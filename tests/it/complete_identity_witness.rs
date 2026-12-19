// SPDX-License-Identifier: AGPL-3.0-or-later
//! Complete native witness checks through the public default-feature API.

use crate::checked_package_v2_owners::{complete_witness_fixture, CompleteWitnessFixture};
use filament_contract_model::{
    ExactTypeProjectionErrorCode as Code, NativeJoinBudget, SelectedExactIdentities,
};
use filament_exact::{PhysicalStop, Stop};
use ix_trace_rs::trace;

fn ample() -> NativeJoinBudget {
    NativeJoinBudget::new(u64::MAX, u64::MAX)
}

fn acquire(
    fixture: &CompleteWitnessFixture,
    omit: Option<usize>,
    budget: &mut NativeJoinBudget,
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
    let mut selected =
        SelectedExactIdentities::from_stage_rows(&fixture.package, declarations, fields, budget)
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
        )
        .unwrap();
    if omit != Some(4) {
        selected = selected
            .with_source_union_rows(
                &fixture.package,
                fixture.identities.source_union_rows().cloned(),
                budget,
            )
            .unwrap();
    }
    if omit != Some(5) {
        selected = selected
            .with_source_record_rows(
                &fixture.package,
                fixture.identities.source_record_rows().cloned(),
                budget,
            )
            .unwrap();
    }
    if omit != Some(6) {
        selected = selected
            .with_source_tuple_rows(
                &fixture.package,
                fixture.identities.source_tuple_rows().cloned(),
                budget,
            )
            .unwrap();
    }
    if omit != Some(7) {
        selected = selected
            .with_source_enum_rows(
                &fixture.package,
                fixture.identities.source_enum_rows().cloned(),
                budget,
            )
            .unwrap();
    }
    if omit != Some(8) {
        selected = selected
            .with_source_collection_rows(
                &fixture.package,
                fixture.identities.source_collection_rows().cloned(),
                budget,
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
    let rebound = original
        .validate_and_rebind(&fixture.package, &mut budget)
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
    assert_eq!(
        original.validate_and_rebind(&fixture.package.clone(), &mut cloned_budget),
        Ok(rebound)
    );
    assert_eq!(
        (budget.visits(), budget.visit_denial()),
        (cloned_budget.visits(), cloned_budget.visit_denial()),
        "clone preserves binding, decisions, and exact visits"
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
        let partial = acquire(&fixture, Some(family), &mut ample());
        let before = partial.clone();
        let mut budget = ample();
        let refusal = partial
            .validate_and_rebind(&fixture.package, &mut budget)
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
            refusal.stop, None,
            "structural refusal is not an execution stop"
        );
        assert_eq!(
            budget.visit_denial(),
            None,
            "structural refusal is not budget exhaustion"
        );
        drop(refusal);
        assert_eq!(
            budget.storage().live(),
            0,
            "a refusal publishes no partial result"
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
    let subset = acquire(&fixture, Some(5), &mut ample());
    let mut budget = ample();
    let refusal = subset
        .validate_and_rebind(&foreign.package, &mut budget)
        .expect_err("foreign binding wins over missing record");
    assert_eq!(refusal.code, Code::ForeignNode);
    assert_eq!(refusal.form.as_deref(), Some("selected_identity"));
    assert_eq!(budget.visits(), 1, "binding check precedes any row");
    assert_eq!(budget.visit_denial(), None);
    drop(refusal);
    assert_eq!(budget.storage().live(), 0);
    macro_rules! refuses_empty_join {
        ($method:ident) => {{
            let mut budget = ample();
            let error = subset
                .$method(&foreign.package, [], &mut budget)
                .unwrap_err();
            assert_eq!(error.code, Code::ForeignNode);
            assert_eq!(
                budget.visits(),
                1,
                "binding check precedes any row or ownership copy"
            );
            drop(error);
            assert_eq!(budget.storage().live(), 0);
        }};
    }
    refuses_empty_join!(with_source_union_rows);
    refuses_empty_join!(with_source_record_rows);
    refuses_empty_join!(with_source_tuple_rows);
    refuses_empty_join!(with_source_enum_rows);
    refuses_empty_join!(with_source_collection_rows);
    assert_eq!(
        subset
            .with_admitted_type_rows(&foreign.package, &[], &[], &mut ample())
            .unwrap_err()
            .code,
        Code::ForeignNode
    );
    assert_eq!(
        subset
            .validate_and_rebind(&fixture.package, &mut ample())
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
    let expected = original
        .validate_and_rebind(&fixture.package, &mut ample_budget)
        .unwrap();
    let required = ample_budget.visits();
    assert!(required > 0);
    assert_eq!(
        ample_budget.storage().live(),
        0,
        "the rebound witness shares its rows and releases its scratch"
    );

    let mut exact = NativeJoinBudget::new(required, u64::MAX);
    assert_eq!(
        original.validate_and_rebind(&fixture.package, &mut exact),
        Ok(expected.clone())
    );
    assert_eq!(exact.visits(), required);
    let mut short = NativeJoinBudget::new(required - 1, u64::MAX);
    let refusal = original
        .validate_and_rebind(&fixture.package, &mut short)
        .unwrap_err();
    assert_eq!(refusal.code, Code::ExhaustedWork);
    assert!(short.visit_denial().is_some());
    assert!(short.visits() <= short.visit_limit());
    assert_eq!(original, fixture.identities);
    let mut repeated = NativeJoinBudget::new(required - 1, u64::MAX);
    assert_eq!(
        original.validate_and_rebind(&fixture.package.clone(), &mut repeated),
        Err(refusal)
    );
    assert_eq!(
        (
            repeated.visits(),
            repeated.visit_denial(),
            repeated.denial_locus()
        ),
        (short.visits(), short.visit_denial(), short.denial_locus()),
        "same first native refusal"
    );
    assert_eq!(short.storage().live(), 0);

    let storage_need = crate::native_join_budget::least_admitting_bound(1, |bound| {
        original
            .validate_and_rebind(
                &fixture.package,
                &mut NativeJoinBudget::new(u64::MAX, bound),
            )
            .is_ok()
    });
    assert!(storage_need > 0, "rebinding leases its scratch");
    let mut short_storage = NativeJoinBudget::new(u64::MAX, storage_need - 1);
    let refusal = original
        .validate_and_rebind(&fixture.package, &mut short_storage)
        .unwrap_err();
    assert_eq!(refusal.code, Code::Stopped);
    assert!(matches!(
        refusal.stop,
        Some(Stop::Physical(PhysicalStop::WorkspaceLimit { .. }))
    ));
    drop(refusal);
    assert_eq!(short_storage.storage().live(), 0);
    assert_eq!(original, fixture.identities);

    let acquisition = fixture.budget.visits();
    let mut shared = NativeJoinBudget::new(u64::MAX, u64::MAX);
    assert_eq!(acquire(&fixture, None, &mut shared), fixture.identities);
    assert_eq!(shared.visits(), acquisition);
    assert_eq!(
        original.validate_and_rebind(&fixture.package, &mut shared),
        Ok(expected)
    );
    assert_eq!(shared.visits(), acquisition + required);
    let mut short = NativeJoinBudget::new(acquisition + required - 1, u64::MAX);
    let acquired = acquire(&fixture, None, &mut short);
    let before = short.visits();
    assert_eq!(
        acquired
            .validate_and_rebind(&fixture.package, &mut short)
            .unwrap_err()
            .code,
        Code::ExhaustedWork
    );
    assert!(short.visits() >= before);
    assert!(short.visit_denial().is_some());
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
    )
    .unwrap();
    let mut budget = ample();
    let first = stage
        .with_admitted_type_rows(&fixture.package, &fixture.tuples, &[], &mut budget)
        .unwrap();
    let (first_visits, first_live) = (budget.visits(), budget.storage().live());
    let both = first
        .with_admitted_type_rows(&fixture.package, &[], &fixture.units, &mut budget)
        .unwrap();
    assert!(budget.visits() > first_visits);
    assert!(
        budget.storage().live() > first_live,
        "the extension retains its rows"
    );
    assert_eq!(
        both.declaration_rows().count(),
        stage.declaration_rows().count()
    );
    assert_eq!(both.field_rows(), stage.field_rows());
    assert_eq!(
        both.with_admitted_type_rows(&fixture.package, &fixture.tuples, &[], &mut ample()),
        Ok(both.clone())
    );
    assert_eq!(
        both.with_admitted_type_rows(&fixture.package, &[], &fixture.units, &mut ample()),
        Ok(both.clone())
    );
    let duplicate_tuple = [fixture.tuples[0].clone(), fixture.tuples[0].clone()];
    assert_eq!(
        stage
            .with_admitted_type_rows(&fixture.package, &duplicate_tuple, &[], &mut ample())
            .unwrap_err()
            .code,
        Code::ConflictingIdentityWitness
    );
    let duplicate_unit = [fixture.units[0].clone(), fixture.units[0].clone()];
    assert_eq!(
        stage
            .with_admitted_type_rows(&fixture.package, &[], &duplicate_unit, &mut ample())
            .unwrap_err()
            .code,
        Code::ConflictingIdentityWitness
    );
    let mut all_budget = ample();
    let expected = stage
        .with_admitted_type_rows(
            &fixture.package,
            &fixture.tuples,
            &fixture.units,
            &mut all_budget,
        )
        .unwrap();
    let required = all_budget.visits();
    let required_live = all_budget.storage().live();
    assert!(required_live > 0, "the retained rows hold live storage");
    for (work, storage) in [(required - 1, u64::MAX), (u64::MAX, required_live - 1)] {
        let mut short = NativeJoinBudget::new(work, storage);
        let error = stage
            .with_admitted_type_rows(
                &fixture.package,
                &fixture.tuples,
                &fixture.units,
                &mut short,
            )
            .unwrap_err();
        if work == u64::MAX {
            assert_eq!(error.code, Code::Stopped);
            assert!(matches!(
                error.stop,
                Some(Stop::Physical(PhysicalStop::WorkspaceLimit { .. }))
            ));
        } else {
            assert_eq!(error.code, Code::ExhaustedWork);
            assert!(short.visit_denial().is_some());
        }
        drop(error);
        assert_eq!(short.storage().live(), 0);
    }
    let mut exact = NativeJoinBudget::new(required, u64::MAX);
    assert_eq!(
        stage.with_admitted_type_rows(
            &fixture.package,
            &fixture.tuples,
            &fixture.units,
            &mut exact
        ),
        Ok(expected)
    );
    let first_unit = stage
        .with_admitted_type_rows(&fixture.package, &[], &fixture.units[..1], &mut ample())
        .unwrap();
    let original_first = first_unit.clone();
    let mut exact = ample();
    let expected_extension = first_unit
        .with_admitted_type_rows(&fixture.package, &[], &fixture.units[1..], &mut exact)
        .unwrap();
    let required_storage = exact.storage().live();
    assert!(
        required_storage > 0,
        "the extension retains its copied rows"
    );
    let mut short = NativeJoinBudget::new(u64::MAX, required_storage - 1);
    let error = first_unit
        .with_admitted_type_rows(&fixture.package, &[], &fixture.units[1..], &mut short)
        .unwrap_err();
    assert_eq!(error.code, Code::Stopped);
    assert!(matches!(
        error.stop,
        Some(Stop::Physical(PhysicalStop::WorkspaceLimit { .. }))
    ));
    assert_eq!(error.requested, None);
    assert_eq!(error.at, None);
    assert_eq!(error.form, None);
    drop(error);
    assert_eq!(
        short.storage().live(),
        0,
        "a failed extension holds nothing"
    );
    let storage_need =
        crate::native_join_budget::least_admitting_bound(required_storage, |bound| {
            first_unit
                .with_admitted_type_rows(
                    &fixture.package,
                    &[],
                    &fixture.units[1..],
                    &mut NativeJoinBudget::new(u64::MAX, bound),
                )
                .is_ok()
        });
    let mut at_limit = NativeJoinBudget::new(u64::MAX, storage_need);
    assert_eq!(
        first_unit.with_admitted_type_rows(
            &fixture.package,
            &[],
            &fixture.units[1..],
            &mut at_limit
        ),
        Ok(expected_extension)
    );
    assert_eq!(at_limit.storage().live(), 0);
    assert_eq!(
        first_unit, original_first,
        "failed COW publishes no extension"
    );
    let mut compound = fixture.units[0].clone();
    compound.unit_id = filament_contract_model::exact_fixture::compound(Vec::new());
    assert_eq!(
        stage
            .with_admitted_type_rows(&fixture.package, &[], &[compound], &mut ample())
            .unwrap_err()
            .code,
        Code::MismatchedIdentityWitness
    );
    let mut changed_tuple = fixture.tuples[0].clone();
    changed_tuple.original_identity = "other/original".into();
    assert_eq!(
        stage
            .with_admitted_type_rows(&fixture.package, &[changed_tuple], &[], &mut ample())
            .unwrap_err()
            .code,
        Code::MismatchedIdentityWitness
    );
    let mut changed_unit = fixture.units[0].clone();
    changed_unit.source_identity = "unselected".into();
    assert_eq!(
        stage
            .with_admitted_type_rows(&fixture.package, &[], &[changed_unit], &mut ample())
            .unwrap_err()
            .code,
        Code::MismatchedIdentityWitness
    );
    let mut foreign = fixture.tuples[0].clone();
    foreign.structural_node.package = "foreign".into();
    assert_eq!(
        stage
            .with_admitted_type_rows(&fixture.package, &[foreign], &[], &mut ample())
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
            .with_admitted_type_rows(&fixture.package, &[conflict], &[], &mut ample())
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
    let rebound = empty.validate_and_rebind(&package, &mut ample()).unwrap();
    assert_eq!(rebound.declaration_rows().count(), 0);
    assert!(rebound.field_rows().is_empty());
    assert_eq!(rebound.source_union_rows().count(), 0);
    assert_eq!(
        rebound.validate_and_rebind(&package.clone(), &mut ample()),
        Ok(rebound.clone())
    );
    let foreign = crate::checked_package_v2_model_fields::integer_add_control();
    assert_eq!(
        rebound
            .validate_and_rebind(&foreign, &mut ample())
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
    let rebound = witness.validate_and_rebind(&package, &mut ample()).unwrap();
    let projected = package
        .project_exact_type(
            &record,
            &rebound,
            &mut NativeJoinBudget::new(100_000, u64::MAX),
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
    let stage = SelectedExactIdentities::from_stage_rows(
        &fixture.package,
        fixture.identities.declaration_rows().cloned(),
        fixture.identities.field_rows().iter().cloned(),
        &mut budget,
    )
    .unwrap();
    let private = stage
        .with_admitted_type_rows(
            &fixture.package,
            &fixture.tuples,
            &fixture.units,
            &mut budget,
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
            .with_source_union_rows(&fixture.package, [union], &mut ample())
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
            .with_source_record_rows(&fixture.package, [record], &mut ample())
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
            .with_source_tuple_rows(&fixture.package, [tuple], &mut ample())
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
            .with_source_enum_rows(&fixture.package, [source_enum], &mut ample())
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
        .with_source_record_rows(&fixture.package, [record.clone()], &mut ample())
        .unwrap();
    let mut tuple = fixture.tuples[0].clone();
    tuple.node_key = record.record_key.clone();
    let tuple_id = tuple.structural_node.clone();
    let error = source
        .with_admitted_type_rows(&fixture.package, &[tuple], &[], &mut ample())
        .unwrap_err();
    assert_eq!(error.code, Code::ConflictingIdentityWitness);
    assert_eq!(error.at.as_deref(), Some(&tuple_id));
    let mut unit = fixture.units[0].clone();
    unit.unit_id = filament_exact::UnitId::Declared(record.record_key);
    let unit_id = unit.structural_node.clone();
    let error = source
        .with_admitted_type_rows(&fixture.package, &[], &[unit], &mut ample())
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
    let empty = SelectedExactIdentities::empty();
    // At the caller's ordinary bounds the long owner comparison is admitted.
    assert!(empty
        .with_admitted_type_rows(
            &fixture.package,
            &[],
            std::slice::from_ref(row),
            &mut ample()
        )
        .is_ok());
    // A text bound below the owner text stops before the comparison.
    let mut limits = *filament_contract_model::exact_fixture::bounds().limits();
    limits.text_input_bytes = 4096;
    let bounds = filament_exact::Bounds::new(limits, filament_exact::Cancel::new());
    let storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
    let mut budget = ample().with_execution(&bounds, &storage);
    let error = empty
        .with_admitted_type_rows(
            &fixture.package,
            &[],
            std::slice::from_ref(row),
            &mut budget,
        )
        .unwrap_err();
    assert_eq!(error.code, Code::Stopped);
    assert!(matches!(
        error.stop,
        Some(Stop::ValueLimit {
            limit: filament_exact::LimitKind::TextInputBytes,
            bound: 4096,
            ..
        })
    ));
    drop(error);
    assert_eq!(storage.live(), 0);
    assert_eq!(empty, SelectedExactIdentities::empty());
}
