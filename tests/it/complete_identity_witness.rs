// SPDX-License-Identifier: AGPL-3.0-or-later
//! Complete native witness checks through the public default-feature API.

use crate::checked_package_v2_owners::{CompleteWitnessFixture, complete_witness_fixture};
use filament_contract_model::{
    ExactTypeProjectionBoundedError, ExactTypeProjectionError,
    ExactTypeProjectionErrorCode as Code, SelectedExactIdentities, SelectedSourceCollectionRow,
    SelectedSourceEnumRow, SelectedSourceRecordRow, SelectedSourceTupleRow, SelectedSourceUnionRow,
    SelectedSourceUnitRow, SelectedTupleDeclarationRow,
};
use filament_exact::{Bounds, PhysicalStop, Stop, StorageBudget, StorageClass};
use ix_trace_rs::trace;

fn ample_bounds() -> Bounds {
    filament_contract_model::exact_fixture::bounds()
}

fn ample_storage() -> StorageBudget {
    StorageBudget::new(StorageClass::Workspace, u64::MAX)
}

fn refusal(error: ExactTypeProjectionBoundedError) -> ExactTypeProjectionError {
    match error {
        ExactTypeProjectionBoundedError::Refused(error) => error,
        ExactTypeProjectionBoundedError::Stopped(stop) => panic!("unexpected stop: {stop:?}"),
    }
}

fn rebind(
    selected: &SelectedExactIdentities,
    package: &filament_contract_model::CheckedPackageV2,
) -> Result<SelectedExactIdentities, ExactTypeProjectionError> {
    selected
        .validate_and_rebind_bounded(package, &ample_bounds(), &ample_storage())
        .map_err(refusal)
}

fn add_types(
    selected: &SelectedExactIdentities,
    package: &filament_contract_model::CheckedPackageV2,
    tuples: &[SelectedTupleDeclarationRow],
    units: &[SelectedSourceUnitRow],
) -> Result<SelectedExactIdentities, ExactTypeProjectionError> {
    selected
        .with_admitted_type_rows_bounded(package, tuples, units, &ample_bounds(), &ample_storage())
        .map_err(refusal)
}

fn add_union(
    selected: &SelectedExactIdentities,
    package: &filament_contract_model::CheckedPackageV2,
    rows: impl IntoIterator<Item = SelectedSourceUnionRow>,
) -> Result<SelectedExactIdentities, ExactTypeProjectionError> {
    selected
        .with_source_union_rows_bounded(package, rows, &ample_bounds(), &ample_storage())
        .map_err(refusal)
}

fn add_record(
    selected: &SelectedExactIdentities,
    package: &filament_contract_model::CheckedPackageV2,
    rows: impl IntoIterator<Item = SelectedSourceRecordRow>,
) -> Result<SelectedExactIdentities, ExactTypeProjectionError> {
    selected
        .with_source_record_rows_bounded(package, rows, &ample_bounds(), &ample_storage())
        .map_err(refusal)
}

fn add_tuple(
    selected: &SelectedExactIdentities,
    package: &filament_contract_model::CheckedPackageV2,
    rows: impl IntoIterator<Item = SelectedSourceTupleRow>,
) -> Result<SelectedExactIdentities, ExactTypeProjectionError> {
    selected
        .with_source_tuple_rows_bounded(package, rows, &ample_bounds(), &ample_storage())
        .map_err(refusal)
}

fn add_enum(
    selected: &SelectedExactIdentities,
    package: &filament_contract_model::CheckedPackageV2,
    rows: impl IntoIterator<Item = SelectedSourceEnumRow>,
) -> Result<SelectedExactIdentities, ExactTypeProjectionError> {
    selected
        .with_source_enum_rows_bounded(package, rows, &ample_bounds(), &ample_storage())
        .map_err(refusal)
}

fn add_collection(
    selected: &SelectedExactIdentities,
    package: &filament_contract_model::CheckedPackageV2,
    rows: impl IntoIterator<Item = SelectedSourceCollectionRow>,
) -> Result<SelectedExactIdentities, ExactTypeProjectionError> {
    selected
        .with_source_collection_rows_bounded(package, rows, &ample_bounds(), &ample_storage())
        .map_err(refusal)
}

fn acquire(fixture: &CompleteWitnessFixture, omit: Option<usize>) -> SelectedExactIdentities {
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
    let mut selected = SelectedExactIdentities::from_stage_rows_bounded(
        &fixture.package,
        declarations,
        fields,
        &ample_bounds(),
        &ample_storage(),
    )
    .unwrap();
    selected = selected
        .with_admitted_type_rows_bounded(
            &fixture.package,
            if omit == Some(2) {
                &[]
            } else {
                &fixture.tuples
            },
            if omit == Some(3) { &[] } else { &fixture.units },
            &ample_bounds(),
            &ample_storage(),
        )
        .unwrap();
    if omit != Some(4) {
        selected = selected
            .with_source_union_rows_bounded(
                &fixture.package,
                fixture.identities.source_union_rows().cloned(),
                &ample_bounds(),
                &ample_storage(),
            )
            .unwrap();
    }
    if omit != Some(5) {
        selected = selected
            .with_source_record_rows_bounded(
                &fixture.package,
                fixture.identities.source_record_rows().cloned(),
                &ample_bounds(),
                &ample_storage(),
            )
            .unwrap();
    }
    if omit != Some(6) {
        selected = selected
            .with_source_tuple_rows_bounded(
                &fixture.package,
                fixture.identities.source_tuple_rows().cloned(),
                &ample_bounds(),
                &ample_storage(),
            )
            .unwrap();
    }
    if omit != Some(7) {
        selected = selected
            .with_source_enum_rows_bounded(
                &fixture.package,
                fixture.identities.source_enum_rows().cloned(),
                &ample_bounds(),
                &ample_storage(),
            )
            .unwrap();
    }
    if omit != Some(8) {
        selected = selected
            .with_source_collection_rows_bounded(
                &fixture.package,
                fixture.identities.source_collection_rows().cloned(),
                &ample_bounds(),
                &ample_storage(),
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
    let rebound = rebind(&original, &fixture.package).expect("complete mixed native fixture");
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
    assert_eq!(rebind(&original, &fixture.package.clone()), Ok(rebound));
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
        let partial = acquire(&fixture, Some(family));
        let before = partial.clone();
        let refusal = rebind(&partial, &fixture.package)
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
        drop(refusal);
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
    let subset = acquire(&fixture, Some(5));
    let refusal =
        rebind(&subset, &foreign.package).expect_err("foreign binding wins over missing record");
    assert_eq!(refusal.code, Code::ForeignNode);
    assert_eq!(refusal.form.as_deref(), Some("selected_identity"));
    drop(refusal);
    macro_rules! refuses_empty_join {
        ($method:ident) => {{
            let error = subset
                .$method(&foreign.package, [], &ample_bounds(), &ample_storage())
                .unwrap_err();
            assert_eq!(refusal(error).code, Code::ForeignNode);
        }};
    }
    refuses_empty_join!(with_source_union_rows_bounded);
    refuses_empty_join!(with_source_record_rows_bounded);
    refuses_empty_join!(with_source_tuple_rows_bounded);
    refuses_empty_join!(with_source_enum_rows_bounded);
    refuses_empty_join!(with_source_collection_rows_bounded);
    let error = subset
        .with_admitted_type_rows_bounded(
            &foreign.package,
            &[],
            &[],
            &ample_bounds(),
            &ample_storage(),
        )
        .unwrap_err();
    assert_eq!(refusal(error).code, Code::ForeignNode);
    assert_eq!(
        rebind(&subset, &fixture.package).unwrap_err().code,
        Code::IncompleteIdentityWitness,
        "no refused join launders the original binding"
    );
}

#[trace("TC-467", "FR-352-AC-25", "FR-352-AC-27")]
#[test]
fn complete_identity_witness_rebind_preserves_atomic_refusal_and_storage_stop() {
    let fixture = complete_witness_fixture();
    let original = fixture.identities.clone();
    assert_eq!(rebind(&original, &fixture.package), Ok(original.clone()));
    let bounds = ample_bounds();
    let storage = StorageBudget::new(StorageClass::Workspace, 0);
    let stopped = original
        .validate_and_rebind_bounded(&fixture.package, &bounds, &storage)
        .unwrap_err();
    assert!(matches!(
        stopped,
        ExactTypeProjectionBoundedError::Stopped(Stop::Physical(
            PhysicalStop::WorkspaceLimit { .. }
        ))
    ));
    assert_eq!(storage.live(), 0);
    assert_eq!(original, fixture.identities);
}

#[trace("TC-467", "FR-352-AC-29", "FR-352-AC-24")]
#[test]
fn complete_identity_witness_private_acquisition_is_checked_incremental_and_bounded() {
    let fixture = complete_witness_fixture();
    let stage = SelectedExactIdentities::from_stage_rows_bounded(
        &fixture.package,
        fixture.identities.declaration_rows().cloned(),
        fixture.identities.field_rows().iter().cloned(),
        &ample_bounds(),
        &ample_storage(),
    )
    .unwrap();
    let first = add_types(&stage, &fixture.package, &fixture.tuples, &[]).unwrap();
    let both = add_types(&first, &fixture.package, &[], &fixture.units).unwrap();
    assert_eq!(
        both.declaration_rows().count(),
        stage.declaration_rows().count()
    );
    assert_eq!(both.field_rows(), stage.field_rows());
    assert_eq!(
        add_types(&both, &fixture.package, &fixture.tuples, &[]),
        Ok(both.clone())
    );
    assert_eq!(
        add_types(&both, &fixture.package, &[], &fixture.units),
        Ok(both.clone())
    );
    let duplicate_tuple = [fixture.tuples[0].clone(), fixture.tuples[0].clone()];
    assert_eq!(
        add_types(&stage, &fixture.package, &duplicate_tuple, &[])
            .unwrap_err()
            .code,
        Code::ConflictingIdentityWitness
    );
    let duplicate_unit = [fixture.units[0].clone(), fixture.units[0].clone()];
    assert_eq!(
        add_types(&stage, &fixture.package, &[], &duplicate_unit)
            .unwrap_err()
            .code,
        Code::ConflictingIdentityWitness
    );
    let first_unit = add_types(&stage, &fixture.package, &[], &fixture.units[..1]).unwrap();
    let original_first = first_unit.clone();
    let expected_extension =
        add_types(&first_unit, &fixture.package, &[], &fixture.units[1..]).unwrap();
    let storage_need = crate::support::checked_package::least_storage_bound(1 << 16, |bound| {
        let storage = StorageBudget::new(StorageClass::Workspace, bound);
        first_unit
            .with_admitted_type_rows_bounded(
                &fixture.package,
                &[],
                &fixture.units[1..],
                &ample_bounds(),
                &storage,
            )
            .is_ok()
    });
    let storage = StorageBudget::new(StorageClass::Workspace, storage_need - 1);
    let error = first_unit
        .with_admitted_type_rows_bounded(
            &fixture.package,
            &[],
            &fixture.units[1..],
            &ample_bounds(),
            &storage,
        )
        .unwrap_err();
    assert!(matches!(
        error,
        ExactTypeProjectionBoundedError::Stopped(Stop::Physical(
            PhysicalStop::WorkspaceLimit { .. }
        ))
    ));
    drop(error);
    assert_eq!(storage.live(), 0);
    let storage = StorageBudget::new(StorageClass::Workspace, storage_need);
    assert_eq!(
        first_unit.with_admitted_type_rows_bounded(
            &fixture.package,
            &[],
            &fixture.units[1..],
            &ample_bounds(),
            &storage
        ),
        Ok(expected_extension)
    );
    assert_eq!(storage.live(), 0);
    assert_eq!(
        first_unit, original_first,
        "failed COW publishes no extension"
    );
    let mut compound = fixture.units[0].clone();
    compound.unit_id = filament_contract_model::exact_fixture::compound(Vec::new());
    assert_eq!(
        add_types(&stage, &fixture.package, &[], &[compound])
            .unwrap_err()
            .code,
        Code::MismatchedIdentityWitness
    );
    let mut changed_tuple = fixture.tuples[0].clone();
    changed_tuple.original_identity = "other/original".into();
    assert_eq!(
        add_types(&stage, &fixture.package, &[changed_tuple], &[])
            .unwrap_err()
            .code,
        Code::MismatchedIdentityWitness
    );
    let mut changed_unit = fixture.units[0].clone();
    changed_unit.source_identity = "unselected".into();
    assert_eq!(
        add_types(&stage, &fixture.package, &[], &[changed_unit])
            .unwrap_err()
            .code,
        Code::MismatchedIdentityWitness
    );
    let mut foreign = fixture.tuples[0].clone();
    foreign.structural_node.package = "foreign".into();
    assert_eq!(
        add_types(&stage, &fixture.package, &[foreign], &[])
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
        add_types(&stage, &fixture.package, &[conflict], &[])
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
    let rebound = rebind(&empty, &package).unwrap();
    assert_eq!(rebound.declaration_rows().count(), 0);
    assert!(rebound.field_rows().is_empty());
    assert_eq!(rebound.source_union_rows().count(), 0);
    assert_eq!(rebind(&rebound, &package.clone()), Ok(rebound.clone()));
    let foreign = crate::checked_package_v2_model_fields::integer_add_control();
    assert_eq!(
        rebind(&rebound, &foreign).unwrap_err().code,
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
    let rebound = rebind(&witness, &package).unwrap();
    let projected = package
        .project_exact_type_bounded(&record, &rebound, &ample_bounds(), &ample_storage())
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
    let stage = SelectedExactIdentities::from_stage_rows_bounded(
        &fixture.package,
        fixture.identities.declaration_rows().cloned(),
        fixture.identities.field_rows().iter().cloned(),
        &ample_bounds(),
        &ample_storage(),
    )
    .unwrap();
    let private = add_types(&stage, &fixture.package, &fixture.tuples, &fixture.units).unwrap();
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
        let error = add_union(&private, &fixture.package, [union]).unwrap_err();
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
        let error = add_record(&private, &fixture.package, [record]).unwrap_err();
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
        let error = add_tuple(&private, &fixture.package, [tuple]).unwrap_err();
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
        let error = add_enum(&private, &fixture.package, [source_enum]).unwrap_err();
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
    let source = add_record(&stage, &fixture.package, [record.clone()]).unwrap();
    let mut tuple = fixture.tuples[0].clone();
    tuple.node_key = record.record_key.clone();
    let tuple_id = tuple.structural_node.clone();
    let error = add_types(&source, &fixture.package, &[tuple], &[]).unwrap_err();
    assert_eq!(error.code, Code::ConflictingIdentityWitness);
    assert_eq!(error.at.as_deref(), Some(&tuple_id));
    let mut unit = fixture.units[0].clone();
    unit.unit_id = filament_exact::UnitId::Declared(record.record_key);
    let unit_id = unit.structural_node.clone();
    let error = add_types(&source, &fixture.package, &[], &[unit]).unwrap_err();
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
    assert!(
        empty
            .with_admitted_type_rows_bounded(
                &fixture.package,
                &[],
                std::slice::from_ref(row),
                &ample_bounds(),
                &ample_storage(),
            )
            .is_ok()
    );
    // A text bound below the owner text stops before the comparison.
    let mut limits = *filament_contract_model::exact_fixture::bounds().limits();
    limits.text_input_bytes = 4096;
    let bounds = filament_exact::Bounds::new(limits, filament_exact::Cancel::new());
    let storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
    let error = empty
        .with_admitted_type_rows_bounded(
            &fixture.package,
            &[],
            std::slice::from_ref(row),
            &bounds,
            &storage,
        )
        .unwrap_err();
    assert!(matches!(
        error,
        ExactTypeProjectionBoundedError::Stopped(Stop::ValueLimit {
            limit: filament_exact::LimitKind::TextInputBytes,
            bound: 4096,
            ..
        })
    ));
    drop(error);
    assert_eq!(storage.live(), 0);
    assert_eq!(empty, SelectedExactIdentities::empty());
}
