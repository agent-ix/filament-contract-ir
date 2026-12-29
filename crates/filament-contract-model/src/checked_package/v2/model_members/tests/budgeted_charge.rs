//! The ModelDocument stage reserves every allocation of the selected model's
//! read from the caller's live storage before it is made (FR-038 "Budget-charged
//! strict read").

use super::*;
use crate::checked_package::v2::PackageReadStage;
use filament_exact::{PhysicalStop, Stop};

/// The position of the selected model whose read these tests bound.
const POSITION: usize = 3;

/// What one read under a live storage bound did.
#[derive(Debug, Eq, PartialEq)]
struct Outcome {
    admitted: bool,
    /// The read ended on the live storage bound.
    storage_stopped: bool,
    allocated: u64,
    /// Highest live storage reservation reached during the read.
    peak_live: u64,
    /// Bytes the caller's storage owner still holds once the context drops.
    live_after_drop: u64,
}

/// Reads `document` as the selected model at [`POSITION`] under a live
/// storage bound of `allowance` bytes, measuring every byte the read allocates.
fn run(document: &Value, allowance: u64) -> Outcome {
    let bytes = serde_json::to_vec(document).expect("authored bytes");
    let mut evidence = CheckedPackageEvidence::new();
    evidence
        .insert_domain_package_document("acme/orders", bytes)
        .expect("first domain evidence insertion succeeds");
    let bounds = crate::checked_package::v2::test_unbounded_bounds();
    let storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, allowance);
    let unit_refs = UnitRefs::default();
    let mut admitted = false;
    let mut storage_stopped = false;
    let measured = allocation_counter::measure(|| {
        let mut cx = ReadContext::bounded(&bounds, &storage);
        let mut read =
            Budget::new(&mut cx, 0, u64::MAX).at(PackageReadStage::ModelDocument, POSITION);
        match admit_selection("acme/orders", "checked", &evidence, &mut read, &unit_refs) {
            Ok(_) => admitted = true,
            Err(SelectionFailure::Limit(ValidationFailure::Stopped(Stop::Physical(
                PhysicalStop::WorkspaceLimit { .. },
            )))) => storage_stopped = true,
            Err(other) => panic!("the read must admit or stop on storage: {other:?}"),
        }
    });
    Outcome {
        admitted,
        storage_stopped,
        allocated: measured.bytes_total,
        peak_live: storage.peak_live(),
        live_after_drop: storage.live(),
    }
}

/// The smallest live storage bound under which the read of `document` is
/// admitted.
fn needed(document: &Value) -> u64 {
    let unlimited = run(document, u64::MAX);
    assert!(unlimited.admitted, "the fixture reads");
    let mut high = unlimited.allocated.max(1);
    while !run(document, high).admitted {
        high = high.checked_mul(2).expect("some bound admits the read");
    }
    let mut low = 0;
    while low < high {
        let middle = low + (high - low) / 2;
        if run(document, middle).admitted {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    high
}

fn operation(owner: &str, name: &str) -> Value {
    let identity = format!("{owner}/{name}");
    json!({
        "identity": identity, "name": name,
        "params": [{
            "identity": format!("{identity}/amount"), "name": "amount",
            "presence": "required",
            "typeRef": "ix://filament/native/Integer",
            "multiplicity": multiplicity(1, Some(1)),
        }],
        "returns": {"typeRef": "ix://filament/native/Integer", "multiplicity": multiplicity(1, Some(1))},
        "frame": {"modifies": ["amount"], "creates": [], "deletes_receiver": false},
    })
}

/// A document that exercises the object, field, operation, relationship,
/// supertype and origin reads.
fn fixture() -> Value {
    let mut widget = object_type(
        WIDGET,
        &[],
        vec![
            field(WIDGET, "code", "ix://filament/native/Integer"),
            field(WIDGET, "label", "ix://filament/native/String"),
        ],
    );
    widget["operations"] = json!([operation(WIDGET, "bump"), operation(WIDGET, "reset")]);
    widget["relationships"] = json!([relationship()]);
    widget["origin"] = json!({"source": {
        "sourceIdentity": WIDGET, "path": "models/Widget.md", "startLine": 1, "startColumn": 1}});
    let gadget = object_type(
        GADGET,
        &[WIDGET],
        vec![field(GADGET, "size", "ix://filament/native/Integer")],
    );
    document(vec![widget, gadget])
}

/// A document that adds tuples, variants, dimensions, units and an alias.
fn wide_fixture() -> Value {
    const PAIR: &str = "ix://acme/orders/Pair";
    const MAYBE: &str = "ix://acme/orders/Maybe";
    const ALIAS: &str = "ix://acme/orders/Count";
    let mut selected = fixture();
    let types = selected["types"].as_array_mut().expect("types");
    types.push(json!({
        "identity": PAIR, "kind": {"module": "acme/orders", "name": "tuple"},
        "positions": [
            {"identity": format!("{PAIR}/p0"), "typeRef": "ix://filament/native/Boolean"},
            {"identity": format!("{PAIR}/p1"), "typeRef": ALIAS},
        ]
    }));
    types.push(json!({
        "identity": MAYBE, "kind": {"module": "acme/orders", "name": "variant"},
        "variants": [
            {"identity": format!("{MAYBE}/Some"), "name": "Some", "payloadType": PAIR},
            {"identity": format!("{MAYBE}/None"), "name": "None"},
        ]
    }));
    types.push(json!({
        "identity": ALIAS, "kind": "alias", "target": "ix://filament/native/Integer"
    }));
    selected["constructs"]
        .as_array_mut()
        .expect("constructs")
        .extend([
            json!({"kind":{"module":"acme/orders","name":"tuple"},
            "construct":{"meaning":"filament.meaning.model.tuple-value-type/v1"}}),
            json!({"kind":{"module":"acme/orders","name":"variant"},
            "construct":{"meaning":"filament.meaning.model.variant-type/v1"}}),
        ]);
    selected["dimensions"] = json!([
        {"identity":"ix://acme/orders/dimension/Time","name":"Time","base":true,"terms":[]},
        {"identity":"ix://acme/orders/dimension/Rate","name":"Rate","base":false,
         "terms":[{"dimension":"ix://acme/orders/dimension/Time","exponent":"-1"}]},
    ]);
    selected["units"] = json!([{
        "identity":"ix://filament/unit/acme/orders/s","name":"s",
        "dimension":"ix://acme/orders/dimension/Time","scale":"1","offset":"0"}]);
    selected
}

/// Both retained population indexes own their identity, and each copy is
/// reserved from live storage before the selected-model reader constructs it.
#[trace("TC-472", "FR-038-AC-511")]
#[test]
fn population_keys_are_reserved_before_both_retained_copies_are_allocated() {
    const POPULATION: &str = "ix://acme/orders/widgets";
    let mut selected = document(vec![object_type(WIDGET, &[], vec![])]);
    selected["constructs"]
        .as_array_mut()
        .expect("construct rows")
        .push(json!({
            "kind": {"module": "acme/orders", "name": "population"},
            "construct": {"meaning": "filament.meaning.model.population/v1"},
        }));
    selected["populations"] = json!([{
        "identity": POPULATION,
        "kind": {"module": "acme/orders", "name": "population"},
        "members": [WIDGET],
    }]);
    let model = read(&selected).expect("selected population reads");
    assert!(model.populations.contains(POPULATION));
    assert!(
        model
            .population_members
            .get(POPULATION)
            .expect("retained population members")
            .contains(WIDGET)
    );

    let unlimited = run(&selected, u64::MAX);
    assert!(unlimited.admitted);
    assert_eq!(unlimited.live_after_drop, 0);
    assert_eq!(run(&selected, u64::MAX), unlimited, "the read repeats");
    let expected_peak = needed(&selected);
    assert!(expected_peak > 0, "the read holds live storage");
    let exact = run(&selected, expected_peak);
    assert!(
        exact.admitted,
        "the independently found minimum bound admits"
    );
    assert_eq!(unlimited.peak_live, expected_peak);
    assert_eq!(exact.peak_live, expected_peak);
    assert_eq!(exact.live_after_drop, 0);
    let short = run(&selected, expected_peak - 1);
    assert!(!short.admitted, "one byte short must stop the read");
    assert!(short.storage_stopped, "the stop is the live storage bound");
    assert_eq!(short.live_after_drop, 0);
    assert_eq!(
        run(&selected, expected_peak - 1),
        short,
        "the short read repeats its stop"
    );
    let zero = run(&selected, 0);
    assert!(!zero.admitted);
    assert!(zero.storage_stopped);
    assert_eq!(zero.live_after_drop, 0);
    assert_eq!(run(&selected, 0), zero, "the zero bound repeats");
}

#[derive(Debug, Eq, PartialEq)]
struct PopulationFaultOutcome {
    failure: ValidationFailure,
    live_while_held: u64,
}

/// Runs the actual selected-model read and its public refusal projection.
fn run_population_fault(document: &Value, allowance: u64) -> PopulationFaultOutcome {
    let mut evidence = CheckedPackageEvidence::new();
    evidence
        .insert_domain_package_document(
            "acme/orders",
            serde_json::to_vec(document).expect("authored selected document"),
        )
        .expect("first selected document");
    let roots = [("acme/orders", 4)];
    let unit_refs = UnitRefs::default();
    let bounds = crate::checked_package::v2::test_unbounded_bounds();
    let storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, allowance);
    let failure = crate::checked_package::v2::validate_domain_packages(
        &roots,
        "checked",
        &evidence,
        &mut ReadContext::bounded(&bounds, &storage),
        u64::MAX,
        &unit_refs,
    )
    .expect_err("the malformed population refuses");
    PopulationFaultOutcome {
        failure,
        live_while_held: storage.live(),
    }
}

/// A bare population refusal carries only its code, cause and owner locus,
/// without exposing intake metadata, and a storage bound that cannot hold the
/// read stops it instead of refusing.
#[trace("TC-229", "FR-038-AC-304", "FR-038-AC-511")]
#[test]
fn bare_population_faults_refuse_with_one_owner_locus_and_stop_on_storage() {
    const POPULATION: &str = "ix://acme/orders/widgets";
    const PATH: &str = "/semantic_graph/nodes/4/owner";
    let mut selected = document(vec![object_type(WIDGET, &[], vec![])]);
    selected["constructs"]
        .as_array_mut()
        .expect("construct rows")
        .push(json!({
            "kind": {"module": "acme/orders", "name": "population"},
            "construct": {"meaning": "filament.meaning.model.population/v1"},
        }));
    selected["populations"] = json!([{
        "identity": POPULATION,
        "kind": {"module": "acme/orders", "name": "population"},
        "members": [WIDGET],
    }]);
    let model = read(&selected).expect("the unmodified population is genuine");
    assert!(model.populations.contains(POPULATION));

    let mut missing_identity = selected.clone();
    missing_identity["populations"][0]
        .as_object_mut()
        .expect("population row")
        .remove("identity");
    let mut forbidden_node = selected.clone();
    forbidden_node["populations"][0]["node"] = json!(POPULATION);
    let mut unresolved = selected.clone();
    unresolved["constructs"]
        .as_array_mut()
        .expect("construct rows")
        .retain(|entry| entry["kind"]["name"] != "population");
    let mut wrong_meaning = selected.clone();
    wrong_meaning["populations"][0]["kind"]["name"] = json!("entity");
    let mut duplicate = selected.clone();
    duplicate["populations"] = json!([
        selected["populations"][0].clone(),
        selected["populations"][0].clone(),
    ]);
    let mut wrong_members = selected.clone();
    wrong_members["populations"][0]["members"] = json!(0);
    let mut wrong_member = selected;
    wrong_member["populations"][0]["members"] = json!([0]);

    let code = Code::InvalidModelBinding;
    for (name, document) in [
        ("missing identity", missing_identity),
        ("forbidden node", forbidden_node),
        ("unresolved construct", unresolved),
        ("wrong meaning", wrong_meaning),
        ("duplicate population", duplicate),
        ("wrong members", wrong_members),
        ("wrong member", wrong_member),
    ] {
        let unlimited = run_population_fault(&document, u64::MAX);
        let ValidationFailure::Refused(refusal) = &unlimited.failure else {
            panic!("{name}: the selected population must refuse semantically");
        };
        assert_eq!(refusal.code, code, "{name}");
        assert_eq!(refusal.cause, Some(Cause::MalformedDeclaration), "{name}");
        assert_eq!(refusal.loci.len(), 1, "{name}");
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(PATH),
            "{name}"
        );
        assert!(refusal.document_pointer.is_none(), "{name}");
        assert!(refusal.locus.is_none(), "{name}");
        assert!(refusal.contract_version.is_none(), "{name}");
        assert!(refusal.extension_detail.is_none(), "{name}");
        assert!(refusal.protocol_detail.is_none(), "{name}");
        assert!(unlimited.live_while_held > 0, "{name}: refusal lease");
        assert_eq!(
            run_population_fault(&document, u64::MAX),
            unlimited,
            "{name}: repeat"
        );

        let zero = run_population_fault(&document, 0);
        assert!(
            matches!(
                zero.failure,
                ValidationFailure::Stopped(Stop::Physical(PhysicalStop::WorkspaceLimit { .. }))
            ),
            "{name}"
        );
        assert_eq!(zero.live_while_held, 0, "{name}");
        assert_eq!(
            run_population_fault(&document, 0),
            zero,
            "{name}: zero repeats"
        );
    }
}

/// The needed bound admits the read and a byte less stops it at the
/// ModelDocument locus, so every allocation is reserved before it is made
/// and nothing stays live once the read ends.
#[trace("TC-472", "FR-038-AC-497")]
#[test]
fn tc_472_model_document_read_reserves_before_it_allocates() {
    for document in [fixture(), wide_fixture()] {
        let needed = needed(&document);
        assert!(needed > 0, "the read holds live storage");

        let exact = run(&document, needed);
        assert!(exact.admitted, "the needed bound admits the read");
        assert_eq!(exact.live_after_drop, 0);

        let short = run(&document, needed - 1);
        assert!(!short.admitted, "one byte short stops");
        assert!(short.storage_stopped);
        assert_eq!(short.live_after_drop, 0);
    }
}

/// No bound below the needed one admits the read, and every shorter read
/// stops on the live storage bound at the ModelDocument locus with nothing
/// left live.
#[trace("TC-472", "FR-038-AC-498")]
#[test]
fn tc_472_model_document_read_stops_on_every_bound_below_its_need() {
    for document in [fixture(), wide_fixture()] {
        let total = needed(&document);
        let mut allowance = 0;
        while allowance < total {
            let outcome = run(&document, allowance);
            assert!(!outcome.admitted, "bound {allowance} is short");
            assert!(outcome.storage_stopped, "bound {allowance}");
            assert_eq!(outcome.live_after_drop, 0, "bound {allowance}");
            allowance += 61;
        }
    }
}

/// Storage requests over a zero bound stop at each name-owned budget.
#[trace("TC-472", "FR-038-AC-511")]
#[test]
fn storage_denial_stops_at_each_name_owned_budget() {
    for (place, root, index, stage) in [
        (Place::Owner, 13, 27, PackageReadStage::ModelDocument),
        (Place::Lock("domain/~é"), 13, 27, PackageReadStage::Lock),
        (Place::Node, 13, 27, PackageReadStage::Graph),
        (Place::NodeOwner, 13, 27, PackageReadStage::Lock),
    ] {
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 0);
        let result = {
            let mut cx = ReadContext::bounded(&bounds, &storage);
            let mut read = Budget {
                cx: &mut cx,
                root,
                bytes: 0,
                stage,
                index,
                place,
            };
            read.request(4096, "model_document")
        };
        assert!(
            matches!(
                result,
                Err(ValidationFailure::Stopped(Stop::Physical(
                    PhysicalStop::WorkspaceLimit { .. }
                )))
            ),
            "a storage denial is the live storage bound's stop"
        );
        assert_eq!(storage.live(), 0);
    }
}
