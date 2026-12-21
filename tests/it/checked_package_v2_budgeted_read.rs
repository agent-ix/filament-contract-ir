// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Strict V2 read semantics and live storage under bounded execution.

use crate::support::checked_package::{
    canonical, evidence_for, least_storage_bound, v2_all_families,
};
use filament_contract_model::{
    CheckedPackageDispatchResult as Read, CheckedPackageEvidence, CheckedPackageReadLimits,
    CheckedPackageRefusalCode as Code, CheckedPackageV2, read_checked_package_bounded,
};
use filament_exact::{Needed, PhysicalStop, StorageBudget, StorageClass};
use ix_trace_rs::trace;
use serde_json::{Value, json};

fn read(bytes: &[u8], evidence: &CheckedPackageEvidence, storage: &StorageBudget) -> Read {
    read_checked_package_bounded(
        bytes,
        CheckedPackageReadLimits::bounded(),
        evidence,
        &filament_contract_model::exact_fixture::bounds(),
        storage,
    )
}
fn read_value(value: &Value, storage: &StorageBudget) -> Read {
    read(&canonical(value), &evidence_for(value), storage)
}
fn stop(result: &Read) -> Option<(u64, u64)> {
    match result {
        Read::Stopped(filament_exact::Stop::Physical(PhysicalStop::WorkspaceLimit {
            bound,
            requested: Needed::Exact(needed),
            ..
        })) => Some((*bound, *needed)),
        _ => None,
    }
}

#[trace("TC-472", "FR-038-AC-495", "FR-038-AC-496")]
#[test]
fn bounded_read_matches_plain_read_and_holds_live_storage() {
    let value = v2_all_families();
    let evidence = evidence_for(&value);
    let filament_contract_model::CheckedPackageV2ReadResult::Admitted(plain) =
        CheckedPackageV2::read(
            &canonical(&value),
            CheckedPackageReadLimits::bounded(),
            &evidence,
        )
    else {
        panic!("fixture admits");
    };
    let storage = StorageBudget::new(StorageClass::Workspace, u64::MAX);
    let Read::AdmittedV2(admitted) = read_value(&value, &storage) else {
        panic!("bounded read admits");
    };
    assert_eq!(*plain, *admitted);
    assert!(storage.live() > 0);
    drop(admitted);
    assert_eq!(storage.live(), 0);
}

#[trace("TC-472", "FR-038-AC-496", "FR-358-AC-7")]
#[test]
fn refused_diagnostic_storage_lives_until_the_last_clone_drops() {
    let storage = StorageBudget::new(StorageClass::Workspace, u64::MAX);
    let Read::Refused(refusal) = read(b"{}", &CheckedPackageEvidence::default(), &storage) else {
        panic!("missing version refuses");
    };
    let retained = storage.live();
    assert!(retained > 0);
    let copied = refusal.clone();
    assert_eq!(storage.live(), retained);
    assert_eq!(copied.code(), refusal.code());
    assert_eq!(copied.locations(), refusal.locations());
    drop(refusal);
    assert_eq!(storage.live(), retained);
    drop(copied);
    assert_eq!(storage.live(), 0);
}

#[trace("TC-472", "FR-038-AC-497", "FR-038-AC-498", "FR-358-AC-13")]
#[test]
fn one_byte_below_live_peak_is_a_typed_storage_stop() {
    let value = v2_all_families();
    let least = least_storage_bound(u64::from(u32::MAX), |bound| {
        matches!(
            read_value(&value, &StorageBudget::new(StorageClass::Workspace, bound)),
            Read::AdmittedV2(_)
        )
    });
    let storage = StorageBudget::new(StorageClass::Workspace, least - 1);
    let result = read_value(&value, &storage);
    assert_eq!(stop(&result), Some((least - 1, least)));
    drop(result);
    assert_eq!(storage.live(), 0);
}

#[trace("TC-472", "FR-038-AC-510", "FR-358-AC-14")]
#[test]
fn zero_storage_stops_but_byte_limit_is_checked_first() {
    let value = v2_all_families();
    let storage = StorageBudget::new(StorageClass::Workspace, 0);
    assert!(matches!(stop(&read_value(&value, &storage)), Some((0, _))));
    let mut limits = CheckedPackageReadLimits::bounded();
    limits.bytes = 8;
    let result = read_checked_package_bounded(
        &canonical(&value),
        limits,
        &evidence_for(&value),
        &filament_contract_model::exact_fixture::bounds(),
        &storage,
    );
    let Read::Incomplete(incomplete) = result else {
        panic!("byte limit is incomplete");
    };
    assert_eq!(
        incomplete.limit_kind,
        filament_contract_model::CheckedPackageLimit::Bytes
    );
    assert_eq!(incomplete.path, None);
    assert_eq!(storage.live(), 0);
}

#[trace("TC-472", "FR-038-AC-497")]
#[test]
fn refusal_diagnostic_storage_is_reserved_before_return() {
    let bytes = b"{\"a\":1,\"a\":2}";
    let evidence = CheckedPackageEvidence::new();
    let least = least_storage_bound(1 << 20, |bound| {
        matches!(
        read(bytes, &evidence, &StorageBudget::new(StorageClass::Workspace, bound)),
        Read::Refused(refusal) if refusal.code == Code::DuplicateMember)
    });
    let storage = StorageBudget::new(StorageClass::Workspace, least - 1);
    let result = read(bytes, &evidence, &storage);
    assert!(stop(&result).is_some());
    drop(result);
    assert_eq!(storage.live(), 0);
}

#[trace("TC-472", "FR-038-AC-509")]
#[test]
fn strict_reader_preserves_first_fault_ordering() {
    let refused = |bytes: &[u8]| {
        let storage = StorageBudget::new(StorageClass::Workspace, u64::MAX);
        match read(bytes, &CheckedPackageEvidence::new(), &storage) {
            Read::Refused(refusal) => (
                refusal.code,
                refusal.loci[0].path.as_ref().map(|p| p.as_str().to_owned()),
            ),
            other => panic!("input must refuse: {other:?}"),
        }
    };
    assert_eq!(
        refused(b"{\"a\":1,\"a\":2,\"b\":\"\xff\"}"),
        (Code::MalformedWire, None)
    );
    assert_eq!(refused(b"{\"a\":1,\"a\":2"), (Code::MalformedWire, None));
    assert_eq!(
        refused(b"{\"x\":{\"a\":1,\"a\":2},\"y\":tru}"),
        (Code::DuplicateMember, Some("/x/a".into()))
    );
    assert_eq!(refused(b"{ }"), (Code::NoncanonicalWire, None));
}

#[trace("TC-472", "FR-038-AC-515", "FR-038-AC-496")]
#[test]
fn independent_reads_and_held_packages_keep_their_own_storage_leases() {
    let value = v2_all_families();
    let first_storage = StorageBudget::new(StorageClass::Workspace, u64::MAX);
    let second_storage = StorageBudget::new(StorageClass::Workspace, u64::MAX);
    let Read::AdmittedV2(first) = read_value(&value, &first_storage) else {
        panic!("first read admits");
    };
    let Read::AdmittedV2(second) = read_value(&value, &second_storage) else {
        panic!("second read admits");
    };
    assert!(first_storage.live() > 0);
    assert_eq!(first_storage.live(), second_storage.live());
    drop((first, second));
    assert_eq!(first_storage.live(), 0);
    assert_eq!(second_storage.live(), 0);

    let probe = StorageBudget::new(StorageClass::Workspace, u64::MAX);
    let Read::AdmittedV2(held) = read_value(&value, &probe) else {
        panic!("read admits");
    };
    let retained = probe.live();
    drop(held);
    let bound = least_storage_bound(u64::from(u32::MAX), |bound| {
        matches!(
            read_value(&value, &StorageBudget::new(StorageClass::Workspace, bound)),
            Read::AdmittedV2(_)
        )
    });
    let storage = StorageBudget::new(StorageClass::Workspace, bound + retained - 1);
    let Read::AdmittedV2(first) = read_value(&value, &storage) else {
        panic!("first read fits");
    };
    assert_eq!(storage.live(), retained);
    let second = read_value(&value, &storage);
    assert!(stop(&second).is_some());
    drop(second);
    drop(first);
    assert!(matches!(read_value(&value, &storage), Read::AdmittedV2(_)));
    assert_eq!(storage.live(), 0);
}

#[trace("TC-472", "FR-038-AC-651")]
#[test]
fn admitted_node_identities_share_one_block_per_name() {
    use filament_contract_model::CheckedNodePathSegment as Segment;
    use std::{collections::BTreeMap, sync::Arc};
    let value = v2_all_families();
    let storage = StorageBudget::new(StorageClass::Workspace, u64::MAX);
    let Read::AdmittedV2(package) = read_value(&value, &storage) else {
        panic!("fixture admits");
    };
    let mut blocks: BTreeMap<String, Arc<str>> = BTreeMap::new();
    let mut repeats = 0;
    for node in package.graph().nodes() {
        let id = node.node_id().into_owned();
        let names = id.path.iter().filter_map(|segment| match segment {
            Segment::Name(name) => Some(name),
            _ => None,
        });
        for text in std::iter::once(&id.package).chain(names) {
            if let Some(first) = blocks.insert(text.to_string(), Arc::clone(text)) {
                assert!(Arc::ptr_eq(&first, text), "{text} has two blocks");
                repeats += 1;
            }
        }
    }
    assert!(repeats > 0, "fixture repeats a name");
}

#[trace("TC-472", "FR-038-AC-497")]
#[test]
fn out_of_range_number_refusal_diagnostic_is_reserved_before_return() {
    let bytes = br#"{"a":1e999}"#;
    let evidence = CheckedPackageEvidence::new();
    let least = least_storage_bound(1 << 20, |bound| {
        matches!(
        read(bytes, &evidence, &StorageBudget::new(StorageClass::Workspace, bound)),
        Read::Refused(refusal) if refusal.code == Code::MalformedWire)
    });
    let storage = StorageBudget::new(StorageClass::Workspace, least - 1);
    let result = read(bytes, &evidence, &storage);
    assert!(stop(&result).is_some(), "{result:?}");
    drop(result);
    assert_eq!(storage.live(), 0);
}

#[trace("TC-472", "FR-038-AC-648")]
#[test]
fn unterminated_string_refusal_storage_need_is_independent_of_length() {
    let refused = |length: usize, bound: u64| {
        let bytes = format!("\"{}", "x".repeat(length));
        let storage = StorageBudget::new(StorageClass::Workspace, bound);
        match read(bytes.as_bytes(), &CheckedPackageEvidence::new(), &storage) {
            Read::Refused(refusal) => {
                assert_eq!(refusal.code, Code::MalformedWire, "{length}");
                assert_eq!(refusal.loci[0].path, None, "{length}");
                true
            }
            Read::Stopped(_) => false,
            other => panic!("{length}: syntax pass refuses: {other:?}"),
        }
    };
    let baseline = least_storage_bound(1 << 24, |bound| refused(1, bound));
    for length in [16_384, 262_144] {
        assert!(refused(length, baseline), "{length}");
        assert!(!refused(length, baseline - 1), "{length}");
    }
}
