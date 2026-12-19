// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! The source-map, equivalence, extension, capability, diagnostic,
//! operation-effect and checked-term-data stages lease their heap from the
//! caller's storage owner before it is requested (TC-472). Each scenario's
//! read holds its lease until the last handle drops, stops with a workspace
//! limit under any bound below what it needs, and the content a stage adds
//! to the package adds to the lease.

use crate::fspec_read_proof::{
    assert_bounds_below_stop, assert_lease_properties, is_workspace_stop, Execution, LeaseReport,
    ReadViewScope,
};
use crate::support::checked_package::{
    canonical, domain_package_document, evidence_for, index_fixture_node_ids, node_id,
    nominal_fixture_members, nominal_package, rebuild_source_map, refresh_identity, select_model,
    v2_all_families,
};
use filament_contract_model::{
    CheckedPackageEvidence, CheckedPackageLimit, CheckedPackageReadLimits,
    CheckedPackageRefusalCode, CheckedPackageV2, CheckedPackageV2BudgetedReadResult as Budgeted,
    CheckedPackageV2ReadResult, NativeJoinBudget, NativeJoinLocusSource, PackageReadStage,
};
use filament_exact::{Needed, PhysicalStop, Stop};
use ix_trace_rs::trace;
use serde_json::{json, Value};

/// Where a storage denial happened: the stage, its index and its form.
type Locus = Option<(PackageReadStage, usize, &'static str)>;

/// A read stopped at a storage bound: where, and the live bytes it needed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Denial {
    locus: Locus,
    needed: u64,
}

fn limits() -> CheckedPackageReadLimits {
    CheckedPackageReadLimits::bounded()
}

/// A read of `bytes` over a storage owner bounded at `bound`, with its denial
/// when it stops. A storage stop is never a refusal or an incomplete, and
/// leaves nothing live once its result drops.
fn read_at_bound(bytes: &[u8], evidence: &CheckedPackageEvidence, bound: u64) -> Option<Denial> {
    let execution = Execution::with_storage_bound(limits(), bound);
    let (result, budget) = execution.read(bytes, limits(), evidence, limits().work);
    let denial = match &result {
        Budgeted::Admitted(_) => None,
        Budgeted::Stopped(Stop::Physical(PhysicalStop::WorkspaceLimit {
            bound: stopped,
            requested: Needed::Exact(needed),
            ..
        })) => {
            assert_eq!(*stopped, bound);
            assert!(*needed > bound);
            Some(Denial {
                locus: budget.denial_locus().map(|locus| {
                    let NativeJoinLocusSource::PackageRead(stage, index) = locus.source else {
                        panic!("a read denial is at a package read locus: {locus:?}");
                    };
                    (stage, index, locus.form)
                }),
                needed: *needed,
            })
        }
        other => panic!("a storage bound of {bound} stops the read, got {other:?}"),
    };
    drop((result, budget));
    assert_eq!(
        execution.storage.live(),
        0,
        "nothing stays live at bound {bound}"
    );
    denial
}

/// Every storage denial of the read, in the order a growing bound meets them:
/// the bound is raised to exactly admit each denied request. Only a request
/// that raises the read's live bytes above all before it can be denied, and
/// every bound between a denial's start and its need is denied at that
/// request, never as a refusal of the input.
fn denials(bytes: &[u8], evidence: &CheckedPackageEvidence) -> Vec<Denial> {
    let mut bound = 0;
    let mut found = Vec::new();
    while let Some(denial) = read_at_bound(bytes, evidence, bound) {
        assert_eq!(
            read_at_bound(bytes, evidence, denial.needed - 1),
            Some(denial),
            "the whole range up to the need is denied at one request"
        );
        bound = denial.needed;
        found.push(denial);
    }
    found
}

/// The lease properties of `wire`'s plain read, and its storage denials.
fn assert_scenario(label: &str, wire: &Value) -> (LeaseReport, Vec<Denial>) {
    let (bytes, evidence) = (canonical(wire), evidence_for(wire));
    let plain = CheckedPackageV2::read(&bytes, limits(), &evidence);
    let report = assert_lease_properties(
        label,
        &bytes,
        limits(),
        &evidence,
        &plain,
        ReadViewScope::Core,
    );
    let found = denials(&bytes, &evidence);
    assert!(
        !found.is_empty(),
        "{label}: some storage bound stops the read"
    );
    (report, found)
}

struct ReadInput {
    bytes: Vec<u8>,
    evidence: CheckedPackageEvidence,
}

fn named_package(name: &str) -> Value {
    let mut package = v2_all_families();
    package["name"] = json!(name);
    index_fixture_node_ids(&mut package);
    package
}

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

/// The smallest bound of `0..=high` for which `admits` holds.
fn smallest(high: u64, admits: impl Fn(u64) -> bool) -> u64 {
    let (mut low, mut high) = (0_u64, high);
    assert!(admits(high), "the upper bound admits");
    while low < high {
        let middle = low + (high - low) / 2;
        if admits(middle) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    high
}

#[trace("TC-472", "FR-038-AC-503")]
#[test]
fn second_selected_model_document_is_leased_and_denied_at_its_reservations() {
    let input = two_selected_models_input();
    let plain = CheckedPackageV2::read(&input.bytes, limits(), &input.evidence);
    assert!(
        matches!(
            plain,
            filament_contract_model::CheckedPackageV2ReadResult::Admitted(_)
        ),
        "the two-model package admits: {plain:?}"
    );
    let report = assert_lease_properties(
        "two selected models",
        &input.bytes,
        limits(),
        &input.evidence,
        &plain,
        ReadViewScope::Core,
    );
    assert!(
        report.live >= 1 << 20,
        "the package retains both 512 KiB model documents: {}",
        report.live
    );
    let found = denials(&input.bytes, &input.evidence);
    assert!(
        found
            .iter()
            .any(|denial| denial.locus
                == Some((PackageReadStage::ModelDocument, 1, "model_document"))),
        "the second document's reservations are denied at its own locus: {found:?}"
    );
    assert!(
        found.iter().any(|denial| denial.needed >= 2 * (512 << 10)),
        "a bound below two documents denies a request: {found:?}"
    );
}

/// The visit limit that stops the read at the second selected model's
/// document, found by raising the limit to exactly admit each denied visit.
fn visit_limit_at_second_document(input: &ReadInput) -> (u64, u128) {
    let mut limit = 0;
    loop {
        let execution = Execution::for_reader(limits());
        let (result, budget) = execution.read(&input.bytes, limits(), &input.evidence, limit);
        assert!(
            matches!(
                &result,
                Budgeted::Incomplete(incomplete) if incomplete.limit_kind == CheckedPackageLimit::Work
            ),
            "a visit limit of {limit} stops the read before it admits: {result:?}"
        );
        let denial = budget.visit_denial().expect("a visit denial");
        let at_second = budget.denial_locus().is_some_and(|locus| {
            locus.source == NativeJoinLocusSource::PackageRead(PackageReadStage::ModelDocument, 1)
                && locus.form == "model_document"
        });
        if at_second {
            return (limit, denial.visits);
        }
        limit = budget.visits() + u64::try_from(denial.visits).expect("bounded visits");
    }
}

#[trace("TC-472", "FR-038-AC-503")]
#[test]
fn second_selected_model_visits_are_admitted_before_its_document_is_leased() {
    let input = two_selected_models_input();
    let (limit, visits) = visit_limit_at_second_document(&input);
    // The document is one visit whatever its length; its bytes are storage.
    assert_eq!(visits, 1);
    let reaches = |bound: u64| {
        let execution = Execution::with_storage_bound(limits(), bound);
        let (result, _) = execution.read(&input.bytes, limits(), &input.evidence, limit);
        matches!(result, Budgeted::Incomplete(_))
    };
    let admits = |bound: u64| {
        let execution = Execution::with_storage_bound(limits(), bound);
        let (result, _) = execution.read(&input.bytes, limits(), &input.evidence, limits().work);
        matches!(result, Budgeted::Admitted(_))
    };
    let ceiling = Execution::for_reader(limits()).storage.bound();
    let at_denial = smallest(ceiling, reaches);
    let whole_read = smallest(ceiling, admits);
    assert!(
        whole_read - at_denial >= 512 << 10,
        "the read leases no byte of the second document before its visits are admitted: \
         {at_denial} bytes reach the denial, {whole_read} admit the whole read"
    );
}

#[trace("TC-472", "FR-038-AC-507", "FR-378-AC-4")]
#[test]
fn retained_dependency_and_package_allocations_hold_one_lease_until_dropped() {
    let input = direct_dependencies_input();
    let plain = CheckedPackageV2::read(&input.bytes, limits(), &input.evidence);
    let with_dependencies = assert_lease_properties(
        "64 direct dependencies",
        &input.bytes,
        limits(),
        &input.evidence,
        &plain,
        ReadViewScope::Core,
    );
    assert!(matches!(plain, CheckedPackageV2ReadResult::Admitted(_)));
    let root = named_package("allocation-root");
    let bare = CheckedPackageV2::read(&canonical(&root), limits(), &evidence_for(&root));
    let without = assert_lease_properties(
        "no direct dependencies",
        &canonical(&root),
        limits(),
        &evidence_for(&root),
        &bare,
        ReadViewScope::Core,
    );
    assert!(
        with_dependencies.live > without.live,
        "the retained dependency tables and closure are leased with the package: {} over {}",
        with_dependencies.live,
        without.live
    );
}

#[trace("TC-472", "FR-038-AC-505")]
#[test]
fn source_map_tables_are_leased_and_denied_without_refusal() {
    assert_scenario("source map", &v2_all_families());
}

/// IR-1590: a storage bound that runs out anywhere in the canonical
/// re-encode, at the first byte or the last byte of any of its requests, ends
/// the read as a typed workspace stop, never as a `noncanonical_wire` refusal
/// of bytes that are canonical.
#[trace("TC-472", "FR-038-AC-505", "FR-038-AC-615")]
#[test]
fn canonical_re_encode_denials_are_storage_stops_never_noncanonical_wire() {
    let wire = v2_all_families();
    let (bytes, evidence) = (canonical(&wire), evidence_for(&wire));
    let found = denials(&bytes, &evidence);
    assert!(
        found.len() >= 3,
        "the read's live storage rises through several requests: {found:?}"
    );
    for denial in &found {
        for bound in [denial.needed - 1, denial.needed.saturating_sub(2)] {
            let execution = Execution::with_storage_bound(limits(), bound);
            let (result, _) = execution.read(&bytes, limits(), &evidence, limits().work);
            assert!(
                is_workspace_stop(&result),
                "bound {bound}: a typed stop, never a refusal: {result:?}"
            );
        }
    }
}

#[trace("TC-472", "FR-038-AC-505")]
#[test]
fn capability_table_is_leased_with_the_package() {
    assert_scenario("capability report", &v2_all_families());
}

#[trace("TC-472", "FR-038-AC-505")]
#[test]
fn equivalence_tables_are_leased_with_the_package() {
    assert_scenario(
        "equivalence",
        &crate::checked_package_v2_dimension_equivalence::package(),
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
fn diagnostic_node_table_is_leased_at_the_diagnostic_entries() {
    let (base, _) = assert_scenario("no diagnostics", &v2_all_families());
    let (with, _) = assert_scenario("a diagnostic with a term detail", &with_diagnostic());
    assert!(
        with.live > base.live,
        "the diagnostic entry and its detail's term walk add to the lease: {} over {}",
        with.live,
        base.live
    );
}

#[trace("TC-472", "FR-038-AC-506")]
#[test]
fn operation_effect_tables_are_leased_at_their_rows() {
    let (base, _) = assert_scenario("no effect rows", &v2_all_families());
    let (with, _) = assert_scenario("two effect rows", &with_effects());
    assert!(
        with.live > base.live,
        "the operation-effect rows add to the lease: {} over {}",
        with.live,
        base.live
    );
}

#[trace("TC-472", "FR-038-AC-506")]
#[test]
fn checked_term_data_tables_are_leased_at_the_checked_term_data() {
    let mut wire = v2_all_families();
    let use_locations = wire["checked_term_data"]["use_locations"].take();
    wire["checked_term_data"] = json!({
        "equality_decisions": [], "protocol_locations": [], "dispatch_tables": [],
        "clause_population_bounds": [], "clause_population_domains": [], "body_locations": [], "probabilistic_claims": [], "use_locations": use_locations
    });
    assert_scenario("checked term data", &wire);
}

/// The smallest visit limit under which `wire` admits.
fn exact_work(wire: &Value) -> u64 {
    let (bytes, evidence) = (canonical(wire), evidence_for(wire));
    let (mut low, mut high) = (0_u64, u64::MAX / 2);
    while low + 1 < high {
        let middle = low + (high - low) / 2;
        let mut budget = NativeJoinBudget::new(middle, u64::MAX);
        match CheckedPackageV2::read_with_budget(&bytes, limits(), &evidence, &mut budget) {
            Budgeted::Admitted(_) => high = middle,
            _ => low = middle,
        }
    }
    high
}

/// A visit denial in a stage owns a pointer: the pointer is leased with the
/// incomplete outcome at the denial's locus, and a storage bound below that
/// lease stops the read instead (FR-038-AC-510).
#[trace("TC-472", "FR-038-AC-510", "FR-038-AC-496")]
#[test]
fn visit_denial_pointer_is_leased_with_the_outcome() {
    let wire = with_effects();
    let (bytes, evidence) = (canonical(&wire), evidence_for(&wire));
    let work = exact_work(&wire) - 1;
    let execution = Execution::for_reader(limits());
    let (result, budget) = execution.read(&bytes, limits(), &evidence, work);
    let Budgeted::Incomplete(incomplete) = &result else {
        panic!("one visit short is an incomplete outcome: {result:?}");
    };
    assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
    let path = incomplete
        .path
        .as_ref()
        .expect("the value whose visit failed");
    let owner_root = wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["semantic_form"] == "model_root")
        .expect("selected model root");
    assert_eq!(
        path.as_str(),
        format!("/semantic_graph/nodes/{owner_root}/owner")
    );
    let locus = budget.denial_locus().expect("a visit denial has a locus");
    assert_eq!(locus.form, "declarations");
    assert_eq!(
        locus.source,
        NativeJoinLocusSource::PackageRead(PackageReadStage::Graph, owner_root)
    );
    let live = execution.storage.live();
    assert!(live > 0, "the pointer is held under a lease");
    drop((result, budget));
    assert_eq!(execution.storage.live(), 0);
    assert_bounds_below_stop(
        "visit denial pointer",
        &bytes,
        limits(),
        &evidence,
        work,
        live,
    );
}

/// A refusal a stage builds is an owned diagnostic: leased with the refusal,
/// and a storage bound below that lease stops the read instead of returning
/// the refusal (FR-038-AC-510).
#[trace("TC-472", "FR-038-AC-510", "FR-038-AC-496")]
#[test]
fn stage_refusal_diagnostic_is_leased_and_stops_when_denied() {
    let mut wire = v2_all_families();
    wire["source_map"][3]["regions"] = json!([]);
    let (bytes, evidence) = (canonical(&wire), evidence_for(&wire));
    let execution = Execution::for_reader(limits());
    let (result, budget) = execution.read(&bytes, limits(), &evidence, limits().work);
    drop(budget);
    let Budgeted::Refused(refusal) = &result else {
        panic!("an entry without regions refuses: {result:?}");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidSourceMap);
    let live = execution.storage.live();
    assert!(live > 0, "the refusal holds its diagnostic");
    drop(result);
    assert_eq!(execution.storage.live(), 0);
    assert_bounds_below_stop(
        "source-map refusal",
        &bytes,
        limits(),
        &evidence,
        limits().work,
        live,
    );
}

/// A diagnostic detail naming a node the graph does not hold refuses at the
/// nested target; its pointer and diagnostic are leased, and denying that
/// lease stops the read (FR-038-AC-506, AC-510).
#[trace("TC-472", "FR-038-AC-506", "FR-038-AC-496")]
#[test]
fn unresolved_detail_target_refusal_is_leased_at_the_diagnostic_entry() {
    let mut wire = v2_all_families();
    let mut missing = wire["semantic_graph"]["nodes"][0]["node_id"].clone();
    missing["ordinal"] = json!(987_654);
    let source = wire["lock"]["sources"][0].clone();
    wire["diagnostics"]["entries"] = json!([{
        "stage": "package_read", "code": "invalid_package", "cause_tag": "invalid-value",
        "details": [{"term": "aggregate", "members": [{"term": "reference", "target": missing}]}],
        "loci": [{"source": source, "start": 0, "end": 1}]
    }]);
    let (bytes, evidence) = (canonical(&wire), evidence_for(&wire));
    let execution = Execution::for_reader(limits());
    let (result, budget) = execution.read(&bytes, limits(), &evidence, limits().work);
    drop(budget);
    let Budgeted::Refused(refusal) = &result else {
        panic!("an unresolved detail target refuses: {result:?}");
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
    let live = execution.storage.live();
    assert!(live > 0, "the refusal holds its diagnostic");
    drop(result);
    assert_eq!(execution.storage.live(), 0);
    assert_bounds_below_stop(
        "unresolved detail target",
        &bytes,
        limits(),
        &evidence,
        limits().work,
        live,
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
fn equality_decision_tables_are_leased_at_the_checked_term_data() {
    let wire = with_equality_decision();
    let (report, _) = assert_scenario("equality decision", &wire);
    assert!(report.live > 0);
}
