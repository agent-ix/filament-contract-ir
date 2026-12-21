// SPDX-License-Identifier: AGPL-3.0-or-later
//! Native own-declaration roots, independent from the provider's resolver.

use crate::checked_package_v2_frame_entries::StatePackage;
use crate::checked_package_v2_use_locations::boolean_expression;
use crate::support::checked_package::{
    canonical, evidence_for, node_id, rebuild_complete_source_map, rebuild_use_locations,
    resolve_operands, settle,
};
use filament_contract_model::{
    CheckedPackageReadLimits, CheckedPackageRefusalCause as Cause,
    CheckedPackageRefusalCode as Code, CheckedPackageV2, CheckedPackageV2ReadResult,
    CheckedUseLocationLocus as Locus, CheckedUseLocationReadError as Error, CheckedUseLocationRoot,
    NativeJoinBudget,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};

/// A context admitting `visits` discrete visits over ample live storage.
fn limited(visits: u64) -> NativeJoinBudget {
    NativeJoinBudget::new(visits, 1 << 24)
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Distinct,
    Shared,
    OwnAndContributor,
    Atomic,
}
struct Fixture {
    value: Value,
    a: Value,
    b: Value,
    g: Value,
}
fn nodes(v: &Value) -> &[Value] {
    v["semantic_graph"]["nodes"].as_array().unwrap()
}
fn root(id: &Value, occurrence: u64) -> CheckedUseLocationRoot {
    serde_json::from_value(json!({"declaration":id,"occurrence":occurrence,
        "slot":{"kind":"state_condition"}}))
    .unwrap()
}
fn read(v: &Value) -> CheckedPackageV2ReadResult {
    crate::read_and_account(
        &canonical(v),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(v),
    )
}
fn admit(v: &Value) -> Box<CheckedPackageV2> {
    match read(v) {
        CheckedPackageV2ReadResult::Admitted(p) => p,
        other => panic!("native own-root fixture: {other:?}"),
    }
}
fn assert_refusal(v: &Value, code: Code, cause: Cause, pointer: &str) {
    let CheckedPackageV2ReadResult::Refused(failure) = read(v) else {
        panic!("expected {pointer}: {:?}", read(v))
    };
    assert_eq!((failure.code, failure.cause), (code, Some(cause)));
    assert_eq!(failure.loci[0].path.as_ref().unwrap().as_str(), pointer);
}
fn fixture(shape: Shape) -> Fixture {
    fixture_padded(shape, 0)
}
fn fixture_padded(shape: Shape, padding: usize) -> Fixture {
    let mut value = StatePackage::new().value;
    resolve_operands(&mut value);
    if padding > 0 {
        let integer = nodes(&value)
            .iter()
            .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == "integer")
            .unwrap()["node_id"]
            .clone();
        for index in 0..padding {
            let mut node = crate::checked_package_v2_temporal::node_with_key(
                &format!("padding-{index}"),
                "value",
                "literal",
                json!({"term":"literal","type":integer,"value_kind":"integer","value":(100_000 + index).to_string()}),
            );
            node["semantic_type"] = integer.clone();
            value["semantic_graph"]["nodes"]
                .as_array_mut()
                .unwrap()
                .push(node);
        }
    }
    if shape == Shape::Atomic {
        value["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .retain(|node| {
                !(node["node_tag"] == "temporal" && node["semantic_form"] == "temporal_clause")
            });
        value
            .as_object_mut()
            .unwrap()
            .remove("temporal_clause_names");
        value.as_object_mut().unwrap().remove("temporal_bindings");
    }
    let boolean = nodes(&value)
        .iter()
        .find(|n| n["node_tag"] == "scalar_type" && n["semantic_form"] == "boolean")
        .unwrap()["node_id"]
        .clone();
    let literal = |b| json!({"term":"literal","type":boolean,"value_kind":"boolean","value":b});
    let (a, b) = if shape == Shape::Atomic {
        let a = nodes(&value)
            .iter()
            .find(|n| {
                n["node_tag"] == "value"
                    && n["body"]["value_kind"] == "boolean"
                    && n["body"]["value"] == true
            })
            .unwrap()["node_id"]
            .clone();
        let mut false_node = crate::checked_package_v2_temporal::node_with_key(
            "own-false",
            "value",
            "literal",
            literal(false),
        );
        false_node["semantic_type"] = boolean.clone();
        let b = false_node["node_id"].clone();
        value["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(false_node);
        (a, b)
    } else {
        let a = boolean_expression(&mut value, "filament.op.boolean.not", vec![literal(true)]);
        let b = boolean_expression(&mut value, "filament.op.boolean.not", vec![literal(false)]);
        (a, b)
    };
    if matches!(shape, Shape::Shared | Shape::OwnAndContributor) {
        for node in value["semantic_graph"]["nodes"].as_array_mut().unwrap() {
            if node["node_id"] == a || (shape == Shape::OwnAndContributor && node["node_id"] == b) {
                node["occurrences"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"role":"expression","ordinal":1}));
            }
        }
    }
    let reference = |id: &Value| json!({"term":"reference","target":id});
    let g = boolean_expression(
        &mut value,
        "filament.op.boolean.and",
        vec![reference(&a), reference(&b)],
    );
    let template = nodes(&value)
        .iter()
        .find(|node| node["body"]["operation"]["member"]["clause"] == "precondition")
        .unwrap()
        .clone();
    for (name, condition, claims) in [
        ("a", &a, if shape == Shape::Shared { 2 } else { 1 }),
        ("b", &b, 1),
        (
            "g",
            &g,
            if matches!(shape, Shape::Shared | Shape::OwnAndContributor) {
                3
            } else {
                2
            },
        ),
    ] {
        let mut node = template.clone();
        node["node_id"] = node_id(&format!("own-post-{name}"));
        node["body"]["operation"]["member"]["clause"] = json!("postcondition");
        node["body"]["arguments"][2] = reference(condition);
        node["occurrences"] = json!((0..claims)
            .map(|ordinal| json!({"role":"claim","ordinal":ordinal}))
            .collect::<Vec<_>>());
        value["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(node);
    }
    settle(&mut value);
    rebuild_complete_source_map(&mut value);
    let expression = |boolean_value: bool| {
        nodes(&value)
            .iter()
            .find(|node| {
                if shape == Shape::Atomic {
                    node["node_tag"] == "value"
                        && node["body"]["value_kind"] == "boolean"
                        && node["body"]["value"] == boolean_value
                } else {
                    node["body"]["operation"]["identity"] == "filament.op.boolean.not"
                        && node["body"]["arguments"][0]["value"] == boolean_value
                }
            })
            .unwrap()["node_id"]
            .clone()
    };
    let (a_expression, b_expression) = (expression(true), expression(false));
    let g_expression = nodes(&value)
        .iter()
        .find(|n| n["body"]["operation"]["identity"] == "filament.op.boolean.and")
        .unwrap()["node_id"]
        .clone();
    let clause = |condition: &Value| {
        nodes(&value)
            .iter()
            .find(|node| {
                node["body"]["operation"]["member"]["clause"] == "postcondition"
                    && node["body"]["arguments"][2]["target"] == *condition
            })
            .unwrap()["node_id"]
            .clone()
    };
    let (a, b, g) = (
        clause(&a_expression),
        clause(&b_expression),
        clause(&g_expression),
    );
    let source = value["lock"]["sources"][0].clone();
    let region = |start, end| json!({"source":source,"start":start,"end":end});
    for row in value["claim_names"].as_array_mut().unwrap() {
        let ordinal = row["occurrence"]["ordinal"].as_u64().unwrap();
        let index = if row["declaration"] == a {
            Some(ordinal)
        } else if row["declaration"] == b {
            Some(if shape == Shape::Shared { 2 } else { 1 })
        } else if row["declaration"] == g {
            Some(ordinal)
        } else {
            None
        };
        if let Some(index) = index {
            row["name"] = json!(format!("Q{}", index + 1));
            row["qualified_name"] = json!([format!("Q{}", index + 1)]);
            row["declaration_region"] = region(1000 + 100 * index, 1080 + 100 * index);
        }
    }
    for entry in value["source_map"].as_array_mut().unwrap() {
        let ordinal = entry["ordinal"].as_u64().unwrap();
        let index = if entry["node_id"] == a {
            Some(ordinal)
        } else if entry["node_id"] == b {
            Some(if shape == Shape::Shared { 2 } else { 1 })
        } else if entry["node_id"] == g {
            Some(ordinal)
        } else {
            None
        };
        if let Some(index) = index {
            entry["regions"] = json!([region(1001 + 100 * index, 1003 + 100 * index)]);
        }
        if entry["role"] == "expression" {
            let start = if entry["node_id"] == a_expression {
                Some(if ordinal == 0 {
                    1010
                } else if shape == Shape::Shared {
                    1110
                } else {
                    1220
                })
            } else if entry["node_id"] == b_expression {
                Some(if ordinal == 1 {
                    1230
                } else if shape == Shape::Shared {
                    1210
                } else {
                    1110
                })
            } else if entry["node_id"] == g_expression {
                Some(1210)
            } else {
                None
            };
            if let Some(start) = start {
                entry["regions"] = json!([region(start, start + 1)]);
            }
        }
    }
    // Construction knows exactly which claims were authored. Do not duplicate
    // the production declaration-set resolver in this fixture or its oracle.
    let all_names = value["claim_names"].clone();
    let all_sources = value["source_map"].clone();
    value["claim_names"].as_array_mut().unwrap().retain(|row| {
        row["declaration"] != g
            || (shape == Shape::OwnAndContributor && row["occurrence"]["ordinal"] == 2)
    });
    rebuild_use_locations(&mut value);
    value["claim_names"] = all_names;
    for original in all_sources.as_array().unwrap().iter().filter(|entry| {
        entry["role"] == "expression"
            && (entry["node_id"] == a_expression
                || entry["node_id"] == b_expression
                || entry["node_id"] == g_expression)
    }) {
        let selected = value["source_map"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|entry| {
                entry["node_id"] == original["node_id"]
                    && entry["role"] == original["role"]
                    && entry["ordinal"] == original["ordinal"]
            })
            .unwrap();
        *selected = original.clone();
    }
    for row in value["checked_term_data"]["use_locations"]
        .as_array_mut()
        .unwrap()
    {
        if shape == Shape::Shared
            && row["root"]["declaration"] == a
            && row["root"]["occurrence"] == 1
        {
            row["occurrence"]["ordinal"] = json!(1);
            row["region"] = region(1110, 1111);
        }
        if shape == Shape::OwnAndContributor && row["root"]["declaration"] == g {
            let visit = row["visit"].as_u64().unwrap();
            if visit > 0 {
                row["occurrence"]["ordinal"] = json!(1);
            }
            let start = 1210 + 10 * visit;
            row["region"] = region(start, start + 1);
        }
    }
    Fixture { value, a, b, g }
}

#[test]
#[trace("TC-495", "FR-038-AC-662", "FR-038-AC-664")]
fn own_root_native_authored_shared_and_per_row_cases_keep_every_exact_fact() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<CheckedPackageV2>();
    for shape in [Shape::Distinct, Shape::Shared, Shape::OwnAndContributor] {
        let f = fixture(shape);
        let p = admit(&f.value);
        assert_eq!(
            p.claim_names().unwrap(),
            serde_json::from_value::<Vec<filament_contract_model::ClaimNameRow>>(
                f.value["claim_names"].clone()
            )
            .unwrap()
        );
        let collect = |root| {
            let mut budget = limited(100_000);
            let mut cursor = p.use_locations_with_budget(&root, &mut budget).unwrap();
            let mut selected = Vec::new();
            while let Some(row) = cursor.next_location().unwrap() {
                selected.push((
                    row.row.visit,
                    row.row.occurrence.ordinal,
                    row.row.region.start,
                ));
            }
            selected
        };
        assert_eq!(collect(root(&f.a, 0)), [(0, 0, 1010)]);
        assert_eq!(
            collect(root(&f.b, 0)),
            [(0, 0, if shape == Shape::Shared { 1210 } else { 1110 })]
        );
        if shape == Shape::Shared {
            assert_eq!(collect(root(&f.a, 1)), [(0, 1, 1110)]);
        }
        if shape == Shape::OwnAndContributor {
            assert_eq!(
                collect(root(&f.g, 2)),
                [(0, 0, 1210), (1, 1, 1220), (2, 1, 1230)]
            );
        }
        for ordinal in 0..if shape == Shape::Shared { 3 } else { 2 } {
            let mut budget = limited(100_000);
            let error = p
                .use_locations_with_budget(&root(&f.g, ordinal), &mut budget)
                .err()
                .unwrap();
            assert_eq!(error, Error::MissingRoot);
            assert!(budget.visits() > 0);
        }
        assert_eq!(
            collect(root(&f.a, 0)),
            [(0, 0, 1010)],
            "restart retains the original package"
        );
        let cloned = p.clone();
        let mut budget = limited(100_000);
        assert!(cloned
            .use_locations_with_budget(&root(&f.a, 0), &mut budget)
            .unwrap()
            .next_location()
            .unwrap()
            .is_some());
    }
}

#[test]
#[trace("TC-495", "FR-038-AC-662")]
fn own_root_native_refusals_keep_authored_coverage_containment_and_name_precedence() {
    let f = fixture(Shape::Distinct);
    admit(&f.value);
    let rows = f.value["checked_term_data"]["use_locations"]
        .as_array()
        .unwrap();
    let a_row = rows
        .iter()
        .position(|r| r["root"]["declaration"] == f.a)
        .unwrap();
    let mut extra = rows[a_row].clone();
    extra["root"] = serde_json::to_value(root(&f.g, 0)).unwrap();
    let mut changed = f.value.clone();
    changed["checked_term_data"]["use_locations"]
        .as_array_mut()
        .unwrap()
        .insert(0, extra.clone());
    assert_refusal(
        &changed,
        Code::InvalidPackage,
        Cause::InvalidValue,
        "/checked_term_data/use_locations/0/root/declaration",
    );
    let mut changed = f.value.clone();
    changed["checked_term_data"]["use_locations"]
        .as_array_mut()
        .unwrap()
        .remove(a_row);
    assert_refusal(
        &changed,
        Code::InvalidPackage,
        Cause::InvalidValue,
        "/checked_term_data/use_locations",
    );
    extra["root"]["slot"]["kind"] = json!("activation_guard");
    changed["checked_term_data"]["use_locations"]
        .as_array_mut()
        .unwrap()
        .insert(0, extra);
    assert_refusal(
        &changed,
        Code::InvalidPackage,
        Cause::InvalidValue,
        "/checked_term_data/use_locations/0/root/declaration",
    );
    let mut changed = f.value.clone();
    changed["checked_term_data"]["use_locations"][a_row]["root"] =
        serde_json::to_value(root(&f.g, 99)).unwrap();
    assert_refusal(
        &changed,
        Code::InvalidPackage,
        Cause::InvalidValue,
        &format!("/checked_term_data/use_locations/{a_row}/root/occurrence"),
    );
    let mut changed = f.value.clone();
    let source = &f.value["lock"]["sources"][0];
    let region = json!({"source":source,"start":1110,"end":1111});
    let app = rows[a_row]["application"].clone();
    let occurrence = rows[a_row]["occurrence"]["ordinal"].clone();
    changed["source_map"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|entry| {
            entry["node_id"] == app
                && entry["role"] == "expression"
                && entry["ordinal"] == occurrence
        })
        .unwrap()["regions"]
        .as_array_mut()
        .unwrap()
        .push(region.clone());
    changed["checked_term_data"]["use_locations"][a_row]["region"] = region;
    assert_refusal(
        &changed,
        Code::InvalidPackage,
        Cause::InvalidValue,
        &format!("/checked_term_data/use_locations/{a_row}/region"),
    );
    // Make {Q1,Q3} and {Q1,Q2} incomparable without changing structural
    // bodies. The existing declaration resolver must refuse before the
    // intentionally missing new consuming row can be considered.
    let mut changed = f.value.clone();
    let a = changed["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|node| node["node_id"] == f.a)
        .unwrap();
    a["occurrences"]
        .as_array_mut()
        .unwrap()
        .push(json!({"role":"claim","ordinal":1}));
    let index = changed["source_map"]
        .as_array()
        .unwrap()
        .iter()
        .position(|entry| entry["node_id"] == f.a && entry["role"] == "claim")
        .unwrap();
    let mut entry = changed["source_map"][index].clone();
    entry["ordinal"] = json!(1);
    entry["regions"] = json!([{"source":source,"start":1201,"end":1203}]);
    changed["source_map"]
        .as_array_mut()
        .unwrap()
        .insert(index + 1, entry);
    let index = changed["claim_names"]
        .as_array()
        .unwrap()
        .iter()
        .position(|row| row["declaration"] == f.a)
        .unwrap();
    let mut named = changed["claim_names"][index].clone();
    named["occurrence"]["ordinal"] = json!(1);
    named["name"] = json!("Q3");
    named["qualified_name"] = json!(["Q3"]);
    named["declaration_region"] = json!({"source":source,"start":1200,"end":1280});
    changed["claim_names"]
        .as_array_mut()
        .unwrap()
        .insert(index + 1, named);
    let last = changed["claim_names"]
        .as_array()
        .unwrap()
        .iter()
        .rposition(|row| row["name"] == "Q1")
        .unwrap();
    assert_refusal(
        &changed,
        Code::AmbiguousDeclaration,
        Cause::AmbiguousName,
        &format!("/claim_names/{last}/qualified_name"),
    );
}

#[test]
#[trace("TC-495", "FR-038-AC-662", "FR-038-AC-660", "FR-038-AC-664")]
fn own_root_native_empty_roots_distinguish_unavailable_and_non_own_factory_requests() {
    let f = fixture(Shape::Atomic);
    let mut present = f.value.clone();
    assert!(present["checked_term_data"]["use_locations"]
        .as_array()
        .unwrap()
        .is_empty());
    let p = admit(&present);
    for id in [&f.a, &f.b] {
        let mut measured = limited(100_000);
        {
            let mut cursor = p
                .use_locations_with_budget(&root(id, 0), &mut measured)
                .unwrap();
            assert!(cursor.next_location().unwrap().is_none());
        }
        let exact = measured.visits();
        let mut at_limit = limited(exact);
        {
            let mut exact_cursor = p
                .use_locations_with_budget(&root(id, 0), &mut at_limit)
                .unwrap();
            assert!(exact_cursor.next_location().unwrap().is_none());
        }
        assert_eq!(at_limit.visits(), exact);
        let mut short = limited(exact - 1);
        let outcome = p
            .use_locations_with_budget(&root(id, 0), &mut short)
            .and_then(|mut cursor| cursor.next_location().map(|row| row.is_some()));
        assert!(matches!(outcome, Err(Error::VisitLimit { .. })));
        match p.use_locations_with_budget(&root(id, 0), &mut limited(0)) {
            Err(error) => assert_eq!(error, Error::VisitLimit { locus: Locus::Root }),
            Ok(_) => panic!("zero visits cannot inspect the channel"),
        }
    }
    assert_eq!(
        p.use_locations_with_budget(&root(&f.g, 0), &mut limited(100_000))
            .err(),
        Some(Error::MissingRoot)
    );
    present["checked_term_data"]
        .as_object_mut()
        .unwrap()
        .remove("use_locations");
    let p = admit(&present);
    for id in [&f.a, &f.g] {
        let mut budget = limited(100_000);
        let error = p
            .use_locations_with_budget(&root(id, 0), &mut budget)
            .err()
            .unwrap();
        assert_eq!(error, Error::Unavailable);
        assert_eq!(budget.visits(), 1);
    }
    present.as_object_mut().unwrap().remove("checked_term_data");
    let p = admit(&present);
    assert_eq!(
        p.use_locations_with_budget(&root(&f.a, 0), &mut limited(100_000))
            .err(),
        Some(Error::Unavailable)
    );
}

#[test]
#[trace("TC-495", "FR-038-AC-663", "FR-038-AC-664")]
fn own_root_factory_uses_the_paid_index_instead_of_initializing_the_padded_graph() {
    let f = fixture_padded(Shape::Distinct, 512);
    let mut limits = CheckedPackageReadLimits::bounded();
    limits.work = 8_000_000; // Explicit finite admission policy for the larger fixture.
    let package =
        match crate::read_and_account(&canonical(&f.value), limits, &evidence_for(&f.value)) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("padded native fixture: {other:?}"),
        };
    assert!(package.graph().nodes().len() > 512);
    // Initializing another graph-sized node/stamp table would alone exceed
    // this allowance. Reserved borrowed lookup and one exact row fit it.
    let mut measured = limited(4096);
    {
        let mut cursor = package
            .use_locations_with_budget(&root(&f.a, 0), &mut measured)
            .expect("the existing admitted index is reused");
        let row = cursor.next_location().unwrap().unwrap();
        assert_eq!(
            (
                row.row.visit,
                row.row.occurrence.ordinal,
                row.row.region.start
            ),
            (0, 0, 1010)
        );
        assert!(cursor.next_location().unwrap().is_none());
    }
    let exact = measured.visits();
    assert!(exact < 4096);
    let mut at_limit = limited(exact);
    {
        let mut exact_cursor = package
            .use_locations_with_budget(&root(&f.a, 0), &mut at_limit)
            .unwrap();
        assert!(exact_cursor.next_location().unwrap().is_some());
        assert!(exact_cursor.next_location().unwrap().is_none());
    }
    assert_eq!(at_limit.visits(), exact);
    let mut one_short = limited(exact - 1);
    {
        let mut short = package
            .use_locations_with_budget(&root(&f.a, 0), &mut one_short)
            .unwrap();
        assert!(short.next_location().unwrap().is_some());
        let failure = short.next_location().unwrap_err();
        assert_eq!(failure, Error::VisitLimit { locus: Locus::Root });
        assert!(short.next_location().unwrap().is_none());
    }
    assert_eq!(one_short.visits(), exact - 1);
}

#[test]
#[trace("TC-495", "FR-038-AC-662", "FR-038-AC-663", "FR-038-AC-664")]
fn own_root_order_and_factory_ranges_survive_a_real_graph_permutation() {
    use crate::support::checked_package::reassign_node_ids;
    use filament_contract_model::CheckedNodeId;
    use std::collections::BTreeMap;
    let f = fixture(Shape::OwnAndContributor);
    let original = admit(&f.value);
    let mut permuted = f.value.clone();
    resolve_operands(&mut permuted);
    let replacements: BTreeMap<CheckedNodeId, CheckedNodeId> = nodes(&permuted)
        .iter()
        .enumerate()
        .map(|(at, node)| {
            (
                serde_json::from_value(node["node_id"].clone()).unwrap(),
                original.structural_key_at(at).unwrap().clone(),
            )
        })
        .collect();
    reassign_node_ids(&mut permuted, &replacements);
    permuted["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .reverse();
    let changed = admit(&permuted);
    let snapshot = |package: &CheckedPackageV2| {
        package
            .checked_term_data()
            .unwrap()
            .use_locations
            .as_ref()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    package
                        .structural_key(&row.root.declaration)
                        .unwrap()
                        .clone(),
                    row.root.occurrence,
                    row.root.slot,
                    row.visit,
                    package.structural_key(&row.application).unwrap().clone(),
                    row.occurrence.clone(),
                    row.term_ordinal,
                    row.region.clone(),
                    row.location.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        snapshot(&original),
        snapshot(&changed),
        "canonical structural order and all selected facts survive changed graph positions"
    );
    for name in ["Q1", "Q2", "Q3"] {
        let row = changed.claim_name_for_path(&[name]).unwrap();
        let selected = root(
            &serde_json::to_value(&row.declaration).unwrap(),
            row.occurrence.ordinal,
        );
        let mut budget = limited(100_000);
        let mut cursor = changed
            .use_locations_with_budget(&selected, &mut budget)
            .unwrap();
        let mut visits = Vec::new();
        while let Some(row) = cursor.next_location().unwrap() {
            visits.push(row.row.visit);
        }
        assert_eq!(visits, if name == "Q3" { vec![0, 1, 2] } else { vec![0] });
    }
}
