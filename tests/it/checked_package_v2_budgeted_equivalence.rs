// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! A sufficient budget returns the unlimited budget's outcome (TC-472).

use crate::fspec_read_proof::assert_admitted_views_equal;
use crate::support::checked_package::{
    canonical, evidence_for, index_fixture_node_ids, least_storage_bound, v2_all_families,
    v2_nominal, v2_reference_chain,
};
use filament_contract_model::{
    initialize_operation_catalog, CheckedPackageEvidence, CheckedPackageReadLimits,
    CheckedPackageRefusalCode, CheckedPackageV2, CheckedPackageV2BudgetedReadResult,
    CheckedPackageV2ReadResult, NativeJoinBudget,
};
use filament_exact::{StorageBudget, StorageClass};
use ix_trace_rs::trace;
use serde_json::Value;

struct Input {
    label: String,
    bytes: Vec<u8>,
    evidence: CheckedPackageEvidence,
    limits: CheckedPackageReadLimits,
}

fn input(label: &str, value: &Value) -> Input {
    let mut wire = value.clone();
    index_fixture_node_ids(&mut wire);
    Input {
        label: label.to_owned(),
        bytes: canonical(&wire),
        evidence: evidence_for(&wire),
        limits: CheckedPackageReadLimits::bounded(),
    }
}

/// The TC-048 vectors this repository builds (the shared fixtures and every
/// admitted catalogue control), then refused and incomplete variants of them.
fn corpus() -> Vec<Input> {
    let mut inputs = vec![
        input("all_families", &v2_all_families()),
        input("nominal", &v2_nominal()),
    ];
    let catalog: Value = serde_json::from_str(
        filament_verification_contracts::operation_catalog::CHECKED_OPERATION_CATALOG_V1,
    )
    .expect("the reader's catalogue is JSON");
    for entry in catalog["operations"].as_array().expect("operations") {
        let identity = entry["identity"].as_str().expect("identity");
        if let Some(package) =
            crate::checked_package_v2_catalogue_differential::admitted_fixture(identity)
        {
            inputs.push(input(identity, &package));
        }
    }
    let (chain, _) = v2_reference_chain(64);
    let mut chain_limits = CheckedPackageReadLimits::bounded();
    chain_limits.nodes = chain_limits.nodes.max(10_000);
    inputs.push(Input {
        label: "reference_chain".to_owned(),
        evidence: evidence_for(&v2_all_families()),
        bytes: chain,
        limits: chain_limits,
    });

    let base = input("base", &v2_all_families());
    let mut refused = Vec::new();
    refused.push(Input {
        label: "truncated".to_owned(),
        bytes: base.bytes[..base.bytes.len() / 2].to_vec(),
        evidence: evidence_for(&v2_all_families()),
        limits: base.limits,
    });
    refused.push(Input {
        label: "not_json".to_owned(),
        bytes: b"not json".to_vec(),
        evidence: evidence_for(&v2_all_families()),
        limits: base.limits,
    });
    let mut missing_name = v2_all_families();
    missing_name.as_object_mut().expect("object").remove("name");
    refused.push(Input {
        label: "missing_name".to_owned(),
        bytes: canonical(&missing_name),
        evidence: evidence_for(&v2_all_families()),
        limits: base.limits,
    });
    let mut over_bytes = input("over_bytes", &v2_all_families());
    over_bytes.limits.bytes = 16;
    refused.push(over_bytes);
    inputs.extend(refused);
    inputs
}

fn plain(input: &Input) -> CheckedPackageV2ReadResult {
    CheckedPackageV2::read(&input.bytes, input.limits, &input.evidence)
}

fn budgeted(input: &Input, budget: &mut NativeJoinBudget) -> CheckedPackageV2BudgetedReadResult {
    CheckedPackageV2::read_with_budget(&input.bytes, input.limits, &input.evidence, budget)
}

/// A context bound to its own storage owner of `bound` bytes.
fn owned(visits: u64, bound: u64) -> (NativeJoinBudget, StorageBudget) {
    let storage = StorageBudget::new(StorageClass::Workspace, bound);
    let bounds = filament_contract_model::exact_fixture::bounds();
    (
        NativeJoinBudget::new(visits, bound).with_execution(&bounds, &storage),
        storage,
    )
}

/// The least storage bound under which the read does not stop on storage.
fn storage_need(input: &Input) -> u64 {
    least_storage_bound(u64::from(u32::MAX), |bound| {
        !matches!(
            budgeted(input, &mut owned(u64::MAX, bound).0),
            CheckedPackageV2BudgetedReadResult::Stopped(_)
        )
    })
}

/// Over the corpus, every budget at least as large as the read's measured
/// visit count and storage need returns the unlimited budget's outcome,
/// equal to the unbudgeted read's; a repeated read visits the same and
/// leaves nothing live once its outcome drops.
#[trace("TC-472", "FR-038-AC-512")]
#[test]
fn a_sufficient_budget_returns_the_unlimited_budgets_outcome_over_the_corpus() {
    initialize_operation_catalog().expect("catalogue reads");
    let inputs = corpus();
    assert!(inputs.len() > 10, "the corpus is not trivial");
    let mut admitted = 0;
    for input in &inputs {
        let label = &input.label;
        let mut unlimited = NativeJoinBudget::unlimited();
        let reference = budgeted(input, &mut unlimited);
        let work = unlimited.visits();
        let storage = storage_need(input);

        // The unbudgeted entry maps onto the same outcome.
        let unbudgeted = plain(input);
        match (&unbudgeted, &reference) {
            (
                CheckedPackageV2ReadResult::Admitted(left),
                CheckedPackageV2BudgetedReadResult::Admitted(right),
            ) => {
                assert_admitted_views_equal(left, right, label);
                admitted += 1;
            }
            (
                CheckedPackageV2ReadResult::Refused(left),
                CheckedPackageV2BudgetedReadResult::Refused(right),
            ) => {
                assert_eq!(left, right, "{label}");
            }
            (
                CheckedPackageV2ReadResult::Incomplete(left),
                CheckedPackageV2BudgetedReadResult::Incomplete(right),
            ) => assert_eq!(left, right, "{label}"),
            (left, right) => panic!("{label}: mismatched public outcomes: {left:?} / {right:?}"),
        }

        // Limits exactly at, and well above, the measured requirement.
        for (work_limit, storage_limit) in [
            (work, storage),
            (work, u64::MAX),
            (u64::MAX, storage),
            (work.saturating_add(1), storage.saturating_add(1)),
        ] {
            let (mut sufficient, owner) = owned(work_limit, storage_limit);
            let result = budgeted(input, &mut sufficient);
            assert_eq!(
                result, reference,
                "{label}: limits {work_limit}/{storage_limit}"
            );
            if let (
                CheckedPackageV2BudgetedReadResult::Admitted(expected),
                CheckedPackageV2BudgetedReadResult::Admitted(actual),
            ) = (&reference, &result)
            {
                assert_admitted_views_equal(expected, actual, label);
            }
            assert_eq!(sufficient.visits(), work, "{label}");
            drop(result);
            assert_eq!(owner.live(), 0, "{label}");
        }

        // Repeating the read visits equally and stops at the same place.
        let mut again = NativeJoinBudget::unlimited();
        assert_eq!(budgeted(input, &mut again), reference, "{label}");
        assert_eq!(again.visits(), work, "{label}");
        assert_eq!(again.visit_denial(), unlimited.visit_denial(), "{label}");
        assert_eq!(
            again.denial_locus(),
            unlimited.denial_locus(),
            "{label}"
        );
    }
    assert!(admitted >= 2, "the corpus admits genuine packages");
}

/// Reading the same bytes twice under one-below limits stops at the same
/// outcome and locus, and a stop or visit-limit outcome follows a denial.
#[trace("TC-472", "FR-038-AC-512")]
#[test]
fn a_repeated_insufficient_read_stops_at_the_same_place() {
    initialize_operation_catalog().expect("catalogue reads");
    for input in corpus() {
        let mut measure = NativeJoinBudget::unlimited();
        let reference = budgeted(&input, &mut measure);
        let work = measure.visits();
        let storage = storage_need(&input);
        for (work_limit, storage_limit) in [
            (work.saturating_sub(1), u64::MAX),
            (u64::MAX, storage.saturating_sub(1)),
            (work.saturating_sub(1), storage.saturating_sub(1)),
        ] {
            // A structural refusal checked before any visit or reservation
            // (for example Bytes) has nothing to deny, so it stays equal.
            let run = || {
                let (mut budget, owner) = owned(work_limit, storage_limit);
                let result = budgeted(&input, &mut budget);
                let stopped = matches!(result, CheckedPackageV2BudgetedReadResult::Stopped(_));
                let outcome = (
                    result,
                    budget.visits(),
                    budget.visit_denial(),
                    budget.denial_locus(),
                    stopped,
                );
                assert!(!stopped || owner.live() == 0, "{}", input.label);
                outcome
            };
            let first = run();
            assert_eq!(
                first,
                run(),
                "{}: {work_limit}/{storage_limit}",
                input.label
            );
            if first.2.is_some() || first.4 {
                assert!(
                    first.3.is_some(),
                    "{}: a denial has a locus",
                    input.label
                );
                assert!(
                    matches!(
                        first.0,
                        CheckedPackageV2BudgetedReadResult::Incomplete(_)
                            | CheckedPackageV2BudgetedReadResult::Stopped(_)
                    ),
                    "{}: no package or semantic refusal after a denial",
                    input.label
                );
            } else {
                assert_eq!(
                    first.0, reference,
                    "{}: structural refusal without a denial",
                    input.label
                );
            }
        }
    }
}

/// An earlier header fault wins over a second malformed member under every
/// sufficient resource combination; the complete typed refusal is preserved.
#[trace("TC-472", "FR-038-AC-512")]
#[test]
fn sufficient_budgets_preserve_the_first_refusal_with_two_header_faults() {
    let mut wire = v2_all_families();
    // Prepare genuine node identities and evidence before introducing faults:
    // fixture indexing requires the package name that this input removes.
    index_fixture_node_ids(&mut wire);
    let evidence = evidence_for(&wire);
    wire["contract_version"] = Value::String("unknown-version".into());
    wire.as_object_mut().expect("package").remove("name");
    let input = Input {
        label: "version before missing name".into(),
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
    let mut measured = NativeJoinBudget::unlimited();
    let CheckedPackageV2BudgetedReadResult::Refused(reference) = budgeted(&input, &mut measured)
    else {
        panic!("the unlimited budget must preserve the semantic refusal");
    };
    assert_eq!(reference, expected);
    let storage = storage_need(&input);
    for (work, storage) in [
        (measured.visits(), storage),
        (u64::MAX, storage),
        (measured.visits(), u64::MAX),
    ] {
        let (mut budget, _owner) = owned(work, storage);
        let CheckedPackageV2BudgetedReadResult::Refused(actual) = budgeted(&input, &mut budget)
        else {
            panic!("sufficient {work}/{storage} must preserve the first refusal");
        };
        assert_eq!(actual, expected);
        assert_eq!(budget.visit_denial(), None);
    }
}

/// Core accounting performs no derived lowering; explicit AC512 comparisons
/// keep every public-consumer check even without a full-proof environment.
#[trace("TC-472", "FR-038-AC-512")]
#[test]
fn core_outcome_comparison_does_not_lower_but_explicit_view_proof_visits_every_node() {
    use crate::fspec_read_proof::equivalence::{take_oracle_visits, OracleVisits, ReadViewScope};
    let input = input("original nominal scope control", &v2_nominal());
    let left = plain(&input);
    let right = budgeted(&input, &mut NativeJoinBudget::unlimited());
    let (
        CheckedPackageV2ReadResult::Admitted(left),
        CheckedPackageV2BudgetedReadResult::Admitted(right_package),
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

#[cfg(feature = "test-support")]
#[trace("TC-472", "FR-038-AC-512")]
#[test]
fn core_observer_keeps_reader_values_and_full_observer_checks_every_node() {
    use crate::fspec_read_proof::{equivalence::take_oracle_visits, Counter, ReadViewScope};
    struct ScopeCounter;
    impl Counter for ScopeCounter {
        fn measure(read: impl FnOnce()) -> u64 {
            crate::measure_fspec_read_requests(read)
        }
    }
    let input = input("original nominal observer scope", &v2_nominal());
    take_oracle_visits();
    let (core, core_events) = crate::fspec_read_proof::observe_native_with_scope::<ScopeCounter>(
        &input.bytes,
        &input.evidence,
        input.limits,
        u64::MAX,
        u64::MAX,
        ReadViewScope::Core,
    );
    let CheckedPackageV2BudgetedReadResult::Admitted(package) = &core.result else {
        panic!("genuine nominal control must admit");
    };
    let nodes = package.resolved_graph().nodes.len();
    assert!(nodes > 0);
    assert!(!core_events.is_empty());
    assert_eq!(take_oracle_visits().lower_calls, 0);
    let (full, full_events) = crate::fspec_read_proof::observe_native_with_scope::<ScopeCounter>(
        &input.bytes,
        &input.evidence,
        input.limits,
        u64::MAX,
        u64::MAX,
        ReadViewScope::Full,
    );
    assert_eq!(core.result, full.result);
    assert_eq!(core.requested, full.requested);
    assert_eq!(core.budget, full.budget);
    assert_eq!(core_events, full_events);
    let full_visits = take_oracle_visits();
    assert_eq!(
        full_visits.comparisons, 2,
        "OFF/count and OFF/record full comparisons"
    );
    assert_eq!(full_visits.nodes, 2 * nodes);
    assert_eq!(full_visits.lower_calls, 4 * nodes);
    // Existing explicit AC512 providers use this unscoped API. Its strong
    // semantics remain independent of any process proof-mode environment.
    let (legacy, legacy_events) = crate::fspec_read_proof::observe_native::<ScopeCounter>(
        &input.bytes,
        &input.evidence,
        input.limits,
        u64::MAX,
        u64::MAX,
    );
    assert_eq!(legacy.result, full.result);
    assert_eq!(legacy.requested, full.requested);
    assert_eq!(legacy.budget, full.budget);
    assert_eq!(legacy_events, full_events);
    let legacy_visits = take_oracle_visits();
    assert_eq!(legacy_visits.comparisons, 2);
    assert_eq!(legacy_visits.nodes, 2 * nodes);
    assert_eq!(legacy_visits.lower_calls, 4 * nodes);
}

#[cfg(feature = "test-support")]
#[trace("TC-472", "FR-038-AC-512")]
#[test]
fn direct_full_native_reference_checks_admitted_views_without_a_mode_environment() {
    use crate::fspec_read_proof::{equivalence::take_oracle_visits, Counter};
    struct ScopeCounter;
    impl Counter for ScopeCounter {
        fn measure(read: impl FnOnce()) -> u64 {
            crate::measure_fspec_read_requests(read)
        }
    }
    let input = input("original nominal direct full proof", &v2_nominal());
    let reference = crate::fspec_read_proof::measure_at::<ScopeCounter>(
        &input.bytes,
        &input.evidence,
        input.limits,
        u64::MAX,
        u64::MAX,
    );
    let CheckedPackageV2BudgetedReadResult::Admitted(package) = &reference.result else {
        panic!("genuine nominal control must admit");
    };
    let nodes = package.resolved_graph().nodes.len();
    take_oracle_visits();
    let (_, events, complete) = crate::fspec_read_proof::full_native_reference(
        &input.bytes,
        input.limits,
        &input.evidence,
        &reference,
        None,
    );
    assert_eq!(complete["outcome"], "admitted");
    assert_eq!(
        complete["public_view_equivalence"],
        "derived-views-and-per-node-lowering"
    );
    assert!(!events.is_empty());
    let visits = take_oracle_visits();
    assert!(visits.comparisons > 0);
    assert_eq!(visits.nodes, visits.comparisons * nodes);
    assert_eq!(visits.lower_calls, 2 * visits.nodes);
}
