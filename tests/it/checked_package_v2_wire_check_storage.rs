// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Storage bounds on the strict checked-package read stop before growth and
//! remain live for an admitted package.

use crate::support::checked_package::{evidence_for, v2_all_families, v2_reference_chain};
use filament_contract_model::{
    CheckedPackageReadLimits, CheckedPackageV2, CheckedPackageV2BudgetedReadResult,
};
use filament_exact::{PhysicalStop, Stop, StorageBudget, StorageClass};
use ix_trace_rs::trace;

const CHAIN: usize = 1000;

fn read_under(limit: u64) -> CheckedPackageV2BudgetedReadResult {
    let (bytes, _) = v2_reference_chain(CHAIN);
    let value = v2_all_families();
    let storage = StorageBudget::new(StorageClass::Workspace, limit);
    CheckedPackageV2::read_with_budget_bounded(
        &bytes,
        CheckedPackageReadLimits::bounded(),
        &evidence_for(&value),
        &filament_contract_model::exact_fixture::bounds(),
        &storage,
    )
}

#[trace("TC-472", "FR-038-AC-499", "FR-038-AC-500", "FR-038-AC-501")]
#[test]
fn wire_and_index_storage_stops_are_typed_and_release_live_leases() {
    let admits = |bound| {
        matches!(
            read_under(bound),
            CheckedPackageV2BudgetedReadResult::Admitted(_)
        )
    };
    let (mut low, mut high) = (0, u64::from(u32::MAX));
    assert!(admits(high), "the full workspace bound admits the read");
    while low < high {
        let middle = low + (high - low) / 2;
        if admits(middle) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    let need = low;
    assert!(need > 0);

    let storage = StorageBudget::new(StorageClass::Workspace, need);
    let CheckedPackageV2BudgetedReadResult::Admitted(package) =
        CheckedPackageV2::read_with_budget_bounded(
            &v2_reference_chain(CHAIN).0,
            CheckedPackageReadLimits::bounded(),
            &evidence_for(&v2_all_families()),
            &filament_contract_model::exact_fixture::bounds(),
            &storage,
        )
    else {
        panic!("the least admitting bound admits the read");
    };
    assert!(storage.live() > 0);
    drop(package);
    assert_eq!(storage.live(), 0);

    let storage = StorageBudget::new(StorageClass::Workspace, need - 1);
    let stopped = CheckedPackageV2::read_with_budget_bounded(
        &v2_reference_chain(CHAIN).0,
        CheckedPackageReadLimits::bounded(),
        &evidence_for(&v2_all_families()),
        &filament_contract_model::exact_fixture::bounds(),
        &storage,
    );
    assert!(matches!(
        stopped,
        CheckedPackageV2BudgetedReadResult::Stopped(Stop::Physical(
            PhysicalStop::WorkspaceLimit { .. }
        ))
    ));
    drop(stopped);
    assert_eq!(storage.live(), 0);
}
