// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Public reader controls using the producer-compatible model and body builders.

use super::*;
use filament_contract_model::{
    CheckedNativeTraversalBudget, CheckedPackageV2BudgetedReadResult, CheckedTraversalBudgetError,
    NativeJoinBudget,
};
use filament_exact::{Cancel, CancelCause};

fn selected() -> Value {
    let mut money = typed_object(
        "Money",
        "record",
        &[],
        &[field("amount", "ix://filament/native/Integer")],
    );
    money["clauses"] = json!([
        {"clauseId":"NonNegative", "language":"quire", "text":"self.amount >= 0"},
        {"clauseId":"OtherLanguage", "language":"other", "text":"not executable"},
    ]);
    let mut selected = document(vec![
        money,
        typed_object(
            "TaxedMoney",
            "record",
            &["Money"],
            &[field("tax", "ix://filament/native/Integer")],
        ),
    ]);
    selected["constructs"].as_array_mut().unwrap().push(json!({
        "kind":{"module":IDENTITY,"name":"record"},
        "construct":{"meaning":"filament.meaning.model.record-value-type/v1"}
    }));
    selected
}

fn fixture() -> (Value, CheckedPackageEvidence) {
    let selected = selected();
    let (mut wire, _, _) = package(
        &selected,
        &[
            ("Money", "record_value_type"),
            ("TaxedMoney", "record_value_type"),
        ],
        &[],
    );
    let mut scalars = BTreeMap::new();
    let text = type_nodes(&Ty::String, &mut scalars);
    let integer = type_nodes(&Ty::Integer, &mut scalars);
    let boolean = type_nodes(&Ty::Boolean, &mut scalars);
    let money = declaration_key("Money", "record_value_type");
    let taxed = declaration_key("TaxedMoney", "record_value_type");
    let binding = |name: &str, ty: &str, kind: &str, value: &str| {
        json!({
            "term":"binding", "name":name,
            "value":{"term":"literal","type":node_id(ty),"value_kind":kind,"value":value}
        })
    };
    let parameter = wire_node(
        "invariant/self",
        "value",
        "parameter",
        &money,
        &[],
        json!({
            "term":"aggregate", "members":[binding("name",&text,"text","self"),binding("level",&integer,"integer","0")]
        }),
    );
    let body = wire_node(
        "invariant/body",
        "value",
        "literal",
        &boolean,
        &[],
        json!({
            "term":"literal","type":node_id(&boolean),"value_kind":"boolean","value":true
        }),
    );
    let nodes = wire["semantic_graph"]["nodes"].as_array_mut().unwrap();
    nodes.extend(scalars.into_values());
    nodes.push(parameter);
    nodes.push(body);
    wire["type_invariant_forms"] = json!([{
        "owner":node_id(&money), "clause":"NonNegative", "body":node_id("invariant/body"),
        "self_parameter":node_id("invariant/self"), "applies_to":[node_id(&money),node_id(&taxed)]
    }]);
    settle(&mut wire);
    index_fixture_node_ids(&mut wire);
    let evidence = evidence_with_document(&wire, IDENTITY, &selected);
    (wire, evidence)
}

fn admit(wire: &Value, evidence: &CheckedPackageEvidence) -> Box<CheckedPackageV2> {
    match CheckedPackageV2::read(
        &canonical(wire),
        CheckedPackageReadLimits::bounded(),
        evidence,
    ) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("expected invariant package: {other:?}"),
    }
}

fn refusal(
    wire: &Value,
    evidence: &CheckedPackageEvidence,
    code: CheckedPackageRefusalCode,
    cause: Option<CheckedPackageRefusalCause>,
    path: &str,
) {
    match CheckedPackageV2::read(
        &canonical(wire),
        CheckedPackageReadLimits::bounded(),
        evidence,
    ) {
        CheckedPackageV2ReadResult::Refused(refused) => {
            assert_eq!(refused.code, code);
            assert_eq!(refused.cause, cause);
            assert_eq!(
                refused.loci[0].path.as_ref().map(|p| p.as_str()),
                Some(path)
            );
        }
        other => panic!("expected refusal at {path}: {other:?}"),
    }
}

#[trace("FR-379-AC-2", "FR-379-AC-4")]
#[test]
fn original_inherited_invariant_is_lent_without_source_or_a_second_graph() {
    let (wire, evidence) = fixture();
    let package = admit(&wire, &evidence);
    drop(evidence);
    let cancel = Cancel::new();
    let mut ledger = NativeJoinBudget::unlimited();
    let mut budget = CheckedNativeTraversalBudget::new(&mut ledger, &cancel);
    let first = package
        .type_invariant_forms_with_budget(&mut budget)
        .unwrap()
        .unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].row.clause.as_ref(), "NonNegative");
    assert_eq!(first[0].row.applies_to.len(), 2);
    assert_eq!(first[0].row.owner, first[0].row.applies_to[0]);
    let paid = budget.consumed();
    let second = package
        .type_invariant_forms_with_budget(&mut budget)
        .unwrap()
        .unwrap();
    assert!(budget.consumed().work > paid.work);
    assert!(budget.consumed().storage > paid.storage);
    assert!(std::ptr::eq(first[0].row, second[0].row));
    assert!(std::ptr::eq(first[0].body, second[0].body));
    assert_eq!(
        format!("{:?}", first[0].clause.node()),
        format!("{:?}", second[0].clause.node())
    );
    cancel.cancel(CancelCause::Requested);
    assert!(matches!(
        package.type_invariant_forms_with_budget(&mut budget),
        Err(CheckedTraversalBudgetError::Cancelled {
            cause: CancelCause::Requested,
            ..
        })
    ));
}

#[trace("FR-379-AC-1", "FR-379-AC-3")]
#[test]
fn absence_is_unavailable_and_complete_empty_requires_no_invariants() {
    let (mut wire, evidence) = fixture();
    wire.as_object_mut().unwrap().remove("type_invariant_forms");
    let package = admit(&wire, &evidence);
    let cancel = Cancel::new();
    let mut ledger = NativeJoinBudget::unlimited();
    assert!(package
        .type_invariant_forms_with_budget(&mut CheckedNativeTraversalBudget::new(
            &mut ledger,
            &cancel
        ))
        .unwrap()
        .is_none());
    wire["type_invariant_forms"] = json!([]);
    refusal(
        &wire,
        &evidence,
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        None,
        "/type_invariant_forms",
    );
    let mut model = selected();
    model["types"][0]["clauses"] = json!([]);
    let evidence = evidence_with_document(&wire, IDENTITY, &model);
    let package = admit(&wire, &evidence);
    assert!(package
        .type_invariant_forms_with_budget(&mut CheckedNativeTraversalBudget::new(
            &mut ledger,
            &cancel
        ))
        .unwrap()
        .unwrap()
        .is_empty());
}

#[trace("FR-379-AC-3")]
#[test]
fn role_body_receiver_applicability_and_coverage_refuse_at_their_members() {
    use CheckedPackageRefusalCause as Cause;
    use CheckedPackageRefusalCode as Code;
    let (base, evidence) = fixture();
    for (member, value, code, cause) in [
        (
            "owner",
            node_id("missing-owner"),
            Code::MissingDeclaration,
            Some(Cause::MissingName),
        ),
        (
            "clause",
            json!("missing-clause"),
            Code::MissingDeclaration,
            Some(Cause::MissingName),
        ),
        (
            "clause",
            json!("OtherLanguage"),
            Code::InvalidModelBinding,
            Some(Cause::MalformedDeclaration),
        ),
        (
            "self_parameter",
            node_id("missing-self"),
            Code::MissingDeclaration,
            Some(Cause::MissingName),
        ),
        (
            "body",
            node_id("missing-body"),
            Code::MissingDeclaration,
            Some(Cause::MissingName),
        ),
        (
            "body",
            base["type_invariant_forms"][0]["owner"].clone(),
            Code::IllTyped,
            Some(Cause::OperatorIneligible),
        ),
        (
            "applies_to",
            json!([base["type_invariant_forms"][0]["owner"]]),
            Code::InvalidModelBinding,
            Some(Cause::MalformedDeclaration),
        ),
    ] {
        let mut wire = base.clone();
        wire["type_invariant_forms"][0][member] = value;
        refusal(
            &wire,
            &evidence,
            code,
            cause,
            &format!("/type_invariant_forms/0/{member}"),
        );
    }
    let mut duplicate = base.clone();
    duplicate["type_invariant_forms"]
        .as_array_mut()
        .unwrap()
        .push(base["type_invariant_forms"][0].clone());
    refusal(
        &duplicate,
        &evidence,
        Code::InvalidSemanticGraph,
        None,
        "/type_invariant_forms/1",
    );
}

#[trace("FR-379-AC-4")]
#[test]
fn exact_native_read_and_one_short_keep_the_original_paid_prefix() {
    let (wire, evidence) = fixture();
    let bytes = canonical(&wire);
    let limits = CheckedPackageReadLimits::bounded();
    let mut measured = NativeJoinBudget::unlimited();
    assert!(matches!(
        CheckedPackageV2::read_with_budget(&bytes, limits, &evidence, &mut measured),
        CheckedPackageV2BudgetedReadResult::Admitted(_)
    ));
    let used = measured.consumed();
    let storage = measured.read_storage_consumed();
    let mut exact = NativeJoinBudget::new(used.work, used.storage).with_read_storage_limit(storage);
    assert!(matches!(
        CheckedPackageV2::read_with_budget(&bytes, limits, &evidence, &mut exact),
        CheckedPackageV2BudgetedReadResult::Admitted(_)
    ));
    assert_eq!(exact.consumed(), used);
    for (work, storage) in [(used.work - 1, storage), (used.work, storage - 1)] {
        let mut short = NativeJoinBudget::new(work, used.storage).with_read_storage_limit(storage);
        assert!(matches!(
            CheckedPackageV2::read_with_budget(&bytes, limits, &evidence, &mut short),
            CheckedPackageV2BudgetedReadResult::BudgetIncomplete(_)
        ));
        assert!(short.consumed().work <= work);
        assert!(short.read_storage_consumed() <= storage);
        assert!(short.first_unpaid().is_some() || short.first_unpaid_read_storage().is_some());
    }
}
