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

/// The authored scoped-path package reads under a lease its package holds
/// until it drops, and a storage bound below that lease is a workspace stop,
/// never a refusal.
#[trace("FR-038-AC-26", "FR-038-AC-508", "FSpec-FR-322-AC-569")]
#[test]
fn scoped_path_storage_denial_is_a_workspace_stop_under_a_lease() {
    use crate::fspec_read_proof::{
        assert_bounds_below_stop, assert_lease_properties, ReadViewScope,
    };
    let (wire, document) = authored("nested-each");
    filament_contract_model::initialize_operation_catalog().unwrap();
    let bytes = serde_json::to_vec(&wire).unwrap();
    let evidence = evidence(&wire, &document);
    let limits = CheckedPackageReadLimits::bounded();
    let plain = filament_contract_model::CheckedPackageV2::read(&bytes, limits, &evidence);
    assert!(matches!(
        plain,
        filament_contract_model::CheckedPackageV2ReadResult::Admitted(_)
    ));
    let report = assert_lease_properties(
        "nested-each",
        &bytes,
        limits,
        &evidence,
        &plain,
        ReadViewScope::Core,
    );
    assert!(report.live > 0);
    assert_bounds_below_stop(
        "nested-each",
        &bytes,
        limits,
        &evidence,
        limits.work,
        report.live,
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
