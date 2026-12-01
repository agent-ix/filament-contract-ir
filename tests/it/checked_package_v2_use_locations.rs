// SPDX-License-Identifier: AGPL-3.0-or-later
//! Exact consuming-use association and bounded lending-reader contracts.

use crate::support::checked_package::{
    canonical, evidence_for, rebuild_complete_source_map, rebuild_use_locations, refresh_identity,
    settle, v2_all_families, v2_nominal,
};
use filament_contract_model::{
    CheckedKeyOrdinal, CheckedPackageReadLimits, CheckedPackageRefusalCause as Cause,
    CheckedPackageRefusalCode as Code, CheckedPackageV2, CheckedPackageV2ReadResult,
    CheckedUseLocationReadError, CheckedUseLocationRoot, CheckedUseLocationSetupError,
    CheckedUseLocationSlot,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};

fn read(value: &Value) -> CheckedPackageV2ReadResult {
    crate::read_and_account(
        &canonical(value),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(value),
    )
}
fn admitted(value: &Value) -> Box<CheckedPackageV2> {
    match read(value) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("use package must admit: {other:?}"),
    }
}
fn rows(value: &Value) -> &Vec<Value> {
    value["checked_term_data"]["use_locations"]
        .as_array()
        .unwrap()
}
fn mutate(value: &Value, index: usize, change: impl FnOnce(&mut Value)) -> Value {
    let mut value = value.clone();
    change(&mut value["checked_term_data"]["use_locations"][index]);
    value
}
fn refusal(value: &Value, code: Code, cause: Option<Cause>, path: &str) {
    let CheckedPackageV2ReadResult::Refused(refused) = read(value) else {
        panic!("expected refusal at {path}, got {:?}", read(value))
    };
    assert_eq!((refused.code, refused.cause), (code, cause));
    assert_eq!(refused.loci[0].path.as_ref().unwrap().as_str(), path);
}
fn formula_root(value: &Value) -> CheckedUseLocationRoot {
    serde_json::from_value(
        rows(value)
            .iter()
            .find(|row| row["root"]["slot"]["kind"] == "formula")
            .unwrap()["root"]
            .clone(),
    )
    .unwrap()
}

/// A real package with one Holds node reached twice. Selected source facts
/// explicitly descend from occurrence 1 to occurrence 0 in wire visit order.
pub(super) fn repeated_formula() -> Value {
    let mut value = v2_all_families();
    let nodes = value["semantic_graph"]["nodes"].as_array_mut().unwrap();
    let outer = nodes
        .iter()
        .position(|node| node["body"]["operation"]["identity"] == "filament.op.temporal.eventually")
        .unwrap();
    let child = nodes[outer]["body"]["arguments"][0].clone();
    nodes[outer]["body"]["operation"]["identity"] = json!("filament.op.temporal.and");
    nodes[outer]["body"]["operation"]["member"] = Value::Null;
    nodes[outer]["body"]["arguments"] = json!([child, child]);
    settle(&mut value);
    let holds = value["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.temporal.holds")
        .unwrap();
    holds["occurrences"] =
        json!([{"role":"expression","ordinal":0},{"role":"expression","ordinal":1}]);
    rebuild_complete_source_map(&mut value);
    refresh_identity(&mut value);
    rebuild_use_locations(&mut value);
    let source = value["lock"]["sources"][0].clone();
    let hold_id = value["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.temporal.holds")
        .unwrap()["node_id"]
        .clone();
    for entry in value["source_map"].as_array_mut().unwrap() {
        if entry["node_id"] == hold_id {
            entry["regions"] = if entry["ordinal"] == 1 {
                json!([{"source":source,"start":120,"end":125},{"source":source,"start":130,"end":135}])
            } else {
                json!([{"source":source,"start":100,"end":105}])
            };
        }
    }
    for name in value["temporal_clause_names"].as_array_mut().unwrap() {
        name["declaration_region"] = json!({"source":source,"start":0,"end":200});
    }
    for row in value["checked_term_data"]["use_locations"]
        .as_array_mut()
        .unwrap()
    {
        if row["root"]["slot"]["kind"] == "formula" {
            let visit = row["visit"].as_u64().unwrap();
            row["location"] = match visit {
                0 => json!({"up":0,"down":[]}),
                1 => json!({"up":0,"down":[8,"9007199254740992"]}),
                _ => json!({"up":1,"down":[3]}),
            };
            if visit > 0 {
                row["occurrence"]["ordinal"] = json!(if visit == 1 { 1 } else { 0 });
                row["term_ordinal"] = json!(0);
                row["region"] = json!({"source":source,"start":if visit==1 {130}else{100},"end":if visit==1 {135}else{105}});
            }
        }
    }
    value
}

#[test]
#[trace("TC-495", "FR-038-AC-657", "FR-038-AC-658")]
fn tc495_explicit_formula_visits_keep_descending_occurrences_and_selected_regions() {
    let value = repeated_formula();
    let package = admitted(&value);
    let root = formula_root(&value);
    let mut cursor = package.use_locations(&root, u64::MAX).unwrap();
    let mut got = Vec::new();
    let mut paths = Vec::new();
    while let Some(view) = cursor.next_location().unwrap() {
        got.push((
            view.row.visit,
            view.row.occurrence.ordinal,
            view.row.region.start,
            view.row.term_ordinal,
        ));
        paths.push(view.path.to_vec());
    }
    assert_eq!(got.len(), 3);
    assert_eq!(&got[1..], &[(1, 1, 130, 0), (2, 0, 100, 0)]);
    assert_eq!(
        paths[1],
        vec![
            CheckedKeyOrdinal::Safe(8),
            CheckedKeyOrdinal::BeyondSafe("9007199254740992".into())
        ]
    );
    assert_eq!(
        paths[2],
        vec![CheckedKeyOrdinal::Safe(8), CheckedKeyOrdinal::Safe(3)]
    );
    let data = package.checked_term_data().unwrap();
    let exact = data.use_locations.as_ref().unwrap();
    assert_eq!(
        exact
            .iter()
            .filter(|row| row.root == root)
            .map(|row| row.application.clone())
            .collect::<Vec<_>>()[1],
        exact
            .iter()
            .filter(|row| row.root == root)
            .map(|row| row.application.clone())
            .collect::<Vec<_>>()[2]
    );
}

#[test]
#[trace("TC-495", "FR-038-AC-657")]
fn tc495_semantic_row_faults_refuse_their_exact_member_before_missing_coverage() {
    let value = repeated_formula();
    admitted(&value);
    let i = rows(&value)
        .iter()
        .position(|row| row["root"]["slot"]["kind"] == "formula" && row["visit"] == 1)
        .unwrap();
    let at = |suffix: &str| format!("/checked_term_data/use_locations/{i}{suffix}");
    for (suffix, changed, cause) in [
        (
            "/root/declaration",
            mutate(&value, i, |row| {
                row["root"]["declaration"]["package"] = json!("foreign")
            }),
            Cause::InvalidValue,
        ),
        (
            "/root/occurrence",
            mutate(&value, i, |row| row["root"]["occurrence"] = json!(99)),
            Cause::InvalidValue,
        ),
        (
            "/root/slot",
            mutate(&value, i, |row| {
                row["root"]["slot"] = json!({"kind":"holds","formula_ordinal":0})
            }),
            Cause::InvalidValue,
        ),
        (
            "/application",
            mutate(&value, i, |row| {
                row["application"]["package"] = json!("foreign")
            }),
            Cause::InvalidValue,
        ),
        (
            "/occurrence",
            mutate(&value, i, |row| row["occurrence"]["ordinal"] = json!(99)),
            Cause::InvalidValue,
        ),
        (
            "/region",
            mutate(&value, i, |row| row["region"]["end"] = json!(136)),
            Cause::InvalidValue,
        ),
        (
            "/term_ordinal",
            mutate(&value, i, |row| row["term_ordinal"] = json!(1)),
            Cause::InvalidValue,
        ),
        (
            "/location/up",
            mutate(&value, i, |row| row["location"]["up"] = json!(1)),
            Cause::InvalidValue,
        ),
    ] {
        refusal(&changed, Code::InvalidPackage, Some(cause), &at(suffix));
    }
    let j = i + 1;
    let nonleast = mutate(&value, j, |row| {
        row["location"] = json!({"up":2,"down":[8,3]})
    });
    refusal(
        &nonleast,
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        &format!("/checked_term_data/use_locations/{j}/location/up"),
    );
    let mut duplicate = value.clone();
    let row = rows(&value)[i].clone();
    duplicate["checked_term_data"]["use_locations"]
        .as_array_mut()
        .unwrap()
        .insert(i + 1, row);
    refusal(
        &duplicate,
        Code::InvalidPackage,
        Some(Cause::ConflictingDefinition),
        &format!("/checked_term_data/use_locations/{}", i + 1),
    );
    for whole in [false, true] {
        let mut absent = value.clone();
        if whole {
            absent.as_object_mut().unwrap().remove("checked_term_data");
        } else {
            absent["checked_term_data"]
                .as_object_mut()
                .unwrap()
                .remove("use_locations");
        }
        refusal(
            &absent,
            Code::InvalidPackage,
            Some(Cause::InvalidValue),
            "/checked_term_data/use_locations",
        );
    }
    let mut missing = value.clone();
    missing["checked_term_data"]["use_locations"]
        .as_array_mut()
        .unwrap()
        .remove(j);
    refusal(
        &missing,
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        "/checked_term_data/use_locations",
    );
    let mut gap = value.clone();
    gap["checked_term_data"]["use_locations"]
        .as_array_mut()
        .unwrap()
        .remove(i);
    refusal(
        &gap,
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        &format!("/checked_term_data/use_locations/{i}/location/up"),
    );
    gap["checked_term_data"]["use_locations"][i]["location"] = json!({"up":0,"down":[8,3]});
    refusal(
        &gap,
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        "/checked_term_data/use_locations",
    );
    let mut descending = value.clone();
    descending["checked_term_data"]["use_locations"]
        .as_array_mut()
        .unwrap()
        .swap(i, j);
    descending["checked_term_data"]["use_locations"][i]["location"] = json!({"up":0,"down":[1]});
    refusal(
        &descending,
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        &format!("/checked_term_data/use_locations/{j}"),
    );
    let first = rows(&value)
        .iter()
        .position(|row| row["root"]["slot"]["kind"] == "formula" && row["visit"] == 0)
        .unwrap();
    let reached = mutate(&value, first, |row| {
        for member in ["application", "occurrence", "region"] {
            row[member] = rows(&value)[i][member].clone();
        }
    });
    refusal(
        &reached,
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        &format!("/checked_term_data/use_locations/{first}/application"),
    );
    let mut outside = value.clone();
    let region = json!({"source":value["lock"]["sources"][0],"start":201,"end":210});
    let selected = &rows(&value)[i];
    outside["source_map"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|entry| {
            entry["node_id"] == selected["application"]
                && entry["role"] == "expression"
                && entry["ordinal"] == selected["occurrence"]["ordinal"]
        })
        .unwrap()["regions"]
        .as_array_mut()
        .unwrap()
        .push(region.clone());
    outside["checked_term_data"]["use_locations"][i]["region"] = region;
    refusal(
        &outside,
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        &format!("/checked_term_data/use_locations/{i}/region"),
    );
    let mut excess = value.clone();
    excess["checked_term_data"]["use_locations"][j]["visit"] = json!(99);
    refusal(
        &excess,
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        &format!("/checked_term_data/use_locations/{j}/visit"),
    );
}

#[test]
#[trace("TC-495", "FR-038-AC-656")]
fn tc495_closed_slot_and_row_grammar_rejects_missing_extra_and_unsafe_members() {
    let value = repeated_formula();
    let i = 0;
    let base = "/checked_term_data/use_locations/0";
    for (suffix, changed) in [
        (
            "/root/slot/kind",
            mutate(&value, i, |row| {
                row["root"]["slot"]["kind"] = json!("unknown")
            }),
        ),
        (
            "/visit",
            mutate(&value, i, |row| {
                row["visit"] = json!(9_007_199_254_740_992_u64)
            }),
        ),
        (
            "/term_ordinal",
            mutate(&value, i, |row| {
                row["term_ordinal"] = json!(9_007_199_254_740_992_u64)
            }),
        ),
        (
            "/occurrence/role",
            mutate(&value, i, |row| row["occurrence"]["role"] = json!("claim")),
        ),
        (
            "/location/up",
            mutate(&value, i, |row| {
                row["location"]["up"] = json!(9_007_199_254_740_992_u64)
            }),
        ),
        ("/extra", mutate(&value, i, |row| row["extra"] = json!(0))),
    ] {
        refusal(
            &changed,
            Code::MalformedWire,
            None,
            &format!("{base}{suffix}"),
        );
    }
    for field in [
        "visit",
        "region",
        "application",
        "root",
        "occurrence",
        "term_ordinal",
        "location",
    ] {
        let changed = mutate(&value, i, |row| {
            row.as_object_mut().unwrap().remove(field);
        });
        refusal(
            &changed,
            Code::MalformedWire,
            None,
            &format!("{base}/{field}"),
        );
    }
    for field in ["up", "down"] {
        let changed = mutate(&value, i, |row| {
            row["location"].as_object_mut().unwrap().remove(field);
        });
        refusal(
            &changed,
            Code::MalformedWire,
            None,
            &format!("{base}/location/{field}"),
        );
    }
    let mut null = value.clone();
    null["checked_term_data"]["use_locations"] = Value::Null;
    refusal(
        &null,
        Code::MalformedWire,
        None,
        "/checked_term_data/use_locations",
    );
    let slots = [
        CheckedUseLocationSlot::Formula,
        CheckedUseLocationSlot::Holds { formula_ordinal: 0 },
        CheckedUseLocationSlot::ActivationGuard,
        CheckedUseLocationSlot::Capture { index: 0 },
        CheckedUseLocationSlot::AggregatePredicate { formula_ordinal: 0 },
        CheckedUseLocationSlot::AggregateValue { formula_ordinal: 0 },
        CheckedUseLocationSlot::AggregateFilter { formula_ordinal: 0 },
        CheckedUseLocationSlot::AggregateThreshold { formula_ordinal: 0 },
        CheckedUseLocationSlot::StateCondition,
        CheckedUseLocationSlot::HyperMatch { index: 0 },
        CheckedUseLocationSlot::HyperBody,
    ];
    for slot in slots {
        let encoded = serde_json::to_value(slot).unwrap();
        assert_eq!(
            serde_json::from_value::<CheckedUseLocationSlot>(encoded.clone()).unwrap(),
            slot
        );
        let mut extra = encoded.clone();
        extra["extra"] = json!(0);
        assert!(serde_json::from_value::<CheckedUseLocationSlot>(extra).is_err());
        let mut missing = encoded;
        missing.as_object_mut().unwrap().remove("kind");
        assert!(serde_json::from_value::<CheckedUseLocationSlot>(missing).is_err());
    }
}

#[test]
#[trace("TC-495", "FR-038-AC-659")]
fn tc495_lending_cursor_exact_work_one_short_fuses_and_drop_restart_preserves_facts() {
    let value = repeated_formula();
    let package = admitted(&value);
    let root = formula_root(&value);
    assert!(matches!(
        package.use_locations(&root, 0),
        Err(CheckedUseLocationReadError::WorkExhausted {
            limit: 0,
            consumed: 1,
            locus: filament_contract_model::CheckedUseLocationLocus::Root,
        })
    ));
    let first_row = rows(&value)
        .iter()
        .position(|row| row["root"] == serde_json::to_value(&root).unwrap())
        .unwrap();
    let mut first = package.use_locations(&root, u64::MAX).unwrap();
    assert_eq!(first.next_location().unwrap().unwrap().row.visit, 0);
    let first_paid = first.consumed_work();
    let mut first_short = package.use_locations(&root, first_paid - 1).unwrap();
    assert!(matches!(
        first_short.next_location(),
        Err(CheckedUseLocationReadError::WorkExhausted { limit, consumed, locus })
            if limit == first_paid - 1 && consumed == first_paid
                && locus == filament_contract_model::CheckedUseLocationLocus::Path(first_row)
    ));
    assert!(first_short.next_location().unwrap().is_none());
    let mut ample = package.use_locations(&root, u64::MAX).unwrap();
    let mut count = 0;
    while ample.next_location().unwrap().is_some() {
        count += 1;
    }
    let exact = ample.consumed_work();
    assert_eq!(count, 3);
    let mut cursor = package.use_locations(&root, exact).unwrap();
    let mut seen = 0;
    while cursor.next_location().unwrap().is_some() {
        seen += 1;
    }
    assert_eq!(seen, 3);
    assert_eq!(cursor.consumed_work(), exact);
    let mut short = package.use_locations(&root, exact - 1).unwrap();
    loop {
        match short.next_location() {
            Ok(Some(_)) => {}
            Err(CheckedUseLocationReadError::WorkExhausted {
                limit,
                consumed,
                locus,
            }) => {
                assert_eq!(limit, exact - 1);
                assert_eq!(consumed, exact);
                assert_eq!(
                    locus,
                    filament_contract_model::CheckedUseLocationLocus::Root
                );
                break;
            }
            other => panic!("must exhaust at first unpaid step: {other:?}"),
        }
    }
    assert!(short.next_location().unwrap().is_none());
    let before = package.checked_term_data().unwrap().clone();
    let mut cancelled = package.use_locations(&root, u64::MAX).unwrap();
    assert!(cancelled.next_location().unwrap().is_some());
    drop(cancelled);
    let mut restarted = package.use_locations(&root, u64::MAX).unwrap();
    assert_eq!(restarted.next_location().unwrap().unwrap().row.visit, 0);
    assert_eq!(package.checked_term_data().unwrap(), &before);
}

fn setup_failure(
    package: &CheckedPackageV2,
    root: &CheckedUseLocationRoot,
    limit: u64,
) -> CheckedUseLocationSetupError {
    match package.use_locations_with_work(root, limit) {
        Err(failure) => failure,
        Ok(_) => panic!("setup unexpectedly succeeded at work limit {limit}"),
    }
}

#[test]
#[trace("FR-038-AC-660")]
fn tc495_setup_multiunit_denial_retains_paid_prefix_and_original_error() {
    let value = repeated_formula();
    let package = admitted(&value);
    let root = formula_root(&value);
    // Each previous attempted amount is an independent admission boundary:
    // at that exact limit the previously denied operation becomes payable.
    let mut boundary = 0;
    for _ in 0..100 {
        let failure = setup_failure(&package, &root, boundary);
        assert_eq!(failure.consumed_work, boundary);
        let CheckedUseLocationReadError::WorkExhausted {
            consumed, locus, ..
        } = failure.error
        else {
            panic!("expected setup work denial: {failure:?}");
        };
        assert!(consumed > boundary);
        if consumed > boundary + 1 {
            let limit = consumed - 1;
            let denied = setup_failure(&package, &root, limit);
            assert_eq!(denied.consumed_work, boundary);
            assert!(denied.consumed_work < limit);
            assert_eq!(
                denied.error,
                CheckedUseLocationReadError::WorkExhausted {
                    limit,
                    consumed,
                    locus
                }
            );
            assert_eq!(
                package.use_locations(&root, limit).err(),
                Some(denied.error)
            );
            return;
        }
        boundary = consumed;
    }
    panic!("fixture must encounter a multi-unit setup operation");
}

// Find the minimum allowance that reaches a non-budget error using only the
// original factory. This oracle does not read the new paid-work report or tariff.
fn minimum_setup_failure_work(
    package: &CheckedPackageV2,
    root: &CheckedUseLocationRoot,
    expected: CheckedUseLocationReadError,
) -> u64 {
    let reaches_error = |limit| match package.use_locations(root, limit) {
        Err(error) if error == expected => true,
        Err(CheckedUseLocationReadError::WorkExhausted { .. }) => false,
        Err(other) => panic!("unexpected setup error: {other:?}"),
        Ok(_) => panic!("missing setup must fail"),
    };
    let mut high = 1_u64;
    while !reaches_error(high) {
        high = high.checked_mul(2).expect("finite fixture setup work");
    }
    let mut low = 0;
    while low + 1 < high {
        let middle = low + (high - low) / 2;
        if reaches_error(middle) {
            high = middle;
        } else {
            low = middle;
        }
    }
    high
}

#[test]
#[trace("FR-038-AC-660")]
fn tc495_setup_nonbudget_failures_report_independently_paid_work() {
    let value = repeated_formula();
    let package = admitted(&value);
    let mut root = formula_root(&value);
    root.occurrence = u64::MAX;
    let unavailable = admitted(&v2_nominal());
    for (package, error) in [
        (package.as_ref(), CheckedUseLocationReadError::MissingRoot),
        (
            unavailable.as_ref(),
            CheckedUseLocationReadError::Unavailable,
        ),
    ] {
        let paid = minimum_setup_failure_work(package, &root, error);
        assert!(paid > 0);
        for limit in [paid, u64::MAX] {
            let failure = setup_failure(package, &root, limit);
            assert_eq!(failure.error, error);
            assert_eq!(failure.consumed_work, paid);
            assert_eq!(
                std::error::Error::source(&failure).unwrap().to_string(),
                error.to_string()
            );
        }
        assert!(matches!(
            setup_failure(package, &root, paid - 1).error,
            CheckedUseLocationReadError::WorkExhausted { .. }
        ));
    }
}

#[test]
#[trace("FR-038-AC-657", "FR-038-AC-659", "FR-038-AC-660")]
fn tc495_work_reporting_factory_preserves_lending_paid_work_and_fused_denial() {
    let value = repeated_formula();
    let package = admitted(&value);
    let root = formula_root(&value);
    let mut original = package.use_locations(&root, u64::MAX).unwrap();
    let mut reporting = package.use_locations_with_work(&root, u64::MAX).unwrap();
    assert_eq!(reporting.consumed_work(), original.consumed_work());
    let mut first_paid = None;
    let mut count = 0;
    loop {
        match (
            original.next_location().unwrap(),
            reporting.next_location().unwrap(),
        ) {
            (Some(expected), Some(actual)) => {
                assert_eq!(actual.row, expected.row);
                assert_eq!(actual.path, expected.path);
                count += 1;
            }
            (None, None) => break,
            _ => panic!("factories must lend the same visits"),
        }
        assert_eq!(reporting.consumed_work(), original.consumed_work());
        first_paid.get_or_insert(original.consumed_work());
    }
    assert_eq!(count, 3);
    assert_eq!(reporting.consumed_work(), original.consumed_work());
    let limit = first_paid.unwrap() - 1;
    let mut original = package.use_locations(&root, limit).unwrap();
    let mut reporting = package.use_locations_with_work(&root, limit).unwrap();
    let expected = original.next_location().unwrap_err();
    assert!(matches!(
        expected,
        CheckedUseLocationReadError::WorkExhausted { .. }
    ));
    assert_eq!(reporting.next_location().unwrap_err(), expected);
    assert_eq!(reporting.consumed_work(), original.consumed_work());
    let paid = reporting.consumed_work();
    assert!(reporting.next_location().unwrap().is_none());
    assert!(reporting.next_location().unwrap().is_none());
    assert_eq!(reporting.consumed_work(), paid);
}

pub(super) fn boolean_expression(
    value: &mut Value,
    identity: &str,
    arguments: Vec<Value>,
) -> Value {
    let boolean = value["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == "boolean")
        .unwrap()["node_id"]
        .clone();
    let form = if arguments.len() == 1 {
        "unary"
    } else {
        "binary"
    };
    let body = json!({"term":"application","operator":form,"operation":{"identity":identity,"laws":[],"mode":null,"member":null,"leaves":[]},"result_type":boolean,"arguments":arguments});
    let label = format!(
        "use-expression-{}",
        value["semantic_graph"]["nodes"].as_array().unwrap().len()
    );
    let mut node =
        crate::checked_package_v2_temporal::node_with_key(&label, "expression", form, body);
    node["semantic_type"] = boolean;
    node["occurrences"] = json!([{"role":"expression","ordinal":0}]);
    let id = node["node_id"].clone();
    value["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(node);
    id
}

#[test]
#[trace("TC-495", "FR-038-AC-657", "FR-038-AC-658")]
fn tc495_repeated_expression_edges_have_distinct_visits_and_per_occurrence_ordinals() {
    let mut value = v2_all_families();
    let boolean = value["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["semantic_form"] == "boolean")
        .unwrap()["node_id"]
        .clone();
    let child = boolean_expression(
        &mut value,
        "filament.op.boolean.not",
        vec![json!({"term":"literal","type":boolean,"value_kind":"boolean","value":true})],
    );
    let outer = boolean_expression(
        &mut value,
        "filament.op.boolean.and",
        vec![
            json!({"term":"reference","target":child}),
            json!({"term":"reference","target":child}),
        ],
    );
    value["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.temporal.holds")
        .unwrap()["body"]["arguments"][0] = json!({"term":"reference","target":outer});
    settle(&mut value);
    let package = admitted(&value);
    let data = package
        .checked_term_data()
        .unwrap()
        .use_locations
        .as_ref()
        .unwrap();
    let root = data
        .iter()
        .find(|row| matches!(row.root.slot, CheckedUseLocationSlot::Holds { .. }))
        .unwrap()
        .root
        .clone();
    let mut cursor = package.use_locations(&root, u64::MAX).unwrap();
    let mut got = Vec::new();
    while let Some(view) = cursor.next_location().unwrap() {
        got.push((
            view.row.visit,
            view.row.application.clone(),
            view.row.occurrence.ordinal,
            view.row.term_ordinal,
        ));
    }
    assert_eq!(got.len(), 3);
    assert_eq!(got[1].1, got[2].1);
    assert_eq!(got[1].2, got[2].2);
    assert_eq!((got[1].0, got[1].3), (1, 0));
    assert_eq!((got[2].0, got[2].3), (2, 1));
    let i = rows(&value)
        .iter()
        .position(|row| row["root"]["slot"]["kind"] == "holds" && row["visit"] == 2)
        .unwrap();
    let duplicate = mutate(&value, i, |row| row["term_ordinal"] = json!(0));
    refusal(
        &duplicate,
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        &format!("/checked_term_data/use_locations/{i}/term_ordinal"),
    );
}

#[test]
#[trace("TC-495", "FR-038-AC-659")]
fn tc495_a_deep_expression_walk_is_iterative_and_keeps_only_its_current_path() {
    let mut value = v2_all_families();
    let boolean = value["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["semantic_form"] == "boolean")
        .unwrap()["node_id"]
        .clone();
    let mut start = json!({"term":"literal","type":boolean,"value_kind":"boolean","value":true});
    for _ in 0..256 {
        let id = boolean_expression(&mut value, "filament.op.boolean.not", vec![start]);
        start = json!({"term":"reference","target":id});
    }
    value["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.temporal.holds")
        .unwrap()["body"]["arguments"][0] = start;
    settle(&mut value);
    let package = admitted(&value);
    let root: CheckedUseLocationRoot = serde_json::from_value(
        rows(&value)
            .iter()
            .find(|row| row["root"]["slot"]["kind"] == "holds")
            .unwrap()["root"]
            .clone(),
    )
    .unwrap();
    let mut cursor = package.use_locations(&root, u64::MAX).unwrap();
    let mut count = 0;
    while let Some(view) = cursor.next_location().unwrap() {
        assert!(view.path.is_empty());
        assert_eq!(view.row.visit, count);
        count += 1;
    }
    assert_eq!(count, 256);
}

#[test]
#[trace("TC-495", "FR-038-AC-659")]
fn tc495_strict_admission_exact_work_and_one_short_return_no_partial_package() {
    let value = repeated_formula();
    let bytes = canonical(&value);
    let evidence = evidence_for(&value);
    let mut limits = CheckedPackageReadLimits::bounded();
    let mut low = 0;
    let mut high = limits.work;
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        limits.work = mid;
        match CheckedPackageV2::read(&bytes, limits, &evidence) {
            CheckedPackageV2ReadResult::Admitted(_) => high = mid,
            CheckedPackageV2ReadResult::Incomplete(_) => low = mid,
            other => panic!("only finite work may stop this valid package: {other:?}"),
        }
    }
    limits.work = high;
    assert!(matches!(
        CheckedPackageV2::read(&bytes, limits, &evidence),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    limits.work = high - 1;
    let CheckedPackageV2ReadResult::Incomplete(stop) =
        CheckedPackageV2::read(&bytes, limits, &evidence)
    else {
        panic!("one short must return no admitted package")
    };
    assert_eq!(
        stop.limit_kind,
        filament_contract_model::CheckedPackageLimit::Work
    );
    assert_eq!(stop.limit, high - 1);
    assert_eq!(stop.consumed, high);
    // The fixture selects one model. Its final owner visit is the last
    // successful work request after checked-term-data admission.
    let model_root = value["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .position(|node| node["owner"]["kind"] == "model_root")
        .unwrap();
    assert_eq!(
        stop.path.as_ref().unwrap().as_str(),
        format!("/semantic_graph/nodes/{model_root}/owner")
    );
}

#[test]
#[trace("TC-495", "FR-038-AC-657")]
fn tc495_two_claim_occurrences_keep_their_separate_selected_expression_facts() {
    let mut value = repeated_formula();
    let root = formula_root(&value);
    let declaration = serde_json::to_value(&root.declaration).unwrap();
    value["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|node| node["node_id"] == declaration)
        .unwrap()["occurrences"]
        .as_array_mut()
        .unwrap()
        .push(json!({"role":"claim","ordinal":1}));
    let mut source = value["source_map"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["node_id"] == declaration && entry["role"] == "claim")
        .unwrap()
        .clone();
    source["ordinal"] = json!(1);
    value["source_map"].as_array_mut().unwrap().push(source);
    let mut name = value["temporal_clause_names"][0].clone();
    name["occurrence"] = json!(1);
    name["name"] = json!("SecondClaim");
    value["temporal_clause_names"]
        .as_array_mut()
        .unwrap()
        .push(name);
    let mut clock = value["temporal_bindings"][0].clone();
    clock["occurrence"] = json!(1);
    value["temporal_bindings"]
        .as_array_mut()
        .unwrap()
        .push(clock);
    let source = value["lock"]["sources"][0].clone();
    let mut extra = rows(&value)
        .iter()
        .filter(|row| row["root"]["declaration"] == declaration)
        .cloned()
        .collect::<Vec<_>>();
    for row in &mut extra {
        row["root"]["occurrence"] = json!(1);
        if row["visit"] == 1 {
            row["occurrence"]["ordinal"] = json!(0);
            row["region"] = json!({"source":source,"start":100,"end":105});
        } else if row["visit"] == 2 {
            row["occurrence"]["ordinal"] = json!(1);
            row["region"] = json!({"source":source,"start":120,"end":125});
        }
    }
    value["checked_term_data"]["use_locations"]
        .as_array_mut()
        .unwrap()
        .extend(extra);
    let package = admitted(&value);
    for (occurrence, expected) in [(0, vec![1, 0]), (1, vec![0, 1])] {
        let root = CheckedUseLocationRoot {
            occurrence,
            ..root.clone()
        };
        let mut cursor = package.use_locations(&root, u64::MAX).unwrap();
        let mut selected = Vec::new();
        while let Some(view) = cursor.next_location().unwrap() {
            if view.row.visit > 0 {
                selected.push(view.row.occurrence.ordinal);
            }
        }
        assert_eq!(selected, expected);
    }
}
