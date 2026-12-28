// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

use super::{
    admitted, bounded_source_rows, callable_package, family_key, id, order_id, row,
    source_identity, source_package, RowError,
};
use filament_contract_model::{
    SelectedClockCollectionLayer, SelectedSourceObjectMember, SelectedSourceObjectOperation,
};
use ix_trace_rs::trace;
use serde_json::json;

#[test]
#[trace("FSpec-FR-610-AC-10", "FSpec-FR-610-AC-11", "FSpec-FR-322-AC-687")]
fn unanchored_results_stay_in_the_identity_census_without_body_evidence() {
    let mut wire = source_package();
    let mut selected = row("Order", vec![], &[]);
    selected.operations[0].result = Some(None);
    let data = SelectedSourceObjectMember::data("result", id(&family_key("a3a3")), false);
    let mut clock =
        SelectedSourceObjectMember::clock("result", "Sequence<Option<ix://filament/native/Clock>>");
    clock.collections.push(SelectedClockCollectionLayer {
        kind: "sequence".into(),
        minimum: "0".into(),
        maximum: "3".into(),
    });
    for (name, query, result) in [
        ("quote", true, Some(Some(data))),
        ("remember", false, Some(Some(clock))),
        ("legacy_command", false, None),
        ("legacy_query", true, None),
    ] {
        selected.operations.push(SelectedSourceObjectOperation {
            identity: format!("Order::{name}").into(),
            query,
            clock_parameters: Vec::new(),
            parameters: Vec::new(),
            result,
        });
    }

    for with_bodies in [false, true] {
        if with_bodies {
            wire["operation_bodies"] = json!([
                "deposit",
                "legacy_command",
                "legacy_query",
                "quote",
                "remember"
            ]
            .map(|name| json!({
                "document": source_identity(),
                "declaring": order_id(),
                "operation": name,
                "body": { "kind": "no_body" }
            })));
        }
        let package = admitted(&wire);
        let joined = bounded_source_rows(&package, [selected.clone()]).expect("results join");
        let owner = id("qualified:Order");
        let actual = &joined.read(&package, &owner).expect("Order row").operations;
        assert_eq!(actual, &selected.operations);
        let bounds = filament_contract_model::exact_fixture::bounds();
        for operation in actual {
            assert_eq!(
                joined
                    .checked_operation_result_type_bounded(&package, &owner, operation, &bounds)
                    .expect("the result read is bounded"),
                None
            );
        }
    }
}

#[test]
#[trace("FSpec-FR-322-AC-687")]
fn contradictory_results_refuse_at_the_exact_identity_entry() {
    let wire = callable_package();
    let package = admitted(&wire);
    assert!(package.operation_body_rows().is_none());
    let correct = SelectedSourceObjectMember::data("result", id(&family_key("aaaa")), false);
    let mut selected = row("Order", vec![], &[]);
    // Deposit has effects. Its query flag gives no authority about its result.
    selected.operations[0].result = Some(Some(correct.clone()));
    bounded_source_rows(&package, [selected.clone()]).expect("the exact checked result joins");

    for result in [
        None,
        Some(SelectedSourceObjectMember::data(
            "result",
            id("qualified:unknown-result"),
            false,
        )),
        Some(SelectedSourceObjectMember::data(
            "result",
            id("fixture/src/body-receiver"),
            false,
        )),
        Some(SelectedSourceObjectMember::data(
            "result",
            id(&family_key("a3a3")),
            false,
        )),
        Some(SelectedSourceObjectMember {
            optional: true,
            ..correct.clone()
        }),
        Some(SelectedSourceObjectMember {
            name: "different".into(),
            ..correct
        }),
    ] {
        let mut wrong = selected.clone();
        wrong.operations[0].result = Some(result);
        let error = bounded_source_rows(&package, [wrong]).expect_err("a contradictory result");
        assert_eq!(error.code, RowError::InvalidValue);
        assert_eq!(
            error
                .locus
                .expect("result locus")
                .path
                .expect("pointer")
                .as_str(),
            "/source_objects/0/operations/0/result"
        );
    }
}

#[test]
#[trace("FSpec-FR-610-AC-12", "FSpec-FR-610-AC-14")]
fn a_legacy_result_uses_only_its_original_joined_member_and_package() {
    let wire = callable_package();
    let package = admitted(&wire);
    let foreign = admitted(&wire);
    let bounds = filament_contract_model::exact_fixture::bounds();
    let selected = row("Order", vec![], &[]);
    let joined = bounded_source_rows(&package, [selected.clone()]).expect("a legacy row joins");
    let owner = id("qualified:Order");
    let operation = &joined.read(&package, &owner).expect("Order row").operations[0];
    assert_eq!(operation.result, None);
    assert_eq!(
        joined
            .checked_operation_result_type_bounded(&package, &owner, operation, &bounds)
            .expect("the result read is bounded"),
        Some(&id(&family_key("aaaa")))
    );
    for (package, operation) in [(&foreign, operation), (&package, &selected.operations[0])] {
        assert_eq!(
            joined
                .checked_operation_result_type_bounded(package, &owner, operation, &bounds)
                .expect("the result read is bounded"),
            None
        );
    }
}
