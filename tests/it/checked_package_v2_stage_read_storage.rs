// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! The source-map, equivalence, extension, capability, diagnostic,
//! operation-effect and checked-term-data stages charge every heap request to
//! the caller's budget before it is made (TC-472).

use crate::support::checked_package::{
    canonical, evidence_for, node_id, nominal_fixture_members, nominal_package, v2_all_families,
};
#[cfg(feature = "test-support")]
use crate::support::checked_package::{
    domain_package_document, index_fixture_node_ids, rebuild_source_map, refresh_identity,
    select_model,
};
#[cfg(feature = "test-support")]
use filament_contract_model::{
    with_native_budget_observer, CheckedPackageEvidence, CheckedPackageV2ReadResult,
    NativeBudgetEvent, NativeBudgetResource,
};
use filament_contract_model::{
    CheckedPackagePendingOutcome, CheckedPackageReadLimits, CheckedPackageRefusalCode,
    CheckedPackageV2, CheckedPackageV2BudgetedReadResult, NativeJoinBudget, NativeJoinLocusSource,
    PackageReadResource, PackageReadStage,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};
#[cfg(feature = "test-support")]
use std::cell::RefCell;

/// One heap request of the read, in the order it was made.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request {
    pub stage: PackageReadStage,
    pub index: usize,
    pub form: &'static str,
    pub amount: u128,
    /// Read storage admitted before this request.
    pub before: u64,
}

type Reader<'a> = &'a dyn Fn(&mut NativeJoinBudget) -> CheckedPackageV2BudgetedReadResult;

fn reader(wire: &Value) -> impl Fn(&mut NativeJoinBudget) -> CheckedPackageV2BudgetedReadResult {
    let bytes = canonical(wire);
    let evidence = evidence_for(wire);
    move |budget| {
        CheckedPackageV2::read_with_budget(
            &bytes,
            CheckedPackageReadLimits::bounded(),
            &evidence,
            budget,
        )
    }
}

fn read_at(read: Reader<'_>, limit: u64) -> (CheckedPackageV2BudgetedReadResult, NativeJoinBudget) {
    let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
    let result = read(&mut budget);
    (result, budget)
}

/// The request a read with `limit` bytes of read storage stops at, if any.
fn denial_at(read: Reader<'_>, limit: u64) -> Option<Request> {
    let (result, budget) = read_at(read, limit);
    if matches!(result, CheckedPackageV2BudgetedReadResult::Admitted(_)) {
        return None;
    }
    let locus = budget.first_unpaid_locus().expect("a denial has a locus");
    let NativeJoinLocusSource::PackageRead(stage, index) = locus.source else {
        panic!("a read denial is at a package read locus: {locus:?}");
    };
    Some(Request {
        stage,
        index,
        form: locus.form,
        amount: budget
            .first_unpaid_read_storage()
            .expect("read storage denial"),
        before: limit,
    })
}

/// Every request the read makes while it is in `stage`, found by raising the
/// limit to exactly admit each request in turn. Labels need not increase:
/// retained tables built after the validators can charge the graph stage.
fn stage_requests(read: Reader<'_>, stage: PackageReadStage) -> Vec<Request> {
    let total = {
        let (result, budget) = read_at(read, u64::MAX);
        assert!(
            matches!(result, CheckedPackageV2BudgetedReadResult::Admitted(_)),
            "{result:?}"
        );
        budget.read_storage_consumed()
    };
    let mut limit = 0;
    let mut found = Vec::new();
    while let Some(mut request) = denial_at(read, limit) {
        request.before = limit;
        let next = limit
            .checked_add(u64::try_from(request.amount).expect("amount fits"))
            .expect("request boundary fits");
        assert!(
            next > limit && next <= total,
            "request boundary advances within the measured read"
        );
        limit = next;
        // The retained tables are charged after every stage, at the graph
        // stage's locus, so the requests of other stages are stepped over.
        if request.stage == stage {
            found.push(request);
        }
    }
    assert_eq!(limit, total, "every charged request boundary is visited");
    found
}

/// Each request of `requests` is charged before it is made: the allowance
/// exactly covering it gets past it, and one byte short is denied at it with
/// its locus and amount.
fn assert_exact_and_one_short(read: Reader<'_>, requests: &[Request]) {
    assert!(!requests.is_empty(), "the stage makes requests");
    for (position, request) in requests.iter().enumerate() {
        let exact = request.before + u64::try_from(request.amount).unwrap();
        let short = denial_at(read, exact - 1).expect("one byte short is denied");
        assert_eq!(
            (short.stage, short.index, short.form, short.amount),
            (request.stage, request.index, request.form, request.amount),
            "request {position}"
        );
        if let Some(next) = denial_at(read, exact) {
            assert!(
                next.stage != request.stage
                    || requests.get(position + 1).is_some_and(|following| {
                        (
                            following.stage,
                            following.index,
                            following.form,
                            following.amount,
                        ) == (next.stage, next.index, next.form, next.amount)
                    }),
                "request {position} got past at its allowance"
            );
        }
    }
}

fn check_stage(wire: &Value, stage: PackageReadStage, form: &str) {
    let read = reader(wire);
    let requests = stage_requests(&read, stage);
    assert!(
        requests.iter().all(|request| request.form == form),
        "{requests:?}"
    );
    assert_exact_and_one_short(&read, &requests);
}

#[cfg(feature = "test-support")]
struct ReadInput {
    bytes: Vec<u8>,
    evidence: CheckedPackageEvidence,
}

#[cfg(feature = "test-support")]
fn named_package(name: &str) -> Value {
    let mut package = v2_all_families();
    package["name"] = json!(name);
    index_fixture_node_ids(&mut package);
    package
}

#[cfg(feature = "test-support")]
fn direct_dependencies_input() -> ReadInput {
    let mut package = named_package("allocation-root");
    let mut evidence = evidence_for(&package);
    let mut selections = Vec::new();
    for index in 0..64 {
        let identity = format!("allocation-dependency-{index:02}");
        let dependency = named_package(&identity);
        let admitted = CheckedPackageV2::read(
            &canonical(&dependency),
            CheckedPackageReadLimits::bounded(),
            &evidence_for(&dependency),
        );
        let CheckedPackageV2ReadResult::Admitted(admitted) = admitted else {
            panic!("dependency fixture {identity} admits: {admitted:?}");
        };
        evidence
            .insert_dependency_package(identity.clone(), admitted)
            .expect("unique dependency evidence");
        selections.push(json!({"identity": identity}));
    }
    package["lock"]["dependency_selections"] = json!(selections);
    ReadInput {
        bytes: canonical(&package),
        evidence,
    }
}

#[cfg(feature = "test-support")]
fn two_selected_models_input() -> ReadInput {
    let mut package = v2_all_families();
    package["name"] = json!("allocation-model-root");
    package["semantic_graph"]["nodes"] = json!([]);
    package["semantic_graph"]["operand_rows"] = json!([]);
    package["source_map"] = json!([]);
    let mut evidence = evidence_for(&package);
    for identity in ["allocation/model-a", "allocation/model-b"] {
        select_model(&mut package, identity);
        let ty = json!({
            "identity": format!("ix://{identity}/Large"), "displayName": "",
            "kind": {"module": identity, "name": "entity"}, "roles": [],
            "constraints": [], "extensions": [], "unknownPolicy": "reject",
            "supertypes": [], "operations": [],
            "fields": [{"identity": format!("ix://{identity}/Large/next"), "name": "next",
                "typeRef": format!("ix://{identity}/Large"), "presence": "required",
                "nullable": false, "defaultKind": "none",
                "multiplicity": {"lower": 1, "upper": 1, "ordered": false, "unique": true}}]
        });
        let mut document = domain_package_document(identity, "1", vec![ty]);
        document["constructs"] = json!([{
            "kind": {"module": identity, "name": "entity"},
            "construct": {"meaning": "filament.meaning.model.object-type/v1"}
        }]);
        let key = format!("model|object_type|{identity}|ix://{identity}/Large");
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(json!({
                "node_id": node_id(&key),
                "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "model", "semantic_form": "object_type",
                "semantic_type": node_id(&key), "dependencies": [],
                "occurrences": [{"role": "type", "ordinal": 0}],
                "owner": {"kind": "model", "identity": identity,
                    "node": format!("ix://{identity}/Large")},
                "body": {"term": "aggregate", "members": []}
            }));
        let padding = (512 << 10) - canonical(&document).len();
        document["types"][0]["displayName"] = json!("m".repeat(padding));
        let bytes = canonical(&document);
        assert_eq!(bytes.len(), 512 << 10);
        evidence
            .insert_domain_package_document(identity, bytes)
            .expect("distinct model evidence");
    }
    rebuild_source_map(&mut package);
    refresh_identity(&mut package);
    index_fixture_node_ids(&mut package);
    ReadInput {
        bytes: canonical(&package),
        evidence,
    }
}

#[cfg(feature = "test-support")]
thread_local! {
    static OBSERVED_READ_STORAGE: RefCell<Vec<NativeBudgetEvent>> = const { RefCell::new(Vec::new()) };
}

#[cfg(feature = "test-support")]
fn capture_read_storage(event: NativeBudgetEvent) {
    if event.admitted {
        OBSERVED_READ_STORAGE.with(|events| events.borrow_mut().push(event));
    }
}

#[cfg(feature = "test-support")]
fn read_storage_requests(
    bytes: &[u8],
    evidence: &filament_contract_model::CheckedPackageEvidence,
) -> Vec<Request> {
    requests_of(
        observed_events(bytes, evidence),
        NativeBudgetResource::ReadStorage,
    )
}

/// Every admitted charge of the read, of every resource, in the order made.
#[cfg(feature = "test-support")]
fn observed_events(
    bytes: &[u8],
    evidence: &filament_contract_model::CheckedPackageEvidence,
) -> Vec<NativeBudgetEvent> {
    let mut budget = NativeJoinBudget::unlimited();
    let (result, events) = observed_read(bytes, evidence, &mut budget);
    assert!(matches!(
        result,
        CheckedPackageV2BudgetedReadResult::Admitted(_)
    ));
    events
}

#[cfg(feature = "test-support")]
fn observed_read(
    bytes: &[u8],
    evidence: &filament_contract_model::CheckedPackageEvidence,
    budget: &mut NativeJoinBudget,
) -> (CheckedPackageV2BudgetedReadResult, Vec<NativeBudgetEvent>) {
    OBSERVED_READ_STORAGE.with(|events| events.borrow_mut().clear());
    let result = with_native_budget_observer(capture_read_storage, || {
        CheckedPackageV2::read_with_budget(
            bytes,
            CheckedPackageReadLimits::bounded(),
            evidence,
            budget,
        )
    });
    (
        result,
        OBSERVED_READ_STORAGE.with(|events| std::mem::take(&mut *events.borrow_mut())),
    )
}

#[cfg(feature = "test-support")]
fn requests_of(events: Vec<NativeBudgetEvent>, resource: NativeBudgetResource) -> Vec<Request> {
    events
        .into_iter()
        .filter(|event| event.resource == resource)
        .map(|event| {
            let locus = event.locus.expect("read-storage request has a locus");
            let NativeJoinLocusSource::PackageRead(stage, index) = locus.source else {
                panic!("strict-reader storage requests use package-read loci");
            };
            Request {
                stage,
                index,
                form: locus.form,
                amount: event.amount,
                before: event.consumed_before,
            }
        })
        .collect()
}

#[cfg(feature = "test-support")]
fn assert_one_byte_short_at_input(
    bytes: &[u8],
    evidence: &filament_contract_model::CheckedPackageEvidence,
    request: &Request,
) {
    let amount = u64::try_from(request.amount).expect("read-storage request fits u64");
    let limit = request.before + amount - 1;
    let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
    let result = CheckedPackageV2::read_with_budget(
        bytes,
        CheckedPackageReadLimits::bounded(),
        evidence,
        &mut budget,
    );
    assert!(!matches!(
        result,
        CheckedPackageV2BudgetedReadResult::Admitted(_)
    ));
    assert_eq!(
        budget
            .first_unpaid_locus()
            .map(|locus| (locus.source, locus.form)),
        Some((
            NativeJoinLocusSource::PackageRead(request.stage, request.index),
            request.form
        ))
    );
    assert_eq!(budget.first_unpaid_read_storage(), Some(request.amount));
}

/// A read whose allowance ends exactly where `request` ends admits the
/// request: it consumed the whole allowance and was refused at a later one
/// (or admitted, when `request` is the read's last).
#[cfg(feature = "test-support")]
fn assert_exact_allowance_admits(
    bytes: &[u8],
    evidence: &filament_contract_model::CheckedPackageEvidence,
    request: &Request,
) {
    let amount = u64::try_from(request.amount).expect("read-storage request fits u64");
    let limit = request.before + amount;
    let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
    let result = CheckedPackageV2::read_with_budget(
        bytes,
        CheckedPackageReadLimits::bounded(),
        evidence,
        &mut budget,
    );
    assert_eq!(budget.read_storage_consumed(), limit, "{request:?}");
    if !matches!(result, CheckedPackageV2BudgetedReadResult::Admitted(_)) {
        let unpaid = budget.first_unpaid_read_storage().expect("a later denial");
        assert!(unpaid > 0, "{request:?}");
    }
}

/// The second selected model's requests, split at the scan of its document:
/// the reader's reservations, the retained document `Arc`, and the declaration
/// tables decoded from the document.
#[cfg(feature = "test-support")]
struct SecondModel {
    reader: Vec<Request>,
    retained_document: Request,
    tables: Vec<Request>,
}

#[cfg(feature = "test-support")]
fn second_model(requests: &[Request]) -> SecondModel {
    let second: Vec<&Request> = requests
        .iter()
        .filter(|request| request.stage == PackageReadStage::ModelDocument && request.index == 1)
        .collect();
    let first_scan = second
        .iter()
        .position(|request| request.form == "declarations")
        .expect("the second document is scanned");
    let retained = first_scan
        + second[first_scan..]
            .iter()
            .position(|request| request.form == "model_document")
            .expect("the second document is retained");
    SecondModel {
        reader: second[..first_scan]
            .iter()
            .map(|request| (*request).clone())
            .collect(),
        retained_document: second[retained].clone(),
        tables: second[retained + 1..]
            .iter()
            .map(|request| (*request).clone())
            .collect(),
    }
}

#[cfg(feature = "test-support")]
#[trace("TC-472", "FR-038-AC-503")]
#[test]
fn second_selected_model_denials_precede_admission_at_its_document_reservations() {
    let input = two_selected_models_input();
    let requests = read_storage_requests(&input.bytes, &input.evidence);
    let second = second_model(&requests);
    assert!(
        second.reader.len() > 2,
        "the 512 KiB document is read through several reservations"
    );
    assert!(second
        .reader
        .iter()
        .all(|request| request.form == "model_document"));
    // The last reservation the reader makes, not the retained document.
    let last_reader = second.reader.last().expect("reader reservations");
    // The type reference's owned text is a table charge of the document.
    let reference = u128::try_from("ix://allocation/model-b/Large".len()).unwrap();
    let amounts: Vec<u128> = second.tables.iter().map(|request| request.amount).collect();
    assert!(
        amounts
            .iter()
            .filter(|amount| **amount == reference)
            .count()
            >= 2,
        "{amounts:?}"
    );
    assert!(second
        .tables
        .iter()
        .all(|table| table.form == "declarations"));
    // The declaration index of the two models holds two entries, and each of
    // its two original-identity row tables is one three-word row per entry.
    let rows = u128::try_from(2 * 3 * std::mem::size_of::<usize>()).unwrap();
    let index_tables: Vec<Request> = requests
        .iter()
        .filter(|request| {
            request.stage == PackageReadStage::Graph
                && request.index == 0
                && request.form == "declarations"
        })
        .cloned()
        .collect();
    assert_eq!(
        index_tables
            .iter()
            .filter(|request| request.amount == rows)
            .count(),
        2,
        "{index_tables:?}"
    );
    let denied = std::iter::once(&second.reader[0])
        .chain(std::iter::once(last_reader))
        .chain(std::iter::once(&second.retained_document))
        .chain(second.tables.iter())
        .chain(index_tables.iter());
    for request in denied {
        assert_one_byte_short_at_input(&input.bytes, &input.evidence, request);
        assert_exact_allowance_admits(&input.bytes, &input.evidence, request);
    }
}

#[cfg(feature = "test-support")]
#[trace("TC-472", "FR-038-AC-503")]
#[test]
fn second_selected_model_work_is_charged_before_its_document_is_read() {
    let input = two_selected_models_input();
    let events = observed_events(&input.bytes, &input.evidence);
    let work = events
        .iter()
        .find(|event| {
            event.resource == NativeBudgetResource::Work
                && event.locus.is_some_and(|locus| {
                    locus.source
                        == NativeJoinLocusSource::PackageRead(PackageReadStage::ModelDocument, 1)
                        && locus.form == "model_document"
                })
        })
        .expect("the second document's work is charged");
    // One unit for each started 1024 bytes of the 512 KiB document.
    assert_eq!(work.amount, 512);
    let allowance = u64::try_from(work.amount).unwrap() - 1;
    let mut budget = NativeJoinBudget::new(work.consumed_before + allowance, 0)
        .with_read_storage_limit(u64::MAX);
    let (result, denied) = observed_read(&input.bytes, &input.evidence, &mut budget);
    assert!(!matches!(
        result,
        CheckedPackageV2BudgetedReadResult::Admitted(_)
    ));
    let second_document = |event: &&NativeBudgetEvent| {
        event.resource == NativeBudgetResource::ReadStorage
            && event.locus.is_some_and(|locus| {
                locus.source
                    == NativeJoinLocusSource::PackageRead(PackageReadStage::ModelDocument, 1)
                    && locus.form == "model_document"
            })
    };
    assert!(
        events.iter().filter(second_document).count() > 0
            && denied.iter().filter(second_document).count() == 0,
        "no byte of the second document is requested before its work is paid"
    );
}

#[cfg(feature = "test-support")]
/// Trace: FR-378-AC-4, FR-038-AC-507
#[trace("TC-472", "FR-038-AC-507", "FR-378-AC-4")]
#[test]
fn retained_dependency_and_package_allocations_are_denied_before_admission() {
    let input = direct_dependencies_input();
    let requests = read_storage_requests(&input.bytes, &input.evidence);
    let retained: Vec<&Request> = requests
        .iter()
        .filter(|request| request.stage == PackageReadStage::Retained)
        .collect();
    for form in [
        "direct_dependencies",
        "closure_index",
        "semantic_graph",
        "node_index",
        "package",
        "admission_binding",
        "result",
    ] {
        assert!(
            retained.iter().any(|request| request.form == form),
            "{form}"
        );
    }
    assert!(
        retained
            .iter()
            .filter(|request| request.form == "package")
            .count()
            >= 7,
        "each retained shared package Arc has its own charged allocation"
    );
    assert!(
        retained.iter().all(|request| request.index == 0),
        "every retained request is at PackageRead(Retained, 0)"
    );
    // The result Box is the read's final request, and it is retained.
    let last = requests.last().expect("the read makes requests");
    assert_eq!(
        (last.stage, last.index, last.form),
        (PackageReadStage::Retained, 0, "result")
    );
    for request in retained.iter().filter(|request| {
        matches!(
            request.form,
            "direct_dependencies"
                | "closure_index"
                | "semantic_graph"
                | "node_index"
                | "package"
                | "admission_binding"
                | "result"
        )
    }) {
        assert_one_byte_short_at_input(&input.bytes, &input.evidence, request);
        assert_exact_allowance_admits(&input.bytes, &input.evidence, request);
    }
    // The read's full requirement admits; one byte below it is refused at
    // the final request.
    let required = last.before + u64::try_from(last.amount).unwrap();
    let (full, budget) = read_at(&reader_of(&input), required);
    assert!(matches!(
        full,
        CheckedPackageV2BudgetedReadResult::Admitted(_)
    ));
    assert_eq!(budget.read_storage_consumed(), required);
    let (short, budget) = read_at(&reader_of(&input), required - 1);
    assert!(!matches!(
        short,
        CheckedPackageV2BudgetedReadResult::Admitted(_)
    ));
    let locus = budget.first_unpaid_locus().expect("a denial has a locus");
    assert_eq!(
        (locus.source, locus.form),
        (
            NativeJoinLocusSource::PackageRead(PackageReadStage::Retained, 0),
            "result"
        )
    );
}

#[cfg(feature = "test-support")]
fn reader_of(
    input: &ReadInput,
) -> impl Fn(&mut NativeJoinBudget) -> CheckedPackageV2BudgetedReadResult + '_ {
    move |budget| {
        CheckedPackageV2::read_with_budget(
            &input.bytes,
            CheckedPackageReadLimits::bounded(),
            &input.evidence,
            budget,
        )
    }
}

#[trace("TC-472", "FR-038-AC-505")]
#[test]
fn source_map_tables_are_charged_one_byte_short_and_admitted_at_the_exact_allowance() {
    let wire = v2_all_families();
    check_stage(&wire, PackageReadStage::SourceMap, "source_map");
    let requests = stage_requests(&reader(&wire), PackageReadStage::SourceMap);
    assert!(
        requests.iter().any(|request| request.index > 0),
        "the per-entry region table is charged at its entry"
    );
}

/// IR-1590: a budget that runs out anywhere in the canonical re-encode, at
/// the first byte or the last byte of any of its requests, ends the read as
/// the typed read-storage stop at the canonical stage, never as a
/// `noncanonical_wire` refusal of bytes that are canonical.
#[trace("TC-472", "FR-038-AC-505")]
#[test]
fn canonical_re_encode_denials_are_budget_stops_never_noncanonical_wire() {
    let read = reader(&v2_all_families());
    let requests = stage_requests(&read, PackageReadStage::Canonical);
    assert!(requests.len() >= 3, "the re-encode grows several times");
    for request in &requests {
        let exact = request.before + u64::try_from(request.amount).unwrap();
        for limit in [request.before, request.before + 1, exact - 1] {
            let (result, budget) = read_at(&read, limit);
            let denied = match &result {
                CheckedPackageV2BudgetedReadResult::BudgetIncomplete(stop) => stop.denied,
                CheckedPackageV2BudgetedReadResult::Exhausted(stop) => stop.denied,
                other => panic!("limit {limit}: typed stop, got {other:?}"),
            };
            assert_eq!(denied.resource, PackageReadResource::ReadStorage);
            assert_eq!(denied.amount, request.amount, "limit {limit}");
            let locus = budget.first_unpaid_locus().expect("a denial has a locus");
            assert_eq!(
                (locus.source, locus.form),
                (
                    NativeJoinLocusSource::PackageRead(PackageReadStage::Canonical, 0),
                    "canonical_bytes"
                ),
                "limit {limit}"
            );
        }
    }
}

#[trace("TC-472", "FR-038-AC-505")]
#[test]
fn capability_table_is_charged_at_the_capability_report() {
    check_stage(
        &v2_all_families(),
        PackageReadStage::Capabilities,
        "capability_report",
    );
}

#[trace("TC-472", "FR-038-AC-505")]
#[test]
fn equivalence_tables_are_charged_at_the_equivalence_stage() {
    check_stage(
        &crate::checked_package_v2_dimension_equivalence::package(),
        PackageReadStage::Equivalence,
        "equivalence",
    );
}

fn with_diagnostic() -> Value {
    let mut wire = v2_all_families();
    let node = wire["semantic_graph"]["nodes"][0]["node_id"].clone();
    let source = wire["lock"]["sources"][0].clone();
    wire["diagnostics"]["entries"] = json!([{
        "stage": "package_read", "code": "invalid_package", "cause_tag": "invalid-value",
        "details": [{"term": "reference", "target": node}],
        "loci": [{"source": source, "start": 0, "end": 1}]
    }]);
    wire
}

#[trace("TC-472", "FR-038-AC-506")]
#[test]
fn diagnostic_node_table_is_charged_at_the_diagnostic_entries() {
    let read = reader(&with_diagnostic());
    let requests = stage_requests(&read, PackageReadStage::Diagnostics);
    assert!(
        requests
            .iter()
            .all(|request| matches!(request.form, "diagnostics.entries" | "walk")),
        "{requests:?}"
    );
    assert!(
        requests.iter().any(|request| request.form == "walk"),
        "the detail's term walk is charged at the diagnostics stage: {requests:?}"
    );
    assert_exact_and_one_short(&read, &requests);
}

fn effect_row(operation: &str) -> Value {
    json!({
        "document": "test/families",
        "declaring": node_id("fixture/1515"),
        "operation": operation,
        "effect": {"modifies": [], "creates": [], "deletes": [], "deletes_scoped": []},
        "provenance": {
            "origin": "model_document_operation_frame",
            "member": format!("ix://test/families/Account/{operation}")
        }
    })
}

fn with_effects() -> Value {
    let mut wire = v2_all_families();
    wire["operation_effects"] = json!([effect_row("deposit"), effect_row("withdraw")]);
    wire
}

#[trace("TC-472", "FR-038-AC-506")]
#[test]
fn operation_effect_tables_are_charged_at_their_rows() {
    let wire = with_effects();
    check_stage(
        &wire,
        PackageReadStage::OperationEffects,
        "operation_effects",
    );
}

#[trace("TC-472", "FR-038-AC-506")]
#[test]
fn checked_term_data_tables_are_charged_at_the_checked_term_data() {
    let mut wire = v2_all_families();
    let use_locations = wire["checked_term_data"]["use_locations"].take();
    wire["checked_term_data"] = json!({
        "equality_decisions": [], "protocol_locations": [], "dispatch_tables": [],
        "clause_population_bounds": [], "clause_population_domains": [], "body_locations": [], "probabilistic_claims": [], "use_locations": use_locations
    });
    check_stage(
        &wire,
        PackageReadStage::CheckedTermData,
        "checked_term_data",
    );
}

/// The smallest work limit under which `wire` admits.
fn exact_work(wire: &Value) -> u64 {
    let read = reader(wire);
    let (mut low, mut high) = (0_u64, u64::MAX / 2);
    while low + 1 < high {
        let middle = low + (high - low) / 2;
        let mut budget = NativeJoinBudget::new(middle, 0).with_read_storage_limit(u64::MAX);
        match read(&mut budget) {
            CheckedPackageV2BudgetedReadResult::Admitted(_) => high = middle,
            _ => low = middle,
        }
    }
    high
}

/// A work denial in a stage owns a pointer: it is charged to read storage at
/// the denial's locus with form `diagnostic` before it is built, and the
/// outcome is `exhausted` when that charge is denied (FR-038-AC-510).
#[trace("TC-472", "FR-038-AC-510")]
#[test]
fn work_denial_pointer_is_charged_before_it_is_built() {
    let wire = with_effects();
    let read = reader(&wire);
    let mut denied =
        NativeJoinBudget::new(exact_work(&wire) - 1, 0).with_read_storage_limit(u64::MAX);
    let CheckedPackageV2BudgetedReadResult::BudgetIncomplete(incomplete) = read(&mut denied) else {
        panic!("one unit of work short is a budget outcome");
    };
    assert_eq!(incomplete.denied.resource, PackageReadResource::Work);
    let path = incomplete.path.expect("the value whose charge failed");
    let full = denied.read_storage_consumed();
    let owner_root = wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["semantic_form"] == "model_root")
        .expect("selected model root");
    let expected_owner_path = format!("/semantic_graph/nodes/{owner_root}/owner");
    assert_eq!(path.as_str(), expected_owner_path);

    // The pointer was paid for within the read's read storage: with exactly
    // that much the outcome is affordable, with one byte less it is
    // exhausted at the work denial's own locus.
    let mut exact = NativeJoinBudget::new(exact_work(&wire) - 1, 0).with_read_storage_limit(full);
    assert!(matches!(
        read(&mut exact),
        CheckedPackageV2BudgetedReadResult::BudgetIncomplete(_)
    ));
    let mut short =
        NativeJoinBudget::new(exact_work(&wire) - 1, 0).with_read_storage_limit(full - 1);
    let CheckedPackageV2BudgetedReadResult::Exhausted(exhausted) = read(&mut short) else {
        panic!("a pointer one byte short is exhausted");
    };
    assert_eq!(exhausted.denied.resource, PackageReadResource::Work);
    assert_eq!(exhausted.locus.form, "declarations");
    let NativeJoinLocusSource::PackageRead(stage, index) = exhausted.locus.source else {
        panic!("a package read locus");
    };
    assert!(
        stage == PackageReadStage::Graph && index == owner_root,
        "{stage:?} for {path}"
    );
}

/// A refusal a stage builds is an owned diagnostic: charged at the stage's
/// locus with form `diagnostic`, and `exhausted` with the refusal code pending
/// when that charge is denied (FR-038-AC-510).
#[trace("TC-472", "FR-038-AC-510")]
#[test]
fn stage_refusal_diagnostic_is_charged_and_exhausts_when_denied() {
    let mut wire = v2_all_families();
    wire["source_map"][3]["regions"] = json!([]);
    let read = reader(&wire);
    let mut unlimited = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(u64::MAX);
    let CheckedPackageV2BudgetedReadResult::Refused(refusal) = read(&mut unlimited) else {
        panic!("an entry without regions refuses");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidSourceMap);
    let total = unlimited.read_storage_consumed();

    let mut exact = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(total);
    assert!(matches!(
        read(&mut exact),
        CheckedPackageV2BudgetedReadResult::Refused(_)
    ));
    let mut short = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(total - 1);
    let CheckedPackageV2BudgetedReadResult::Exhausted(exhausted) = read(&mut short) else {
        panic!("a refusal diagnostic one byte short is exhausted");
    };
    assert_eq!(
        exhausted.pending,
        Some(CheckedPackagePendingOutcome::Refused(
            CheckedPackageRefusalCode::InvalidSourceMap
        ))
    );
    assert_eq!(
        (exhausted.locus.source, exhausted.locus.form),
        (
            NativeJoinLocusSource::PackageRead(PackageReadStage::SourceMap, 3),
            "diagnostic"
        )
    );
}

/// A diagnostic detail naming a node the graph does not hold refuses at the
/// nested target; its pointer is a charged diagnostic, and denying that charge
/// exhausts the read at the diagnostics stage (FR-038-AC-506, AC-510).
#[trace("TC-472", "FR-038-AC-506")]
#[test]
fn unresolved_detail_target_refusal_is_charged_at_the_diagnostic_entry() {
    let mut wire = v2_all_families();
    let mut missing = wire["semantic_graph"]["nodes"][0]["node_id"].clone();
    missing["ordinal"] = json!(987_654);
    let source = wire["lock"]["sources"][0].clone();
    wire["diagnostics"]["entries"] = json!([{
        "stage": "package_read", "code": "invalid_package", "cause_tag": "invalid-value",
        "details": [{"term": "aggregate", "members": [{"term": "reference", "target": missing}]}],
        "loci": [{"source": source, "start": 0, "end": 1}]
    }]);
    let read = reader(&wire);
    let mut unlimited = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(u64::MAX);
    let CheckedPackageV2BudgetedReadResult::Refused(refusal) = read(&mut unlimited) else {
        panic!("an unresolved detail target refuses");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal
            .loci
            .first()
            .and_then(|locus| locus.path.as_ref())
            .map(|path| path.as_str()),
        Some("/diagnostics/entries/0/details/0/members/0/target")
    );
    let total = unlimited.read_storage_consumed();

    let mut exact = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(total);
    assert!(matches!(
        read(&mut exact),
        CheckedPackageV2BudgetedReadResult::Refused(_)
    ));
    let mut short = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(total - 1);
    let CheckedPackageV2BudgetedReadResult::Exhausted(exhausted) = read(&mut short) else {
        panic!("a refusal diagnostic one byte short is exhausted");
    };
    assert_eq!(
        exhausted.pending,
        Some(CheckedPackagePendingOutcome::Refused(
            CheckedPackageRefusalCode::InvalidSemanticGraph
        ))
    );
    assert_eq!(
        (exhausted.locus.source, exhausted.locus.form),
        (
            NativeJoinLocusSource::PackageRead(PackageReadStage::Diagnostics, 0),
            "diagnostic"
        )
    );
}

/// A package whose checked-term data holds one admitted equality decision.
fn with_equality_decision() -> Value {
    let members = nominal_fixture_members()
        .into_iter()
        .skip(2)
        .collect::<Vec<_>>();
    let mut wire = nominal_package(&members);
    let boolean = json!({"package":wire["name"],"path":["scalar_type","boolean"],"ordinal":0});
    let application = node_id("equality-application");
    let unit = node_id("qualified:Example/Metre");
    let dimension = node_id("qualified:Example/Length");
    let source = wire["lock"]["sources"][0].clone();
    let graph_nodes = wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    graph_nodes.push(json!({
        "node_id":boolean,"schema_version":"filament.checked-semantic-graph/v2",
        "node_tag":"scalar_type","semantic_form":"boolean","semantic_type":boolean,
        "dependencies":[],"occurrences":[{"role":"type","ordinal":0}],
        "body":{"term":"aggregate","members":[]}
    }));
    graph_nodes.push(json!({
        "node_id":application,"schema_version":"filament.checked-semantic-graph/v2",
        "node_tag":"expression","semantic_form":"binary","semantic_type":boolean,
        "dependencies":[unit],"occurrences":[{"role":"expression","ordinal":0}],
        "body":{"term":"application","operator":"binary",
            "operation":{"identity":"filament.op.quantity.eq","laws":[],"mode":null,
                "member":null,"leaves":[]},
            "result_type":boolean,
            "arguments":[{"term":"reference","target":unit},{"term":"reference","target":unit}]}
    }));
    let source_map = wire["source_map"].as_array_mut().expect("source map");
    source_map.push(json!({"node_id":boolean,"role":"type","ordinal":0,
        "regions":[{"source":source,"start":0,"end":1}]}));
    source_map.push(
        json!({"node_id":application,"role":"expression","ordinal":0,
        "regions":[{"source":source,"start":1,"end":2}]}),
    );
    wire["checked_term_data"] = json!({"equality_decisions":[{
        "application":application,"occurrence":{"role":"expression","ordinal":0},
        "term_path":[],"operator":"equal","schedule":"quantity",
        "left":{"operand":0,"source_type":unit,"conversion_target":null},
        "right":{"operand":1,"source_type":unit,"conversion_target":null},
        "units":[{"quantity_type":unit,"unit":unit,"form":{
            "kind":"declared","dimension_node":dimension,"dimension_terms":[],
            "root_unit":unit,"path":[]}}],"enum_members":[]
    }],"protocol_locations":[],"dispatch_tables":[],"clause_population_bounds": [], "clause_population_domains": [], "body_locations": [], "probabilistic_claims":[]});
    wire
}

#[trace("TC-472", "FR-038-AC-506")]
#[test]
fn equality_decision_tables_are_charged_one_byte_short_at_the_checked_term_data() {
    let wire = with_equality_decision();
    check_stage(
        &wire,
        PackageReadStage::CheckedTermData,
        "checked_term_data",
    );
    let requests = stage_requests(&reader(&wire), PackageReadStage::CheckedTermData);
    // The node table, the source-map table and the decision table.
    assert!(requests.len() >= 3, "{requests:?}");
}
