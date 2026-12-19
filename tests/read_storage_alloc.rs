// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Lease checks of the bounded strict read (FR-038-AC-496, FR-038-AC-511,
//! TC-472) over a counting global allocator: the read reserves live storage
//! before it requests heap, an admitted package or refusal holds its lease
//! until the last handle drops, and the heap an admitted read still holds is
//! covered by that lease, whatever the input size.
//!
//! `allocation_counter` measures on the reading thread and is armed only
//! around the read.

#[path = "it/support/checked_package.rs"]
mod checked_package;
#[path = "it/support/dependency_selection_inputs.rs"]
mod dependency_selection_inputs;
#[path = "it/support/fspec_read_proof.rs"]
mod fspec_read_proof;
#[path = "it/support/read_storage_inputs.rs"]
mod read_storage_inputs;

use checked_package::{
    canonical, evidence_for, family_key, node_id, positive_operation_identities, refresh_identity,
    settle, v2_all_families, v2_nominal,
};
use filament_contract_model::{
    initialize_operation_catalog, CheckedPackageEvidence, CheckedPackageLimit,
    CheckedPackageReadLimits, CheckedPackageRefusalCode, CheckedPackageV2,
    CheckedPackageV2BudgetedReadResult as Budgeted, CheckedPackageV2ReadResult as Plain,
    NativeJoinLocus, NativeJoinLocusSource, NativeJoinVisitDenial, PackageReadStage,
};
use filament_exact::{PhysicalStop, Stop, StorageBudget, StorageClass};
use fspec_read_proof::{
    assert_bounds_below_stop, assert_budgeted_results_equal, assert_lease_properties,
    is_workspace_stop, read_and_account, Execution, ReadViewScope,
};
use ix_trace_rs::trace;
use read_and_account as fixture_read;

fn measure_fspec_read_requests(read: impl FnOnce()) -> u64 {
    allocation_counter::measure(read).bytes_total
}

fn without_fspec_instrumentation<T>(operation: impl FnOnce() -> T) -> T {
    let mut result = None;
    allocation_counter::opt_out(|| {
        result = Some(std::panic::catch_unwind(std::panic::AssertUnwindSafe(
            operation,
        )));
    });
    match result.expect("instrumentation runs once") {
        Ok(value) => value,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

fn generous_limits() -> CheckedPackageReadLimits {
    CheckedPackageReadLimits {
        bytes: 1 << 30,
        nodes: 1 << 24,
        edges: 1 << 26,
        occurrences: 1 << 26,
        diagnostics: 1 << 24,
        work: 1 << 50,
    }
}

/// Heap bytes the reading thread still holds after an admitted read, beyond
/// what it held before.
fn net_heap_after_admitted_read(
    bytes: &[u8],
    evidence: &CheckedPackageEvidence,
    limits: CheckedPackageReadLimits,
) -> (i64, u64) {
    initialize_operation_catalog().expect("catalogue gate");
    // The first read initializes lazily built statics outside the measurement.
    drop(Execution::for_reader(limits).read(bytes, limits, evidence, limits.work));
    let execution = Execution::for_reader(limits);
    let mut held = None;
    let measured = allocation_counter::measure(|| {
        let (result, budget) = execution.read(bytes, limits, evidence, limits.work);
        drop(budget);
        held = Some(result);
    });
    let result = held.expect("the read ran");
    assert!(
        matches!(result, Budgeted::Admitted(_)),
        "the measured read admits: {result:?}"
    );
    let live = execution.storage.live();
    drop(result);
    assert_eq!(execution.storage.live(), 0);
    (measured.bytes_current, live)
}

/// An admitted read holds no heap its lease does not cover.
fn assert_net_heap_within_lease(
    label: &str,
    bytes: &[u8],
    evidence: &CheckedPackageEvidence,
    limits: CheckedPackageReadLimits,
) {
    let (net, live) = net_heap_after_admitted_read(bytes, evidence, limits);
    assert!(
        net <= i64::try_from(live).expect("bounded live bytes"),
        "{label}: the admitted read holds {net} heap bytes over {live} leased bytes"
    );
}

/// Whole-read lease properties of a positive fixture, compared with the plain
/// read through every derived view and every node's own lowering.
fn whole_read(label: &str, bytes: &[u8], evidence: &CheckedPackageEvidence) {
    whole_read_scoped(label, bytes, evidence, ReadViewScope::Full);
}

/// Whole-read lease properties of an adverse shape, compared with the plain
/// read by its complete retained outcome. AC-512's derived-view and per-node
/// lowering equality is scoped to the TC-048 corpus, whose reads keep the full
/// comparison.
fn whole_read_adverse(label: &str, bytes: &[u8], evidence: &CheckedPackageEvidence) {
    whole_read_scoped(label, bytes, evidence, ReadViewScope::Core);
}

fn whole_read_scoped(
    label: &str,
    bytes: &[u8],
    evidence: &CheckedPackageEvidence,
    views: ReadViewScope,
) {
    initialize_operation_catalog().expect("catalogue gate");
    let limits = generous_limits();
    let plain = CheckedPackageV2::read(bytes, limits, evidence);
    assert!(
        matches!(plain, Plain::Admitted(_)),
        "{label}: the fixture admits: {plain:?}"
    );
    let report = assert_lease_properties(label, bytes, limits, evidence, &plain, views);
    assert!(report.live > 0, "{label}: the package holds a lease");
    drop(plain);
    assert_net_heap_within_lease(label, bytes, evidence, limits);
}

#[trace("TC-472", "FR-038-AC-496", "FR-038-AC-511")]
#[test]
fn whole_read_small_package_holds_its_lease_until_dropped() {
    let value = v2_all_families();
    whole_read("all families", &canonical(&value), &evidence_for(&value));
}

#[trace("TC-472", "FR-038-AC-496", "FR-038-AC-511")]
#[test]
fn whole_read_over_one_mebibyte_holds_its_lease_until_dropped() {
    let value = v2_all_families();
    let (bytes, _) = checked_package::v2_reference_chain(4000);
    assert!(bytes.len() > 1 << 20);
    whole_read_adverse("over1MiB sequence", &bytes, &evidence_for(&value));
}

/// Reads one package shape at growing sizes. At every size the admitted read's
/// retained heap is covered by its lease, and the lease per input byte of the
/// largest input is no more than the smallest's, so no per-byte or per-node
/// growth passes.
fn assert_lease_does_not_outgrow_input(
    shape: &str,
    inputs: Vec<(usize, Vec<u8>, CheckedPackageEvidence)>,
) {
    let limits = generous_limits();
    let mut leases = Vec::new();
    for (size, bytes, evidence) in &inputs {
        let (net, live) = net_heap_after_admitted_read(bytes, evidence, limits);
        assert!(
            net <= i64::try_from(live).expect("bounded live bytes"),
            "{shape} of size {size} holds {net} heap bytes over {live} leased bytes"
        );
        leases.push((u128::from(live), bytes.len() as u128));
    }
    let (smallest, largest) = (&inputs[0], &inputs[inputs.len() - 1]);
    assert!(
        largest.1.len() > 16 * smallest.1.len(),
        "{shape} inputs span a wide range of sizes"
    );
    let (small_lease, small_bytes) = leases[0];
    let (large_lease, large_bytes) = leases[leases.len() - 1];
    assert!(
        large_lease * small_bytes <= small_lease * large_bytes,
        "{shape}: the lease per input byte grows with input size: {leases:?}"
    );
}

#[trace("TC-472", "FR-038-AC-511")]
#[test]
fn retained_heap_stays_within_the_lease_as_input_size_grows() {
    let value = v2_all_families();
    let evidence = evidence_for(&value);
    initialize_operation_catalog().expect("catalogue gate");
    assert_lease_does_not_outgrow_input(
        "reference chain",
        [50, 200, 800, 3200]
            .into_iter()
            .map(|length| {
                let (bytes, _) = checked_package::v2_reference_chain(length);
                (length, bytes, evidence.clone())
            })
            .collect(),
    );
    assert_lease_does_not_outgrow_input(
        "string member",
        [1 << 10, 1 << 16, 1 << 20]
            .into_iter()
            .map(|length| {
                let input = read_storage_inputs::string_of(length);
                (length, input.bytes, input.evidence)
            })
            .collect(),
    );
}

#[trace("TC-472", "FR-358-AC-12", "FR-038-AC-511")]
#[test]
fn retained_json_payloads_are_leased_with_the_package() {
    initialize_operation_catalog().expect("catalogue gate");
    let input = read_storage_inputs::retained_literal_payloads(10_000);
    whole_read_adverse("retained JSON payloads", &input.bytes, &input.evidence);
}

#[trace("TC-472", "FR-358-AC-12", "FR-038-AC-511")]
#[test]
fn body_location_walks_are_leased_with_the_package() {
    initialize_operation_catalog().expect("catalogue gate");
    let input = read_storage_inputs::body_location_walks(128);
    whole_read_adverse(
        "many-function body locations",
        &input.bytes,
        &input.evidence,
    );
}

#[trace("TC-472", "FR-038-AC-512")]
#[test]
fn malformed_first_fault_is_the_plain_reads_under_a_lease() {
    initialize_operation_catalog().expect("catalogue gate");
    let base = v2_all_families();
    let evidence = evidence_for(&base);
    let mut unknown = base.clone();
    unknown["unexpected"] = serde_json::json!(true);
    unknown["diagnostics"] = serde_json::json!(null);
    let mut missing = base.clone();
    missing.as_object_mut().expect("object").remove("name");
    missing["diagnostics"] = serde_json::json!(null);
    let limits = generous_limits();
    for bytes in [
        b"{\"name\":\"first\",\"name\":\"duplicate\"}".to_vec(),
        b"not json".to_vec(),
        canonical(&unknown),
        canonical(&missing),
    ] {
        let plain = CheckedPackageV2::read(&bytes, limits, &evidence);
        let execution = Execution::for_reader(limits);
        let (result, budget) = execution.read(&bytes, limits, &evidence, limits.work);
        drop(budget);
        let (Plain::Refused(expected), Budgeted::Refused(actual)) = (&plain, &result) else {
            panic!("malformed input must refuse: {plain:?}/{result:?}");
        };
        assert_eq!(
            actual, expected,
            "code/cause/ordered loci/node/document pointer preserve first fault"
        );
        assert!(
            !actual.loci.is_empty(),
            "refusal retains ordered primary locations"
        );
        drop(result);
        assert_eq!(execution.storage.live(), 0);
        assert_lease_properties(
            "malformed/refused",
            &bytes,
            limits,
            &evidence,
            &plain,
            ReadViewScope::Full,
        );
    }
}

#[trace("TC-472", "FR-038-AC-614", "FR-358-AC-13")]
#[test]
fn a_zero_storage_bound_stops_a_warm_read_before_any_lease_is_held() {
    initialize_operation_catalog().expect("catalogue gate");
    let value = v2_all_families();
    let bytes = canonical(&value);
    let evidence = evidence_for(&value);
    let limits = generous_limits();
    for _ in 0..2 {
        let stopped = Execution::with_storage_bound(limits, 0);
        let (result, budget) = stopped.read(&bytes, limits, &evidence, limits.work);
        let Budgeted::Stopped(Stop::Physical(PhysicalStop::WorkspaceLimit { bound, .. })) = &result
        else {
            panic!("a zero bound is a workspace stop, never a refusal: {result:?}");
        };
        assert_eq!(*bound, 0);
        drop((result, budget));
        assert_eq!(stopped.storage.live(), 0);
    }
}

#[trace("TC-472", "FR-038-AC-512")]
#[test]
fn duplicate_member_precedes_a_later_out_of_range_number() {
    initialize_operation_catalog().expect("catalogue gate");
    let evidence = CheckedPackageEvidence::new();
    let limits = generous_limits();
    for (index, bytes) in [
        br#"{"name":"first","name":"duplicate"}"#.as_slice(),
        br#"{"name":"first","name":"duplicate","later":1e999}"#.as_slice(),
    ]
    .into_iter()
    .enumerate()
    {
        let plain = CheckedPackageV2::read(bytes, limits, &evidence);
        // The fault named is the first the shared reader detects. It detects
        // a repeated name when its object closes, so a later out-of-range
        // number in the same object is read, and named, first.
        let expected = if index == 0 {
            CheckedPackageRefusalCode::DuplicateMember
        } else {
            CheckedPackageRefusalCode::MalformedWire
        };
        let Plain::Refused(refusal) = &plain else {
            panic!("duplicate member must refuse: {plain:?}");
        };
        assert_eq!(refusal.code, expected);
        assert_lease_properties(
            "duplicate first fault",
            bytes,
            limits,
            &evidence,
            &plain,
            ReadViewScope::Full,
        );
    }
}

#[trace("TC-472", "FR-038-AC-511")]
#[test]
fn whole_read_chain_100000() {
    let input = read_storage_inputs::chain_100000();
    // A large graph of shallow reference terms is not a single deep term walk.
    whole_read_adverse("chain_100000", &input.bytes, &input.evidence);
}

#[trace("TC-472", "FR-038-AC-511")]
#[test]
fn whole_read_flat_graph_and_source_map_10000() {
    let input = read_storage_inputs::flat_graph_and_source_map_10000();
    whole_read_adverse(
        "flat_graph_and_source_map_10000",
        &input.bytes,
        &input.evidence,
    );
}

#[trace("TC-472", "FR-038-AC-511")]
#[test]
fn whole_read_node_with_10000_dependencies() {
    let input = read_storage_inputs::dependencies_10000();
    whole_read_adverse("dependencies_10000", &input.bytes, &input.evidence);
}

#[trace("TC-472", "FR-038-AC-511")]
#[test]
fn whole_read_single_string_one_mebibyte() {
    let input = read_storage_inputs::string_one_mebibyte();
    whole_read_adverse("string_one_mebibyte", &input.bytes, &input.evidence);
}

#[trace("TC-472", "FR-038-AC-511")]
#[test]
fn whole_read_diagnostics_10000_with_details() {
    let input = read_storage_inputs::diagnostics_10000();
    whole_read_adverse("diagnostics_10000", &input.bytes, &input.evidence);
}

#[trace("TC-472", "FR-038-AC-511")]
#[test]
fn whole_read_direct_dependencies_64() {
    let input = read_storage_inputs::direct_dependencies_64();
    whole_read_adverse("direct_dependencies_64", &input.bytes, &input.evidence);
}

#[trace("TC-472", "FR-038-AC-511")]
#[test]
fn whole_read_two_selected_documents_512k() {
    let input = read_storage_inputs::selected_models_two_512k();
    whole_read_adverse("selected_models_two_512k", &input.bytes, &input.evidence);
}

/// Bytes requested while the outcome of a read drops.
fn requested_by_drop(result: Budgeted) -> u64 {
    measure_fspec_read_requests(|| drop(result))
}

/// A returned outcome releases its storage when it drops and requests nothing
/// further, whether it was admitted, refused or stopped.
#[trace("TC-472", "FR-038-AC-511", "FR-038-AC-496")]
#[test]
fn returned_admitted_refused_and_stopped_outcomes_drop_without_allocating() {
    initialize_operation_catalog().expect("catalog gate");
    let value = v2_all_families();
    let bytes = canonical(&value);
    let evidence = evidence_for(&value);
    let limits = generous_limits();
    let execution = Execution::for_reader(limits);
    let (admitted, _) = execution.read(&bytes, limits, &evidence, limits.work);
    assert!(matches!(admitted, Budgeted::Admitted(_)));
    let live = execution.storage.live();
    assert!(live > 0);
    assert_eq!(requested_by_drop(admitted), 0);
    assert_eq!(execution.storage.live(), 0);
    let (refused, _) = execution.read(b"not JSON", limits, &evidence, limits.work);
    assert!(matches!(refused, Budgeted::Refused(_)));
    assert_eq!(requested_by_drop(refused), 0);
    assert_eq!(execution.storage.live(), 0);
    let short = Execution::with_storage_bound(limits, live - 1);
    let (stopped, _) = short.read(&bytes, limits, &evidence, limits.work);
    assert!(is_workspace_stop(&stopped), "{stopped:?}");
    assert_eq!(requested_by_drop(stopped), 0);
    assert_eq!(short.storage.live(), 0);
}

/// Sufficient bounds, whether exactly the visits the read makes or above it,
/// give the original views and lowering of every node.
#[trace("TC-472", "FR-038-AC-511", "FR-038-AC-512")]
#[test]
fn sufficient_visit_and_storage_bounds_preserve_the_original_model_views_and_lowering() {
    let wire = v2_all_families();
    let bytes = canonical(&wire);
    let evidence = evidence_for(&wire);
    let limits = generous_limits();
    let reference = Execution::for_reader(limits);
    let (result, budget) = reference.read(&bytes, limits, &evidence, u64::MAX);
    let Budgeted::Admitted(package) = &result else {
        panic!("the original all-families fixture must admit");
    };
    assert!(
        package.selected_model_packages().next().is_some(),
        "genuine selected model views execute"
    );
    let visits = budget.visits();
    assert!(visits > 0);
    for (visit_limit, storage) in [
        (
            visits,
            StorageBudget::new(StorageClass::Workspace, limits.storage_bound()),
        ),
        (
            visits.checked_add(1).expect("above visits"),
            StorageBudget::new(StorageClass::Workspace, u64::MAX),
        ),
    ] {
        let sufficient = Execution {
            bounds: Execution::for_reader(limits).bounds,
            storage,
        };
        let (again, _) = sufficient.read(&bytes, limits, &evidence, visit_limit);
        // The shared oracle executes every node's kind/term/model/operation
        // views, population projections, lowering result and canonical bytes.
        assert_budgeted_results_equal(&result, &again, "original all-families sufficient bounds");
    }
}

/// The visit limits below a read's need stop it as incomplete for `work`;
/// the limit equal to its need admits the same outcome.
fn assert_visit_limits(label: &str, bytes: &[u8], evidence: &CheckedPackageEvidence) {
    initialize_operation_catalog().expect("catalogue gate");
    let limits = generous_limits();
    let plain = CheckedPackageV2::read(bytes, limits, evidence);
    let reference = Execution::for_reader(limits);
    let (result, budget) = reference.read(bytes, limits, evidence, u64::MAX);
    let visits = budget.visits();
    assert!(visits > 0, "{label}: the read reaches discrete visits");
    drop((result, budget));
    for limit in [0, visits / 2, visits - 1] {
        let execution = Execution::for_reader(limits);
        let (result, budget) = execution.read(bytes, limits, evidence, limit);
        let Budgeted::Incomplete(incomplete) = &result else {
            panic!("{label}: a visit limit of {limit} of {visits} is incomplete: {result:?}");
        };
        assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
        assert_eq!(incomplete.limit, limit);
        assert!(budget.visit_denial().is_some());
        assert!(budget.visits() <= limit);
        drop((result, budget));
        assert_eq!(execution.storage.live(), 0, "{label}: nothing stays live");
    }
    let exact = Execution::for_reader(limits);
    let (result, budget) = exact.read(bytes, limits, evidence, visits);
    assert!(budget.visit_denial().is_none(), "{label}");
    assert_eq!(budget.visits(), visits);
    match (&plain, &result) {
        (Plain::Admitted(a), Budgeted::Admitted(b)) => assert_eq!(a, b),
        (Plain::Refused(a), Budgeted::Refused(b)) => assert_eq!(a, b),
        other => panic!("{label}: exact visit limit preserves the outcome: {other:?}"),
    }
}

#[trace("TC-472", "FR-038-AC-508", "FR-358-AC-4")]
#[test]
fn visit_limits_below_the_need_are_incomplete_for_work_on_a_genuine_package() {
    let value = v2_all_families();
    assert_visit_limits("genuine", &canonical(&value), &evidence_for(&value));
}

#[trace("TC-472", "FR-038-AC-508", "FR-358-AC-18")]
#[test]
fn visit_limits_below_the_need_are_incomplete_before_a_malformed_body_refusal() {
    let mut value = v2_all_families();
    let node = value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .iter_mut()
        .find(|node| node["node_tag"] == "expression" && node["semantic_form"] == "reference")
        .expect("reference fixture");
    node["body"] = serde_json::json!({"term":"reference"});
    let bytes = canonical(&value);
    let evidence = evidence_for(&value);
    let result = CheckedPackageV2::read(&bytes, generous_limits(), &evidence);
    assert!(
        matches!(result, Plain::Refused(ref refusal) if refusal.code == CheckedPackageRefusalCode::InvalidSemanticGraph),
        "genuine malformed-body first fault: {result:?}"
    );
    assert_visit_limits("malformed body", &bytes, &evidence);
}

/// A second read on the same storage owner sees the memory the first still
/// holds, and the read's own leases are released when it stops.
#[trace("TC-472", "FR-038-AC-496", "FR-358-AC-13")]
#[test]
fn a_read_sees_the_storage_other_leases_hold() {
    initialize_operation_catalog().expect("catalog gate");
    let value = v2_all_families();
    let bytes = canonical(&value);
    let evidence = evidence_for(&value);
    let limits = generous_limits();
    let bound = 1_u64 << 32;
    let owner = Execution::with_storage_bound(limits, bound);
    let (first, _) = owner.read(&bytes, limits, &evidence, limits.work);
    assert!(matches!(first, Budgeted::Admitted(_)));
    let held = owner.storage.live();
    assert!(held > 0);
    let (second, _) = owner.read(&bytes, limits, &evidence, limits.work);
    assert!(matches!(second, Budgeted::Admitted(_)));
    let both = owner.storage.live();
    assert!(both > held, "the second read adds to the first's lease");
    drop(first);
    assert_eq!(
        owner.storage.live(),
        both - held,
        "dropping the first releases exactly its own lease"
    );
    drop(second);
    assert_eq!(owner.storage.live(), 0);

    let (first, _) = owner.read(&bytes, limits, &evidence, limits.work);
    let fill = owner
        .storage
        .reserve(bound - held - (held - 1))
        .expect("the owner has room for the filler");
    let nearly_full = owner.storage.live();
    let (second, _) = owner.read(&bytes, limits, &evidence, limits.work);
    assert!(
        is_workspace_stop(&second),
        "the second read finds {} free bytes and needs {held}: {second:?}",
        bound - nearly_full
    );
    drop(second);
    assert_eq!(
        owner.storage.live(),
        nearly_full,
        "the stopped read leaves the first read's lease and the filler alone"
    );
    drop(fill);
    drop(first);
    assert_eq!(owner.storage.live(), 0);
}

fn assert_read_with_original_counter(bytes: &[u8], evidence: &CheckedPackageEvidence) {
    let limits = CheckedPackageReadLimits::bounded();
    let mut wrapped = None;
    let measured = measure_fspec_read_requests(|| {
        wrapped = Some(read_and_account(bytes, limits, evidence));
    });
    let mut original = None;
    let expected = measure_fspec_read_requests(|| {
        original = Some(CheckedPackageV2::read(bytes, limits, evidence));
    });
    assert_eq!(wrapped, original);
    assert_eq!(
        measured, expected,
        "proof instrumentation does not alter the original allocator oracle"
    );
    let with_drop = measure_fspec_read_requests(|| {
        drop(read_and_account(bytes, limits, evidence));
    });
    let original_drop = measure_fspec_read_requests(|| {
        drop(CheckedPackageV2::read(bytes, limits, evidence));
    });
    assert_eq!(
        with_drop, original_drop,
        "original requested bytes preserved including result drop"
    );
}

#[trace("TC-472", "FR-038-AC-511")]
#[test]
fn original_dedicated_counter_observes_only_its_original_read() {
    let wire = v2_all_families();
    assert_read_with_original_counter(&canonical(&wire), &evidence_for(&wire));
}

#[path = "it/support/canonical_class_denial.rs"]
mod canonical_class_denial;

/// The work limit at which a read stops at `path` with its first denial at
/// `locus`: the read is incomplete for `work`, publishes its pointer under a
/// lease, and a storage bound below that lease stops it instead.
fn assert_work_denial(
    label: &str,
    bytes: &[u8],
    evidence: &CheckedPackageEvidence,
    work: u64,
    path: &str,
    locus: NativeJoinLocus,
) {
    initialize_operation_catalog().expect("catalogue gate");
    let limits = CheckedPackageReadLimits {
        work,
        ..generous_limits()
    };
    let execution = Execution::for_reader(limits);
    let (result, budget) = execution.read(bytes, limits, evidence, work);
    let Budgeted::Incomplete(outcome) = &result else {
        panic!("{label}: the work control must be incomplete: {result:?}");
    };
    assert_eq!(outcome.limit_kind, CheckedPackageLimit::Work);
    assert_eq!(outcome.limit, work);
    assert_eq!(outcome.consumed, work + 1);
    assert_eq!(
        outcome.path.as_ref().map(|pointer| pointer.as_str()),
        Some(path),
        "{label}"
    );
    assert_eq!(
        budget.denial_locus(),
        Some(locus),
        "{label}: preserve the caller's inherited first-denial locus"
    );
    assert_eq!(
        budget.visit_denial(),
        Some(NativeJoinVisitDenial { visits: 1 })
    );
    assert_eq!(budget.visits(), work);
    let live = execution.storage.live();
    assert!(live > 0, "{label}: the pointer is held under a lease");
    drop(budget);
    let again = Execution::for_reader(limits)
        .read(bytes, limits, evidence, work)
        .0;
    assert_eq!(again, result, "{label}: the work denial repeats");
    drop(again);
    drop(result);
    assert_eq!(execution.storage.live(), 0);
    assert_bounds_below_stop(label, bytes, limits, evidence, work, live);
    let plain = CheckedPackageV2::read(bytes, limits, evidence);
    assert_lease_properties(label, bytes, limits, evidence, &plain, ReadViewScope::Core);
}

#[trace("TC-472", "FR-038-AC-496", "FR-358-AC-18")]
#[test]
fn nominal_validation_work_denial_holds_its_original_body_pointer() {
    // The work limit that lands the denial on the nominal body pointer. The
    // read admits 20 visits before join stage 4 (edge existence), which
    // admits 1 + dependencies per in-stage node of this four-node fixture
    // (2 + 1 + 1 + 1 = 5); the nominal join's first visit is node 3's body
    // and its second node 2's body.
    const WORK: u64 = 20 + 5 + 1;
    let wire = v2_nominal();
    assert_work_denial(
        "nominal body",
        &canonical(&wire),
        &evidence_for(&wire),
        WORK,
        "/semantic_graph/nodes/2/body",
        NativeJoinLocus {
            source: NativeJoinLocusSource::PackageRead(PackageReadStage::Graph, 0),
            form: "dependency_order",
        },
    );
}

fn importer_with_dependency() -> (Vec<u8>, CheckedPackageEvidence) {
    let dependency_wire =
        dependency_selection_inputs::dependency_selection_package("test/geometry");
    let (_, dependency) = checked_package::admitted_dependency(&dependency_wire);
    let mut importer = dependency_selection_inputs::dependency_selection_package("test/importer");
    importer["lock"]["dependency_selections"] = serde_json::json!([{"identity":"test/geometry"}]);
    let bytes = canonical(&importer);
    let mut evidence = evidence_for(&importer);
    evidence
        .insert_dependency_package("test/geometry", dependency)
        .expect("dependency");
    (bytes, evidence)
}

#[trace("TC-472", "FR-038-AC-496", "FR-358-AC-18")]
#[test]
fn imported_nominals_work_denial_holds_its_original_graph_pointer() {
    // Join stage 4 (edge existence) pays 1 unit for this fixture's one
    // in-stage node before the imported nominal walk.
    const WORK: u64 = 5 + 1;
    let (bytes, evidence) = importer_with_dependency();
    assert_work_denial(
        "imported nominals",
        &bytes,
        &evidence,
        WORK,
        "/semantic_graph/nodes",
        NativeJoinLocus {
            source: NativeJoinLocusSource::PackageRead(PackageReadStage::Graph, 0),
            form: "dependency_order",
        },
    );
}

#[trace("TC-472", "FR-038-AC-496", "FR-358-AC-18")]
#[test]
fn dependency_closure_work_denial_holds_its_original_lock_pointer() {
    let (bytes, evidence) = importer_with_dependency();
    assert_work_denial(
        "dependency closure",
        &bytes,
        &evidence,
        1,
        "/lock/dependency_selections/0",
        NativeJoinLocus {
            source: NativeJoinLocusSource::PackageRead(PackageReadStage::Lock, 0),
            form: "dependencies",
        },
    );
}

#[trace("TC-472", "FR-038-AC-496", "FR-038-AC-511")]
#[test]
fn nonidentifier_enum_member_refusal_holds_its_diagnostic_lease() {
    initialize_operation_catalog().expect("catalogue gate");
    let mut wire = v2_nominal();
    wire["semantic_graph"]["nodes"][0]["body"]["value"] = serde_json::json!("Gold Plus");
    let bytes = canonical(&wire);
    let evidence = evidence_for(&wire);
    let limits = generous_limits();
    let execution = Execution::for_reader(limits);
    let (result, budget) = execution.read(&bytes, limits, &evidence, limits.work);
    drop(budget);
    let Budgeted::Refused(refusal) = &result else {
        panic!("nonidentifier scalar enum must refuse: {result:?}");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert!(refusal.cause.is_none());
    assert_eq!(refusal.loci.len(), 1);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some("/semantic_graph/nodes/0/body/value")
    );
    assert!(refusal.locus.is_none());
    assert!(refusal.loci[0].source_region.is_none());
    assert!(refusal.contract_version.is_none());
    assert!(refusal.document_pointer.is_none());
    assert!(refusal.extension_detail.is_none());
    assert!(refusal.protocol_detail.is_none());
    let live = execution.storage.live();
    assert!(live > 0, "the refusal holds its diagnostic");
    drop(result);
    assert_eq!(execution.storage.live(), 0);
    // One byte below the diagnostic's lease the read is stopped: no refusal
    // is constructed without its storage.
    assert_bounds_below_stop(
        "nonidentifier enum refusal",
        &bytes,
        limits,
        &evidence,
        limits.work,
        live,
    );
    let plain = CheckedPackageV2::read(&bytes, limits, &evidence);
    assert_lease_properties(
        "nonidentifier enum refusal",
        &bytes,
        limits,
        &evidence,
        &plain,
        ReadViewScope::Core,
    );
}

/// A call whose callee function binds `parameters` holds the declared
/// parameter types it checks the call's arguments against (FR-347).
#[trace("TC-472", "FR-038-AC-511")]
#[test]
fn function_call_parameter_check_is_leased() {
    initialize_operation_catalog().expect("catalogue gate");
    let reference = |key: &str| serde_json::json!({"term": "reference", "target": node_id(key)});
    let literal = |type_key: &str, kind: &str, value: &str| serde_json::json!({"term": "literal", "type": node_id(type_key), "value_kind": kind, "value": value});
    let mut package = v2_all_families();
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    let function = nodes
        .iter_mut()
        .find(|node| node["node_id"] == node_id(&family_key("8080")))
        .expect("the fixture's function node");
    function["body"] = serde_json::json!({"term": "aggregate", "members": [{
        "term": "binding", "name": "parameters",
        "value": {"term": "aggregate", "members": [reference("parameter/0")]}
    }]});
    nodes.push(serde_json::json!({
        "node_id": node_id("parameter/0"),
        "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": "value",
        "semantic_form": "parameter",
        "semantic_type": node_id(&family_key("aaaa")),
        "dependencies": [],
        "occurrences": [{"role": "expression", "ordinal": 0}],
        "body": {"term": "aggregate", "members": [
            {"term": "binding", "name": "name", "value": literal(&family_key("a1a1"), "text", "x")},
            {"term": "binding", "name": "level", "value": literal(&family_key("a3a3"), "integer", "0")},
        ]},
    }));
    let call = nodes
        .iter_mut()
        .find(|node| node["node_tag"] == "function" && node["body"]["term"] == "application")
        .expect("the fixture's function call node");
    call["body"]["arguments"]
        .as_array_mut()
        .expect("arguments")
        .push(reference("parameter/0"));
    settle(&mut package);
    whole_read_adverse(
        "function call parameter check",
        &canonical(&package),
        &evidence_for(&package),
    );
}

fn protocol_location_package(row: impl FnOnce(&mut serde_json::Value)) -> serde_json::Value {
    let mut package = positive_operation_identities();
    let call = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "expression" && node["body"]["term"] == "application")
        .expect("the fixture's local application");
    let (application, occurrence) = (call["node_id"].clone(), call["occurrences"][0].clone());
    let mut location = serde_json::json!({
        "application": application, "occurrence": occurrence, "term_ordinal": 0,
        "location": {"origin": {"kind": "type_declaration", "name": "Example"}, "path": []}
    });
    row(&mut location);
    package["checked_term_data"] = serde_json::json!({
        "equality_decisions": [],
        "protocol_locations": [location],
        "dispatch_tables": [], "clause_population_bounds": [], "clause_population_domains": [], "body_locations": [], "probabilistic_claims": []
    });
    refresh_identity(&mut package);
    package
}

/// A protocol-location sidecar row decodes its origin under the read's leases
/// (FR-322-AC-289).
#[trace("TC-472", "FR-038-AC-511")]
#[test]
fn protocol_location_origin_is_leased() {
    initialize_operation_catalog().expect("catalogue gate");
    let package = protocol_location_package(|_| {});
    whole_read_adverse(
        "protocol location origin",
        &canonical(&package),
        &evidence_for(&package),
    );
}

/// A refused protocol-location row holds its refusal diagnostic under a lease
/// (FR-322-AC-289).
#[trace("TC-472", "FR-038-AC-496", "FR-038-AC-511")]
#[test]
fn protocol_location_refusals_hold_their_diagnostic_lease() {
    initialize_operation_catalog().expect("catalogue gate");
    let package = protocol_location_package(|row| {
        row["occurrence"]["ordinal"] = serde_json::json!(999);
    });
    let bytes = canonical(&package);
    let evidence = evidence_for(&package);
    let limits = generous_limits();
    let plain = CheckedPackageV2::read(&bytes, limits, &evidence);
    assert!(
        matches!(plain, Plain::Refused(_)),
        "the unmapped occurrence refuses: {plain:?}"
    );
    let report = assert_lease_properties(
        "protocol location refusal",
        &bytes,
        limits,
        &evidence,
        &plain,
        ReadViewScope::Core,
    );
    assert!(report.live > 0, "the refusal holds its diagnostic");
}

/// The bytes an admitted read leases beyond the heap it holds after the read,
/// per node a reference chain adds. The package's lease covers what it
/// retains; every scratch block of the read (walk cursors and stacks, decoded
/// tables the typed tables consume, per-check lists) is released when it is
/// freed, so a node adds to the lease only what the package keeps of it.
#[trace("TC-472", "FR-038-AC-496", "FR-038-AC-679")]
#[test]
fn an_admitted_chain_leases_no_freed_read_storage_per_node() {
    let value = v2_all_families();
    let evidence = evidence_for(&value);
    let limits = generous_limits();
    let unheld = |length: usize| {
        let (bytes, _) = checked_package::v2_reference_chain(length);
        let (net, live) = net_heap_after_admitted_read(&bytes, &evidence, limits);
        i64::try_from(live).expect("bounded live bytes") - net
    };
    let (small, large) = (unheld(500), unheld(1500));
    let per_node = (large - small) / 1000;
    // A chain node's lease may exceed the heap the package holds for it only
    // by UNHELD_PER_NODE_BOUND. One placement walk's cursor and stack left
    // leased (640 bytes per node), the consumed term table (328), the decoded
    // node table (344), the reference lists (325), a dependency-reference
    // walk's lists (56) or a reference target's path (32) each fail it.
    assert!(
        per_node <= UNHELD_PER_NODE_BOUND,
        "a chain node adds {per_node} leased bytes the admitted package does not hold"
    );
}

/// The lease a chain node may hold beyond its retained heap: rounding only.
/// Measured at 2 bytes per node, the per-node share of the fixed-size blocks
/// whose sizes differ between the two chains. 16 bytes, one pointer pair, is
/// well below the smallest per-node scratch block this read releases (32
/// bytes, a reference target's path).
const UNHELD_PER_NODE_BOUND: i64 = 16;
