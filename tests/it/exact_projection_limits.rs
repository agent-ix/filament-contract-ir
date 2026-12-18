// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Public admitted type reads with finite work and deep or cyclic type graphs.

use crate::support::checked_package::{
    canonical, evidence_for, evidence_with_document, node_id, nominal_package, select_model,
    settle, structural_id,
};
use filament_contract_model::{
    CheckedNodeId, CheckedPackageReadLimits, CheckedPackageRefusalCause, CheckedPackageRefusalCode,
    CheckedPackageV2, CheckedPackageV2ReadResult, ExactTypeProjectionErrorCode, NativeJoinBudget,
    NativeJoinChargeKind, NativeJoinLocus, NativeJoinLocusSource, SelectedExactDeclarationForm,
    SelectedExactDeclarationRow, SelectedExactFieldRow, SelectedExactIdentities,
    SelectedExactIdentity,
};
use filament_exact::{
    Integer, IntegerInterval, MemberId, MemberOwner, NodeKey, PathSegment, Presence, ValueType,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};

use crate::support::fspec_text_inputs;

fn node(name: &str, tag: &str, form: &str, ty: &str, dependencies: &[&str], body: Value) -> Value {
    {
        let mut node = json!({"node_id": node_id(name), "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": tag, "semantic_form": form, "semantic_type": node_id(ty),
        "dependencies": dependencies.iter().map(|name| node_id(name)).collect::<Vec<_>>(),
        "occurrences": [{"role": "type", "ordinal": 0}], "body": body});
        crate::support::checked_package::carry_check_mode(&mut node);
        node
    }
}

fn package(nodes: Vec<Value>) -> Value {
    let mut wire = nominal_package(&[]);
    wire["semantic_graph"]["nodes"] = Value::Array(nodes);
    settle(&mut wire);
    wire
}

fn read(wire: &Value) -> CheckedPackageV2ReadResult {
    let bytes = canonical(wire);
    CheckedPackageV2::read(
        &bytes,
        CheckedPackageReadLimits {
            bytes: u64::try_from(bytes.len()).expect("fixture length fits the reader budget"),
            ..CheckedPackageReadLimits::bounded()
        },
        &evidence_for(wire),
    )
}

fn admitted(wire: &Value) -> Box<CheckedPackageV2> {
    match read(wire) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("independent type graph must admit: {other:?}"),
    }
}

#[trace("TC-467", "FR-358-AC-8")]
#[test]
fn original_limits_survive_stage_projection_and_later_shared_exhaustion() {
    let wire = package(vec![node(
        "integer",
        "scalar_type",
        "integer",
        "integer",
        &[],
        json!({"term":"aggregate","members":[]}),
    )]);
    let package = admitted(&wire);
    let integer: CheckedNodeId = serde_json::from_value(node_id("integer")).unwrap();
    let mut stage = NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut stage_account =
        filament_contract_model::test_support::read_account_with_work(stage.work_limit());
    let identities = SelectedExactIdentities::from_stage_rows(
        &package,
        [],
        [],
        &mut stage,
        &mut stage_account.cursor(),
    )
    .expect("genuine empty stage joins this admitted package");
    let mut projection = NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut projection_account =
        filament_contract_model::test_support::read_account_with_work(projection.work_limit());
    let expected = package
        .project_exact_type(
            &integer,
            &identities,
            &mut projection,
            &mut projection_account.cursor(),
        )
        .expect("scalar projection");
    let stage_charge = crate::native_join_budget::projection_charge(&stage, &mut stage_account);
    let projection_charge =
        crate::native_join_budget::projection_charge(&projection, &mut projection_account);
    assert!(projection_charge.work > 0 && projection_charge.storage > 0);

    for kind in [NativeJoinChargeKind::Work, NativeJoinChargeKind::Storage] {
        let (work, storage) = match kind {
            NativeJoinChargeKind::Work => {
                (stage_charge.work + 2 * projection_charge.work - 1, u64::MAX)
            }
            NativeJoinChargeKind::Storage => (
                u64::MAX,
                stage_charge.storage + 2 * projection_charge.storage - 1,
            ),
        };
        assert_ne!(work, storage);
        let mut shared = NativeJoinBudget::new(work, storage);
        let mut shared_account =
            filament_contract_model::test_support::read_account_with_work(shared.work_limit());
        assert_eq!(
            (shared.work_limit(), shared.storage_limit()),
            (work, storage)
        );
        let joined = SelectedExactIdentities::from_stage_rows(
            &package,
            [],
            [],
            &mut shared,
            &mut shared_account.cursor(),
        )
        .expect("initial stage fits the shared allowance");
        assert_eq!(joined, identities);
        assert_eq!(
            (shared.work_limit(), shared.storage_limit()),
            (work, storage)
        );
        assert_eq!(
            package.project_exact_type(
                &integer,
                &joined,
                &mut shared,
                &mut shared_account.cursor()
            ),
            Ok(expected.clone())
        );
        assert_eq!(
            crate::native_join_budget::projection_charge(&shared, &mut shared_account).work,
            stage_charge.work + projection_charge.work
        );
        assert_eq!(
            shared.consumed().storage,
            stage_charge.storage + projection_charge.storage
        );
        assert_eq!(
            (shared.work_limit(), shared.storage_limit()),
            (work, storage)
        );
        let error = package
            .project_exact_type(&integer, &joined, &mut shared, &mut shared_account.cursor())
            .expect_err("second projection exceeds the cumulative allowance");
        let bound = match kind {
            NativeJoinChargeKind::Work => work,
            NativeJoinChargeKind::Storage => storage,
        };
        assert_eq!(error.configured_bound, Some(bound));
        if kind == NativeJoinChargeKind::Work {
            assert!(error.accounting.is_some());
            assert_eq!(shared.first_unpaid(), None);
        } else {
            crate::native_join_budget::assert_projection_stop(
                &shared,
                error.denied,
                error.accounting.is_some(),
            );
        }
        assert_eq!(error.denied.expect("native denial").kind, kind);
        assert_eq!(shared.last_success_delta(), None);
        assert_eq!(
            (shared.work_limit(), shared.storage_limit()),
            (work, storage)
        );
        assert!(
            crate::native_join_budget::projection_charge(&shared, &mut shared_account).work <= work
                && shared.consumed().storage <= storage
        );
    }
}

/// Trace: TC-471, FR-358-AC-10.
#[trace("TC-471", "FR-358-AC-10")]
#[test]
fn external_locus_charges_accumulate_with_the_following_native_read() {
    let wire = package(vec![node(
        "integer",
        "scalar_type",
        "integer",
        "integer",
        &[],
        json!({"term":"aggregate","members":[]}),
    )]);
    let package = admitted(&wire);
    let integer: CheckedNodeId = serde_json::from_value(node_id("integer")).unwrap();
    let mut measured = NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut measured_account =
        filament_contract_model::test_support::read_account_with_work(measured.work_limit());
    let selected = SelectedExactIdentities::from_stage_rows(
        &package,
        [],
        [],
        &mut measured,
        &mut measured_account.cursor(),
    )
    .unwrap();
    let expected = package
        .project_exact_type(
            &integer,
            &selected,
            &mut measured,
            &mut measured_account.cursor(),
        )
        .unwrap();
    let native_work =
        crate::native_join_budget::projection_charge(&measured, &mut measured_account).work;

    {
        let mut exact = NativeJoinBudget::new(native_work + 4, u64::MAX);
        let mut exact_account =
            filament_contract_model::test_support::read_account_with_work(exact.work_limit());
        assert!(matches!(
            crate::native_join_budget::grant_prefix(&mut exact_account.cursor(), 4),
            filament_exact::accounting_v2::AdmissionResult::Granted(_)
        ));
        let joined = SelectedExactIdentities::from_stage_rows(
            &package,
            [],
            [],
            &mut exact,
            &mut exact_account.cursor(),
        )
        .unwrap();
        assert_eq!(
            package.project_exact_type(&integer, &joined, &mut exact, &mut exact_account.cursor()),
            Ok(expected.clone())
        );
        assert_eq!(
            crate::native_join_budget::projection_charge(&exact, &mut exact_account).work,
            native_work + 4
        );

        let mut short = NativeJoinBudget::new(native_work + 3, u64::MAX);
        let mut short_account =
            filament_contract_model::test_support::read_account_with_work(short.work_limit());
        assert!(matches!(
            crate::native_join_budget::grant_prefix(&mut short_account.cursor(), 4),
            filament_exact::accounting_v2::AdmissionResult::Granted(_)
        ));
        let joined = SelectedExactIdentities::from_stage_rows(
            &package,
            [],
            [],
            &mut short,
            &mut short_account.cursor(),
        )
        .unwrap();
        let refusal = package
            .project_exact_type(&integer, &joined, &mut short, &mut short_account.cursor())
            .unwrap_err();
        assert_eq!(refusal.code, ExactTypeProjectionErrorCode::ExhaustedWork);
        assert!(refusal.accounting.is_some());
        assert_eq!(short.first_unpaid(), None);
    }
}

/// Trace: FR-358-AC-9, FR-357-AC-15.
#[trace("TC-467", "FR-358-AC-9", "FR-357-AC-15")]
#[test]
fn external_charges_compose_with_native_stage_and_projection() {
    let wire = package(vec![node(
        "integer",
        "scalar_type",
        "integer",
        "integer",
        &[],
        json!({"term":"aggregate","members":[]}),
    )]);
    let package = admitted(&wire);
    let integer: CheckedNodeId = serde_json::from_value(node_id("integer")).unwrap();
    let locus = NativeJoinLocus {
        source: NativeJoinLocusSource::Package,
        form: "driver selection",
    };
    let mut measured = NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut measured_account =
        filament_contract_model::test_support::read_account_with_work(measured.work_limit());
    let selected = SelectedExactIdentities::from_stage_rows(
        &package,
        [],
        [],
        &mut measured,
        &mut measured_account.cursor(),
    )
    .unwrap();
    let stage = crate::native_join_budget::projection_charge(&measured, &mut measured_account);
    let expected = package
        .project_exact_type(
            &integer,
            &selected,
            &mut measured,
            &mut measured_account.cursor(),
        )
        .unwrap();
    let native = crate::native_join_budget::projection_charge(&measured, &mut measured_account);
    let work_limit = native.work + 2;
    let storage_limit = native.storage + 3;

    let mut exact = NativeJoinBudget::new(work_limit, storage_limit);
    let mut exact_account =
        filament_contract_model::test_support::read_account_with_work(exact.work_limit());
    exact.resume();
    assert!(matches!(
        crate::native_join_budget::grant_prefix(&mut exact_account.cursor(), 2),
        filament_exact::accounting_v2::AdmissionResult::Granted(_)
    ));
    assert_eq!(
        exact.accounted_charge(NativeJoinChargeKind::Storage, 3, locus),
        Ok(())
    );
    let joined = SelectedExactIdentities::from_stage_rows(
        &package,
        [],
        [],
        &mut exact,
        &mut exact_account.cursor(),
    )
    .unwrap();
    assert_eq!(joined, selected);
    assert_eq!(
        package.project_exact_type(&integer, &joined, &mut exact, &mut exact_account.cursor()),
        Ok(expected)
    );
    assert_eq!(
        crate::native_join_budget::projection_charge(&exact, &mut exact_account).work,
        work_limit
    );
    assert_eq!(exact.consumed().storage, storage_limit);
    assert_eq!(
        (exact.work_limit(), exact.storage_limit()),
        (work_limit, storage_limit)
    );

    let mut short = NativeJoinBudget::new(work_limit - 1, storage_limit);
    let mut short_account =
        filament_contract_model::test_support::read_account_with_work(short.work_limit());
    short.resume();
    assert!(matches!(
        crate::native_join_budget::grant_prefix(&mut short_account.cursor(), 2),
        filament_exact::accounting_v2::AdmissionResult::Granted(_)
    ));
    assert_eq!(
        short.accounted_charge(NativeJoinChargeKind::Storage, 3, locus),
        Ok(())
    );
    let joined = SelectedExactIdentities::from_stage_rows(
        &package,
        [],
        [],
        &mut short,
        &mut short_account.cursor(),
    )
    .unwrap();
    assert_eq!(
        crate::native_join_budget::projection_charge(&short, &mut short_account).work,
        stage.work + 2
    );
    let refusal = package
        .project_exact_type(&integer, &joined, &mut short, &mut short_account.cursor())
        .unwrap_err();
    assert_eq!(refusal.code, ExactTypeProjectionErrorCode::ExhaustedWork);
    assert!(refusal.accounting.is_some());
    assert_eq!(short.first_unpaid(), None);
    assert_eq!(refusal.configured_bound, Some(work_limit - 1));
    assert_eq!(
        (short.work_limit(), short.storage_limit()),
        (work_limit - 1, storage_limit)
    );

    let mut storage_short = NativeJoinBudget::new(work_limit, storage_limit - 1);
    let mut storage_short_account =
        filament_contract_model::test_support::read_account_with_work(storage_short.work_limit());
    storage_short.resume();
    assert!(matches!(
        crate::native_join_budget::grant_prefix(&mut storage_short_account.cursor(), 2),
        filament_exact::accounting_v2::AdmissionResult::Granted(_)
    ));
    assert_eq!(
        storage_short.accounted_charge(NativeJoinChargeKind::Storage, 3, locus),
        Ok(())
    );
    let joined = SelectedExactIdentities::from_stage_rows(
        &package,
        [],
        [],
        &mut storage_short,
        &mut storage_short_account.cursor(),
    )
    .unwrap();
    let refusal = package
        .project_exact_type(
            &integer,
            &joined,
            &mut storage_short,
            &mut storage_short_account.cursor(),
        )
        .unwrap_err();
    assert_eq!(refusal.code, ExactTypeProjectionErrorCode::ExhaustedStorage);
    crate::native_join_budget::assert_projection_stop(
        &storage_short,
        refusal.denied,
        refusal.accounting.is_some(),
    );
    assert_eq!(refusal.configured_bound, Some(storage_limit - 1));
    assert!(storage_short.consumed().storage < storage_limit);
}

#[trace("TC-467", "FR-358-AC-8")]
#[test]
fn original_zero_and_diagnostic_bounds_are_present_but_semantic_refusals_have_none() {
    let wire = package(vec![
        node(
            "integer",
            "scalar_type",
            "integer",
            "integer",
            &[],
            json!({"term":"aggregate","members":[]}),
        ),
        node(
            "text",
            "scalar_type",
            "text",
            "text",
            &[],
            json!({"term":"aggregate","members":[]}),
        ),
    ]);
    let package = admitted(&wire);
    for (work, storage, kind) in [
        (0, 10_000, NativeJoinChargeKind::Work),
        (0, 1, NativeJoinChargeKind::Work),
        (10_000, 0, NativeJoinChargeKind::Storage),
    ] {
        let mut budget = NativeJoinBudget::new(work, storage);
        let mut budget_account =
            filament_contract_model::test_support::read_account_with_work(budget.work_limit());
        let error = SelectedExactIdentities::from_stage_rows(
            &package,
            [],
            [],
            &mut budget,
            &mut budget_account.cursor(),
        )
        .expect_err("stage cannot exceed its original configured bound");
        assert_eq!(error.configured_bound, Some(0));
        if kind == NativeJoinChargeKind::Work {
            assert!(error.accounting.is_some());
            assert_eq!(budget.first_unpaid(), None);
        } else {
            crate::native_join_budget::assert_projection_stop(
                &budget,
                error.denied,
                error.accounting.is_some(),
            );
        }
        assert_eq!(error.denied.expect("first unpaid charge").kind, kind);
        assert_eq!(error.requested, None);
        assert_eq!(
            (budget.work_limit(), budget.storage_limit()),
            (work, storage)
        );
    }
    let text: CheckedNodeId = serde_json::from_value(node_id("text")).unwrap();
    let identities = SelectedExactIdentities::empty();
    let mut ample = NativeJoinBudget::new(10_000, 20_000);
    let mut ample_account =
        filament_contract_model::test_support::read_account_with_work(ample.work_limit());
    let semantic = package
        .project_exact_type(&text, &identities, &mut ample, &mut ample_account.cursor())
        .expect_err("unsupported native type is a semantic refusal");
    assert_eq!(
        semantic.code,
        ExactTypeProjectionErrorCode::UnsupportedExactType
    );
    assert_eq!(semantic.configured_bound, None);
    assert_eq!(semantic.denied, None);
    let storage = ample.consumed().storage - 1;
    let mut short = NativeJoinBudget::new(10_000, storage);
    let mut short_account =
        filament_contract_model::test_support::read_account_with_work(short.work_limit());
    let compact = package
        .project_exact_type(&text, &identities, &mut short, &mut short_account.cursor())
        .expect_err("complete semantic diagnostic is unaffordable");
    assert_eq!(compact.code, ExactTypeProjectionErrorCode::ExhaustedStorage);
    assert_eq!(compact.configured_bound, Some(storage));
    crate::native_join_budget::assert_projection_stop(
        &short,
        compact.denied,
        compact.accounting.is_some(),
    );
    assert_eq!(compact.requested, None);
    assert_eq!(
        (short.work_limit(), short.storage_limit()),
        (10_000, storage)
    );
}

#[trace("TC-468", "FR-359-AC-1", "FR-359-AC-2", "FR-359-AC-3", "FR-359-AC-5")]
#[test]
fn exact_projection_charges_complete_values_and_semantic_diagnostics() {
    let empty = json!({"term":"aggregate","members":[]});
    let wire = package(vec![
        node("integer", "scalar_type", "integer", "integer", &[], empty),
        node(
            "text",
            "scalar_type",
            "text",
            "text",
            &[],
            json!({"term":"aggregate","members":[]}),
        ),
    ]);
    let admitted = admitted(&wire);
    let cloned = admitted.clone();
    let identities = SelectedExactIdentities::empty();
    let integer: CheckedNodeId = serde_json::from_value(node_id("integer")).unwrap();
    let text: CheckedNodeId = serde_json::from_value(node_id("text")).unwrap();

    let mut ample = NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut ample_account =
        filament_contract_model::test_support::read_account_with_work(ample.work_limit());
    let expected = admitted
        .project_exact_type(
            &integer,
            &identities,
            &mut ample,
            &mut ample_account.cursor(),
        )
        .expect("scalar projects");
    let required = crate::native_join_budget::projection_charge(&ample, &mut ample_account);
    assert!(required.work > 0 && required.storage > 0);
    let mut exact = NativeJoinBudget::new(required.work, required.storage);
    let mut exact_account =
        filament_contract_model::test_support::read_account_with_work(exact.work_limit());
    assert_eq!(
        admitted.project_exact_type(
            &integer,
            &identities,
            &mut exact,
            &mut exact_account.cursor()
        ),
        Ok(expected.clone())
    );
    assert_eq!(
        crate::native_join_budget::projection_delta(&exact, &mut exact_account, 0),
        required
    );
    for kind in [NativeJoinChargeKind::Work, NativeJoinChargeKind::Storage] {
        let mut short = match kind {
            NativeJoinChargeKind::Work => {
                NativeJoinBudget::new(required.work - 1, required.storage)
            }
            NativeJoinChargeKind::Storage => {
                NativeJoinBudget::new(required.work, required.storage - 1)
            }
        };
        let mut short_account =
            filament_contract_model::test_support::read_account_with_work(short.work_limit());
        let error = admitted
            .project_exact_type(
                &integer,
                &identities,
                &mut short,
                &mut short_account.cursor(),
            )
            .unwrap_err();
        assert_eq!(error.denied.unwrap().kind, kind);
        assert_eq!(error.requested, None);
        assert_eq!(error.at, None);
        assert_eq!(error.form, None);
        assert_eq!(short.last_success_delta(), None);
        crate::native_join_budget::assert_projection_stop(
            &short,
            error.denied,
            error.accounting.is_some(),
        );
    }
    let mut stage_ample = NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut stage_ample_account =
        filament_contract_model::test_support::read_account_with_work(stage_ample.work_limit());
    let staged = SelectedExactIdentities::from_stage_rows(
        &admitted,
        [],
        [],
        &mut stage_ample,
        &mut stage_ample_account.cursor(),
    )
    .expect("empty selected stage admits");
    let stage_storage = stage_ample.consumed().storage;
    assert!(stage_storage > 0);
    let mut shared = NativeJoinBudget::new(u64::MAX, stage_storage + required.storage - 1);
    let mut shared_account =
        filament_contract_model::test_support::read_account_with_work(shared.work_limit());
    SelectedExactIdentities::from_stage_rows(
        &admitted,
        [],
        [],
        &mut shared,
        &mut shared_account.cursor(),
    )
    .expect("prior stage is affordable");
    let shared_error = admitted
        .project_exact_type(&integer, &staged, &mut shared, &mut shared_account.cursor())
        .unwrap_err();
    assert_eq!(
        shared_error.code,
        ExactTypeProjectionErrorCode::ExhaustedStorage
    );
    assert_eq!(
        shared.first_unpaid().unwrap().kind,
        NativeJoinChargeKind::Storage
    );
    assert_eq!(shared.last_success_delta(), None);

    let mut semantic_budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut semantic_budget_account =
        filament_contract_model::test_support::read_account_with_work(semantic_budget.work_limit());
    let semantic = admitted
        .project_exact_type(
            &text,
            &identities,
            &mut semantic_budget,
            &mut semantic_budget_account.cursor(),
        )
        .unwrap_err();
    assert_eq!(
        semantic.code,
        ExactTypeProjectionErrorCode::UnsupportedExactType
    );
    assert_eq!(semantic.at.as_deref(), Some(&text));
    let diagnostic_storage = semantic_budget.consumed().storage;
    let mut exact_diagnostic = NativeJoinBudget::new(u64::MAX, diagnostic_storage);
    let mut exact_diagnostic_account =
        filament_contract_model::test_support::read_account_with_work(
            exact_diagnostic.work_limit(),
        );
    assert_eq!(
        admitted.project_exact_type(
            &text,
            &identities,
            &mut exact_diagnostic,
            &mut exact_diagnostic_account.cursor()
        ),
        Err(semantic.clone())
    );
    assert_eq!(exact_diagnostic.last_success_delta(), None);
    for storage in [0, diagnostic_storage - 1] {
        let mut short = NativeJoinBudget::new(u64::MAX, storage);
        let mut short_account =
            filament_contract_model::test_support::read_account_with_work(short.work_limit());
        let error = cloned
            .project_exact_type(&text, &identities, &mut short, &mut short_account.cursor())
            .unwrap_err();
        assert_eq!(error.code, ExactTypeProjectionErrorCode::ExhaustedStorage);
        assert_eq!(error.requested, None);
        assert_eq!(error.at, None);
        assert_eq!(error.form, None);
        assert_eq!(short.last_success_delta(), None);
        assert_eq!(
            short.first_unpaid().unwrap().kind,
            NativeJoinChargeKind::Storage
        );
    }
}

#[trace("FR-352-AC-7", "FR-352-AC-48")]
#[test]
fn admitted_projection_repeats_scalar_and_unsupported_outcomes_on_a_small_stack() {
    std::thread::Builder::new().stack_size(256 * 1024).spawn(|| {
        let empty = || json!({"term": "aggregate", "members": []});
        let mut nodes = vec![node("integer", "scalar_type", "integer", "integer", &[], empty()), node("text", "scalar_type", "text", "text", &[], empty())];
        nodes.push(node("digit", "bounded_domain", "integer_range", "integer", &["integer"], json!({"term": "aggregate", "members": [
            {"term": "binding", "name": "min", "value": {"term": "literal", "type": node_id("integer"), "value_kind": "integer", "value": "0"}},
            {"term": "binding", "name": "max", "value": {"term": "literal", "type": node_id("integer"), "value_kind": "integer", "value": "9"}}
        ]})));
        let mut parameter = node("parameter", "value", "parameter", "digit", &[], json!({"term": "aggregate", "members": [
            {"term": "binding", "name": "name", "value": {"term": "literal", "type": node_id("text"), "value_kind": "text", "value": "digit_parameter"}},
            {"term": "binding", "name": "level", "value": {"term": "literal", "type": node_id("integer"), "value_kind": "integer", "value": "0"}}
        ]}));
        parameter["occurrences"][0]["role"] = json!("expression");
        nodes.push(parameter);
        let mut target = "integer".to_owned();
        for index in 0..4096 {
            let name = format!("deep-{index}");
            nodes.push(node(&name, "composite_type", "option", &name, &[&target], json!({"term": "aggregate", "members": [{"term": "reference", "target": node_id(&target)}]})));
            target = name;
        }
        let mut cyclic = node("cyclic", "composite_type", "option", "cyclic", &["cyclic"], json!({"term": "aggregate", "members": [{"term": "reference", "target": node_id("cyclic") }]}));
        cyclic["recursion_group"] = json!("recursive-type");
        nodes.push(cyclic);
        let wire = package(nodes);
        let mut invalid = wire.clone();
        invalid["semantic_graph"]["nodes"][0]["semantic_type"] = node_id("missing-type");
        match read(&invalid) {
            CheckedPackageV2ReadResult::Refused(error) => {
                assert_eq!(error.code, CheckedPackageRefusalCode::InvalidPackage);
                assert_eq!(error.cause, Some(CheckedPackageRefusalCause::InvalidDerivedShape));
                assert_eq!(error.locus, Some(serde_json::from_value(node_id("integer")).unwrap()));
            }
            other => panic!("an invalid type fixture cannot grant admission: {other:?}"),
        }
        let admitted = admitted(&wire);
        drop(invalid);
        drop(wire);
        let clone = admitted.clone();
        let identities = SelectedExactIdentities::empty();
        let nested = (0..4096).fold(ValueType::Integer, |inner, _| ValueType::option(inner));
        for (name, work, expected) in [
            ("integer", 2, Some(ValueType::Integer)),
            ("parameter", 4, Some(ValueType::Int(IntegerInterval::new(Integer::from(0_i64), Integer::from(9_i64)).unwrap()))),
            (target.as_str(), 4098, Some(nested)), ("cyclic", 64, None),
        ] {
            let id: CheckedNodeId = serde_json::from_value(node_id(name)).unwrap();
            let result = admitted.project_exact_type(&id, &identities, &mut filament_contract_model::NativeJoinBudget::new(work, u64::MAX), &mut filament_contract_model::test_support::read_account_with_work(work).cursor());
            assert_eq!(result, clone.project_exact_type(&id, &identities, &mut filament_contract_model::NativeJoinBudget::new(work, u64::MAX), &mut filament_contract_model::test_support::read_account_with_work(work).cursor()));
            assert_eq!(result, admitted.project_exact_type(&id, &identities, &mut filament_contract_model::NativeJoinBudget::new(work, u64::MAX), &mut filament_contract_model::test_support::read_account_with_work(work).cursor()));
            match expected {
                Some(expected) => {
                    let projection = result.expect("complete Exact type at its exact work limit");
                    assert_eq!(projection.value_type(), &expected);
                    assert_eq!(projection.work(), work);
                    assert_eq!(projection.node(), &id);
                    assert_eq!(projection.record_view(), None);
                }
                None => {
                    let error = result.expect_err("a cyclic option exhausts without a partial view");
                    assert_eq!(error.code, ExactTypeProjectionErrorCode::ExhaustedWork);
                    assert_eq!(error.at, None);
                    assert_eq!(error.form, None);
                    assert_eq!(error.work, work);
                }
            }
            let error = admitted.project_exact_type(&id, &identities, &mut filament_contract_model::NativeJoinBudget::new(work-1, u64::MAX), &mut filament_contract_model::test_support::read_account_with_work(work-1).cursor()).expect_err("one below required work must exhaust");
            assert_eq!(error, clone.project_exact_type(&id, &identities, &mut filament_contract_model::NativeJoinBudget::new(work-1, u64::MAX), &mut filament_contract_model::test_support::read_account_with_work(work-1).cursor()).unwrap_err());
            assert_eq!(error.code, ExactTypeProjectionErrorCode::ExhaustedWork);
            assert_eq!(error.requested, None);
            assert_eq!(error.at, None);
            assert_eq!(error.work, if name == "parameter" { 2 } else { work - 1 });
            assert_eq!(error.form, None);
            assert_eq!(error.denied.unwrap().kind, filament_contract_model::NativeJoinChargeKind::Work);
        }
    }).expect("spawn small-stack reader").join().expect("bounded public reads must not grow the stack with type depth");
}

/// Nominal record handles preserve a recursive type without unfolding it.
/// Every read still visits, witnesses and charges its own nested target.
#[trace("FR-352-AC-7", "TC-468", "FR-359-AC-1")]
#[test]
fn admitted_selected_record_cycle_projects_complete_views_and_charges_inner_targets() {
    std::thread::Builder::new().stack_size(256 * 1024).spawn(|| {
        const MODEL: &str = "limits/selected";
        const COUNT: usize = 128;
        let original = |index| format!("ix://limits/selected/Record{index}");
        let id = |index| structural_id(MODEL, vec![json!("model"), json!("record_value_type"), json!(original(index))], 0);
        let key = |index| NodeKey::new("selected-stage", vec![PathSegment::Text(format!("Record{index}"))], 0).unwrap();
        let member = |index| MemberId::new(MemberOwner::Node(key(index)), "next").unwrap();
        let mut declarations = Vec::new();
        let mut nodes = Vec::new();
        for index in 0..COUNT {
            let next = (index + 1) % COUNT;
            declarations.push(json!({
                "identity": original(index), "displayName": format!("Record{index}"),
                "kind": {"module": MODEL, "name": "record"}, "roles": [], "constraints": [],
                "extensions": [], "unknownPolicy": "reject", "supertypes": [], "operations": [],
                "fields": [{"identity": format!("{}/next", original(index)), "name": "next",
                    "typeRef": original(next), "presence": "required", "nullable": false,
                    "defaultKind": "none", "multiplicity": {"lower": 1, "upper": 1, "ordered": false, "unique": true}}]
            }));
            nodes.push(json!({"node_id": id(index), "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "model", "semantic_form": "record_value_type", "semantic_type": id(index),
                "dependencies": [], "occurrences": [{"role": "type", "ordinal": 0}],
                "owner": {"kind": "model", "identity": MODEL, "node": original(index)},
                "body": {"term": "aggregate", "members": []}}));
        }
        let document = json!({"contractVersion": "2.0.0", "package": {"identity": MODEL, "version": "1.0.0"},
            "constructs": [{"kind": {"module": MODEL, "name": "record"}, "construct": {"meaning": "filament.meaning.model.record-value-type/v1"}}],
            "types": declarations});
        let mut wire = package(nodes);
        select_model(&mut wire, MODEL);
        settle(&mut wire);
        let evidence = evidence_with_document(&wire, MODEL, &document);
        let bytes = canonical(&wire);
        let admitted = match CheckedPackageV2::read(&bytes, CheckedPackageReadLimits {bytes: u64::try_from(bytes.len()).unwrap(), ..CheckedPackageReadLimits::bounded()}, &evidence) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("selected recursive record declarations must admit: {other:?}"),
        };
        let declaration_rows = (0..COUNT).map(|index| SelectedExactDeclarationRow::new(
            serde_json::from_value(id(index)).unwrap(), MODEL, SelectedExactDeclarationForm::RecordValueType,
            original(index), SelectedExactIdentity::Record(key(index)),
        )).collect::<Vec<_>>();
        let field_rows = (0..COUNT).map(|index| SelectedExactFieldRow::new(
            serde_json::from_value(id(index)).unwrap(), MODEL, original(index), format!("{}/next", original(index)), member(index),
        )).collect::<Vec<_>>();
        let identities = SelectedExactIdentities::from_stage_rows(&admitted, declaration_rows.clone(), field_rows.clone(), &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX), &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor()).expect("stage rows join the admitted selected model");
        drop(bytes);
        drop(evidence);
        drop(wire);
        drop(document);
        let clone = admitted.clone();
        let work = u64::try_from(COUNT).unwrap() + 4;
        for index in 0..COUNT {
            let requested: CheckedNodeId = serde_json::from_value(id(index)).unwrap();
            let next = (index + 1) % COUNT;
            let projected = admitted.project_exact_type(&requested, &identities, &mut filament_contract_model::NativeJoinBudget::new(work, u64::MAX), &mut filament_contract_model::test_support::read_account_with_work(work).cursor()).expect("complete nominal recursive record view");
            assert_eq!(clone.project_exact_type(&requested, &identities, &mut filament_contract_model::NativeJoinBudget::new(work, u64::MAX), &mut filament_contract_model::test_support::read_account_with_work(work).cursor()), Ok(projected.clone()));
            assert_eq!(admitted.project_exact_type(&requested, &identities, &mut filament_contract_model::NativeJoinBudget::new(work, u64::MAX), &mut filament_contract_model::test_support::read_account_with_work(work).cursor()), Ok(projected.clone()));
            assert_eq!(projected.node(), &requested);
            assert_eq!(projected.type_node(), &requested);
            assert_eq!(projected.value_type(), &ValueType::Composite(key(index)));
            assert_eq!(projected.work(), work);
            let view = projected.record_view().expect("complete selected record fields");
            assert_eq!(view.record_key(), &key(index));
            let fields = view.fields();
            assert_eq!(fields.len(), 1);
            assert_eq!(fields[0].ir_identity(), format!("{}/next", original(index)));
            assert_eq!(fields[0].name(), "next");
            assert_eq!(fields[0].member_id(), &member(index));
            assert_eq!(fields[0].presence(), Presence::Required);
            assert_eq!(fields[0].value_type(), &ValueType::Composite(key(next)));
            let exhausted = admitted.project_exact_type(&requested, &identities, &mut filament_contract_model::NativeJoinBudget::new(work - 1, u64::MAX), &mut filament_contract_model::test_support::read_account_with_work(work - 1).cursor()).expect_err("inner target inspection must be charged before the complete view");
            assert_eq!(clone.project_exact_type(&requested, &identities, &mut filament_contract_model::NativeJoinBudget::new(work - 1, u64::MAX), &mut filament_contract_model::test_support::read_account_with_work(work - 1).cursor()), Err(exhausted.clone()));
            assert_eq!(exhausted.code, ExactTypeProjectionErrorCode::ExhaustedWork);
            assert_eq!(exhausted.requested, None);
            assert_eq!(exhausted.at, None);
            assert_eq!(exhausted.form, None);
            assert_eq!(exhausted.denied.unwrap().kind, filament_contract_model::NativeJoinChargeKind::Work);
            assert_eq!(exhausted.work, work - 1);
        }
        let requested: CheckedNodeId = serde_json::from_value(id(0)).unwrap();
        let mut stage_ample = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let mut stage_ample_account = filament_contract_model::test_support::read_account_with_work(stage_ample.work_limit());
        let staged = SelectedExactIdentities::from_stage_rows(
            &admitted,
            declaration_rows.clone(),
            field_rows.clone(),
            &mut stage_ample, &mut stage_ample_account.cursor(),
        )
        .expect("selected stage joins");
        let stage_work = crate::native_join_budget::projection_charge(&stage_ample, &mut stage_ample_account).work;
        assert!(stage_work > 0);
        let mut exact_ample = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let mut exact_ample_account = filament_contract_model::test_support::read_account_with_work(exact_ample.work_limit());
        admitted
            .project_exact_type(&requested, &staged, &mut exact_ample, &mut exact_ample_account.cursor())
            .expect("record projects after stage");
        let exact_work = crate::native_join_budget::projection_charge(&exact_ample, &mut exact_ample_account).work;
        let mut shared = NativeJoinBudget::new(stage_work + exact_work - 1, u64::MAX);
        let mut shared_account = filament_contract_model::test_support::read_account_with_work(shared.work_limit());
        SelectedExactIdentities::from_stage_rows(
            &admitted,
            declaration_rows.clone(),
            field_rows.clone(),
            &mut shared, &mut shared_account.cursor(),
        )
        .expect("prior stage remains affordable");
        let denied = admitted
            .project_exact_type(&requested, &staged, &mut shared, &mut shared_account.cursor())
            .unwrap_err();
        assert_eq!(denied.code, ExactTypeProjectionErrorCode::ExhaustedWork);
        assert!(denied.accounting.is_some());
        assert_eq!(denied.denied.unwrap().kind, NativeJoinChargeKind::Work);
        assert_eq!(shared.last_success_delta(), None);
        let target: CheckedNodeId = serde_json::from_value(id(1)).unwrap();
        let missing = SelectedExactIdentities::from_stage_rows(&admitted, declaration_rows.into_iter().filter(|row| row.structural_node != target), field_rows.into_iter().filter(|row| row.record_node != target), &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX), &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor()).unwrap();
        let error = admitted.project_exact_type(&requested, &missing, &mut filament_contract_model::NativeJoinBudget::new(work, u64::MAX), &mut filament_contract_model::test_support::read_account_with_work(work).cursor()).expect_err("a nested record cannot borrow another declaration's identity");
        assert_eq!(error.code, ExactTypeProjectionErrorCode::UnavailableIdentityWitness);
        assert_eq!(error.requested.as_deref(), Some(&requested));
        assert_eq!(error.at.as_deref(), Some(&target));
        assert_eq!(error.form.as_deref(), Some("model/record_value_type"));
    }).expect("spawn supported recursive projection consumer").join().expect("supported nominal targets must remain bounded on a small stack");
}

#[trace("FR-352-AC-47")]
#[test]
fn standalone_text_bounds_preserve_every_profile_and_exact_paid_limits() {
    for profile in filament_exact::TextProfile::ALL {
        let (wire, position) =
            fspec_text_inputs::bounded_literal(1, 64, profile.as_str(), json!("a"));
        let package = admitted(&wire);
        let requested: CheckedNodeId =
            serde_json::from_value(wire["semantic_graph"]["nodes"][position]["node_id"].clone())
                .unwrap();
        let identities = SelectedExactIdentities::empty();
        let mut ample = NativeJoinBudget::new(10_000, 10_000);
        let mut ample_account =
            filament_contract_model::test_support::read_account_with_work(ample.work_limit());
        let expected = package
            .project_exact_type(
                &requested,
                &identities,
                &mut ample,
                &mut ample_account.cursor(),
            )
            .expect("standalone bounded native Text projects");
        assert_eq!(
            expected.value_type(),
            &ValueType::Text(filament_exact::TextType::new(1, 64, profile).unwrap())
        );
        assert_eq!(expected.node(), &requested);
        let required = crate::native_join_budget::projection_charge(&ample, &mut ample_account);
        assert_eq!(required.work, 2 + 1 + 2 + profile.as_str().len() as u64);
        assert!(required.storage >= 8);
        for admitted in [&*package, &*package.clone()] {
            let mut exact = NativeJoinBudget::new(required.work, required.storage);
            let mut exact_account =
                filament_contract_model::test_support::read_account_with_work(exact.work_limit());
            assert_eq!(
                admitted.project_exact_type(
                    &requested,
                    &identities,
                    &mut exact,
                    &mut exact_account.cursor()
                ),
                Ok(expected.clone())
            );
            assert_eq!(
                crate::native_join_budget::projection_delta(&exact, &mut exact_account, 0),
                required
            );
            for kind in [NativeJoinChargeKind::Work, NativeJoinChargeKind::Storage] {
                let mut short = match kind {
                    NativeJoinChargeKind::Work => {
                        NativeJoinBudget::new(required.work - 1, required.storage)
                    }
                    NativeJoinChargeKind::Storage => {
                        NativeJoinBudget::new(required.work, required.storage - 1)
                    }
                };
                let mut short_account =
                    filament_contract_model::test_support::read_account_with_work(
                        short.work_limit(),
                    );
                let error = admitted
                    .project_exact_type(
                        &requested,
                        &identities,
                        &mut short,
                        &mut short_account.cursor(),
                    )
                    .unwrap_err();
                crate::native_join_budget::assert_projection_stop(
                    &short,
                    error.denied,
                    error.accounting.is_some(),
                );
                assert_eq!(error.denied.unwrap().kind, kind);
                assert_eq!(short.last_success_delta(), None);
                assert_eq!(
                    error.code,
                    match kind {
                        NativeJoinChargeKind::Work => ExactTypeProjectionErrorCode::ExhaustedWork,
                        NativeJoinChargeKind::Storage =>
                            ExactTypeProjectionErrorCode::ExhaustedStorage,
                    }
                );
            }
        }
        let mut short_type_storage = NativeJoinBudget::new(required.work, 7);
        let mut short_type_storage_account =
            filament_contract_model::test_support::read_account_with_work(
                short_type_storage.work_limit(),
            );
        let error = package
            .project_exact_type(
                &requested,
                &identities,
                &mut short_type_storage,
                &mut short_type_storage_account.cursor(),
            )
            .unwrap_err();
        let denied = error.denied.unwrap();
        assert_eq!(denied.kind, NativeJoinChargeKind::Storage);
        assert_eq!(denied.amount, 8);
        assert_eq!(
            short_type_storage.first_unpaid_locus().unwrap().form,
            "text_bounds"
        );

        let mut shared = NativeJoinBudget::new(2 * required.work, 2 * required.storage - 1);
        let mut shared_account =
            filament_contract_model::test_support::read_account_with_work(shared.work_limit());
        package
            .project_exact_type(
                &requested,
                &identities,
                &mut shared,
                &mut shared_account.cursor(),
            )
            .unwrap();
        let error = package
            .project_exact_type(
                &requested,
                &identities,
                &mut shared,
                &mut shared_account.cursor(),
            )
            .unwrap_err();
        assert_eq!(error.code, ExactTypeProjectionErrorCode::ExhaustedStorage);
        assert_eq!(
            shared.first_unpaid().unwrap().kind,
            NativeJoinChargeKind::Storage
        );
    }
}

#[trace("FR-352-AC-47")]
#[test]
fn standalone_text_bounds_keep_maximum_length_and_refuse_larger_without_narrowing() {
    for upper in [u64::MAX.to_string(), "18446744073709551616".into()] {
        let (wire, bounds_position) = fspec_text_inputs::text_bounds_package(
            &[
                json!({"name": "min", "value_kind": "integer", "value": "0"}),
                json!({"name": "max", "value_kind": "integer", "value": upper}),
                json!({"name": "text_profile", "value_kind": "text", "value": "nfc"}),
            ],
            "a",
        );
        let position = bounds_position + 1;
        let package = admitted(&wire);
        let requested: CheckedNodeId =
            serde_json::from_value(wire["semantic_graph"]["nodes"][position]["node_id"].clone())
                .unwrap();
        let mut budget = NativeJoinBudget::new(10_000, 10_000);
        let mut budget_account =
            filament_contract_model::test_support::read_account_with_work(budget.work_limit());
        let result = package.project_exact_type(
            &requested,
            &SelectedExactIdentities::empty(),
            &mut budget,
            &mut budget_account.cursor(),
        );
        if upper == u64::MAX.to_string() {
            assert_eq!(
                result.unwrap().value_type(),
                &ValueType::Text(
                    filament_exact::TextType::new(0, u64::MAX, filament_exact::TextProfile::Nfc)
                        .unwrap()
                )
            );
        } else {
            let error = result.unwrap_err();
            assert_eq!(
                error.code,
                ExactTypeProjectionErrorCode::UnsupportedExactType
            );
            assert_eq!(
                error.at.as_ref(),
                Some(&Box::new(
                    serde_json::from_value(
                        wire["semantic_graph"]["nodes"][position]["semantic_type"].clone()
                    )
                    .unwrap()
                ))
            );
            assert_eq!(budget.last_success_delta(), None);
        }
    }
}

fn option_node(name: &str, inner: &str) -> Value {
    node(
        name,
        "composite_type",
        "option",
        name,
        &[inner],
        json!({"term":"aggregate","members":[{"term":"reference","target":node_id(inner)}]}),
    )
}

#[trace("FR-352-AC-48", "FR-352-AC-7")]
#[test]
fn native_options_preserve_nested_shape_bounds_and_every_paid_prefix() {
    use filament_contract_model::SelectedSourceCollectionRow;
    use filament_exact::{CardinalityBound, CollectionKind, CollectionType};
    let mut request = node(
        "request",
        "value",
        "parameter",
        "bounded",
        &[],
        json!({"term":"aggregate","members":[
            {"term":"binding","name":"name","value":{"term":"literal","type":node_id("text"),"value_kind":"text","value":"request"}},
            {"term":"binding","name":"level","value":{"term":"literal","type":node_id("integer"),"value_kind":"integer","value":"0"}}
        ]}),
    );
    request["occurrences"][0]["role"] = json!("expression");
    let wire = package(vec![
        node(
            "boolean",
            "scalar_type",
            "boolean",
            "boolean",
            &[],
            json!({"term":"aggregate","members":[]}),
        ),
        node(
            "integer",
            "scalar_type",
            "integer",
            "integer",
            &[],
            json!({"term":"aggregate","members":[]}),
        ),
        node(
            "text",
            "scalar_type",
            "text",
            "text",
            &[],
            json!({"term":"aggregate","members":[]}),
        ),
        option_node("inner", "boolean"),
        option_node("outer", "inner"),
        node(
            "sequence",
            "composite_type",
            "sequence",
            "sequence",
            &["inner"],
            json!({"term":"aggregate","members":[{"term":"reference","target":node_id("inner")}]}),
        ),
        node(
            "bounded",
            "bounded_domain",
            "collection_bounds",
            "sequence",
            &["sequence"],
            json!({"term":"aggregate","members":[
                {"term":"binding","name":"min","value":{"term":"literal","type":node_id("integer"),"value_kind":"integer","value":"0"}},
                {"term":"binding","name":"max","value":{"term":"literal","type":node_id("integer"),"value_kind":"integer","value":"3"}}
            ]}),
        ),
        option_node("optional_sequence", "bounded"),
        request,
    ]);
    let package = admitted(&wire);
    let id = |name| serde_json::from_value::<CheckedNodeId>(node_id(name)).unwrap();
    let nested = ValueType::option(ValueType::option(ValueType::Boolean));
    let sequence = ValueType::collection(CollectionType::new(
        CollectionKind::Sequence,
        ValueType::option(ValueType::Boolean),
        Some(CardinalityBound::new(0, 3).unwrap()),
    ));
    let identities = SelectedExactIdentities::empty()
        .with_source_collection_rows(
            &package,
            [SelectedSourceCollectionRow {
                structural_node: id("bounded"),
                base_node: id("sequence"),
                key_node: None,
                element_node: id("inner"),
                value_type: sequence.clone(),
            }],
            &mut NativeJoinBudget::new(100_000, 100_000),
            &mut filament_contract_model::test_support::read_account_with_work(100_000).cursor(),
        )
        .unwrap();
    for (name, type_name, value) in [
        ("outer", "outer", nested),
        ("request", "bounded", sequence.clone()),
        (
            "optional_sequence",
            "optional_sequence",
            ValueType::option(sequence),
        ),
    ] {
        let requested = id(name);
        let mut ample = NativeJoinBudget::new(100_000, 100_000);
        let mut ample_account =
            filament_contract_model::test_support::read_account_with_work(ample.work_limit());
        let expected = package
            .project_exact_type(
                &requested,
                &identities,
                &mut ample,
                &mut ample_account.cursor(),
            )
            .unwrap();
        assert_eq!(expected.value_type(), &value);
        assert_eq!(expected.node(), &requested);
        assert_eq!(expected.type_node(), &id(type_name));
        assert_eq!(expected.record_view(), None);
        let required = crate::native_join_budget::projection_charge(&ample, &mut ample_account);
        let mut exact = NativeJoinBudget::new(required.work, required.storage);
        let mut exact_account =
            filament_contract_model::test_support::read_account_with_work(exact.work_limit());
        assert_eq!(
            package.project_exact_type(
                &requested,
                &identities,
                &mut exact,
                &mut exact_account.cursor()
            ),
            Ok(expected.clone())
        );
        assert_eq!(
            crate::native_join_budget::projection_delta(&exact, &mut exact_account, 0),
            required
        );
        for kind in [NativeJoinChargeKind::Work, NativeJoinChargeKind::Storage] {
            let maximum = match kind {
                NativeJoinChargeKind::Work => required.work,
                NativeJoinChargeKind::Storage => required.storage,
            };
            for allowance in 0..maximum {
                let (work, storage) = match kind {
                    NativeJoinChargeKind::Work => (allowance, required.storage),
                    NativeJoinChargeKind::Storage => (required.work, allowance),
                };
                let mut short = NativeJoinBudget::new(work, storage);
                let mut short_account =
                    filament_contract_model::test_support::read_account_with_work(
                        short.work_limit(),
                    );
                let error = package
                    .project_exact_type(
                        &requested,
                        &identities,
                        &mut short,
                        &mut short_account.cursor(),
                    )
                    .unwrap_err();
                crate::native_join_budget::assert_projection_stop(
                    &short,
                    error.denied,
                    error.accounting.is_some(),
                );
                assert_eq!(error.denied.unwrap().kind, kind);
                assert_eq!(error.configured_bound, Some(allowance));
                assert!(
                    crate::native_join_budget::projection_charge(&short, &mut short_account).work
                        <= work
                        && short.consumed().storage <= storage
                );
                assert_eq!(short.last_success_delta(), None);
                let mut cloned_budget = NativeJoinBudget::new(work, storage);
                let mut cloned_budget_account =
                    filament_contract_model::test_support::read_account_with_work(
                        cloned_budget.work_limit(),
                    );
                assert_eq!(
                    package.clone().project_exact_type(
                        &requested,
                        &identities,
                        &mut cloned_budget,
                        &mut cloned_budget_account.cursor()
                    ),
                    Err(error)
                );
                assert_eq!(
                    short.first_unpaid_locus(),
                    cloned_budget.first_unpaid_locus()
                );
                assert_eq!(
                    crate::native_join_budget::projection_charge(&short, &mut short_account),
                    crate::native_join_budget::projection_charge(
                        &cloned_budget,
                        &mut cloned_budget_account
                    )
                );
            }
            let (work, storage) = match kind {
                NativeJoinChargeKind::Work => (2 * required.work - 1, 2 * required.storage),
                NativeJoinChargeKind::Storage => (2 * required.work, 2 * required.storage - 1),
            };
            let mut shared = NativeJoinBudget::new(work, storage);
            let mut shared_account =
                filament_contract_model::test_support::read_account_with_work(shared.work_limit());
            assert_eq!(
                package.project_exact_type(
                    &requested,
                    &identities,
                    &mut shared,
                    &mut shared_account.cursor()
                ),
                Ok(expected.clone())
            );
            let error = package
                .project_exact_type(
                    &requested,
                    &identities,
                    &mut shared,
                    &mut shared_account.cursor(),
                )
                .unwrap_err();
            assert_eq!(error.denied.unwrap().kind, kind);
        }
    }
}

#[trace("FR-352-AC-48")]
#[test]
fn native_options_keep_unsupported_child_refusal_and_prepaid_wrapper_locus() {
    let wire = package(vec![
        node(
            "text",
            "scalar_type",
            "text",
            "text",
            &[],
            json!({"term":"aggregate","members":[]}),
        ),
        option_node("inner", "text"),
        option_node("outer", "inner"),
    ]);
    let package = admitted(&wire);
    let requested: CheckedNodeId = serde_json::from_value(node_id("outer")).unwrap();
    let text: CheckedNodeId = serde_json::from_value(node_id("text")).unwrap();
    let identities = SelectedExactIdentities::empty();
    let mut ample = NativeJoinBudget::new(100_000, 100_000);
    let mut ample_account =
        filament_contract_model::test_support::read_account_with_work(ample.work_limit());
    let error = package
        .project_exact_type(
            &requested,
            &identities,
            &mut ample,
            &mut ample_account.cursor(),
        )
        .unwrap_err();
    assert_eq!(
        error.code,
        ExactTypeProjectionErrorCode::UnsupportedExactType
    );
    assert_eq!(error.requested.as_deref(), Some(&requested));
    assert_eq!(error.at.as_deref(), Some(&text));
    assert_eq!(error.form.as_deref(), Some("scalar_type/text"));
    assert_eq!(error.denied, None);
    assert_eq!(
        crate::native_join_budget::projection_charge(&ample, &mut ample_account).work,
        4
    );
    let mut short = NativeJoinBudget::new(100_000, 1);
    let mut short_account =
        filament_contract_model::test_support::read_account_with_work(short.work_limit());
    let refused = package
        .project_exact_type(
            &requested,
            &identities,
            &mut short,
            &mut short_account.cursor(),
        )
        .unwrap_err();
    assert_eq!(refused.code, ExactTypeProjectionErrorCode::ExhaustedStorage);
    assert_eq!(short.consumed().storage, 1);
    assert_eq!(short.first_unpaid().unwrap().amount, 1);
    assert_eq!(short.first_unpaid_locus().unwrap().form, "option_value");
    assert!(matches!(
        short.first_unpaid_locus().unwrap().source,
        NativeJoinLocusSource::GraphNode(_)
    ));
    assert_eq!(short.last_success_delta(), None);
}

#[trace("FR-352-AC-48", "FR-352-AC-7", "FR-352-AC-21")]
#[test]
fn native_options_and_collections_refuse_mixed_cycle_without_recursive_expansion() {
    use filament_contract_model::SelectedSourceCollectionRow;
    use filament_exact::{CollectionKind, CollectionType};
    std::thread::Builder::new().stack_size(256 * 1024).spawn(|| {
        let mut collection = node("cycle_collection", "composite_type", "sequence", "cycle_collection", &["cycle_option"],
            json!({"term":"aggregate","members":[{"term":"reference","target":node_id("cycle_option")}]}));
        collection["recursion_group"] = json!("mixed-native-cycle");
        let mut option = option_node("cycle_option", "cycle_collection");
        option["recursion_group"] = json!("mixed-native-cycle");
        let package = admitted(&package(vec![collection, option]));
        let id = |name| serde_json::from_value::<CheckedNodeId>(node_id(name)).unwrap();
        let collection = id("cycle_collection");
        let option = id("cycle_option");
        let row = SelectedSourceCollectionRow {
            structural_node: collection.clone(), base_node: collection.clone(), key_node: None,
            element_node: option.clone(),
            value_type: ValueType::collection(CollectionType::new(CollectionKind::Sequence, ValueType::option(ValueType::Boolean), None)),
        };
        let identities = SelectedExactIdentities::empty().with_source_collection_rows(&package, [row], &mut NativeJoinBudget::new(100_000,100_000), &mut filament_contract_model::test_support::read_account_with_work(100_000).cursor()).unwrap();
        for requested in [&collection, &option] {
            let mut ample = NativeJoinBudget::new(1_000_000_000,1_000_000_000);
            let mut ample_account = filament_contract_model::test_support::read_account_with_work(ample.work_limit());
            let expected = package.project_exact_type(requested,&identities,&mut ample, &mut ample_account.cursor()).unwrap_err();
            assert_eq!(expected.code,ExactTypeProjectionErrorCode::MismatchedIdentityWitness);
            assert_eq!(expected.requested.as_deref(),Some(requested));
            assert_eq!(expected.at.as_deref(),Some(&collection));
            assert_eq!(expected.form.as_deref(),Some("selected_source_collection"));
            assert_eq!(expected.denied,None);
            let required = crate::native_join_budget::projection_charge(&ample, &mut ample_account);
            let mut exact=NativeJoinBudget::new(required.work,required.storage);
            let mut exact_account = filament_contract_model::test_support::read_account_with_work(exact.work_limit());
            assert_eq!(package.clone().project_exact_type(requested,&identities,&mut exact, &mut exact_account.cursor()),Err(expected));
            assert_eq!(crate::native_join_budget::projection_charge(&exact, &mut exact_account),required);
            for kind in [NativeJoinChargeKind::Work,NativeJoinChargeKind::Storage] {
                let (work,storage)=match kind {NativeJoinChargeKind::Work=>(required.work-1,required.storage),NativeJoinChargeKind::Storage=>(required.work,required.storage-1)};
                let mut short=NativeJoinBudget::new(work,storage);
                let mut short_account = filament_contract_model::test_support::read_account_with_work(short.work_limit());
                let error=package.project_exact_type(requested,&identities,&mut short, &mut short_account.cursor()).unwrap_err();
                crate::native_join_budget::assert_projection_stop(&short, error.denied, error.accounting.is_some());
                assert_eq!(error.denied.unwrap().kind,kind);
                if kind == NativeJoinChargeKind::Storage {
                    assert!(short.first_unpaid_locus().is_some());
                } else {
                    assert!(error.accounting.is_some());
                }
                assert_eq!(short.last_success_delta(),None);
            }
        }
    }).unwrap().join().expect("mixed native cycle returns a typed refusal on a small stack");
}

#[trace("FR-352-AC-48", "FR-352-AC-7", "FR-352-AC-20")]
#[test]
fn native_options_and_collections_project_deep_alternating_shared_children_iteratively() {
    use filament_contract_model::SelectedSourceCollectionRow;
    use filament_exact::{CollectionKind, CollectionType};
    std::thread::Builder::new().stack_size(256 * 1024).spawn(|| {
        let id=|name: &str| serde_json::from_value::<CheckedNodeId>(node_id(name)).unwrap();
        let mut nodes=vec![node("boolean","scalar_type","boolean","boolean",&[],json!({"term":"aggregate","members":[]}))];
        let mut child="boolean".to_owned();
        let mut child_type=ValueType::Boolean;
        let mut rows=Vec::new();
        for depth in 0..512 {
            let option=format!("alternating_option_{depth}");
            let collection=format!("alternating_collection_{depth}");
            nodes.push(option_node(&option,&child));
            nodes.push(node(&collection,"composite_type","sequence",&collection,&[&option],json!({"term":"aggregate","members":[{"term":"reference","target":node_id(&option)}]})));
            child_type=ValueType::collection(CollectionType::new(CollectionKind::Sequence,ValueType::option(child_type),None));
            rows.push(SelectedSourceCollectionRow {structural_node:id(&collection),base_node:id(&collection),key_node:None,element_node:id(&option),value_type:child_type.clone()});
            child=collection;
        }
        nodes.push(option_node("shared_option",&child));
        let mut roots=Vec::new();
        for (name,form,kind) in [("shared_sequence","sequence",CollectionKind::Sequence),("shared_set","set",CollectionKind::Set)] {
            nodes.push(node(name,"composite_type",form,name,&["shared_option"],json!({"term":"aggregate","members":[{"term":"reference","target":node_id("shared_option")}]})));
            let value=ValueType::collection(CollectionType::new(kind,ValueType::option(child_type.clone()),None));
            rows.push(SelectedSourceCollectionRow {structural_node:id(name),base_node:id(name),key_node:None,element_node:id("shared_option"),value_type:value.clone()});
            roots.push((id(name),value));
        }
        let package=admitted(&package(nodes));
        let identities=SelectedExactIdentities::empty().with_source_collection_rows(&package,rows,&mut NativeJoinBudget::new(100_000_000,100_000_000), &mut filament_contract_model::test_support::read_account_with_work(100_000_000).cursor()).unwrap();
        for (requested,value) in roots {
            let mut ample=NativeJoinBudget::new(100_000_000,100_000_000);
            let mut ample_account = filament_contract_model::test_support::read_account_with_work(ample.work_limit());
            let expected=package.project_exact_type(&requested,&identities,&mut ample, &mut ample_account.cursor()).unwrap();
            assert_eq!(expected.value_type(),&value);
            assert_eq!(expected.node(),&requested);
            assert_eq!(expected.type_node(),&requested);
            let required=crate::native_join_budget::projection_charge(&ample, &mut ample_account);
            let mut exact=NativeJoinBudget::new(required.work,required.storage);
            let mut exact_account = filament_contract_model::test_support::read_account_with_work(exact.work_limit());
            assert_eq!(package.clone().project_exact_type(&requested,&identities,&mut exact, &mut exact_account.cursor()),Ok(expected.clone()));
            assert_eq!(crate::native_join_budget::projection_delta(&exact, &mut exact_account, 0), required);
            for kind in [NativeJoinChargeKind::Work,NativeJoinChargeKind::Storage] {
                let (work,storage)=match kind {NativeJoinChargeKind::Work=>(required.work-1,required.storage),NativeJoinChargeKind::Storage=>(required.work,required.storage-1)};
                let mut short=NativeJoinBudget::new(work,storage);
                let mut short_account = filament_contract_model::test_support::read_account_with_work(short.work_limit());
                let error=package.project_exact_type(&requested,&identities,&mut short, &mut short_account.cursor()).unwrap_err();
                assert_eq!(error.denied.unwrap().kind,kind);
                assert_eq!(short.last_success_delta(),None);
            }
        }
    }).unwrap().join().expect("deep alternating native types and shared child rows use a fixed host stack");
}

#[trace("FR-352-AC-48", "FR-352-AC-7")]
#[test]
fn native_options_and_unwitnessed_maps_keep_cycles_and_bounded_depth_on_the_shared_budget() {
    use filament_exact::{CardinalityBound, MapType};
    std::thread::Builder::new().stack_size(256 * 1024).spawn(|| {
        let map_node=|name: &str,child: &str| {
            let mut dependencies=["integer",child];
            dependencies.sort_unstable();
            let mut map=node(name,"composite_type","map",name,&dependencies,json!({"term":"aggregate","members":[
                {"term":"binding","name":"key","value":{"term":"reference","target":node_id("integer")}},
                {"term":"binding","name":"value","value":{"term":"reference","target":node_id(child)}}
            ]}));
            let id=structural_id("test/families",vec![json!("composite_type"),json!("map"),node_id("integer"),node_id(child)],0);
            map["node_id"]=id.clone(); map["semantic_type"]=id;
            map
        };
        let read_graph=|nodes| {
            let mut wire=package(nodes);
            crate::support::checked_package::index_fixture_node_ids(&mut wire);
            admitted(&wire)
        };
        let integer=|| node("integer","scalar_type","integer","integer",&[],json!({"term":"aggregate","members":[]}));
        let mut map=map_node("cycle_map","cycle_option");
        map["recursion_group"]=json!("generic-map-option-cycle");
        let mut option=option_node("cycle_option","cycle_map");
        option["recursion_group"]=json!("generic-map-option-cycle");
        option["dependencies"]=json!([map["node_id"]]);
        option["body"]["members"][0]["target"]=map["node_id"].clone();
        let cyclic=read_graph(vec![integer(),map,option]);
        let requested=cyclic.resolved_graph().nodes.iter().find(|node|node.semantic_form.as_ref()=="map").unwrap().node_id.clone();
        let identities=SelectedExactIdentities::empty();
        let mut bounded=NativeJoinBudget::new(10_000,1_000_000);
        let mut bounded_account = filament_contract_model::test_support::read_account_with_work(bounded.work_limit());
        let error=cyclic.project_exact_type(&requested,&identities,&mut bounded, &mut bounded_account.cursor()).unwrap_err();
        assert_eq!(error.code,ExactTypeProjectionErrorCode::ExhaustedWork);
        crate::native_join_budget::assert_projection_stop(&bounded, error.denied, error.accounting.is_some());
        assert_eq!(crate::native_join_budget::projection_charge(&bounded, &mut bounded_account).work,10_000);
        assert_eq!(bounded.last_success_delta(),None);
        let mut repeated=NativeJoinBudget::new(10_000,1_000_000);
        let mut repeated_account = filament_contract_model::test_support::read_account_with_work(repeated.work_limit());
        assert_eq!(cyclic.clone().project_exact_type(&requested,&identities,&mut repeated, &mut repeated_account.cursor()),Err(error));
        assert_eq!(crate::native_join_budget::projection_charge(&repeated, &mut repeated_account),crate::native_join_budget::projection_charge(&bounded, &mut bounded_account));

        let mut nodes=vec![integer(),node("boolean","scalar_type","boolean","boolean",&[],json!({"term":"aggregate","members":[]}))];
        let mut child="boolean".to_owned();
        let mut child_type=ValueType::Boolean;
        for depth in 0..512 {
            let option=format!("generic_option_{depth}");
            let map=format!("generic_map_{depth}");
            let bounds=format!("generic_bounds_{depth}");
            nodes.push(option_node(&option,&child));
            let map_node=map_node(&map,&option);
            let map_id=map_node["node_id"].clone();
            nodes.push(map_node);
            let mut bound_node=node(&bounds,"bounded_domain","collection_bounds",&map,&[&map],json!({"term":"aggregate","members":[
                {"term":"binding","name":"min","value":{"term":"literal","type":node_id("integer"),"value_kind":"integer","value":"0"}},
                {"term":"binding","name":"max","value":{"term":"literal","type":node_id("integer"),"value_kind":"integer","value":"3"}}
            ]}));
            bound_node["semantic_type"]=map_id.clone(); bound_node["dependencies"]=json!([map_id]);
            nodes.push(bound_node);
            child_type=ValueType::map(MapType::new(ValueType::Integer,ValueType::option(child_type),Some(CardinalityBound::new(0,3).unwrap())).unwrap());
            child=bounds;
        }
        nodes.push(option_node("generic_root",&child));
        let package=read_graph(nodes);
        let requested: CheckedNodeId=serde_json::from_value(node_id("generic_root")).unwrap();
        let mut ample=NativeJoinBudget::new(100_000_000,100_000_000);
        let mut ample_account = filament_contract_model::test_support::read_account_with_work(ample.work_limit());
        let projection=package.project_exact_type(&requested,&identities,&mut ample, &mut ample_account.cursor()).unwrap();
        assert_eq!(projection.value_type(),&ValueType::option(child_type));
        assert_eq!(projection.type_node(),&requested);
        let required=crate::native_join_budget::projection_charge(&ample, &mut ample_account);
        let mut exact=NativeJoinBudget::new(required.work,required.storage);
        let mut exact_account = filament_contract_model::test_support::read_account_with_work(exact.work_limit());
        assert_eq!(package.clone().project_exact_type(&requested,&identities,&mut exact, &mut exact_account.cursor()),Ok(projection));
        for kind in [NativeJoinChargeKind::Work,NativeJoinChargeKind::Storage] {
            let (work,storage)=match kind {NativeJoinChargeKind::Work=>(required.work-1,required.storage),NativeJoinChargeKind::Storage=>(required.work,required.storage-1)};
            let mut short=NativeJoinBudget::new(work,storage);
            let mut short_account = filament_contract_model::test_support::read_account_with_work(short.work_limit());
            let error=package.project_exact_type(&requested,&identities,&mut short, &mut short_account.cursor()).unwrap_err();
            assert_eq!(error.denied.unwrap().kind,kind);
            assert_eq!(short.last_success_delta(),None);
        }
    }).unwrap().join().expect("generic maps and options remain iterative with finite funding and original bounds");
}
