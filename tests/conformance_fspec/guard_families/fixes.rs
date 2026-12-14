// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

use super::*;

fn authored(subject: &str) -> (Value, Value) {
    let proposal = proposal_dir_of(&fixtures_dir());
    let mut wire = read_json_wire(&fixtures_dir().join("positive-guard-families.json")).unwrap();
    let document =
        read_json_wire(&proposal.join("domain-package-acme-guard-families.json")).unwrap();
    if subject != "each" {
        let vectors = read_json_wire(&proposal.join("guard-family-vectors.json")).unwrap();
        let case = vectors["reader_cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["subject"] == subject)
            .unwrap();
        for patch in case["patch"].as_array().unwrap() {
            fspec_inputs::apply_vector_patch(&mut wire, patch);
        }
    }
    (wire, document)
}

fn review_case(subject: &str) -> (Value, Value, Value) {
    let vectors: Value = serde_json::from_str(include_str!(
        "../../fixtures/guard-family-review-vectors.json"
    ))
    .unwrap();
    let case = vectors["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["subject"] == subject)
        .unwrap()
        .clone();
    let (mut wire, mut document) = authored(case["base_case"].as_str().unwrap());
    if let Some(parent) = case.get("parent_case").and_then(Value::as_str) {
        let parent = vectors["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["subject"] == parent)
            .unwrap();
        assert!(
            parent.get("parent_case").is_none(),
            "authored patch composition has one explicit base"
        );
        assert_eq!(parent["base_case"], case["base_case"]);
        for patch in parent["patch"].as_array().unwrap() {
            fspec_inputs::apply_vector_patch(&mut wire, patch);
        }
        for patch in parent["document_patch"].as_array().unwrap() {
            fspec_inputs::apply_vector_patch(&mut document, patch);
        }
    }
    for patch in case["patch"].as_array().unwrap() {
        fspec_inputs::apply_vector_patch(&mut wire, patch);
    }
    for patch in case["document_patch"].as_array().unwrap() {
        fspec_inputs::apply_vector_patch(&mut document, patch);
    }
    (wire, document, case)
}

fn check_review_case(subject: &str) {
    let (wire, document, case) = review_case(subject);
    let result = read(&wire, &document);
    if case["expected"] == "admitted" {
        assert!(
            matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
            "{subject}: {result:#?}"
        );
    } else {
        let CheckedPackageV2ReadResult::Refused(refusal) = result else {
            panic!("{subject}: {result:#?}");
        };
        let actual = json!({"code":refusal.code,"cause":refusal.cause,"locus":refusal.loci[0].path.as_ref().map(ToString::to_string)});
        assert_eq!(
            actual,
            json!({"code":case["code"],"cause":case["cause"],"locus":case["locus"]}),
            "{subject}"
        );
        assert!(
            wire.pointer(case["locus"].as_str().unwrap()).is_some(),
            "{subject}: exact refusal locus resolves"
        );
    }
}

#[trace("FR-038-AC-321", "FSpec-FR-322-AC-569", "FSpec-FR-772-AC-3")]
#[test]
fn review_body_and_domain_type_precedence() {
    for subject in [
        "duplicate-before-unrelated-operation",
        "unrelated-operation-alone",
        "typed-place-operand",
        "typed-outer-selector",
    ] {
        check_review_case(subject);
    }
}

#[trace("FSpec-FR-322-AC-568", "FSpec-FR-322-AC-569")]
#[test]
fn review_place_reads_authenticate_identity_and_retain_genuine_inputs() {
    for subject in [
        "present-matching",
        "present-wrong-owner",
        "present-wrong-collection",
        "present-free-selector",
        "present-lexical-selector",
        "present-operation-selector",
    ] {
        check_review_case(subject);
    }
}

#[trace("FSpec-FR-772-AC-3")]
#[test]
fn review_descendant_slot_bounds_and_prohibited_consumers() {
    for subject in [
        "bounded-descendant",
        "trailing-row-bound",
        "count-domain-operand-zero",
        "forall-domain-operand-one",
        "exists-domain-operand-one",
    ] {
        check_review_case(subject);
    }
}

#[trace("FSpec-FR-322-AC-568", "FSpec-FR-322-AC-569")]
#[test]
fn review_inherited_selectors_own_their_exact_collection_depth() {
    for subject in [
        "genuine-third-selector",
        "independent-third-selector",
        "independent-nonconsuming-selector",
        "nested-present-outer-matching",
        "nested-present-outer-mismatch",
    ] {
        check_review_case(subject);
    }
}

#[cfg(feature = "test-support")]
#[trace("FR-038-AC-508", "FSpec-FR-322-AC-569", "FSpec-FR-772-AC-3")]
#[test]
fn review_domain_index_charges_actual_graph_and_consumer_visits_once() {
    use filament_contract_model::{
        CheckedPackageV2BudgetedReadResult as Result, NativeBudgetResource as Resource,
    };
    let mut counts = Vec::new();
    for (subject, uses) in [
        ("index-small", 1),
        ("index-large", 1),
        ("index-one-padded", 1),
        ("index-three-uses", 3),
    ] {
        let (wire, document, _) = review_case(subject);
        let (observed, events) = funded(&wire, &document, u64::MAX, u64::MAX);
        assert!(
            matches!(&observed.result, Result::Admitted(_)),
            "{subject}: {:?}",
            observed.result
        );
        let nodes = wire["semantic_graph"]["nodes"].as_array().unwrap().len() as u64;
        let mut work = 0;
        for event in events
            .iter()
            .filter(|event| event.resource == Resource::Work)
        {
            assert_eq!(
                event.consumed_before, work,
                "every real work request retains its original prefix"
            );
            assert!(event.admitted);
            work += u64::try_from(event.amount).unwrap();
        }
        assert_eq!(work, observed.budget.consumed().work);
        let charged = |form| {
            events
                .iter()
                .filter(|event| {
                    event.resource == Resource::Work
                        && event.locus.is_some_and(|locus| locus.form == form)
                })
                .map(|event| u64::try_from(event.amount).unwrap())
                .sum::<u64>()
        };
        assert_eq!(charged("guard_domain_index_init"), nodes);
        assert_eq!(
            charged("guard_domain_index"),
            nodes,
            "each graph node is visited once, independently of application count"
        );
        assert_eq!(
            charged("guard_domain_register"),
            uses,
            "each actual family domain is registered once"
        );
        let first_scan = *events
            .iter()
            .find(|event| {
                event.resource == Resource::Work
                    && event
                        .locus
                        .is_some_and(|locus| locus.form == "guard_domain_index")
            })
            .unwrap();
        let bound = first_scan.consumed_before + u64::try_from(first_scan.amount).unwrap() - 1;
        let (denied, denial_events) = funded(&wire, &document, bound, u64::MAX);
        let _ = crate::fspec_read_proof::assert_native_denial(
            &denied,
            first_scan,
            bound,
            &denial_events,
        );
        assert_eq!(denied.budget.consumed().work, first_scan.consumed_before);
        let Result::BudgetIncomplete(incomplete) = &denied.result else {
            panic!("{subject}: first index visit must deny without partial admission");
        };
        assert_eq!(
            incomplete.path.as_ref().map(|path| path.as_str()),
            Some("/semantic_graph/nodes/0")
        );
        assert!(wire.pointer("/semantic_graph/nodes/0").is_some());
        eprintln!(
            "guard-index {subject}: nodes={nodes} registrations={uses} work={} first-scan-prefix={} attempted={}",
            observed.budget.consumed().work,
            first_scan.consumed_before,
            first_scan.amount
        );
        counts.push((nodes, uses));
    }
    assert_eq!(
        counts[1].0 - counts[0].0,
        4,
        "graph size varies with the domain count held fixed"
    );
    assert_eq!(
        counts[2].0, counts[3].0,
        "domain application count varies with graph size held fixed"
    );
}

#[cfg(feature = "test-support")]
fn funded(
    wire: &Value,
    document: &Value,
    work: u64,
    storage: u64,
) -> (
    crate::fspec_read_proof::Observation,
    Vec<filament_contract_model::NativeBudgetEvent>,
) {
    filament_contract_model::initialize_operation_catalog().unwrap();
    let bytes = serde_json::to_vec(wire).unwrap();
    let evidence = evidence(wire, document);
    crate::fspec_read_proof::observe_native::<crate::fspec_read_proof::DriverCounter>(
        &bytes,
        &evidence,
        CheckedPackageReadLimits::bounded(),
        work,
        storage,
    )
}

#[cfg(feature = "test-support")]
#[trace("FR-038-AC-26", "FR-038-AC-508", "FSpec-FR-322-AC-569")]
#[test]
fn scoped_order_work_denial_uses_the_actual_nested_member() {
    use filament_contract_model::{
        CheckedPackageV2BudgetedReadResult as Result, NativeBudgetResource as Resource,
    };
    for (subject, member) in [("each", 1), ("nested-each", 2)] {
        let (wire, document) = authored(subject);
        let (reference, events) = funded(&wire, &document, u64::MAX, u64::MAX);
        assert!(matches!(&reference.result, Result::Admitted(_)));
        let needed = reference.budget.consumed().work;
        let (exact, _) = funded(&wire, &document, needed, u64::MAX);
        assert!(
            matches!(&exact.result, Result::Admitted(_)),
            "the exact original work funds the whole read"
        );
        assert_eq!(exact.budget.consumed().work, needed);
        let charge = *events
            .iter()
            .find(|event| {
                event.resource == Resource::Work
                    && event
                        .locus
                        .is_some_and(|locus| locus.form == "guard_family_order")
            })
            .unwrap();
        assert_eq!(charge.amount, 1);
        let bound = charge.consumed_before + u64::try_from(charge.amount).unwrap() - 1;
        let (denied, denial_events) = funded(&wire, &document, bound, u64::MAX);
        let _ =
            crate::fspec_read_proof::assert_native_denial(&denied, charge, bound, &denial_events);
        assert_eq!(
            denied.budget.consumed().work,
            charge.consumed_before,
            "the original paid prefix is retained"
        );
        let Result::BudgetIncomplete(incomplete) = &denied.result else {
            panic!("work denial owns its diagnostic: {:?}", denied.result);
        };
        let expected = format!(
            "/semantic_graph/nodes/94/body/members/1/value/members/0/members/1/value/members/0/members/3/value/members/0/members/{member}"
        );
        assert_eq!(
            incomplete.path.as_ref().map(ToString::to_string),
            Some(expected.clone())
        );
        assert!(
            wire.pointer(&expected).is_some(),
            "the denied member resolves in the actual input"
        );
        eprintln!(
            "guard-order {subject}: exact-work={needed} paid-prefix={} attempted={} locus={expected}",
            charge.consumed_before, charge.amount
        );
    }
}

#[cfg(feature = "test-support")]
#[trace("FR-038-AC-26", "FR-038-AC-508", "FSpec-FR-322-AC-569")]
#[test]
fn scoped_path_storage_denial_retains_its_original_request_and_locus() {
    use filament_contract_model::{
        CheckedPackageV2BudgetedReadResult as Result, NativeBudgetResource as Resource,
    };
    let (wire, document) = authored("nested-each");
    let (reference, events) = funded(&wire, &document, u64::MAX, u64::MAX);
    assert!(matches!(&reference.result, Result::Admitted(_)));
    let needed = reference.budget.read_storage_consumed();
    let (exact, _) = funded(&wire, &document, u64::MAX, needed);
    assert!(
        matches!(&exact.result, Result::Admitted(_)),
        "exact original read-storage funds the whole read"
    );
    assert_eq!(exact.budget.read_storage_consumed(), needed);
    let charge = *events
        .iter()
        .find(|event| {
            event.resource == Resource::ReadStorage
                && event.amount > 0
                && event
                    .locus
                    .is_some_and(|locus| locus.form == "guard_scope_path")
        })
        .unwrap();
    let bound = charge.consumed_before + u64::try_from(charge.amount).unwrap() - 1;
    let (denied, denial_events) = funded(&wire, &document, u64::MAX, bound);
    let _ = crate::fspec_read_proof::assert_native_denial(&denied, charge, bound, &denial_events);
    let first = denial_events.iter().find(|event| !event.admitted).unwrap();
    assert_eq!(first.consumed_before, charge.consumed_before);
    assert_eq!(first.amount, charge.amount);
    let Result::BudgetIncomplete(incomplete) = &denied.result else {
        panic!(
            "the selected path allocation leaves room for its diagnostic: {:?}",
            denied.result
        );
    };
    let path = incomplete
        .path
        .as_ref()
        .expect("scoped storage locus")
        .as_str();
    assert_eq!(path, "/semantic_graph/nodes/94/body/members/1/value");
    assert!(wire.pointer(path).is_some());
    eprintln!(
        "guard-storage: exact-read-storage={needed} paid-prefix={} attempted={} locus={path}",
        charge.consumed_before, charge.amount
    );
}

#[trace("FSpec-FR-322-AC-569")]
#[test]
fn nested_constraint_order_failure_reports_its_authored_child_member() {
    let (mut wire, document) = authored("each");
    let family = &mut wire["semantic_graph"]["nodes"][94]["body"]["members"][1]["value"]["members"]
        [0]["members"][1]["value"]["members"][0];
    let later = family["members"][3]["value"]["members"][1]["members"][1].clone();
    family["members"][3]["value"]["members"][0]["members"]
        .as_array_mut()
        .unwrap()
        .insert(1, later);
    let result = read(&wire, &document);
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("reversed nested constraints must refuse: {result:#?}");
    };
    assert_eq!(refusal.code, Code::InvalidSemanticGraph);
    let expected = "/semantic_graph/nodes/94/body/members/1/value/members/0/members/1/value/members/0/members/3/value/members/0/members/2";
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(expected)
    );
    assert!(wire.pointer(expected).is_some());
}
