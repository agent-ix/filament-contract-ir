// SPDX-License-Identifier: AGPL-3.0-or-later
//! Complete native witness checks through the public default-feature API.

use crate::checked_package_v2_owners::{complete_witness_fixture, CompleteWitnessFixture};
use filament_contract_model::{
    ExactTypeProjectionErrorCode as Code, NativeJoinBudget, NativeJoinCharge, NativeJoinChargeKind,
    SelectedExactIdentities,
};
use ix_trace_rs::trace;

fn ample() -> NativeJoinBudget {
    NativeJoinBudget::new(u64::MAX, u64::MAX)
}

fn acquire(
    fixture: &CompleteWitnessFixture,
    omit: Option<usize>,
    budget: &mut NativeJoinBudget,
    cursor: &mut filament_exact::accounting_v2::Cursor<'_>,
) -> SelectedExactIdentities {
    let declarations: Vec<_> = fixture.identities.declaration_rows().cloned().collect();
    let fields = if omit == Some(1) {
        Vec::new()
    } else {
        fixture.identities.field_rows().to_vec()
    };
    let declarations = if omit == Some(0) {
        Vec::new()
    } else {
        declarations
    };
    let fields = if omit == Some(0) { Vec::new() } else { fields };
    let mut selected = SelectedExactIdentities::from_stage_rows(
        &fixture.package,
        declarations,
        fields,
        budget,
        cursor,
    )
    .unwrap();
    selected = selected
        .with_admitted_type_rows(
            &fixture.package,
            if omit == Some(2) {
                &[]
            } else {
                &fixture.tuples
            },
            if omit == Some(3) { &[] } else { &fixture.units },
            budget,
            cursor,
        )
        .unwrap();
    if omit != Some(4) {
        selected = selected
            .with_source_union_rows(
                &fixture.package,
                fixture.identities.source_union_rows().cloned(),
                budget,
                cursor,
            )
            .unwrap();
    }
    if omit != Some(5) {
        selected = selected
            .with_source_record_rows(
                &fixture.package,
                fixture.identities.source_record_rows().cloned(),
                budget,
                cursor,
            )
            .unwrap();
    }
    if omit != Some(6) {
        selected = selected
            .with_source_tuple_rows(
                &fixture.package,
                fixture.identities.source_tuple_rows().cloned(),
                budget,
                cursor,
            )
            .unwrap();
    }
    if omit != Some(7) {
        selected = selected
            .with_source_enum_rows(
                &fixture.package,
                fixture.identities.source_enum_rows().cloned(),
                budget,
                cursor,
            )
            .unwrap();
    }
    if omit != Some(8) {
        selected = selected
            .with_source_collection_rows(
                &fixture.package,
                fixture.identities.source_collection_rows().cloned(),
                budget,
                cursor,
            )
            .unwrap();
    }
    selected
}

#[trace("TC-467", "FR-352-AC-22", "FR-352-AC-28")]
#[test]
fn complete_identity_witness_preserves_every_family_and_cloned_admission() {
    let fixture = complete_witness_fixture();
    let original = fixture.identities.clone();
    let mut budget = ample();
    let mut budget_account =
        filament_contract_model::test_support::read_account_with_work(budget.work_limit());
    let rebound = original
        .validate_and_rebind(&fixture.package, &mut budget, &mut budget_account.cursor())
        .expect("complete mixed native fixture");
    assert_eq!(rebound, original);
    assert_eq!(rebound.declaration_rows().count(), 2);
    assert_eq!(
        rebound.field_rows().len(),
        3,
        "unread selected fields remain present"
    );
    assert_eq!(rebound.source_union_rows().count(), 1);
    assert_eq!(rebound.source_record_rows().count(), 1);
    assert_eq!(rebound.source_tuple_rows().count(), 1);
    assert_eq!(rebound.source_enum_rows().count(), 1);
    assert_eq!(rebound.source_collection_rows().count(), 1);
    let mut cloned_budget = ample();
    let mut cloned_budget_account =
        filament_contract_model::test_support::read_account_with_work(cloned_budget.work_limit());
    assert_eq!(
        original.validate_and_rebind(
            &fixture.package.clone(),
            &mut cloned_budget,
            &mut cloned_budget_account.cursor()
        ),
        Ok(rebound)
    );
    assert_eq!(
        budget, cloned_budget,
        "clone preserves binding, decisions, and exact charges"
    );
    assert_eq!(original, fixture.identities, "input remains immutable");
}

#[trace("TC-467", "FR-352-AC-23", "FR-352-AC-26")]
#[test]
fn complete_identity_witness_refuses_each_missing_family_and_private_channel() {
    let fixture = complete_witness_fixture();
    for (family, form) in [
        (0, "selected_declaration"),
        (1, "selected_effective_field"),
        (2, "selected_model_tuple"),
        (3, "selected_source_unit"),
        (4, "selected_source_union"),
        (5, "selected_source_record"),
        (6, "selected_source_tuple"),
        (7, "selected_source_enum"),
        (8, "selected_collection"),
    ] {
        let partial = acquire(
            &fixture,
            Some(family),
            &mut ample(),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        );
        let before = partial.clone();
        let mut budget = ample();
        let mut budget_account =
            filament_contract_model::test_support::read_account_with_work(budget.work_limit());
        let refusal = partial
            .validate_and_rebind(&fixture.package, &mut budget, &mut budget_account.cursor())
            .expect_err("valid subset cannot certify completeness");
        assert_eq!(
            refusal.code,
            Code::IncompleteIdentityWitness,
            "family {family}"
        );
        assert_eq!(
            refusal.form.as_deref(),
            Some(form),
            "first missing family {family}"
        );
        let expected = match family {
            0 => fixture
                .identities
                .declaration_rows()
                .map(|row| &row.structural_node)
                .min()
                .unwrap(),
            1 => &fixture.identities.field_rows()[0].record_node,
            2 => fixture
                .tuples
                .iter()
                .map(|row| &row.structural_node)
                .min()
                .unwrap(),
            3 => fixture
                .units
                .iter()
                .map(|row| &row.structural_node)
                .min()
                .unwrap(),
            4 => {
                &fixture
                    .identities
                    .source_union_rows()
                    .next()
                    .unwrap()
                    .structural_node
            }
            5 => {
                &fixture
                    .identities
                    .source_record_rows()
                    .next()
                    .unwrap()
                    .structural_node
            }
            6 => {
                &fixture
                    .identities
                    .source_tuple_rows()
                    .next()
                    .unwrap()
                    .structural_node
            }
            7 => {
                &fixture
                    .identities
                    .source_enum_rows()
                    .next()
                    .unwrap()
                    .declaration
                    .structural_node
            }
            8 => {
                &fixture
                    .identities
                    .source_collection_rows()
                    .next()
                    .unwrap()
                    .structural_node
            }
            _ => unreachable!(),
        };
        assert_eq!(refusal.at.as_deref(), Some(expected));
        assert_eq!(
            budget.last_success_delta(),
            None,
            "late census refusal clears nested join success"
        );
        assert_eq!(
            budget.first_unpaid(),
            None,
            "structural refusal is not budget exhaustion"
        );
        assert_eq!(partial, before);
    }
}

#[trace("TC-467", "FR-352-AC-24", "FR-352-AC-26")]
#[test]
fn complete_identity_witness_binding_precedes_content_and_missing_families() {
    let fixture = complete_witness_fixture();
    let foreign = complete_witness_fixture();
    assert_eq!(
        fixture.package, foreign.package,
        "independently admitted contents and local selectors collide"
    );
    let subset = acquire(
        &fixture,
        Some(5),
        &mut ample(),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    );
    let mut budget = ample();
    let mut budget_account =
        filament_contract_model::test_support::read_account_with_work(budget.work_limit());
    let refusal = subset
        .validate_and_rebind(&foreign.package, &mut budget, &mut budget_account.cursor())
        .expect_err("foreign binding wins over missing record");
    assert_eq!(refusal.code, Code::ForeignNode);
    assert_eq!(refusal.form.as_deref(), Some("selected_identity"));
    assert_eq!(
        crate::native_join_budget::projection_charge(&budget, &mut budget_account),
        NativeJoinCharge {
            work: 1,
            storage: 0
        }
    );
    assert_eq!(budget.last_success_delta(), None);
    assert_eq!(budget.first_unpaid(), None);
    macro_rules! refuses_empty_join {
        ($method:ident) => {{
            let mut budget = ample();
            let mut account =
                filament_contract_model::test_support::read_account_with_work(u64::MAX);
            let mut cursor = account.cursor();
            let error = subset
                .$method(&foreign.package, [], &mut budget, &mut cursor)
                .unwrap_err();
            assert_eq!(error.code, Code::ForeignNode);
            assert_eq!(
                error.work,
                crate::native_join_budget::projection_charge(&budget, &mut budget_account).work
            );
            assert_eq!(
                error.work, 1,
                "binding check precedes any row or ownership copy"
            );
            assert_eq!(budget.last_success_delta(), None);
        }};
    }
    refuses_empty_join!(with_source_union_rows);
    refuses_empty_join!(with_source_record_rows);
    refuses_empty_join!(with_source_tuple_rows);
    refuses_empty_join!(with_source_enum_rows);
    refuses_empty_join!(with_source_collection_rows);
    assert_eq!(
        subset
            .with_admitted_type_rows(
                &foreign.package,
                &[],
                &[],
                &mut ample(),
                &mut filament_contract_model::test_support::read_account_with_work(u64::MAX)
                    .cursor()
            )
            .unwrap_err()
            .code,
        Code::ForeignNode
    );
    assert_eq!(
        subset
            .validate_and_rebind(
                &fixture.package,
                &mut ample(),
                &mut filament_contract_model::test_support::read_account_with_work(u64::MAX)
                    .cursor()
            )
            .unwrap_err()
            .code,
        Code::IncompleteIdentityWitness,
        "no refused join launders the original binding"
    );
}

#[trace("TC-467", "FR-352-AC-25", "FR-352-AC-27")]
#[test]
fn complete_identity_witness_exact_limits_cumulative_charges_and_atomic_refusals() {
    let fixture = complete_witness_fixture();
    let original = fixture.identities.clone();
    let mut ample_budget = ample();
    let mut ample_budget_account =
        filament_contract_model::test_support::read_account_with_work(ample_budget.work_limit());
    let expected = original
        .validate_and_rebind(
            &fixture.package,
            &mut ample_budget,
            &mut ample_budget_account.cursor(),
        )
        .unwrap();
    let required =
        crate::native_join_budget::projection_charge(&ample_budget, &mut ample_budget_account);
    assert_eq!(
        ample_budget.last_success_delta().unwrap().storage,
        required.storage
    );
    assert!(required.work > 0 && required.storage >= 10);
    for kind in [NativeJoinChargeKind::Work, NativeJoinChargeKind::Storage] {
        let limits = match kind {
            NativeJoinChargeKind::Work => (required.work, u64::MAX),
            NativeJoinChargeKind::Storage => (u64::MAX, required.storage),
        };
        let mut exact = NativeJoinBudget::new(limits.0, limits.1);
        let mut exact_account =
            filament_contract_model::test_support::read_account_with_work(exact.work_limit());
        assert_eq!(
            original.validate_and_rebind(&fixture.package, &mut exact, &mut exact_account.cursor()),
            Ok(expected.clone())
        );
        assert_eq!(
            crate::native_join_budget::projection_charge(&exact, &mut exact_account),
            required
        );
        let limits = match kind {
            NativeJoinChargeKind::Work => (required.work - 1, u64::MAX),
            NativeJoinChargeKind::Storage => (u64::MAX, required.storage - 1),
        };
        let mut short = NativeJoinBudget::new(limits.0, limits.1);
        let mut short_account =
            filament_contract_model::test_support::read_account_with_work(short.work_limit());
        let refusal = original
            .validate_and_rebind(&fixture.package, &mut short, &mut short_account.cursor())
            .unwrap_err();
        assert_eq!(
            refusal.code,
            match kind {
                NativeJoinChargeKind::Work => Code::ExhaustedWork,
                NativeJoinChargeKind::Storage => Code::ExhaustedStorage,
            }
        );
        crate::native_join_budget::assert_projection_stop(
            &short,
            refusal.denied,
            refusal.accounting.is_some(),
        );
        assert_eq!(refusal.denied.unwrap().kind, kind);
        assert!(refusal.denied.unwrap().amount > 0);
        assert_eq!(short.last_success_delta(), None);
        assert_eq!(
            refusal.work,
            crate::native_join_budget::projection_charge(&short, &mut short_account).work
        );
        assert_eq!(original, fixture.identities);
        let mut repeated = NativeJoinBudget::new(limits.0, limits.1);
        let mut repeated_account =
            filament_contract_model::test_support::read_account_with_work(repeated.work_limit());
        assert_eq!(
            original.validate_and_rebind(
                &fixture.package.clone(),
                &mut repeated,
                &mut repeated_account.cursor()
            ),
            Err(refusal)
        );
        assert_eq!(repeated, short, "same first native stop and unpaid amount");
        if kind == NativeJoinChargeKind::Storage {
            assert_eq!(
                short.first_unpaid().unwrap().amount,
                10,
                "last returned-handle copy is precharged atomically"
            );
        }
    }
    let acquisition = fixture.paid;
    let mut shared = NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut shared_account =
        filament_contract_model::test_support::read_account_with_work(shared.work_limit());
    assert_eq!(
        acquire(&fixture, None, &mut shared, &mut shared_account.cursor()),
        fixture.identities
    );
    assert_eq!(
        original.validate_and_rebind(&fixture.package, &mut shared, &mut shared_account.cursor()),
        Ok(expected)
    );
    assert_eq!(
        crate::native_join_budget::projection_delta(&shared, &mut shared_account, acquisition.work),
        required
    );
    assert_eq!(
        crate::native_join_budget::projection_charge(&shared, &mut shared_account),
        NativeJoinCharge {
            work: acquisition.work + required.work,
            storage: acquisition.storage + required.storage
        }
    );
    let mut short = NativeJoinBudget::new(acquisition.work + required.work - 1, u64::MAX);
    let mut short_account =
        filament_contract_model::test_support::read_account_with_work(short.work_limit());
    let acquired = acquire(&fixture, None, &mut short, &mut short_account.cursor());
    let before = crate::native_join_budget::projection_charge(&short, &mut short_account);
    let error = acquired
        .validate_and_rebind(&fixture.package, &mut short, &mut short_account.cursor())
        .unwrap_err();
    assert_eq!(error.code, Code::ExhaustedWork);
    assert!(error.accounting.is_some());
    assert!(
        crate::native_join_budget::projection_charge(&short, &mut short_account).work
            >= before.work
    );
    assert!(short.consumed().storage >= before.storage);
    assert_eq!(short.last_success_delta(), None);
    assert_eq!(error.denied.unwrap().kind, NativeJoinChargeKind::Work);
}

#[trace("TC-467", "FR-352-AC-29", "FR-352-AC-24")]
#[test]
fn complete_identity_witness_private_acquisition_is_checked_incremental_and_bounded() {
    let fixture = complete_witness_fixture();
    let stage = SelectedExactIdentities::from_stage_rows(
        &fixture.package,
        fixture.identities.declaration_rows().cloned(),
        fixture.identities.field_rows().iter().cloned(),
        &mut ample(),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .unwrap();
    let mut budget = ample();
    let mut budget_account =
        filament_contract_model::test_support::read_account_with_work(budget.work_limit());
    let first = stage
        .with_admitted_type_rows(
            &fixture.package,
            &fixture.tuples,
            &[],
            &mut budget,
            &mut budget_account.cursor(),
        )
        .unwrap();
    let first_charge = crate::native_join_budget::projection_charge(&budget, &mut budget_account);
    let both = first
        .with_admitted_type_rows(
            &fixture.package,
            &[],
            &fixture.units,
            &mut budget,
            &mut budget_account.cursor(),
        )
        .unwrap();
    assert!(
        crate::native_join_budget::projection_charge(&budget, &mut budget_account).work
            > first_charge.work
            && budget.consumed().storage > first_charge.storage
    );
    assert_eq!(
        both.declaration_rows().count(),
        stage.declaration_rows().count()
    );
    assert_eq!(both.field_rows(), stage.field_rows());
    assert_eq!(
        both.with_admitted_type_rows(
            &fixture.package,
            &fixture.tuples,
            &[],
            &mut ample(),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor()
        ),
        Ok(both.clone())
    );
    assert_eq!(
        both.with_admitted_type_rows(
            &fixture.package,
            &[],
            &fixture.units,
            &mut ample(),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor()
        ),
        Ok(both.clone())
    );
    let duplicate_tuple = [fixture.tuples[0].clone(), fixture.tuples[0].clone()];
    assert_eq!(
        stage
            .with_admitted_type_rows(
                &fixture.package,
                &duplicate_tuple,
                &[],
                &mut ample(),
                &mut filament_contract_model::test_support::read_account_with_work(u64::MAX)
                    .cursor()
            )
            .unwrap_err()
            .code,
        Code::ConflictingIdentityWitness
    );
    let duplicate_unit = [fixture.units[0].clone(), fixture.units[0].clone()];
    assert_eq!(
        stage
            .with_admitted_type_rows(
                &fixture.package,
                &[],
                &duplicate_unit,
                &mut ample(),
                &mut filament_contract_model::test_support::read_account_with_work(u64::MAX)
                    .cursor()
            )
            .unwrap_err()
            .code,
        Code::ConflictingIdentityWitness
    );
    let mut all_budget = ample();
    let mut all_budget_account =
        filament_contract_model::test_support::read_account_with_work(all_budget.work_limit());
    let expected = stage
        .with_admitted_type_rows(
            &fixture.package,
            &fixture.tuples,
            &fixture.units,
            &mut all_budget,
            &mut all_budget_account.cursor(),
        )
        .unwrap();
    let required =
        crate::native_join_budget::projection_charge(&all_budget, &mut all_budget_account);
    for (work, storage, code) in [
        (required.work - 1, u64::MAX, Code::ExhaustedWork),
        (u64::MAX, required.storage - 1, Code::ExhaustedStorage),
    ] {
        let mut short = NativeJoinBudget::new(work, storage);
        let mut short_account =
            filament_contract_model::test_support::read_account_with_work(short.work_limit());
        let error = stage
            .with_admitted_type_rows(
                &fixture.package,
                &fixture.tuples,
                &fixture.units,
                &mut short,
                &mut short_account.cursor(),
            )
            .unwrap_err();
        assert_eq!(error.code, code);
        assert_eq!(short.last_success_delta(), None);
        crate::native_join_budget::assert_projection_stop(
            &short,
            error.denied,
            error.accounting.is_some(),
        );
    }
    let mut exact = NativeJoinBudget::new(required.work, required.storage);
    let mut exact_account =
        filament_contract_model::test_support::read_account_with_work(exact.work_limit());
    assert_eq!(
        stage.with_admitted_type_rows(
            &fixture.package,
            &fixture.tuples,
            &fixture.units,
            &mut exact,
            &mut exact_account.cursor()
        ),
        Ok(expected)
    );
    let first_unit = stage
        .with_admitted_type_rows(
            &fixture.package,
            &[],
            &fixture.units[..1],
            &mut ample(),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap();
    let original_first = first_unit.clone();
    let mut exact = ample();
    let mut exact_account =
        filament_contract_model::test_support::read_account_with_work(exact.work_limit());
    let expected_extension = first_unit
        .with_admitted_type_rows(
            &fixture.package,
            &[],
            &fixture.units[1..],
            &mut exact,
            &mut exact_account.cursor(),
        )
        .unwrap();
    let required_storage = exact.consumed().storage;
    let mut short = NativeJoinBudget::new(u64::MAX, required_storage - 1);
    let mut short_account =
        filament_contract_model::test_support::read_account_with_work(short.work_limit());
    let error = first_unit
        .with_admitted_type_rows(
            &fixture.package,
            &[],
            &fixture.units[1..],
            &mut short,
            &mut short_account.cursor(),
        )
        .unwrap_err();
    let denied = short.first_unpaid().expect("copy charge is first unpaid");
    assert_eq!(error.code, Code::ExhaustedStorage);
    assert_eq!(denied.kind, NativeJoinChargeKind::Storage);
    assert!(
        denied.amount > 2,
        "nonempty map keys/entries/handles are charged before COW"
    );
    assert_eq!(
        u128::from(short.consumed().storage) + denied.amount,
        u128::from(required_storage)
    );
    assert_eq!(error.denied, Some(denied));
    assert_eq!(error.requested, None);
    assert_eq!(error.at, None);
    assert_eq!(error.form, None);
    assert_eq!(short.last_success_delta(), None);
    let mut at_limit = NativeJoinBudget::new(u64::MAX, required_storage);
    let mut at_limit_account =
        filament_contract_model::test_support::read_account_with_work(at_limit.work_limit());
    assert_eq!(
        first_unit.with_admitted_type_rows(
            &fixture.package,
            &[],
            &fixture.units[1..],
            &mut at_limit,
            &mut at_limit_account.cursor()
        ),
        Ok(expected_extension)
    );
    assert_eq!(at_limit.consumed().storage, required_storage);
    assert_eq!(
        first_unit, original_first,
        "failed COW publishes no extension"
    );
    let mut compound = fixture.units[0].clone();
    compound.unit_id = filament_exact::UnitId::compound(Vec::new());
    assert_eq!(
        stage
            .with_admitted_type_rows(
                &fixture.package,
                &[],
                &[compound],
                &mut ample(),
                &mut filament_contract_model::test_support::read_account_with_work(u64::MAX)
                    .cursor()
            )
            .unwrap_err()
            .code,
        Code::MismatchedIdentityWitness
    );
    let mut changed_tuple = fixture.tuples[0].clone();
    changed_tuple.original_identity = "other/original".into();
    assert_eq!(
        stage
            .with_admitted_type_rows(
                &fixture.package,
                &[changed_tuple],
                &[],
                &mut ample(),
                &mut filament_contract_model::test_support::read_account_with_work(u64::MAX)
                    .cursor()
            )
            .unwrap_err()
            .code,
        Code::MismatchedIdentityWitness
    );
    let mut changed_unit = fixture.units[0].clone();
    changed_unit.source_identity = "unselected".into();
    assert_eq!(
        stage
            .with_admitted_type_rows(
                &fixture.package,
                &[],
                &[changed_unit],
                &mut ample(),
                &mut filament_contract_model::test_support::read_account_with_work(u64::MAX)
                    .cursor()
            )
            .unwrap_err()
            .code,
        Code::MismatchedIdentityWitness
    );
    let mut foreign = fixture.tuples[0].clone();
    foreign.structural_node.package = "foreign".into();
    assert_eq!(
        stage
            .with_admitted_type_rows(
                &fixture.package,
                &[foreign],
                &[],
                &mut ample(),
                &mut filament_contract_model::test_support::read_account_with_work(u64::MAX)
                    .cursor()
            )
            .unwrap_err()
            .code,
        Code::ForeignNode
    );
    let mut conflict = fixture.tuples[0].clone();
    conflict.node_key = match &fixture
        .identities
        .declaration_rows()
        .find(|row| {
            row.form == filament_contract_model::SelectedExactDeclarationForm::RecordValueType
        })
        .unwrap()
        .exact_identity
    {
        filament_contract_model::SelectedExactIdentity::Record(key) => key.clone(),
        _ => unreachable!(),
    };
    assert_eq!(
        stage
            .with_admitted_type_rows(
                &fixture.package,
                &[conflict],
                &[],
                &mut ample(),
                &mut filament_contract_model::test_support::read_account_with_work(u64::MAX)
                    .cursor()
            )
            .unwrap_err()
            .code,
        Code::ConflictingIdentityWitness
    );
}

#[trace("TC-467", "FR-352-AC-22")]
#[test]
fn complete_identity_witness_obligation_free_package_accepts_empty_witness() {
    let package = crate::checked_package_v2_model_fields::integer_add_control();
    let empty = SelectedExactIdentities::empty();
    let rebound = empty
        .validate_and_rebind(
            &package,
            &mut ample(),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap();
    assert_eq!(rebound.declaration_rows().count(), 0);
    assert!(rebound.field_rows().is_empty());
    assert_eq!(rebound.source_union_rows().count(), 0);
    assert_eq!(
        rebound.validate_and_rebind(
            &package.clone(),
            &mut ample(),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor()
        ),
        Ok(rebound.clone())
    );
    let foreign = crate::checked_package_v2_model_fields::integer_add_control();
    assert_eq!(
        rebound
            .validate_and_rebind(
                &foreign,
                &mut ample(),
                &mut filament_contract_model::test_support::read_account_with_work(u64::MAX)
                    .cursor()
            )
            .unwrap_err()
            .code,
        Code::ForeignNode
    );
}

#[trace("TC-467", "FR-352-AC-22", "FR-352-AC-29")]
#[test]
fn complete_identity_witness_retains_private_value_identities_after_producer_rows_drop() {
    let fixture = complete_witness_fixture();
    let tuple = fixture.tuples[0].node_key.clone();
    let unit = fixture
        .units
        .iter()
        .find(|row| {
            row.qualified_declaration
                .last()
                .is_some_and(|name| name.as_ref() == "Metre")
        })
        .unwrap()
        .unit_id
        .clone();
    let record = fixture
        .identities
        .declaration_rows()
        .find(|row| {
            row.form == filament_contract_model::SelectedExactDeclarationForm::RecordValueType
        })
        .unwrap()
        .structural_node
        .clone();
    let package = fixture.package;
    let witness = fixture.identities;
    drop(fixture.tuples);
    drop(fixture.units);
    let rebound = witness
        .validate_and_rebind(
            &package,
            &mut ample(),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap();
    let projected = package
        .project_exact_type(
            &record,
            &rebound,
            &mut NativeJoinBudget::new(100_000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100_000).cursor(),
        )
        .unwrap();
    let fields = projected.record_view().unwrap().fields();
    assert_eq!(
        fields
            .iter()
            .find(|field| field.name() == "pair")
            .unwrap()
            .value_type(),
        &filament_exact::ValueType::Composite(tuple)
    );
    assert_eq!(
        fields
            .iter()
            .find(|field| field.name() == "distance")
            .unwrap()
            .value_type(),
        &filament_exact::ValueType::Quantity(unit)
    );
}

#[trace("TC-467", "FR-352-AC-26", "FR-352-AC-29")]
#[test]
fn complete_identity_witness_source_joins_preserve_private_handle_ownership() {
    let fixture = complete_witness_fixture();
    let mut budget = ample();
    let mut budget_account =
        filament_contract_model::test_support::read_account_with_work(budget.work_limit());
    let stage = SelectedExactIdentities::from_stage_rows(
        &fixture.package,
        fixture.identities.declaration_rows().cloned(),
        fixture.identities.field_rows().iter().cloned(),
        &mut budget,
        &mut budget_account.cursor(),
    )
    .unwrap();
    let private = stage
        .with_admitted_type_rows(
            &fixture.package,
            &fixture.tuples,
            &fixture.units,
            &mut budget,
            &mut budget_account.cursor(),
        )
        .unwrap();
    let before = private.clone();
    let filament_exact::UnitId::Declared(unit_key) = &fixture.units[0].unit_id else {
        panic!("declared producer unit");
    };
    for claimed in [&fixture.tuples[0].node_key, unit_key] {
        let mut union = fixture
            .identities
            .source_union_rows()
            .next()
            .unwrap()
            .clone();
        union.type_handle = claimed.clone();
        let union_id = union.structural_node.clone();
        let error = private
            .with_source_union_rows(
                &fixture.package,
                [union],
                &mut ample(),
                &mut filament_contract_model::test_support::read_account_with_work(u64::MAX)
                    .cursor(),
            )
            .unwrap_err();
        assert_eq!(error.code, Code::ConflictingIdentityWitness);
        assert_eq!(error.at.as_deref(), Some(&union_id));
        let mut record = fixture
            .identities
            .source_record_rows()
            .next()
            .unwrap()
            .clone();
        record.record_key = claimed.clone();
        let record_id = record.structural_node.clone();
        let error = private
            .with_source_record_rows(
                &fixture.package,
                [record],
                &mut ample(),
                &mut filament_contract_model::test_support::read_account_with_work(u64::MAX)
                    .cursor(),
            )
            .unwrap_err();
        assert_eq!(error.code, Code::ConflictingIdentityWitness);
        assert_eq!(error.at.as_deref(), Some(&record_id));
        let mut tuple = fixture
            .identities
            .source_tuple_rows()
            .next()
            .unwrap()
            .clone();
        tuple.type_handle = claimed.clone();
        let tuple_id = tuple.structural_node.clone();
        let error = private
            .with_source_tuple_rows(
                &fixture.package,
                [tuple],
                &mut ample(),
                &mut filament_contract_model::test_support::read_account_with_work(u64::MAX)
                    .cursor(),
            )
            .unwrap_err();
        assert_eq!(error.code, Code::ConflictingIdentityWitness);
        assert_eq!(error.at.as_deref(), Some(&tuple_id));
        let mut source_enum = fixture
            .identities
            .source_enum_rows()
            .next()
            .unwrap()
            .clone();
        source_enum.declaration.node_key = claimed.clone();
        let enum_id = source_enum.declaration.structural_node.clone();
        let error = private
            .with_source_enum_rows(
                &fixture.package,
                [source_enum],
                &mut ample(),
                &mut filament_contract_model::test_support::read_account_with_work(u64::MAX)
                    .cursor(),
            )
            .unwrap_err();
        assert_eq!(error.code, Code::ConflictingIdentityWitness);
        assert_eq!(error.at.as_deref(), Some(&enum_id));
        assert_eq!(
            private, before,
            "refusal never publishes competing ownership"
        );
    }
    let record = fixture
        .identities
        .source_record_rows()
        .next()
        .unwrap()
        .clone();
    let source = stage
        .with_source_record_rows(
            &fixture.package,
            [record.clone()],
            &mut ample(),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap();
    let mut tuple = fixture.tuples[0].clone();
    tuple.node_key = record.record_key.clone();
    let tuple_id = tuple.structural_node.clone();
    let error = source
        .with_admitted_type_rows(
            &fixture.package,
            &[tuple],
            &[],
            &mut ample(),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap_err();
    assert_eq!(error.code, Code::ConflictingIdentityWitness);
    assert_eq!(error.at.as_deref(), Some(&tuple_id));
    let mut unit = fixture.units[0].clone();
    unit.unit_id = filament_exact::UnitId::Declared(record.record_key);
    let unit_id = unit.structural_node.clone();
    let error = source
        .with_admitted_type_rows(
            &fixture.package,
            &[],
            &[unit],
            &mut ample(),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap_err();
    assert_eq!(error.code, Code::ConflictingIdentityWitness);
    assert_eq!(error.at.as_deref(), Some(&unit_id));
}

#[trace("TC-467", "FR-352-AC-25", "FR-352-AC-29")]
#[test]
fn complete_identity_witness_precharges_long_source_owner_comparison() {
    let fixture = crate::checked_package_v2_owners::complete_witness_long_source_fixture();
    let row = &fixture.units[0];
    assert!(row.source_authority.len() > 4096);
    // Fixed FR-358 ledger: binding (1+7), row, each selected source and
    // its two compared text pairs, followed by the qualified declaration.
    // No amount is obtained from running the implementation.
    let prefix = 8
        + 1
        + fixture
            .package
            .lock()
            .sources
            .iter()
            .map(|source| {
                1 + source.authority.len()
                    + row.source_authority.len()
                    + source.identity.len()
                    + row.source_identity.len()
            })
            .sum::<usize>()
        + row
            .qualified_declaration
            .iter()
            .map(|part| 2 * part.len())
            .sum::<usize>();
    let mut budget = NativeJoinBudget::new(prefix as u64, u64::MAX);
    let mut budget_account =
        filament_contract_model::test_support::read_account_with_work(budget.work_limit());
    let empty = SelectedExactIdentities::empty();
    let error = empty
        .with_admitted_type_rows(
            &fixture.package,
            &[],
            std::slice::from_ref(row),
            &mut budget,
            &mut budget_account.cursor(),
        )
        .unwrap_err();
    assert_eq!(error.code, Code::ExhaustedWork);
    assert!(error.accounting.is_some());
    assert_eq!(
        crate::native_join_budget::projection_charge(&budget, &mut budget_account).work,
        prefix as u64
    );
    assert_eq!(
        error.denied.unwrap().amount,
        (2 * row.source_authority.len()) as u128
    );
    assert_eq!(budget.last_success_delta(), None);
    assert_eq!(empty, SelectedExactIdentities::empty());
}
