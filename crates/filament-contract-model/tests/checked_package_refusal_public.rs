// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Public bounded construction and take-back of a typed refusal.

use filament_contract_model::{
    CheckedPackageRefusal, CheckedPackageRefusalCode, CheckedPackageRefusalData,
    CheckedPackageRefusalLocation, CheckedSourceRef, CheckedSourceRegion, JsonPointer,
};
use filament_exact::{
    Bounds, Cancel, CancelCause, PhysicalStop, Stop, StorageBudget, StorageClass, ValueLimits,
};
use ix_trace_rs::trace;

fn bounds() -> Bounds {
    Bounds::new(
        ValueLimits {
            integer_bits: 4096,
            decimal_digits: 4096,
            scale_expansion: 4096,
            text_input_bytes: 4096,
            text_scalars: 4096,
            normalized_scalars: 4096,
            unit_edges: 128,
            value_occurrences: 128,
        },
        Cancel::new(),
    )
}

fn storage(bound: u64) -> StorageBudget {
    StorageBudget::new(StorageClass::Retained, bound)
}

fn location(path: &str) -> CheckedPackageRefusalLocation {
    CheckedPackageRefusalLocation {
        path: Some(JsonPointer::parse(path).expect("a valid pointer")),
        source_region: None,
    }
}

fn data() -> CheckedPackageRefusalData {
    CheckedPackageRefusalData {
        code: CheckedPackageRefusalCode::MalformedWire,
        loci: vec![location("/semantic_graph/nodes/0")],
        cause: None,
        locus: None,
        contract_version: Some("filament.checked-package/v2".into()),
        document_pointer: Some(JsonPointer::parse("/lock").expect("a valid pointer")),
        extension_detail: None,
        protocol_detail: None,
        type_argument_detail: None,
        selected_function_name: Some("checker_function".into()),
        clause_occurrence: None,
    }
}

fn located() -> Vec<CheckedPackageRefusalLocation> {
    vec![
        CheckedPackageRefusalLocation {
            path: Some(JsonPointer::parse("/source_map/3").expect("a valid pointer")),
            source_region: Some(CheckedSourceRegion {
                source: CheckedSourceRef {
                    authority: "test".into(),
                    identity: "document".into(),
                },
                start: 4,
                end: 9,
            }),
        },
        location("/lock/sources/1"),
    ]
}

/// Bytes the budget holds while one refusal built from `data()` is live.
fn exact_fit() -> u64 {
    let probe = storage(1 << 20);
    let refusal = CheckedPackageRefusal::from_data(data(), &bounds(), &probe).expect("fits");
    let live = probe.live();
    drop(refusal);
    live
}

#[trace("TC-048", "FR-038-AC-686")]
#[test]
fn from_data_round_trips_every_field() {
    let owner = storage(1 << 20);
    let refusal = CheckedPackageRefusal::from_data(data(), &bounds(), &owner).expect("admits");
    let expected = data();
    assert_eq!(refusal.code(), expected.code);
    assert_eq!(refusal.locations(), expected.loci.as_slice());
    assert_eq!(
        refusal.contract_version(),
        Some("filament.checked-package/v2")
    );
    assert_eq!(
        refusal.document_pointer(),
        expected.document_pointer.as_ref()
    );
    assert_eq!(refusal.selected_function_name(), Some("checker_function"));
    assert_eq!(*refusal, expected);
    assert!(owner.live() > 0, "the retained bytes are leased");
}

#[trace("TC-048", "FR-038-AC-686")]
#[test]
fn with_loci_replaces_only_the_locations() {
    let owner = storage(1 << 20);
    let refusal = CheckedPackageRefusal::from_data(data(), &bounds(), &owner).expect("admits");
    let rebuilt = refusal
        .with_loci(located(), &bounds(), &owner)
        .expect("rebuilds");
    assert_eq!(rebuilt.locations(), located().as_slice());
    let mut expected = data();
    expected.loci = located();
    assert_eq!(*rebuilt, expected);
}

#[trace("TC-048", "FR-038-AC-686")]
#[test]
fn one_byte_short_storage_refuses_and_retains_nothing() {
    let fit = exact_fit();
    let owner = storage(fit - 1);
    let stop = CheckedPackageRefusal::from_data(data(), &bounds(), &owner)
        .expect_err("one byte short refuses");
    assert!(
        matches!(stop, Stop::Physical(PhysicalStop::WorkspaceLimit { .. })),
        "{stop:?}"
    );
    assert_eq!(owner.live(), 0);

    let roomy = storage(1 << 20);
    let refusal = CheckedPackageRefusal::from_data(data(), &bounds(), &roomy).expect("admits");
    let held = roomy.live();
    let tight = storage(held);
    let seed = CheckedPackageRefusal::from_data(data(), &bounds(), &tight).expect("fits");
    let stop = seed
        .with_loci(located(), &bounds(), &tight)
        .expect_err("the rebuilt refusal does not fit beside the old one");
    assert!(matches!(
        stop,
        Stop::Physical(PhysicalStop::WorkspaceLimit { .. })
    ));
    assert_eq!(tight.live(), 0, "the consumed refusal's lease is released");
    drop(refusal);
}

#[trace("TC-048", "FR-038-AC-686")]
#[test]
fn exact_fit_admits() {
    let fit = exact_fit();
    let owner = storage(fit);
    let refusal = CheckedPackageRefusal::from_data(data(), &bounds(), &owner).expect("exact fit");
    assert_eq!(owner.live(), fit);
    drop(refusal);
}

#[trace("TC-048", "FR-038-AC-686")]
#[test]
fn storage_follows_the_last_clone() {
    let owner = storage(1 << 20);
    let refusal = CheckedPackageRefusal::from_data(data(), &bounds(), &owner).expect("admits");
    let clone = refusal.clone();
    let held = owner.live();
    assert_eq!(held, exact_fit(), "a clone shares the lease");
    drop(refusal);
    assert_eq!(owner.live(), held, "a clone keeps the lease");
    drop(clone);
    assert_eq!(owner.live(), 0);
}

#[trace("TC-048", "FR-038-AC-686")]
#[test]
fn take_back_releases_the_old_lease() {
    let owner = storage(1 << 20);
    let refusal = CheckedPackageRefusal::from_data(data(), &bounds(), &owner).expect("admits");
    let rebuilt = refusal
        .with_loci(located(), &bounds(), &owner)
        .expect("rebuilds");
    let alone = {
        let probe = storage(1 << 20);
        let mut expected = data();
        expected.loci = located();
        let value = CheckedPackageRefusal::from_data(expected, &bounds(), &probe).expect("fits");
        let live = probe.live();
        drop(value);
        live
    };
    assert_eq!(owner.live(), alone, "only the rebuilt refusal stays leased");
    drop(rebuilt);
    assert_eq!(owner.live(), 0);
}

#[trace("TC-048", "FR-038-AC-686")]
#[test]
fn cancellation_before_admission_retains_nothing() {
    let cancel = Cancel::new();
    let cancelled = Bounds::new(*bounds().limits(), cancel.clone());
    let owner = storage(1 << 20);
    let refusal = CheckedPackageRefusal::from_data(data(), &bounds(), &owner).expect("admits");
    let baseline = owner.live();
    cancel.cancel(CancelCause::Requested);

    let stop = CheckedPackageRefusal::from_data(data(), &cancelled, &owner)
        .expect_err("cancelled before admission");
    assert_eq!(
        stop,
        Stop::Cancelled {
            cause: CancelCause::Requested
        }
    );
    assert_eq!(owner.live(), baseline);

    let stop = refusal
        .with_loci(located(), &cancelled, &owner)
        .expect_err("cancelled before the rebuild");
    assert!(matches!(stop, Stop::Cancelled { .. }));
    assert_eq!(owner.live(), 0, "the consumed refusal's lease is released");
}
