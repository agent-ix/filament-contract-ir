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

#[test]
#[trace("FSpec-FR-610-AC-14")]
fn a_same_spelling_body_owned_by_another_source_is_no_result_evidence() {
    use super::{fixture_source, node_id, nodes_mut, settle, OTHER_UNIT};
    let mut wire = callable_package();
    let other = json!({"authority": fixture_source()["authority"], "identity": OTHER_UNIT});
    wire["lock"]["sources"]
        .as_array_mut()
        .expect("sources")
        .push(other.clone());
    let body_id = node_id("qualified:Order/deposit/body");
    let function = nodes_mut(&mut wire)
        .iter_mut()
        .find(|node| node["node_id"] == body_id)
        .expect("the body function");
    function["owner"] =
        json!({"kind": "source", "authority": other["authority"], "identity": OTHER_UNIT});
    settle(&mut wire);
    for entry in wire["source_map"].as_array_mut().expect("source map") {
        if entry["node_id"] == body_id {
            entry["regions"][0]["source"] = other.clone();
        }
    }
    let package = admitted(&wire);
    let declared_body = id("qualified:Order/deposit/body");
    let body = package
        .resolved_graph()
        .nodes
        .iter()
        .find(|node| node.node_id == declared_body)
        .expect("admitted foreign callable");
    assert!(matches!(
        &body.owner,
        Some(filament_contract_model::CheckedNodeOwner::Source { identity, .. })
            if identity.as_ref() == OTHER_UNIT
    ));
    let owner = id("qualified:Order");
    let selected = row("Order", vec![], &[]);
    let joined = bounded_source_rows(&package, [selected]).expect("the original row joins");
    let operation = &joined.read(&package, &owner).expect("Order row").operations[0];
    assert_eq!(operation.result, None);
    assert_eq!(
        joined
            .checked_operation_result_type_bounded(
                &package,
                &owner,
                operation,
                &filament_contract_model::exact_fixture::bounds(),
            )
            .expect("bounded lookup"),
        None,
    );
}

#[test]
#[trace("FSpec-FR-322-AC-687")]
fn clock_result_bounds_and_layer_order_are_checked() {
    let package = admitted(&source_package());
    let mut selected = row("Order", vec![], &[]);
    let mut clock = SelectedSourceObjectMember::clock(
        "result",
        "Sequence<Option<Set<ix://filament/native/Clock>>>",
    );
    clock.collections = [("sequence", "0", "unbounded"), ("set", "1", "3")]
        .map(|(kind, minimum, maximum)| SelectedClockCollectionLayer {
            kind: kind.into(),
            minimum: minimum.into(),
            maximum: maximum.into(),
        })
        .into();
    selected.operations[0].result = Some(Some(clock.clone()));
    bounded_source_rows(&package, [selected.clone()]).expect("both clock layers agree");

    let changes: [fn(&mut SelectedSourceObjectMember); 6] = [
        |clock| clock.collections.swap(0, 1),
        |clock| {
            clock.collections.pop();
        },
        |clock| clock.collections[0].minimum = "00".into(),
        |clock| clock.collections[1].minimum = "4".into(),
        |clock| clock.collections[1].maximum = "+3".into(),
        |clock| clock.member_type = Some("Invalid<ix://filament/native/Clock>".into()),
    ];
    for change in changes {
        let mut malformed = clock.clone();
        change(&mut malformed);
        selected.operations[0].result = Some(Some(malformed));
        let error =
            bounded_source_rows(&package, [selected.clone()]).expect_err("malformed clock result");
        assert_eq!(error.code, RowError::InvalidValue);
        assert_eq!(
            error.locus.unwrap().path.unwrap().as_str(),
            "/source_objects/0/operations/0/result"
        );
    }
}

#[test]
#[trace("FSpec-FR-610-AC-10")]
fn duplicate_bodyless_operation_identity_refuses_before_its_result() {
    let package = admitted(&source_package());
    let mut selected = row("Order", vec![], &[]);
    selected.operations[0].result = Some(None);
    let mut repeated = selected.operations[0].clone();
    repeated.result = Some(Some(SelectedSourceObjectMember::data(
        "result",
        id(&family_key("a3a3")),
        false,
    )));
    selected.operations.push(repeated);
    let error = bounded_source_rows(&package, [selected]).expect_err("duplicate operations refuse");
    assert_eq!(error.code, RowError::InvalidValue);
    assert_eq!(
        error.locus.unwrap().path.unwrap().as_str(),
        "/source_objects/0/operations/1/identity"
    );
}

#[test]
#[trace("FSpec-FR-322-AC-687")]
fn clock_map_results_require_scalar_keys_and_a_zero_unbounded_minimum() {
    let package = admitted(&source_package());
    let mut selected = row("Order", vec![], &[]);
    for (rendering, minimum, allowed) in [
        ("Map<Text, ix://filament/native/Clock>", "0", true),
        ("Map<Clock, ix://filament/native/Clock>", "0", false),
        (
            "Map<ix://filament/native/Clock, ix://filament/native/Clock>",
            "0",
            false,
        ),
        (
            "Map<ix://src/unknown/Record, ix://filament/native/Clock>",
            "0",
            false,
        ),
        ("Map<Text, ix://filament/native/Clock>", "1", false),
    ] {
        let mut clock = SelectedSourceObjectMember::clock("result", rendering);
        clock.collections.push(SelectedClockCollectionLayer {
            kind: "map".into(),
            minimum: minimum.into(),
            maximum: "unbounded".into(),
        });
        selected.operations[0].result = Some(Some(clock));
        let result = bounded_source_rows(&package, [selected.clone()]);
        if allowed {
            result.expect("the canonical unbounded map result joins");
        } else {
            let error = result.expect_err("the map result refuses");
            assert_eq!(error.code, RowError::InvalidValue);
            assert_eq!(
                error.locus.unwrap().path.unwrap().as_str(),
                "/source_objects/0/operations/0/result"
            );
        }
    }
}

#[test]
#[trace("FSpec-FR-322-AC-687", "FSpec-FR-610-AC-10")]
fn clock_map_result_uses_the_selected_models_original_key_alias() {
    use super::{indexed, mixed_package};
    use crate::support::checked_package::{
        canonical, evidence_with_document, family_model_document,
    };
    use filament_contract_model::{CheckedPackageReadLimits, CheckedPackageV2ReadResult};

    let wire = indexed(&mixed_package());
    let mut document = family_model_document();
    let identity = document["package"]["identity"]
        .as_str()
        .expect("selected model")
        .to_owned();
    let object = document["types"][0]["identity"]
        .as_str()
        .expect("object identity")
        .to_owned();
    let alias = format!("ix://{identity}/OrderKey");
    document["types"]
        .as_array_mut()
        .expect("types")
        .push(json!({
            "identity": alias, "kind": "alias", "target": "ix://filament/native/Integer"
        }));
    let evidence = evidence_with_document(&wire, &identity, &document);
    let CheckedPackageV2ReadResult::Admitted(package) = crate::read_and_account(
        &canonical(&wire),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    ) else {
        panic!("the selected package with a scalar key alias must admit");
    };

    let mut selected = row("Order", vec![], &[]);
    for (key, accepted) in [
        (alias.as_str(), true),
        (object.as_str(), false),
        ("ix://missing/domain/OrderKey", false),
    ] {
        let mut clock = SelectedSourceObjectMember::clock(
            "result",
            format!("Map<{key}, ix://filament/native/Clock>"),
        );
        clock.collections.push(SelectedClockCollectionLayer {
            kind: "map".into(),
            minimum: "0".into(),
            maximum: "unbounded".into(),
        });
        selected.operations[0].result = Some(Some(clock));
        let joined = bounded_source_rows(&package, [selected.clone()]);
        if accepted {
            joined.expect("the original selected scalar key joins");
        } else {
            let error = joined.expect_err("the wrong key refuses");
            assert_eq!(error.code, RowError::InvalidValue);
            assert_eq!(
                error.locus.unwrap().path.unwrap().as_str(),
                "/source_objects/0/operations/0/result"
            );
        }
    }
}
