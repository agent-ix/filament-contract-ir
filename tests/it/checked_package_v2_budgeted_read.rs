// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! The bounded strict V2 read: entries, visit counts, live storage leases
//! and the typed storage stop of the envelope stages (TC-472).

use crate::support::checked_package::{
    all_families_read_work, canonical, evidence_for, least_storage_bound, v2_all_families,
};
use filament_contract_model::{
    initialize_operation_catalog, read_checked_package_with_budget,
    CheckedPackageBudgetedDispatchResult, CheckedPackageEvidence, CheckedPackageLimit,
    CheckedPackageReadLimits, CheckedPackageV2, CheckedPackageV2BudgetedReadResult,
    CheckedPackageV2ReadResult, NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource,
    PackageReadStage,
};
use filament_exact::{Needed, PhysicalStop, Stop, StorageBudget, StorageClass};
use ix_trace_rs::trace;
use serde_json::{json, Value};

fn bytes() -> Vec<u8> {
    canonical(&v2_all_families())
}

fn read_with(budget: &mut NativeJoinBudget) -> CheckedPackageV2BudgetedReadResult {
    let value = v2_all_families();
    CheckedPackageV2::read_with_budget(
        &canonical(&value),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(&value),
        budget,
    )
}

fn envelope_locus(stage: PackageReadStage, form: &'static str) -> NativeJoinLocus {
    NativeJoinLocus {
        source: NativeJoinLocusSource::PackageRead(stage, 0),
        form,
    }
}

/// A context bound to its own live storage owner of `bound` bytes.
fn owned(visits: u64, bound: u64) -> (NativeJoinBudget, StorageBudget) {
    let storage = StorageBudget::new(StorageClass::Workspace, bound);
    let bounds = filament_contract_model::exact_fixture::bounds();
    (
        NativeJoinBudget::new(visits, bound).with_execution(&bounds, &storage),
        storage,
    )
}

/// The typed stop of a storage bound, with the total live bytes it needed.
fn storage_stop(result: &CheckedPackageV2BudgetedReadResult) -> Option<(u64, u64)> {
    match result {
        CheckedPackageV2BudgetedReadResult::Stopped(Stop::Physical(
            PhysicalStop::WorkspaceLimit {
                bound,
                requested: Needed::Exact(needed),
                ..
            },
        )) => Some((*bound, *needed)),
        _ => None,
    }
}

/// The budgeted read admits what the unbudgeted read admits, with the visit
/// count of the unbudgeted work boundary; its storage is live while the
/// package is held and released when it drops.
#[trace("TC-472", "FR-038-AC-495", "FR-038-AC-496", "FR-038-AC-508")]
#[test]
fn budgeted_read_matches_the_unbudgeted_read_and_holds_live_storage() {
    let value = v2_all_families();
    let evidence = evidence_for(&value);
    let CheckedPackageV2ReadResult::Admitted(plain) =
        CheckedPackageV2::read(&bytes(), CheckedPackageReadLimits::bounded(), &evidence)
    else {
        panic!("the fixture admits");
    };
    let (mut budget, storage) = owned(u64::MAX, u64::MAX);
    let CheckedPackageV2BudgetedReadResult::Admitted(budgeted) = read_with(&mut budget) else {
        panic!("the fixture admits under an unlimited budget");
    };
    assert_eq!(*plain, *budgeted);
    assert_eq!(budget.visits(), all_families_read_work());
    assert!(storage.live() > 0, "the admitted package holds its storage");
    drop(budgeted);
    assert_eq!(
        storage.live(),
        0,
        "dropping the package releases its storage"
    );
}

#[trace("TC-472", "FR-038-AC-496", "FR-358-AC-7")]
#[test]
fn refused_read_retains_its_diagnostic_storage_until_the_last_clone_drops() {
    let mut budget = NativeJoinBudget::unlimited();
    let CheckedPackageV2BudgetedReadResult::Refused(refusal) = CheckedPackageV2::read_with_budget(
        b"{}",
        CheckedPackageReadLimits::bounded(),
        &CheckedPackageEvidence::default(),
        &mut budget,
    ) else {
        panic!("a missing contract version must refuse");
    };
    let retained = budget.storage().live();
    assert!(retained > 0);
    let copied = refusal.clone();
    assert_eq!(budget.storage().live(), retained);
    assert_eq!(copied.code(), refusal.code());
    assert_eq!(copied.locations(), refusal.locations());
    assert_eq!(
        serde_json::to_value(&copied).unwrap(),
        serde_json::to_value(&refusal).unwrap()
    );
    drop(refusal);
    assert_eq!(budget.storage().live(), retained);
    drop(copied);
    assert_eq!(budget.storage().live(), 0);
}

/// Node identities of an admitted package that spell one package name hold one
/// block, as do equal path names.
#[trace("TC-472", "FR-038-AC-651")]
#[test]
fn admitted_node_identities_share_one_block_per_name() {
    use filament_contract_model::CheckedNodePathSegment as Segment;
    use std::collections::BTreeMap;
    use std::sync::Arc;

    let mut budget = NativeJoinBudget::unlimited();
    let CheckedPackageV2BudgetedReadResult::Admitted(package) = read_with(&mut budget) else {
        panic!("the fixture admits under an unlimited budget");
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
    assert!(repeats > 0, "the fixture repeats a name");
}

/// One visit below the requirement stops at the same value the unbudgeted
/// read reports, as the same `incomplete` outcome.
#[trace("TC-472", "FR-038-AC-495", "FR-038-AC-510")]
#[test]
fn one_below_the_visit_requirement_is_incomplete_matching_the_plain_read() {
    let value = v2_all_families();
    let evidence = evidence_for(&value);
    let work = all_families_read_work();
    let mut limits = CheckedPackageReadLimits::bounded();
    limits.work = work - 1;
    let CheckedPackageV2ReadResult::Incomplete(plain) =
        CheckedPackageV2::read(&bytes(), limits, &evidence)
    else {
        panic!("one below the requirement is incomplete");
    };
    assert_eq!(plain.limit_kind, CheckedPackageLimit::Work);
    let mut budget = NativeJoinBudget::new(work - 1, u64::MAX);
    let CheckedPackageV2BudgetedReadResult::Incomplete(denied) = read_with(&mut budget) else {
        panic!("one below the requirement is incomplete");
    };
    assert_eq!(denied, plain);
    assert!(budget.visit_denial().is_some());
}

/// The least storage bound at which the read admits is its live peak: one
/// byte below stops with the typed storage stop naming that need, before
/// any visit is refused, and leaves nothing live.
#[trace(
    "TC-472",
    "FR-038-AC-497",
    "FR-038-AC-498",
    "FR-358-AC-13",
    "FR-358-AC-21"
)]
#[test]
fn one_byte_below_the_live_peak_is_the_typed_storage_stop() {
    let least = least_storage_bound(u64::from(u32::MAX), |bound| {
        matches!(
            read_with(&mut owned(u64::MAX, bound).0),
            CheckedPackageV2BudgetedReadResult::Admitted(_)
        )
    });
    let (mut short, storage) = owned(u64::MAX, least - 1);
    let result = read_with(&mut short);
    assert_eq!(
        storage_stop(&result),
        Some((least - 1, least)),
        "{result:?}"
    );
    assert_eq!(short.visit_denial(), None);
    assert!(short.denial_locus().is_some(), "the stop has a read locus");
    drop(result);
    assert_eq!(storage.live(), 0);
}

/// A zero storage bound stops at the first reservation of the read, the
/// operation catalog; an input over the byte limit is still `incomplete`
/// for `bytes`, checked before any reservation.
#[trace("TC-472", "FR-038-AC-510", "FR-358-AC-14")]
#[test]
fn zero_storage_stops_at_the_first_reservation_and_bytes_precede_it() {
    let (mut zero, storage) = owned(u64::MAX, 0);
    let result = read_with(&mut zero);
    assert!(matches!(storage_stop(&result), Some((0, _))), "{result:?}");
    assert_eq!(
        zero.denial_locus(),
        Some(envelope_locus(
            PackageReadStage::Envelope,
            "operation_catalog"
        ))
    );
    assert_eq!(storage.live(), 0);

    let value = v2_all_families();
    let mut limits = CheckedPackageReadLimits::bounded();
    limits.bytes = 8;
    let (mut budget, _) = owned(u64::MAX, 0);
    let CheckedPackageV2BudgetedReadResult::Incomplete(bytes) = CheckedPackageV2::read_with_budget(
        &canonical(&value),
        limits,
        &evidence_for(&value),
        &mut budget,
    ) else {
        panic!("over the byte limit is incomplete");
    };
    assert_eq!(bytes.limit_kind, CheckedPackageLimit::Bytes);
    assert_eq!(bytes.path, None);
}

/// The context's API: the configured visit limit and storage bound are
/// stable, and the dispatch shares the same owner, whose live bytes are the
/// admitted package's until it drops.
#[trace("TC-472", "FR-358-AC-14")]
#[test]
fn context_api_and_dispatch() {
    let fresh = NativeJoinBudget::new(5, 6);
    assert_eq!(fresh.visit_limit(), 5);
    assert_eq!(fresh.visits(), 0);
    assert_eq!(fresh.storage().bound(), 6);
    assert_eq!(fresh.storage().live(), 0);
    assert_eq!(fresh.visit_denial(), None);
    let unlimited = NativeJoinBudget::unlimited();
    assert_eq!(unlimited.visit_limit(), u64::MAX);
    assert_eq!(unlimited.storage().bound(), u64::MAX);

    let value = v2_all_families();
    let (mut budget, storage) = owned(u64::MAX, u64::MAX);
    let CheckedPackageBudgetedDispatchResult::AdmittedV2(package) =
        read_checked_package_with_budget(
            &canonical(&value),
            CheckedPackageReadLimits::bounded(),
            &evidence_for(&value),
            &mut budget,
        )
    else {
        panic!("the dispatch admits");
    };
    assert!(storage.live() > 0);
    drop(package);
    assert_eq!(storage.live(), 0);
}

/// Two reads on one owner: while the first package is held its storage stays
/// live, so a bound that fits one read beside it but not both stops the
/// second with the typed storage stop; dropping the first lets it admit.
#[trace("TC-472", "FR-038-AC-496", "FR-358-AC-9")]
#[test]
fn a_held_package_keeps_its_storage_live_for_a_later_read() {
    let least = least_storage_bound(u64::from(u32::MAX), |bound| {
        matches!(
            read_with(&mut owned(u64::MAX, bound).0),
            CheckedPackageV2BudgetedReadResult::Admitted(_)
        )
    });
    let (mut probe, probe_storage) = owned(u64::MAX, u64::MAX);
    let CheckedPackageV2BudgetedReadResult::Admitted(held) = read_with(&mut probe) else {
        panic!("the fixture admits");
    };
    let retained = probe_storage.live();
    drop(held);

    let (mut budget, storage) = owned(u64::MAX, least + retained - 1);
    let CheckedPackageV2BudgetedReadResult::Admitted(first) = read_with(&mut budget) else {
        panic!("the first read fits its bound");
    };
    assert_eq!(storage.live(), retained);
    let second = read_with(&mut budget);
    assert!(storage_stop(&second).is_some(), "{second:?}");
    drop(second);
    assert_eq!(storage.live(), retained);
    drop(first);
    assert!(matches!(
        read_with(&mut budget),
        CheckedPackageV2BudgetedReadResult::Admitted(_)
    ));
    assert_eq!(storage.live(), 0);
}

fn small_package() -> Value {
    let id = json!({"package":"complete-native", "path":["scalar_type","boolean"], "ordinal":0});
    let source = json!({"authority":"test","identity":"complete-native"});
    json!({
        "contract_version":"filament.checked-package/v2", "name":"complete-native",
        "lock":{"sources":[source],"edition":{"role":"edition","definition":{"authority":"test","identity":"edition"}},
            "profile_selections":[],"definition_selections":[],"required_features":[],"dependency_selections":[]},
        "semantic_graph":{"graph_version":"filament.checked-semantic-graph/v2","nodes":[{
            "node_id":id,"schema_version":"filament.checked-semantic-graph/v2","node_tag":"scalar_type","semantic_form":"boolean",
            "semantic_type":id,"dependencies":[],"occurrences":[{"role":"type","ordinal":0}],"body":{"term":"aggregate","members":[]}
        }],"operand_rows":[[]]},
        "source_map":[{"node_id":id,"role":"type","ordinal":0,"regions":[{"source":source,"start":0,"end":1}]}],
        "capability_report":[],"diagnostics":{"catalog":{"authority":"test","identity":"diagnostics"},"entries":[]}
    })
}

fn read_bytes(bytes: &[u8], budget: &mut NativeJoinBudget) -> CheckedPackageV2BudgetedReadResult {
    CheckedPackageV2::read_with_budget(
        bytes,
        CheckedPackageReadLimits::bounded(),
        &CheckedPackageEvidence::new(),
        budget,
    )
}

/// Every reservation that raises the read's live peak is made only after its
/// storage is admitted. Walking the bound up from zero through each stop's
/// need visits them in runtime order: each stop names a need past its bound,
/// at a package read locus, in non-decreasing stage order, and the walk ends
/// in admission. The first is the operation catalog of the envelope stage.
#[trace("TC-472", "FR-038-AC-497")]
#[test]
fn each_peak_raising_envelope_and_canonical_reservation_stops_one_byte_below() {
    let bytes = serde_json::to_vec(&small_package()).unwrap();
    let mut bound = 0_u64;
    let mut stages = Vec::new();
    loop {
        let (mut budget, storage) = owned(u64::MAX, bound);
        let result = read_bytes(&bytes, &mut budget);
        let Some((stopped_at, needed)) = storage_stop(&result) else {
            assert!(
                matches!(result, CheckedPackageV2BudgetedReadResult::Admitted(_)),
                "bound {bound}: {result:?}"
            );
            break;
        };
        assert_eq!(stopped_at, bound);
        assert!(needed > bound, "bound {bound}: the need is past the bound");
        let stage = match budget.denial_locus().expect("denial locus").source {
            NativeJoinLocusSource::PackageRead(stage, _) => stage,
            other => panic!("bound {bound}: {other:?}"),
        };
        if let Some(last) = stages.last() {
            assert!(
                stage >= *last,
                "bound {bound}: stages are ordered: {last:?} then {stage:?}"
            );
        }
        stages.push(stage);
        drop(result);
        assert_eq!(
            storage.live(),
            0,
            "bound {bound}: a stop leaves nothing live"
        );
        bound = needed;
    }
    assert_eq!(stages.first(), Some(&PackageReadStage::Envelope));
    assert!(stages.len() >= 2, "{stages:?}");
}

/// The pointer of a duplicate-name refusal and the lexeme of a number outside
/// the double range are reserved before the refusal is returned: one byte
/// below the refusal's live need stops on storage instead of refusing.
#[trace("TC-472", "FR-038-AC-497")]
#[test]
fn duplicate_name_and_out_of_range_number_diagnostics_are_reserved_before_return() {
    for (bytes, code) in [
        (
            br#"{"a":1,"a":2}"#.as_slice(),
            filament_contract_model::CheckedPackageRefusalCode::DuplicateMember,
        ),
        (
            br#"{"a":1e999}"#.as_slice(),
            filament_contract_model::CheckedPackageRefusalCode::MalformedWire,
        ),
    ] {
        let refuses = |bound: u64| {
            matches!(
                read_bytes(bytes, &mut owned(u64::MAX, bound).0),
                CheckedPackageV2BudgetedReadResult::Refused(refusal) if refusal.code == code
            )
        };
        let least = least_storage_bound(1 << 20, refuses);
        assert!(least > 0, "{code:?}: the refusal holds storage");
        let (mut short, storage) = owned(u64::MAX, least - 1);
        let result = read_bytes(bytes, &mut short);
        assert!(storage_stop(&result).is_some(), "{code:?}: {result:?}");
        drop(result);
        assert_eq!(storage.live(), 0);
    }
}

/// Each read reserves its fresh owned catalog, so explicit validation of the
/// catalog does not change either read's visits or retained storage, and a
/// zero bound stops at the catalog.
#[trace("TC-472", "FR-038-AC-515")]
#[test]
fn every_read_reserves_its_owned_catalog_independently() {
    assert!(initialize_operation_catalog().is_ok());
    let (mut first, first_storage) = owned(u64::MAX, u64::MAX);
    let (mut later, later_storage) = owned(u64::MAX, u64::MAX);
    let CheckedPackageV2BudgetedReadResult::Admitted(one) = read_with(&mut first) else {
        panic!("the fixture admits");
    };
    let CheckedPackageV2BudgetedReadResult::Admitted(two) = read_with(&mut later) else {
        panic!("the fixture admits");
    };
    assert_eq!(first.visits(), later.visits());
    assert_eq!(first_storage.live(), later_storage.live());
    drop((one, two));
    let (mut denied, storage) = owned(u64::MAX, 0);
    let result = read_with(&mut denied);
    assert!(storage_stop(&result).is_some(), "{result:?}");
    assert_eq!(
        denied.denial_locus(),
        Some(envelope_locus(
            PackageReadStage::Envelope,
            "operation_catalog"
        ))
    );
    drop(result);
    assert_eq!(storage.live(), 0);
}

/// A refusal's record, location and owned pointer are leased diagnostics.
/// At its least bound the refusal is returned with its retained storage; one
/// byte short the read stops on storage and returns no refusal.
#[trace("TC-472", "FR-038-AC-510")]
#[test]
fn an_unaffordable_refusal_diagnostic_is_the_typed_storage_stop() {
    let mut package = small_package();
    package["unknown_member"] = json!(1);
    let bytes = serde_json::to_vec(&package).unwrap();
    let mut measure = NativeJoinBudget::unlimited();
    let CheckedPackageV2BudgetedReadResult::Refused(refusal) = read_bytes(&bytes, &mut measure)
    else {
        panic!("an unknown member refuses");
    };
    assert_eq!(refusal.loci.len(), 1);
    assert!(refusal.loci[0].source_region.is_none());
    assert!(refusal.cause.is_none());
    assert!(refusal.locus.is_none());
    assert!(refusal.contract_version.is_none());
    assert!(refusal.document_pointer.is_none());
    assert!(refusal.extension_detail.is_none());
    assert!(refusal.protocol_detail.is_none());
    let pointer = refusal.loci[0]
        .path
        .as_ref()
        .expect("a pointer")
        .as_str()
        .len() as u64;
    assert!(pointer > 0);
    let retained = measure.storage().live();
    assert!(retained >= pointer, "the refusal leases its pointer");
    let least = least_storage_bound(1 << 20, |bound| {
        matches!(
            read_bytes(&bytes, &mut owned(u64::MAX, bound).0),
            CheckedPackageV2BudgetedReadResult::Refused(_)
        )
    });
    assert!(least >= retained);
    let (mut short, storage) = owned(u64::MAX, least - 1);
    let result = read_bytes(&bytes, &mut short);
    assert!(storage_stop(&result).is_some(), "{result:?}");
    drop(result);
    assert_eq!(storage.live(), 0);
}

/// A visit-limit stop names the value it was checking, and that pointer is a
/// leased diagnostic: under a storage bound too small for it the read stops
/// on storage instead, with nothing live.
#[trace("TC-472", "FR-038-AC-510")]
#[test]
fn an_unaffordable_visit_limit_diagnostic_is_the_typed_storage_stop() {
    let work = all_families_read_work();
    let mut measure = NativeJoinBudget::new(work - 1, u64::MAX);
    let CheckedPackageV2BudgetedReadResult::Incomplete(denied) = read_with(&mut measure) else {
        panic!("one below the visit requirement is incomplete");
    };
    let pointer = denied.path.as_ref().expect("a pointer").as_str().len() as u64;
    assert!(pointer > 0);
    let least = least_storage_bound(u64::from(u32::MAX), |bound| {
        matches!(
            read_with(&mut owned(work - 1, bound).0),
            CheckedPackageV2BudgetedReadResult::Incomplete(_)
        )
    });
    let (mut starved, storage) = owned(work - 1, least - 1);
    let result = read_with(&mut starved);
    assert!(storage_stop(&result).is_some(), "{result:?}");
    drop(result);
    assert_eq!(storage.live(), 0);
}

/// serde_json reads an object whose first member is its private number name as
/// a number, so that spelling would decode to the same package as the plain
/// number: the strict reader refuses it as noncanonical.
#[trace("TC-472", "FR-038-AC-509")]
#[test]
fn serde_json_number_token_spelling_is_noncanonical_where_the_number_admits() {
    // `source_map[0].regions[0].start` is a number the package admits.
    let read_with_start = |start: Value| {
        let mut package = small_package();
        package["source_map"][0]["regions"][0]["start"] = start;
        let mut budget = NativeJoinBudget::unlimited();
        read_bytes(&serde_json::to_vec(&package).unwrap(), &mut budget)
    };
    let plain = read_with_start(json!(0));
    assert!(
        matches!(plain, CheckedPackageV2BudgetedReadResult::Admitted(_)),
        "{plain:?}"
    );
    let CheckedPackageV2BudgetedReadResult::Refused(refusal) =
        read_with_start(json!({"$serde_json::private::Number": "0"}))
    else {
        panic!("the token spelling must not read as a number");
    };
    assert_eq!(
        refusal.code,
        filament_contract_model::CheckedPackageRefusalCode::NoncanonicalWire
    );
    assert_eq!(refusal.loci[0].path, None);
}

/// The shared reader's first-fault precedence on the V2 envelope: invalid
/// UTF-8 anywhere is first; a repeated member followed in its own object by a
/// truncation is `malformed_wire`; a repeated member in an object closed before
/// a later grammar fault is `duplicate_member`; every byte-stream fault
/// precedes `noncanonical_wire`.
#[trace("TC-472", "FR-038-AC-509")]
#[test]
fn the_shared_reader_orders_first_faults_on_the_v2_envelope() {
    use filament_contract_model::CheckedPackageRefusalCode as Code;
    let refused = |bytes: &[u8]| {
        let mut budget = NativeJoinBudget::unlimited();
        match read_bytes(bytes, &mut budget) {
            CheckedPackageV2BudgetedReadResult::Refused(refusal) => (
                refusal.code,
                refusal.loci[0].path.as_ref().map(|p| p.as_str().to_owned()),
            ),
            other => panic!(
                "{:?} must refuse: {other:?}",
                String::from_utf8_lossy(bytes)
            ),
        }
    };
    // Invalid UTF-8 after a repeated member still refuses malformed_wire first.
    assert_eq!(
        refused(b"{\"a\":1,\"a\":2,\"b\":\"\xff\"}"),
        (Code::MalformedWire, None)
    );
    // A repeated member and then truncation inside the same object.
    assert_eq!(refused(b"{\"a\":1,\"a\":2"), (Code::MalformedWire, None));
    // A repeated member in an object closed before a later fault.
    assert_eq!(
        refused(b"{\"x\":{\"a\":1,\"a\":2},\"y\":tru}"),
        (Code::DuplicateMember, Some("/x/a".to_owned()))
    );
    // Whitespace makes valid JSON non-canonical, after every grammar fault.
    assert_eq!(refused(b"{ }"), (Code::NoncanonicalWire, None));
    // The in-order canonical writer refuses rather than buffering and sorting
    // an otherwise valid object whose names arrive out of order.
    assert_eq!(refused(br#"{"b":1,"a":2}"#), (Code::NoncanonicalWire, None));
}

/// The exact reader's counting pass finds a syntax fault before it reserves a
/// document list, so an unterminated string needs the same live storage
/// whatever its length. A reader that grows its text list while it reads
/// needs more for the longer string and fails this.
#[trace("TC-472", "FR-038-AC-648")]
#[test]
fn an_unterminated_string_is_refused_at_a_storage_need_independent_of_its_length() {
    use filament_contract_model::CheckedPackageRefusalCode as Code;

    // Whether an unterminated string of `length` bytes is refused, without a
    // pointer, under a storage bound of `bound` bytes.
    let refused = |length: usize, bound: u64| {
        let bytes = format!("\"{}", "x".repeat(length));
        match read_bytes(bytes.as_bytes(), &mut owned(u64::MAX, bound).0) {
            CheckedPackageV2BudgetedReadResult::Refused(refusal) => {
                assert_eq!(refusal.code, Code::MalformedWire, "{length}");
                assert_eq!(refusal.loci[0].path, None, "{length}");
                true
            }
            CheckedPackageV2BudgetedReadResult::Stopped(_) => false,
            other => panic!("{length}: pass 1 refuses before any list: {other:?}"),
        }
    };

    // One byte of string: the operation-catalog read and the diagnostic.
    let baseline = least_storage_bound(1 << 24, |bound| refused(1, bound));
    for length in [16_384, 262_144] {
        assert!(refused(length, baseline), "{length}");
        assert!(!refused(length, baseline - 1), "{length}");
    }
}
