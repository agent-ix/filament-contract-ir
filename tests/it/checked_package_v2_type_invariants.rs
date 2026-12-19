// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Public reader controls using the producer-compatible model and body builders.

use super::*;
use filament_contract_model::{
    CheckedNativeTraversalBudget, CheckedPackageV2BudgetedReadResult,
    CheckedReferenceTraversalError, NativeJoinBudget,
};
use filament_exact::{CancelCause, PhysicalStop, Stop, StorageBudget, StorageClass};

fn selected() -> Value {
    let mut money = typed_object(
        "Money",
        "record",
        &[],
        &[field("amount", "ix://filament/native/Integer")],
    );
    money["clauses"] = json!([
        {"identity":orders("Money/NonNegative"), "clauseId":"NonNegative", "language":"filament", "text":"self.amount >= 0"},
        {"identity":orders("Money/OtherLanguage"), "clauseId":"OtherLanguage", "language":"ocl", "text":"not executable"},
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
    let text = "scalar_type/text".to_owned();
    scalars.insert(
        text.clone(),
        wire_node(&text, "scalar_type", "text", &text, &[], empty()),
    );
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
    let mut parameter = wire_node(
        "invariant/self",
        "value",
        "parameter",
        &money,
        &[],
        json!({
            "term":"aggregate", "members":[binding("name",&text,"text","self"),binding("level",&integer,"integer","0")]
        }),
    );
    let mut projection = wire_node(
        "invariant/amount",
        "expression",
        "query",
        &integer,
        &["invariant/self"],
        json!({
            "term":"application", "operator":"query", "result_type":node_id(&integer),
            "operation":{"identity":"filament.op.record.project","laws":[],"mode":null,"member":{"kind":"field","declaration":node_id(&money),"name":"amount"},"leaves":[]},
            "arguments":[reference("invariant/self")]
        }),
    );
    let mut body = wire_node(
        "invariant/body",
        "expression",
        "binary",
        &boolean,
        &["invariant/amount"],
        json!({
            "term":"application", "operator":"binary", "result_type":node_id(&boolean),
            "operation":{"identity":"filament.op.integer.ge","laws":[],"mode":null,"member":null,"leaves":[]},
            "arguments":[reference("invariant/amount"), {"term":"literal","type":node_id(&integer),"value_kind":"integer","value":"0"}]
        }),
    );
    for node in [&mut parameter, &mut projection, &mut body] {
        node["occurrences"][0]["role"] = json!("expression");
    }
    let nodes = wire["semantic_graph"]["nodes"].as_array_mut().unwrap();
    nodes.extend(scalars.into_values());
    nodes.push(parameter);
    nodes.push(projection);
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
    let mut ledger = NativeJoinBudget::unlimited();
    let CheckedPackageV2BudgetedReadResult::Admitted(package) = CheckedPackageV2::read_with_budget(
        &canonical(&wire),
        CheckedPackageReadLimits::bounded(),
        &evidence,
        &mut ledger,
    ) else {
        panic!("invariant package admits under the original ledger");
    };
    drop(evidence);
    let before = ledger.storage().live();
    let mut budget = CheckedNativeTraversalBudget::new(ledger.bounds(), ledger.storage());
    let first = package
        .type_invariant_forms_with_budget(&mut budget)
        .unwrap()
        .unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].row.clause.as_ref(), "NonNegative");
    let filament_contract_model::CheckedTerm::Application { operation, .. } = first[0].body else {
        panic!("original Boolean comparison body");
    };
    assert_eq!(operation.identity(), Some("filament.op.integer.ge"));
    let filament_canonical::Node::String(identity) =
        first[0].clause.get("clauseId").unwrap().node()
    else {
        panic!("original clause identity");
    };
    assert_eq!(identity, "NonNegative");
    assert_eq!(first[0].row.applies_to.len(), 2);
    assert_eq!(first[0].row.owner, first[0].row.applies_to[0]);
    let held = ledger.storage().live();
    assert!(
        held > before,
        "the borrowed rows hold live storage while held"
    );
    let second = package
        .type_invariant_forms_with_budget(&mut budget)
        .unwrap()
        .unwrap();
    assert!(
        ledger.storage().live() > held,
        "each read holds its own rows"
    );
    assert!(std::ptr::eq(first[0].row, second[0].row));
    assert!(std::ptr::eq(first[0].body, second[0].body));
    assert_eq!(
        format!("{:?}", first[0].clause.node()),
        format!("{:?}", second[0].clause.node())
    );
    ledger.bounds().cancel().cancel(CancelCause::Requested);
    assert!(matches!(
        package.type_invariant_forms_with_budget(&mut budget),
        Err(CheckedReferenceTraversalError::Budget(Stop::Cancelled {
            cause: CancelCause::Requested,
        }))
    ));
    drop(first);
    drop(second);
    assert_eq!(
        ledger.storage().live(),
        before,
        "dropping the rows releases them"
    );
}

#[trace("FR-379-AC-1", "FR-379-AC-6")]
#[test]
fn encoding_borrows_original_optional_rows_and_preserves_admitted_bytes() {
    use filament_contract_model::{
        encode_checked_package_v2_with_type_invariant_forms, CheckedPackageSidecarsRef,
        CheckedPackageSourceCorrespondenceRef,
    };

    for slot in ["absent", "empty", "populated"] {
        let (mut wire, mut evidence) = fixture();
        match slot {
            "absent" => {
                wire.as_object_mut().unwrap().remove("type_invariant_forms");
            }
            "empty" => {
                wire["type_invariant_forms"] = json!([]);
                let mut model = selected();
                model["types"][0]["clauses"] = json!([]);
                evidence = evidence_with_document(&wire, IDENTITY, &model);
            }
            "populated" => {}
            _ => unreachable!(),
        }
        let original = canonical(&wire);
        let mut ledger = NativeJoinBudget::unlimited();
        let CheckedPackageV2BudgetedReadResult::Admitted(package) =
            CheckedPackageV2::read_with_budget(
                &original,
                CheckedPackageReadLimits::bounded(),
                &evidence,
                &mut ledger,
            )
        else {
            panic!("the {slot} invariant slot must genuinely admit");
        };
        let live = ledger.storage().live();
        let rows = package.type_invariant_form_rows();
        assert_eq!(
            ledger.storage().live(),
            live,
            "borrowing the retained rows takes no storage"
        );
        assert_eq!(rows, package.type_invariant_form_rows());
        match (slot, rows) {
            ("absent", None) => {}
            ("empty", Some(rows)) => assert!(rows.is_empty()),
            ("populated", Some(rows)) => {
                assert!(!rows.is_empty());
                assert_eq!(
                    serde_json::to_value(rows).unwrap(),
                    wire["type_invariant_forms"]
                );
            }
            _ => panic!("the {slot} invariant slot changed presence"),
        }

        let bounded = package
            .type_invariant_forms_with_budget(&mut CheckedNativeTraversalBudget::new(
                ledger.bounds(),
                ledger.storage(),
            ))
            .unwrap();
        match (rows, bounded) {
            (None, None) => {}
            (Some(rows), Some(bounded)) => {
                assert_eq!(rows.len(), bounded.len());
                for (row, view) in rows.iter().zip(bounded.iter()) {
                    assert!(std::ptr::eq(row, view.row));
                }
                assert_eq!(
                    rows.as_ptr(),
                    package.type_invariant_form_rows().unwrap().as_ptr()
                );
            }
            _ => panic!("encoding and semantic reads disagree on presence"),
        }

        let graph = package.graph().to_owned_wire();
        let encoded = encode_checked_package_v2_with_type_invariant_forms(
            package.name(),
            package.lock(),
            &graph,
            CheckedPackageSourceCorrespondenceRef {
                source_map: package.source_map(),
                refinement_step_rows: package.refinement_step_rows(),
            },
            CheckedPackageSidecarsRef {
                checked_term_data: package.checked_term_data(),
                temporal_bindings: package.temporal_bindings(),
                temporal_clause_names: package.temporal_clause_names(),
                claim_names: package.claim_names(),
                schedulability_claims: package.schedulability_claim_rows(),
                operation_effects: package.operation_effect_rows(),
                operation_bodies: package.operation_body_rows(),
            },
            wire.get("requirement_items")
                .map(|_| package.requirement_items()),
            None,
            wire.get("path_condition_frames")
                .map(|_| package.path_condition_frames()),
            rows,
            package.capability_report(),
            package.diagnostics(),
            filament_canonical::Limits::new(u64::MAX),
        )
        .unwrap();
        assert_eq!(
            encoded, original,
            "the {slot} package must re-encode exactly"
        );
        let readback = admit(&serde_json::from_slice(&encoded).unwrap(), &evidence);
        assert_eq!(readback.graph().to_owned_wire(), graph);
    }
}

#[trace("FR-379-AC-1", "FR-379-AC-3")]
#[test]
fn absence_is_unavailable_and_complete_empty_requires_no_invariants() {
    let (mut wire, evidence) = fixture();
    wire.as_object_mut().unwrap().remove("type_invariant_forms");
    let package = admit(&wire, &evidence);
    let ledger = NativeJoinBudget::unlimited();
    assert!(package
        .type_invariant_forms_with_budget(&mut CheckedNativeTraversalBudget::new(
            ledger.bounds(),
            ledger.storage()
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
            ledger.bounds(),
            ledger.storage()
        ))
        .unwrap()
        .unwrap()
        .is_empty());
}

#[trace("FR-379-AC-5")]
#[test]
fn invalid_clause_languages_refuse_before_absent_empty_or_populated_invariant_tables() {
    let (base, _) = fixture();
    for language in [
        "quire", "fsl", "Filament", "QUIRE", "", "unknown", "Acme:tla", "acme:", "a:b:c",
    ] {
        for mixed in [false, true] {
            for table in ["absent", "empty", "populated"] {
                let mut wire = base.clone();
                match table {
                    "absent" => {
                        wire.as_object_mut().unwrap().remove("type_invariant_forms");
                    }
                    "empty" => wire["type_invariant_forms"] = json!([]),
                    _ => {}
                }
                let mut model = selected();
                model["types"][0]["clauses"] = json!([
                    {"identity":orders("Money/NonNegative"), "clauseId":"NonNegative", "language":language, "text":"self.amount >= 0"}
                ]);
                if mixed {
                    model["types"][0]["clauses"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({
                            "identity":orders("Money/New"), "clauseId":"New", "language":"filament", "text":"true"
                        }));
                }
                let evidence = evidence_with_document(&wire, IDENTITY, &model);
                match CheckedPackageV2::read(
                    &canonical(&wire),
                    CheckedPackageReadLimits::bounded(),
                    &evidence,
                ) {
                    CheckedPackageV2ReadResult::Refused(refused) => {
                        assert_eq!(
                            refused.code,
                            CheckedPackageRefusalCode::InvalidModelBinding,
                            "mixed={mixed}, table={table}"
                        );
                        assert_eq!(
                            refused.cause,
                            Some(CheckedPackageRefusalCause::MalformedDeclaration)
                        );
                        assert_eq!(
                            refused.document_pointer.as_ref().map(|path| path.as_str()),
                            Some("/types/0/clauses/0/language")
                        );
                    }
                    other => {
                        panic!("old language must refuse, mixed={mixed}, table={table}: {other:?}")
                    }
                }
            }
        }
    }
}

#[trace("FR-379-AC-2", "FR-379-AC-5")]
#[test]
fn valid_carried_languages_remain_excluded_from_invariant_rows() {
    let (base, _) = fixture();
    for language in ["ocl", "sysml", "fretish", "acme:Filament_1", "quire:legacy"] {
        let mut wire = base.clone();
        wire["type_invariant_forms"] = json!([]);
        let mut model = selected();
        model["types"][0]["clauses"][0]["language"] = json!(language);
        let evidence = evidence_with_document(&wire, IDENTITY, &model);
        let _ = admit(&wire, &evidence);
    }
}

#[trace("FR-379-AC-3", "FR-379-AC-5")]
#[test]
fn an_earlier_contract_version_refusal_precedes_the_old_language_refusal() {
    let (mut wire, _) = fixture();
    let mut model = selected();
    model["types"][0]["clauses"][0]["language"] = json!("quire");
    wire["contract_version"] = json!("unknown_contract_version");
    let evidence = evidence_with_document(&wire, IDENTITY, &model);
    refusal(
        &wire,
        &evidence,
        CheckedPackageRefusalCode::UnknownContractVersion,
        None,
        "/contract_version",
    );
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
fn exact_native_read_and_one_short_keep_the_visit_and_storage_outcomes() {
    let (wire, evidence) = fixture();
    let bytes = canonical(&wire);
    let limits = CheckedPackageReadLimits::bounded();
    let mut measured = NativeJoinBudget::unlimited();
    let result = CheckedPackageV2::read_with_budget(&bytes, limits, &evidence, &mut measured);
    assert!(matches!(
        result,
        CheckedPackageV2BudgetedReadResult::Admitted(_)
    ));
    let needed_visits = measured.visits();
    assert!(needed_visits > 0);
    let held = measured.storage().live();
    assert!(held > 0, "the admitted package holds live storage");
    drop(result);
    assert_eq!(measured.storage().live(), 0);

    let mut exact = NativeJoinBudget::new(needed_visits, 1 << 30);
    assert!(matches!(
        CheckedPackageV2::read_with_budget(&bytes, limits, &evidence, &mut exact),
        CheckedPackageV2BudgetedReadResult::Admitted(_)
    ));
    assert!(exact.visits() <= exact.visit_limit());
    assert_eq!(exact.storage().live(), 0);

    let mut short = NativeJoinBudget::new(needed_visits - 1, 1 << 30);
    assert!(matches!(
        CheckedPackageV2::read_with_budget(&bytes, limits, &evidence, &mut short),
        CheckedPackageV2BudgetedReadResult::Incomplete(_)
    ));
    assert!(short.visits() <= short.visit_limit());
    assert_eq!(short.storage().live(), 0);

    let mut small = NativeJoinBudget::new(u64::MAX, held - 1);
    let CheckedPackageV2BudgetedReadResult::Stopped(Stop::Physical(PhysicalStop::WorkspaceLimit {
        bound,
        ..
    })) = CheckedPackageV2::read_with_budget(&bytes, limits, &evidence, &mut small)
    else {
        panic!("a storage bound below the live need stops the read");
    };
    assert_eq!(bound, held - 1);
    assert_eq!(small.storage().live(), 0);

    let mut cancelled = NativeJoinBudget::unlimited();
    cancelled.bounds().cancel().cancel(CancelCause::Deadline);
    assert_eq!(
        CheckedPackageV2::read_with_budget(&bytes, limits, &evidence, &mut cancelled),
        CheckedPackageV2BudgetedReadResult::Stopped(Stop::Cancelled {
            cause: CancelCause::Deadline
        })
    );
    assert_eq!(cancelled.storage().live(), 0);
}

#[trace("FR-379-AC-1")]
#[test]
fn closed_carrier_shapes_refuse_before_model_joins() {
    use CheckedPackageRefusalCode as Code;
    let (base, evidence) = fixture();
    for value in [Value::Null, json!(false), json!({})] {
        let mut wire = base.clone();
        wire["type_invariant_forms"] = value;
        refusal(
            &wire,
            &evidence,
            Code::MalformedWire,
            None,
            "/type_invariant_forms",
        );
    }
    for member in ["owner", "clause", "body", "self_parameter", "applies_to"] {
        let mut wire = base.clone();
        wire["type_invariant_forms"][0]
            .as_object_mut()
            .unwrap()
            .remove(member);
        // Missing fields are attributed to their closed row by the shared decoder.
        refusal(
            &wire,
            &evidence,
            Code::MalformedWire,
            None,
            "/type_invariant_forms/0",
        );
    }
    for (member, value) in [
        ("clause", json!("")),
        ("applies_to", json!([])),
        (
            "applies_to",
            json!([
                base["type_invariant_forms"][0]["owner"],
                base["type_invariant_forms"][0]["owner"]
            ]),
        ),
    ] {
        let mut wire = base.clone();
        wire["type_invariant_forms"][0][member] = value;
        refusal(
            &wire,
            &evidence,
            Code::MalformedWire,
            None,
            &format!("/type_invariant_forms/0/{member}"),
        );
    }
    let mut wire = base;
    wire["type_invariant_forms"][0]["unexpected"] = json!(1);
    refusal(
        &wire,
        &evidence,
        Code::MalformedWire,
        None,
        "/type_invariant_forms/0/unexpected",
    );
    wire["type_invariant_forms"][0]
        .as_object_mut()
        .unwrap()
        .remove("unexpected");
    wire["type_invariant_forms"][0]["applies_to"][0]["ordinal"] = json!(9_007_199_254_740_992_u64);
    refusal(
        &wire,
        &evidence,
        Code::MalformedWire,
        None,
        "/type_invariant_forms/0/applies_to/0",
    );
}

#[trace("FR-379-AC-1", "FR-379-AC-2")]
#[test]
fn canonical_writer_preserves_optional_rows_without_changing_other_facts() {
    use filament_contract_model::{
        encode_checked_package_v2_with_type_invariant_forms, CheckedPackageSidecarsRef,
        CheckedPackageSourceCorrespondenceRef, TypeInvariantFormRow,
    };
    let (wire, evidence) = fixture();
    let package = admit(&wire, &evidence);
    let graph = package.graph().to_owned_wire();
    let row: TypeInvariantFormRow =
        serde_json::from_value(wire["type_invariant_forms"][0].clone()).unwrap();
    let supplied = vec![row.clone(), row.clone()];
    let mut baseline = None;
    for rows in [
        None,
        Some(&[][..]),
        Some(std::slice::from_ref(&row)),
        Some(supplied.as_slice()),
    ] {
        let bytes = encode_checked_package_v2_with_type_invariant_forms(
            package.name(),
            package.lock(),
            &graph,
            CheckedPackageSourceCorrespondenceRef {
                source_map: package.source_map(),
                refinement_step_rows: None,
            },
            CheckedPackageSidecarsRef {
                checked_term_data: package.checked_term_data(),
                temporal_bindings: None,
                temporal_clause_names: None,
                claim_names: None,
                schedulability_claims: None,
                operation_effects: None,
                operation_bodies: None,
            },
            None,
            None,
            None,
            rows,
            package.capability_report(),
            package.diagnostics(),
            filament_canonical::Limits::new(u64::MAX),
        )
        .unwrap();
        let mut encoded: Value = serde_json::from_slice(&bytes).unwrap();
        if rows.is_some_and(|rows| rows.len() == 1) {
            match CheckedPackageV2::read(&bytes, CheckedPackageReadLimits::bounded(), &evidence) {
                CheckedPackageV2ReadResult::Admitted(readback) => {
                    let ledger = NativeJoinBudget::unlimited();
                    let borrowed = readback
                        .type_invariant_forms_with_budget(&mut CheckedNativeTraversalBudget::new(
                            ledger.bounds(),
                            ledger.storage(),
                        ))
                        .unwrap()
                        .unwrap();
                    assert_eq!(borrowed[0].row, &row);
                }
                other => panic!("typed writer output must read: {other:?}"),
            }
        }
        match rows {
            None => assert!(encoded.get("type_invariant_forms").is_none()),
            Some(rows) => assert_eq!(
                encoded["type_invariant_forms"],
                serde_json::to_value(rows).unwrap()
            ),
        }
        encoded
            .as_object_mut()
            .unwrap()
            .remove("type_invariant_forms");
        match &baseline {
            None => baseline = Some(encoded),
            Some(expected) => assert_eq!(&encoded, expected),
        }
    }
}

#[trace("FR-379-AC-3")]
#[test]
fn changed_receiver_body_binding_and_applicability_cannot_be_admitted() {
    use CheckedPackageRefusalCause as Cause;
    use CheckedPackageRefusalCode as Code;
    let (base, evidence) = fixture();
    let self_pos = base["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .position(|n| n["semantic_form"] == "parameter")
        .unwrap();
    let mut wrong_receiver = base.clone();
    let mut parameter = base["semantic_graph"]["nodes"][self_pos].clone();
    parameter["node_id"] = node_id("invariant/subtype-self");
    parameter["semantic_type"] = base["type_invariant_forms"][0]["applies_to"][1].clone();
    wrong_receiver["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(parameter);
    wrong_receiver["type_invariant_forms"][0]["self_parameter"] = node_id("invariant/subtype-self");
    settle(&mut wrong_receiver);
    index_fixture_node_ids(&mut wrong_receiver);
    refusal(
        &wrong_receiver,
        &evidence,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        "/type_invariant_forms/0/self_parameter",
    );

    let mut binding = base.clone();
    let mut other = base["semantic_graph"]["nodes"][self_pos].clone();
    other["node_id"] = node_id("invariant/other");
    other["body"]["members"][0]["value"]["value"] = json!("other");
    binding["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(other);
    let projection = binding["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|n| n["semantic_form"] == "query")
        .unwrap();
    projection["body"]["arguments"][0]["target"] = node_id("invariant/other");
    settle(&mut binding);
    index_fixture_node_ids(&mut binding);
    refusal(
        &binding,
        &evidence,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        "/type_invariant_forms/0/self_parameter",
    );

    for values in [
        json!([
            base["type_invariant_forms"][0]["applies_to"][1],
            base["type_invariant_forms"][0]["applies_to"][0]
        ]),
        json!([node_id("missing-applicable")]),
    ] {
        let missing = values[0] == node_id("missing-applicable");
        let mut wire = base.clone();
        wire["type_invariant_forms"][0]["applies_to"] = values;
        refusal(
            &wire,
            &evidence,
            if missing {
                Code::MissingDeclaration
            } else {
                Code::InvalidModelBinding
            },
            Some(if missing {
                Cause::MissingName
            } else {
                Cause::MalformedDeclaration
            }),
            "/type_invariant_forms/0/applies_to",
        );
    }
    let mut non_boolean = base.clone();
    let amount = base["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["semantic_form"] == "query")
        .unwrap()["node_id"]
        .clone();
    non_boolean["type_invariant_forms"][0]["body"] = amount;
    refusal(
        &non_boolean,
        &evidence,
        Code::IllTyped,
        Some(Cause::OperatorIneligible),
        "/type_invariant_forms/0/body",
    );
}

#[trace("FR-379-AC-3")]
#[test]
fn free_parameters_above_the_receiver_level_are_not_local_binders() {
    for level in ["1", "2", "999999999999999999999999999999999999999"] {
        let (mut wire, evidence) = fixture();
        let nodes = wire["semantic_graph"]["nodes"].as_array_mut().unwrap();
        let mut other = nodes
            .iter()
            .find(|n| n["semantic_form"] == "parameter")
            .unwrap()
            .clone();
        other["node_id"] = node_id("invariant/free");
        other["body"]["members"][0]["value"]["value"] = json!("other");
        other["body"]["members"][1]["value"]["value"] = json!(level);
        nodes.push(other);
        nodes
            .iter_mut()
            .find(|n| n["semantic_form"] == "query")
            .unwrap()["body"]["arguments"][0]["target"] = node_id("invariant/free");
        settle(&mut wire);
        index_fixture_node_ids(&mut wire);
        refusal(
            &wire,
            &evidence,
            CheckedPackageRefusalCode::InvalidModelBinding,
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            "/type_invariant_forms/0/self_parameter",
        );
    }
}

/// Reuse the real receiver, projection and comparison under a lexical let.
fn locally_bound_fixture(nested: bool) -> (Value, CheckedPackageEvidence) {
    let (mut wire, _) = fixture();
    let mut model = selected();
    model["types"][0]["clauses"][0]["text"] = json!(if nested {
        "let local = self in let local = local in local.amount >= 0"
    } else {
        "let local = self in local.amount >= 0"
    });
    let boolean = "scalar_type/boolean";
    let nodes = wire["semantic_graph"]["nodes"].as_array_mut().unwrap();
    let parameter = nodes
        .iter()
        .find(|n| n["semantic_form"] == "parameter")
        .unwrap()
        .clone();
    for (key, level) in [("invariant/local", "1"), ("invariant/shadow", "2")]
        .into_iter()
        .take(if nested { 2 } else { 1 })
    {
        let mut local = parameter.clone();
        local["node_id"] = node_id(key);
        local["body"]["members"][0]["value"]["value"] = json!("local");
        local["body"]["members"][1]["value"]["value"] = json!(level);
        nodes.push(local);
    }
    nodes
        .iter_mut()
        .find(|n| n["semantic_form"] == "query")
        .unwrap()["body"]["arguments"][0]["target"] = node_id(if nested {
        "invariant/shadow"
    } else {
        "invariant/local"
    });
    let mut add_let = |key: &str, binder: &str, value: &str, body: &str| {
        let mut node = wire_node(
            key,
            "expression",
            "let",
            boolean,
            &[],
            json!({
                "term":"application", "operator":"let", "result_type":node_id(boolean),
                "operation":{"identity":"filament.op.control.let","laws":[],"mode":null,"member":null,"leaves":[]},
                "arguments":[{"term":"binding","name":"local","binder":node_id(binder),"value":reference(value)},reference(body)]
            }),
        );
        node["occurrences"][0]["role"] = json!("expression");
        nodes.push(node);
    };
    if nested {
        add_let(
            "invariant/inner-let",
            "invariant/shadow",
            "invariant/local",
            "invariant/body",
        );
    }
    add_let(
        "invariant/let",
        "invariant/local",
        "invariant/self",
        if nested {
            "invariant/inner-let"
        } else {
            "invariant/body"
        },
    );
    wire["type_invariant_forms"][0]["body"] = node_id("invariant/let");
    settle(&mut wire);
    index_fixture_node_ids(&mut wire);
    let evidence = evidence_with_document(&wire, IDENTITY, &model);
    (wire, evidence)
}

#[trace("FR-379-AC-2", "FR-379-AC-3")]
#[test]
fn nested_locals_shadow_without_granting_the_let_initializer_a_scope() {
    for nested in [false, true] {
        let (mut wire, evidence) = locally_bound_fixture(nested);
        admit(&wire, &evidence);
        let outer = wire["type_invariant_forms"][0]["body"].clone();
        let local = wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|n| n["node_id"] == outer)
            .unwrap();
        // The same local is valid inside the body, but free in the initializer.
        local["body"]["arguments"][0]["value"] = reference("invariant/local");
        settle(&mut wire);
        index_fixture_node_ids(&mut wire);
        refusal(
            &wire,
            &evidence,
            CheckedPackageRefusalCode::InvalidModelBinding,
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            "/type_invariant_forms/0/self_parameter",
        );
    }
}

#[trace("FR-379-AC-2", "FR-379-AC-3")]
#[test]
fn a_catalogued_quantifier_binds_its_item_without_opening_its_domain_scope() {
    let (mut wire, _) = fixture();
    let mut model = selected();
    model["types"][0]["clauses"][0]["text"] = json!("forall item in [self] : item.amount >= 0");
    let money = declaration_key("Money", "record_value_type");
    let mut types = BTreeMap::new();
    let sequence = type_nodes(
        &Ty::Collection(Kind::Set, Box::new(Ty::Record(money)), None),
        &mut types,
    );
    let nodes = wire["semantic_graph"]["nodes"].as_array_mut().unwrap();
    let mut item = nodes
        .iter()
        .find(|n| n["semantic_form"] == "parameter")
        .unwrap()
        .clone();
    item["node_id"] = node_id("invariant/item");
    item["body"]["members"][0]["value"]["value"] = json!("item");
    item["body"]["members"][1]["value"]["value"] = json!("1");
    nodes
        .iter_mut()
        .find(|n| n["semantic_form"] == "query")
        .unwrap()["body"]["arguments"][0]["target"] = node_id("invariant/item");
    let mut domain = wire_node(
        "invariant/domain",
        "value",
        "collection_value",
        &sequence,
        &[],
        json!({"term":"aggregate","members":[reference("invariant/self")]}),
    );
    domain["occurrences"][0]["role"] = json!("expression");
    let boolean = "scalar_type/boolean";
    let mut quantify = wire_node(
        "invariant/forall",
        "expression",
        "quantify",
        boolean,
        &[],
        json!({
            "term":"application","operator":"quantify","result_type":node_id(boolean),
            "operation":{"identity":"filament.op.collection.forall","laws":[],"mode":null,"member":null,"leaves":[]},
            "arguments":[reference("invariant/domain"),{"term":"binding","name":"item","value":reference("invariant/body")}]
        }),
    );
    quantify["occurrences"][0]["role"] = json!("expression");
    nodes.extend(types.into_values());
    nodes.extend([item, domain, quantify]);
    wire["type_invariant_forms"][0]["body"] = node_id("invariant/forall");
    settle(&mut wire);
    index_fixture_node_ids(&mut wire);
    let evidence = evidence_with_document(&wire, IDENTITY, &model);
    admit(&wire, &evidence);
    let domain_id = wire["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["semantic_form"] == "collection_value")
        .unwrap()["node_id"]
        .clone();
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|n| n["node_id"] == domain_id)
        .unwrap()["body"]["members"][0] = reference("invariant/item");
    settle(&mut wire);
    index_fixture_node_ids(&mut wire);
    refusal(
        &wire,
        &evidence,
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        "/type_invariant_forms/0/self_parameter",
    );
}

#[trace("FR-379-AC-3")]
#[test]
fn an_existing_owner_without_the_clause_and_an_extra_unrelated_model_refuse() {
    let (mut wire, evidence) = fixture();
    wire["type_invariant_forms"][0]["owner"] =
        wire["type_invariant_forms"][0]["applies_to"][1].clone();
    refusal(
        &wire,
        &evidence,
        CheckedPackageRefusalCode::MissingDeclaration,
        Some(CheckedPackageRefusalCause::MissingName),
        "/type_invariant_forms/0/clause",
    );

    let (mut wire, _) = fixture();
    let mut model = selected();
    model["types"]
        .as_array_mut()
        .unwrap()
        .push(object("Account", &[], &[]));
    let account = declaration_key("Account", "object_type");
    let mut owner = wire_node(&account, "model", "object_type", &account, &[], empty());
    owner["owner"] = json!({"kind":"model","identity":IDENTITY,"node":orders("Account")});
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(owner);
    settle(&mut wire);
    index_fixture_node_ids(&mut wire);
    let evidence = evidence_with_document(&wire, IDENTITY, &model);
    admit(&wire, &evidence);
    let account_id = wire["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["semantic_form"] == "object_type")
        .unwrap()["node_id"]
        .clone();
    let mut applicability: Vec<filament_contract_model::CheckedNodeId> =
        serde_json::from_value(wire["type_invariant_forms"][0]["applies_to"].clone()).unwrap();
    applicability.push(serde_json::from_value(account_id).unwrap());
    applicability.sort();
    wire["type_invariant_forms"][0]["applies_to"] = serde_json::to_value(applicability).unwrap();
    refusal(
        &wire,
        &evidence,
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        "/type_invariant_forms/0/applies_to",
    );
}

#[trace("FR-379-AC-2", "FR-379-AC-3")]
#[test]
fn fold_and_case_locals_are_scoped_to_their_own_bodies() {
    for is_fold in [true, false] {
        let (mut wire, _) = fixture();
        let mut model = selected();
        model["types"][0]["clauses"][0]["text"] = json!(if is_fold {
            "fold [self] from self with acc, item => item end.amount >= 0"
        } else {
            "case Present(self) of Present(item) => item end.amount >= 0"
        });
        let money = declaration_key("Money", "record_value_type");
        let mut types = BTreeMap::new();
        let collection = type_nodes(
            &Ty::Collection(Kind::Set, Box::new(Ty::Record(money.clone())), None),
            &mut types,
        );
        let nodes = wire["semantic_graph"]["nodes"].as_array_mut().unwrap();
        let parameter = nodes
            .iter()
            .find(|n| n["semantic_form"] == "parameter")
            .unwrap()
            .clone();
        let mut item = parameter.clone();
        item["node_id"] = node_id("invariant/item");
        item["body"]["members"][0]["value"]["value"] = json!("item");
        item["body"]["members"][1]["value"]["value"] = json!(if is_fold { "2" } else { "1" });
        nodes.push(item);
        let (operation, arguments) = if is_fold {
            let mut accumulator = parameter;
            accumulator["node_id"] = node_id("invariant/acc");
            accumulator["body"]["members"][0]["value"]["value"] = json!("acc");
            accumulator["body"]["members"][1]["value"]["value"] = json!("1");
            let mut domain = wire_node(
                "invariant/domain",
                "value",
                "collection_value",
                &collection,
                &[],
                json!({"term":"aggregate","members":[reference("invariant/self")]}),
            );
            domain["occurrences"][0]["role"] = json!("expression");
            nodes.extend(types.into_values());
            nodes.extend([accumulator, domain]);
            (
                "filament.op.collection.fold",
                json!([reference("invariant/domain"), {"term":"binding","name":"acc","value":{"term":"aggregate","members":[{"term":"binding","name":"item","value":reference("invariant/item")}]}},reference("invariant/self")]),
            )
        } else {
            let union_id = "invariant/union";
            let mut union = wire_node(
                union_id,
                "composite_type",
                "union",
                union_id,
                &[],
                json!({"term":"aggregate","members":[{"term":"binding","name":"Present","value":{"term":"aggregate","members":[reference(&money)]}}]}),
            );
            union["occurrences"][0]["role"] = json!("declaration");
            union["declaration"] = json!({"qualified_name":["StoredMoney"]});
            let union = owned_structural_node(union, source_owner(&fixture_source()));
            let mut value = wire_node(
                "invariant/present",
                "value",
                "union_value",
                union_id,
                &[],
                json!({"term":"aggregate","members":[{"term":"binding","name":"Present","value":{"term":"aggregate","members":[reference("invariant/self")]}}]}),
            );
            value["occurrences"][0]["role"] = json!("expression");
            nodes.extend([union, value]);
            (
                "filament.op.control.case",
                json!([reference("invariant/present"), {"term":"binding","name":"Present","value":{"term":"aggregate","members":[{"term":"aggregate","members":[reference("invariant/item")]},reference("invariant/item")]}}]),
            )
        };
        let form = if is_fold { "collection" } else { "case" };
        let mut expression = wire_node(
            "invariant/local-result",
            "expression",
            form,
            &money,
            &[],
            json!({
                "term":"application","operator":form,"result_type":node_id(&money),
                "operation":{"identity":operation,"laws":[],"mode":null,"member":null,"leaves":[]},
                "arguments":arguments
            }),
        );
        if is_fold {
            expression["body"]["operation"]["member"] =
                json!({"kind":"type_argument","declaration":node_id(&money)});
        }
        expression["occurrences"][0]["role"] = json!("expression");
        nodes.push(expression);
        nodes
            .iter_mut()
            .find(|n| n["semantic_form"] == "query")
            .unwrap()["body"]["arguments"][0]["target"] = node_id("invariant/local-result");
        settle(&mut wire);
        index_fixture_node_ids(&mut wire);
        let evidence = evidence_with_document(&wire, IDENTITY, &model);
        admit(&wire, &evidence);
        // A direct use outside the fold step/case arm has no local binder.
        wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|n| n["semantic_form"] == "query")
            .unwrap()["body"]["arguments"][0]["target"] =
            reference("invariant/item")["target"].clone();
        settle(&mut wire);
        index_fixture_node_ids(&mut wire);
        refusal(
            &wire,
            &evidence,
            CheckedPackageRefusalCode::InvalidModelBinding,
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            "/type_invariant_forms/0/self_parameter",
        );
    }
}

#[trace("FR-379-AC-3")]
#[test]
fn row_order_coverage_and_an_earlier_ordinary_defect_keep_their_precedence() {
    use CheckedPackageRefusalCode as Code;
    let (base, _) = fixture();
    let mut model = selected();
    model["types"][0]["clauses"]
        .as_array_mut()
        .unwrap()
        .push(json!({"identity":orders("Money/Positive"),"clauseId":"Positive","language":"filament","text":"self.amount >= 0"}));
    let evidence = evidence_with_document(&base, IDENTITY, &model);
    refusal(
        &base,
        &evidence,
        Code::InvalidSemanticGraph,
        None,
        "/type_invariant_forms",
    );
    let mut wire = base.clone();
    let mut second = wire["type_invariant_forms"][0].clone();
    second["clause"] = json!("Positive");
    wire["type_invariant_forms"]
        .as_array_mut()
        .unwrap()
        .push(second);
    let _ = admit(&wire, &evidence);
    wire["type_invariant_forms"]
        .as_array_mut()
        .unwrap()
        .reverse();
    refusal(
        &wire,
        &evidence,
        Code::InvalidSemanticGraph,
        None,
        "/type_invariant_forms/1",
    );
    let pos = wire["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .position(|n| n["semantic_form"] == "parameter")
        .unwrap();
    wire["semantic_graph"]["nodes"][pos]["body"]["members"][1]["value"]["value"] = json!("-1");
    refusal(
        &wire,
        &evidence,
        Code::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{pos}/body"),
    );
}

#[trace("FR-379-AC-4")]
#[test]
fn projection_storage_bound_and_cancellation_return_the_callers_own_stop() {
    let (wire, evidence) = fixture();
    let package = admit(&wire, &evidence);
    let bounds = filament_contract_model::exact_fixture::bounds();
    let measured = StorageBudget::new(StorageClass::Workspace, 1 << 30);
    let rows = package
        .type_invariant_forms_with_budget(&mut CheckedNativeTraversalBudget::new(
            &bounds, &measured,
        ))
        .unwrap()
        .unwrap();
    assert_eq!(rows.len(), 1);
    let held = measured.live();
    assert!(held > 0);
    drop(rows);
    assert_eq!(measured.live(), 0);
    for (bound, success) in [(held, true), (held - 1, false), (0, false)] {
        let storage = StorageBudget::new(StorageClass::Workspace, bound);
        let outcome = package.type_invariant_forms_with_budget(
            &mut CheckedNativeTraversalBudget::new(&bounds, &storage),
        );
        if success {
            assert_eq!(outcome.unwrap().unwrap().len(), 1);
        } else {
            let Err(CheckedReferenceTraversalError::Budget(Stop::Physical(
                PhysicalStop::WorkspaceLimit { bound: limit, .. },
            ))) = outcome
            else {
                panic!("storage bound below the live need");
            };
            assert_eq!(limit, bound);
        }
        assert_eq!(storage.live(), 0);
    }
    let storage = StorageBudget::new(StorageClass::Workspace, 1 << 30);
    bounds.cancel().cancel(CancelCause::Deadline);
    assert!(matches!(
        package.type_invariant_forms_with_budget(&mut CheckedNativeTraversalBudget::new(
            &bounds, &storage
        )),
        Err(CheckedReferenceTraversalError::Budget(Stop::Cancelled {
            cause: CancelCause::Deadline
        }))
    ));
    assert_eq!(storage.live(), 0);
}

#[trace("FR-379-AC-3")]
#[test]
fn a_valid_object_reference_receiver_does_not_bind_a_record_invariant() {
    let (mut wire, _) = fixture();
    let mut model = selected();
    model["types"]
        .as_array_mut()
        .unwrap()
        .push(object("Account", &[], &[]));
    let account = declaration_key("Account", "object_type");
    let mut owner = wire_node(&account, "model", "object_type", &account, &[], empty());
    owner["owner"] = json!({"kind":"model","identity":IDENTITY,"node":orders("Account")});
    let mut types = BTreeMap::new();
    let reference_type = type_nodes(&Ty::Reference(account), &mut types);
    let mut parameter = wire["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["semantic_form"] == "parameter")
        .unwrap()
        .clone();
    parameter["node_id"] = node_id("invariant/reference-self");
    parameter["semantic_type"] = node_id(&reference_type);
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .extend(types.into_values());
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .extend([owner, parameter]);
    wire["type_invariant_forms"][0]["self_parameter"] = node_id("invariant/reference-self");
    settle(&mut wire);
    index_fixture_node_ids(&mut wire);
    let evidence = evidence_with_document(&wire, IDENTITY, &model);
    refusal(
        &wire,
        &evidence,
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        "/type_invariant_forms/0/self_parameter",
    );
}

#[trace("FR-379-AC-2", "FR-379-AC-3", "FR-379-AC-5")]
#[test]
fn original_contract_and_guard_roles_are_not_effective_invariants() {
    let (mut wire, _) = fixture();
    let mut model = selected();
    let mut machine = typed_object("Machine", "machine", &[], &[]);
    machine["clauses"] = json!([
        {"identity":orders("Machine/Guard"),"clauseId":"Guard","language":"filament","text":"true"},
        {"identity":orders("Machine/Contract"),"clauseId":"Contract","language":"filament","text":"true"}
    ]);
    machine["operations"] = json!([{"identity":format!("{}/step",orders("Machine")),"name":"step","params":[],"pre":["Contract"]}]);
    machine["states"] = json!([{"identity":format!("{}/ready",orders("Machine")),"name":"ready"}]);
    machine["transitions"] = json!([{
        "identity":format!("{}/stay",orders("Machine")),"from":format!("{}/ready",orders("Machine")),
        "to":format!("{}/ready",orders("Machine")),"trigger":format!("{}/step",orders("Machine")),
        "guard":"Guard","emits":[]
    }]);
    model["constructs"].as_array_mut().unwrap().push(json!({"kind":{"module":IDENTITY,"name":"machine"},"construct":{"meaning":"filament.meaning.model.state-machine/v1"}}));
    model["types"].as_array_mut().unwrap().push(machine);
    let key = declaration_key("Machine", "state_machine");
    let mut declaration = wire_node(&key, "model", "state_machine", &key, &[], empty());
    declaration["owner"] = json!({"kind":"model","identity":IDENTITY,"node":orders("Machine")});
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(declaration);
    let reference_key = format!("composite_type/reference/{key}");
    let reference_type = wire_node(
        &reference_key,
        "composite_type",
        "reference",
        &reference_key,
        &[&key],
        json!({"term":"aggregate","members":[reference(&key)]}),
    );
    let binding = |name: &str, value: Value| json!({"term":"binding","name":name,"value":value});
    let literal = |ty: &str, kind: &str, value: Value| json!({"term":"literal","type":node_id(ty),"value_kind":kind,"value":value});
    let mut parameter = wire_node(
        "machine/contract-self",
        "value",
        "parameter",
        &reference_key,
        &[],
        json!({"term":"aggregate","members":[
            binding("name",literal("scalar_type/text","text",json!("self"))),
            binding("level",literal("scalar_type/integer","integer",json!("0")))
        ]}),
    );
    parameter["occurrences"][0]["role"] = json!("expression");
    let mut condition = wire_node(
        "machine/contract-true",
        "value",
        "literal",
        "scalar_type/boolean",
        &[],
        literal("scalar_type/boolean", "boolean", json!(true)),
    );
    condition["occurrences"][0]["role"] = json!("expression");
    let mut frame = wire_node(
        "machine/contract-frame",
        "state",
        "frame",
        &key,
        &[],
        json!({"term":"frame","modifies":[],"creates":[],"deletes":[],"deletes_scoped":[]}),
    );
    frame["occurrences"][0]["role"] = json!("generated");
    let mut anchor = wire_node(
        "machine/contract-anchor",
        "state",
        "operation_anchor",
        &key,
        &[&key, "machine/contract-frame"],
        json!({"term":"aggregate","members":[
            binding("context",reference(&key)),
            binding("operation",literal("scalar_type/text","text",json!("step"))),
            binding("frame",reference("machine/contract-frame"))
        ]}),
    );
    anchor["occurrences"][0]["role"] = json!("anchor");
    let mut contract = wire_node(
        "machine/contract-clause",
        "state",
        "state_clause",
        "scalar_type/boolean",
        &[
            "machine/contract-self",
            "machine/contract-anchor",
            "machine/contract-true",
        ],
        json!({"term":"application","operator":"state_clause",
            "operation":{"identity":"filament.op.state.clause","laws":[],"mode":null,"member":{
                "kind":"state_clause","clause":"precondition","imported_operation":{"position":0}},"leaves":[]},
            "result_type":node_id("scalar_type/boolean"),"arguments":[
                {"term":"aggregate","members":[reference("machine/contract-self")]},
                reference("machine/contract-anchor"),reference("machine/contract-true")]}),
    );
    contract["occurrences"][0]["role"] = json!("claim");
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .extend([
            reference_type,
            parameter,
            condition,
            frame,
            anchor,
            contract,
        ]);
    settle(&mut wire);
    index_fixture_node_ids(&mut wire);
    let contract = wire["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["body"]["operation"]["member"]["imported_operation"]["position"] == 0)
        .unwrap()["node_id"]
        .clone();
    if let Some(names) = wire["claim_names"].as_array_mut() {
        names.retain(|row| row["declaration"] != contract);
        if names.is_empty() {
            wire.as_object_mut().unwrap().remove("claim_names");
        }
    }
    let source = json!({"authority":IDENTITY,"identity":orders("Machine/Contract")});
    for entry in wire["source_map"].as_array_mut().unwrap() {
        if entry["node_id"] == contract && entry["role"] == "claim" {
            entry["regions"] = json!([{"source":source,"start":0,"end":4}]);
        }
    }
    let sources = wire["lock"]["sources"].as_array_mut().unwrap();
    sources.push(source);
    sources.sort_by(|left, right| {
        left["authority"]
            .as_str()
            .cmp(&right["authority"].as_str())
            .then(left["identity"].as_str().cmp(&right["identity"].as_str()))
    });
    let evidence = evidence_with_document(&wire, IDENTITY, &model);
    let _ = admit(&wire, &evidence);
    // The guard is a clause id string (FR-208); its clause carries the language.
    for (guard, code, cause) in [
        (
            json!("Missing"),
            CheckedPackageRefusalCode::MissingDeclaration,
            CheckedPackageRefusalCause::MissingName,
        ),
        (
            json!({"language":"filament","clauseId":"Guard"}),
            CheckedPackageRefusalCode::InvalidModelBinding,
            CheckedPackageRefusalCause::MalformedDeclaration,
        ),
    ] {
        let mut altered = model.clone();
        let machine = altered["types"].as_array_mut().unwrap().last_mut().unwrap();
        machine["transitions"][0]["guard"] = guard;
        let evidence = evidence_with_document(&wire, IDENTITY, &altered);
        // The refusal locus is the owning declaration node; the strict reader
        // carries no pointer into the model document body.
        refusal(
            &wire,
            &evidence,
            code,
            Some(cause),
            "/semantic_graph/nodes/2/owner",
        );
    }
    for language in ["quire", "ocl"] {
        let mut altered = model.clone();
        let machine = altered["types"].as_array_mut().unwrap().last_mut().unwrap();
        machine["clauses"][0]["language"] = json!(language);
        let evidence = evidence_with_document(&wire, IDENTITY, &altered);
        match CheckedPackageV2::read(
            &canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &evidence,
        ) {
            CheckedPackageV2ReadResult::Refused(refused) => {
                assert_eq!(refused.code, CheckedPackageRefusalCode::InvalidModelBinding);
                assert_eq!(
                    refused.cause,
                    Some(CheckedPackageRefusalCause::MalformedDeclaration)
                );
            }
            other => panic!("clause with {language} language must refuse: {other:?}"),
        }
    }
    for role in ["Guard", "Contract"] {
        let mut altered = wire.clone();
        altered["type_invariant_forms"][0]["owner"] = node_id(&key);
        altered["type_invariant_forms"][0]["clause"] = json!(role);
        refusal(
            &altered,
            &evidence,
            CheckedPackageRefusalCode::InvalidModelBinding,
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            "/type_invariant_forms/0/clause",
        );
    }
}
