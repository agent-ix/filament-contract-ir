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

/// One discrete visit of a read, found by raising the visit limit to exactly
/// admit each denied visit: the visits admitted before it, the visits it
/// needed, where it was denied, and the value whose visit failed.
struct VisitStep {
    prefix: u64,
    amount: u128,
    form: &'static str,
    path: Option<String>,
}

fn read_with_visits(
    wire: &Value,
    document: &Value,
    work: u64,
) -> (
    filament_contract_model::CheckedPackageV2BudgetedReadResult,
    filament_contract_model::NativeJoinBudget,
) {
    filament_contract_model::initialize_operation_catalog().unwrap();
    let bytes = serde_json::to_vec(wire).unwrap();
    let evidence = evidence(wire, document);
    let mut budget = filament_contract_model::NativeJoinBudget::new(work, u64::MAX);
    let result = filament_contract_model::CheckedPackageV2::read_with_budget(
        &bytes,
        CheckedPackageReadLimits::bounded(),
        &evidence,
        &mut budget,
    );
    (result, budget)
}

/// Every visit of the read in order, and the visits the whole read makes.
fn visit_steps(wire: &Value, document: &Value) -> (Vec<VisitStep>, u64) {
    use filament_contract_model::CheckedPackageV2BudgetedReadResult as Result;
    let mut steps = Vec::new();
    let mut limit = 0;
    loop {
        let (result, budget) = read_with_visits(wire, document, limit);
        match result {
            Result::Admitted(_) => {
                assert_eq!(budget.visits(), limit);
                return (steps, limit);
            }
            Result::Incomplete(incomplete) => {
                let denial = budget.visit_denial().expect("a visit denial");
                steps.push(VisitStep {
                    prefix: budget.visits(),
                    amount: denial.visits,
                    form: budget.denial_locus().expect("a denial locus").form,
                    path: incomplete
                        .path
                        .as_ref()
                        .map(|path| path.as_str().to_owned()),
                });
                limit = budget.visits() + u64::try_from(denial.visits).unwrap();
            }
            other => panic!("a visit limit of {limit} stops the read: {other:?}"),
        }
    }
}

#[trace("FR-038-AC-508", "FSpec-FR-322-AC-569", "FSpec-FR-772-AC-3")]
#[test]
fn review_domain_index_visits_actual_graph_and_consumers_once() {
    use filament_contract_model::CheckedPackageV2BudgetedReadResult as Result;
    let mut counts = Vec::new();
    for (subject, uses) in [
        ("index-small", 1),
        ("index-large", 1),
        ("index-one-padded", 1),
        ("index-three-uses", 3),
    ] {
        let (wire, document, _) = review_case(subject);
        let (steps, total) = visit_steps(&wire, &document);
        let nodes = wire["semantic_graph"]["nodes"].as_array().unwrap().len() as u64;
        let charged = |form| {
            steps
                .iter()
                .filter(|step| step.form == form)
                .map(|step| u64::try_from(step.amount).unwrap())
                .sum::<u64>()
        };
        assert_eq!(
            steps
                .iter()
                .map(|step| u64::try_from(step.amount).unwrap())
                .sum::<u64>(),
            total,
            "every visit of the read is one of the steps"
        );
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
        let first_scan = steps
            .iter()
            .find(|step| step.form == "guard_domain_index")
            .unwrap();
        let (denied, budget) = read_with_visits(&wire, &document, first_scan.prefix);
        assert_eq!(budget.visits(), first_scan.prefix);
        let Result::Incomplete(incomplete) = &denied else {
            panic!("{subject}: first index visit must deny without partial admission");
        };
        assert_eq!(
            incomplete.path.as_ref().map(|path| path.as_str()),
            Some("/semantic_graph/nodes/0")
        );
        assert!(wire.pointer("/semantic_graph/nodes/0").is_some());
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

#[trace("FR-038-AC-26", "FR-038-AC-508", "FSpec-FR-322-AC-569")]
#[test]
fn scoped_order_visit_denial_uses_the_actual_nested_member() {
    use filament_contract_model::CheckedPackageV2BudgetedReadResult as Result;
    for (subject, member) in [("each", 1), ("nested-each", 2)] {
        let (wire, document) = authored(subject);
        let (steps, needed) = visit_steps(&wire, &document);
        let (exact, budget) = read_with_visits(&wire, &document, needed);
        assert!(
            matches!(&exact, Result::Admitted(_)),
            "the exact visits admit the whole read"
        );
        assert_eq!(budget.visits(), needed);
        let charge = steps
            .iter()
            .find(|step| step.form == "guard_family_order")
            .unwrap();
        assert_eq!(charge.amount, 1);
        let (denied, budget) = read_with_visits(&wire, &document, charge.prefix);
        assert_eq!(
            budget.visits(),
            charge.prefix,
            "the admitted prefix is retained"
        );
        assert_eq!(
            budget.denial_locus().map(|locus| locus.form),
            Some("guard_family_order")
        );
        let Result::Incomplete(incomplete) = &denied else {
            panic!("a visit denial owns its pointer: {denied:?}");
        };
        let expected = format!(
            "/semantic_graph/nodes/94/body/members/1/value/members/0/members/1/value/members/0/members/3/value/members/0/members/{member}"
        );
        assert_eq!(
            incomplete.path.as_ref().map(ToString::to_string),
            Some(expected.clone())
        );
        assert_eq!(charge.path.as_deref(), Some(expected.as_str()));
        assert!(
            wire.pointer(&expected).is_some(),
            "the denied member resolves in the actual input"
        );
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
