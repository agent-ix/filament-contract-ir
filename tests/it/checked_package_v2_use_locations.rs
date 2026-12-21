// SPDX-License-Identifier: AGPL-3.0-or-later
//! Exact consuming-use association and bounded lending-reader contracts.

use crate::support::checked_package::{
    canonical, evidence_for, rebuild_complete_source_map, rebuild_use_locations, refresh_identity,
    settle, v2_all_families, v2_nominal,
};
use filament_contract_model::{
    CheckedKeyOrdinal, CheckedPackageReadLimits, CheckedPackageRefusalCause as Cause,
    CheckedPackageRefusalCode as Code, CheckedPackageV2, CheckedPackageV2ReadResult,
    CheckedUseLocationLocus as Locus, CheckedUseLocationReadError, CheckedUseLocationRoot,
    CheckedUseLocationSlot, NativeJoinBudget,
};
use filament_exact::{CancelCause, PhysicalStop, Stop};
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
/// A context admitting `visits` discrete visits over ample live storage.
fn limited(visits: u64) -> NativeJoinBudget {
    NativeJoinBudget::new(visits, 1 << 24)
}
/// Reads every location of `root` under `budget`, returning each row's visit.
fn drain(
    package: &CheckedPackageV2,
    root: &CheckedUseLocationRoot,
    budget: &mut NativeJoinBudget,
) -> Result<Vec<u64>, CheckedUseLocationReadError> {
    let mut cursor = package.use_locations_with_budget(root, budget)?;
    let mut visits = Vec::new();
    while let Some(view) = cursor.next_location()? {
        visits.push(view.row.visit);
    }
    Ok(visits)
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
    let mut budget = NativeJoinBudget::unlimited();
    let mut cursor = package
        .use_locations_with_budget(&root, &mut budget)
        .unwrap();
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
        CheckedUseLocationSlot::TemporalInterval { formula_ordinal: 0 },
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
fn tc495_lending_cursor_exact_visits_one_short_fuses_and_drop_restart_preserves_facts() {
    let value = repeated_formula();
    let package = admitted(&value);
    let root = formula_root(&value);
    assert!(matches!(
        package.use_locations_with_budget(&root, &mut limited(0)),
        Err(CheckedUseLocationReadError::VisitLimit { locus: Locus::Root })
    ));
    let first_row = rows(&value)
        .iter()
        .position(|row| row["root"] == serde_json::to_value(&root).unwrap())
        .unwrap();
    let mut measured = NativeJoinBudget::unlimited();
    {
        let mut first = package
            .use_locations_with_budget(&root, &mut measured)
            .unwrap();
        assert_eq!(first.next_location().unwrap().unwrap().row.visit, 0);
    }
    let first_paid = measured.visits();
    let mut first_limit = limited(first_paid - 1);
    {
        let mut first_short = package
            .use_locations_with_budget(&root, &mut first_limit)
            .unwrap();
        assert!(matches!(
            first_short.next_location(),
            Err(CheckedUseLocationReadError::VisitLimit { locus })
                if locus == Locus::Path(first_row)
        ));
        assert!(first_short.next_location().unwrap().is_none());
    }
    assert!(first_limit.visits() < first_paid);
    assert_eq!(
        first_limit.visit_denial().map(|denial| denial.visits),
        Some(1)
    );

    let mut ample = NativeJoinBudget::unlimited();
    let count = drain(&package, &root, &mut ample).unwrap().len();
    let exact = ample.visits();
    assert_eq!(count, 3);
    let mut at_limit = limited(exact);
    assert_eq!(drain(&package, &root, &mut at_limit).unwrap().len(), 3);
    assert_eq!(at_limit.visits(), exact);
    assert_eq!(at_limit.visit_denial(), None);

    let mut one_short = limited(exact - 1);
    {
        let mut short = package
            .use_locations_with_budget(&root, &mut one_short)
            .unwrap();
        loop {
            match short.next_location() {
                Ok(Some(_)) => {}
                Err(CheckedUseLocationReadError::VisitLimit { locus }) => {
                    assert_eq!(locus, Locus::Root);
                    break;
                }
                other => panic!("must stop at the first refused step: {other:?}"),
            }
        }
        assert!(short.next_location().unwrap().is_none());
    }
    assert_eq!(one_short.visits(), exact - 1);
    assert!(one_short.visits() <= one_short.visit_limit());

    let before = package.checked_term_data().unwrap().clone();
    let mut abandoned = NativeJoinBudget::unlimited();
    let mut cancelled = package
        .use_locations_with_budget(&root, &mut abandoned)
        .unwrap();
    assert!(cancelled.next_location().unwrap().is_some());
    drop(cancelled);
    let mut restart = NativeJoinBudget::unlimited();
    let mut restarted = package
        .use_locations_with_budget(&root, &mut restart)
        .unwrap();
    assert_eq!(restarted.next_location().unwrap().unwrap().row.visit, 0);
    assert_eq!(package.checked_term_data().unwrap(), &before);
}

#[test]
#[trace("TC-495", "FR-038-AC-659", "FR-038-AC-678")]
fn tc495_lending_cursor_leases_path_storage_and_stops_on_cancellation_or_storage_bound() {
    let value = repeated_formula();
    let package = admitted(&value);
    let root = formula_root(&value);
    let run = |bound: u64| -> Result<(usize, bool), CheckedUseLocationReadError> {
        let mut budget = NativeJoinBudget::new(u64::MAX, bound);
        let owner = budget.storage().clone();
        let outcome = (|| -> Result<(usize, bool), CheckedUseLocationReadError> {
            let mut cursor = package.use_locations_with_budget(&root, &mut budget)?;
            let (mut rows, mut leased) = (0, false);
            while let Some(view) = cursor.next_location()? {
                rows += 1;
                leased |= !view.path.is_empty() && owner.live() > 0;
            }
            Ok((rows, leased))
        })();
        assert_eq!(
            owner.live(),
            0,
            "a finished or dropped cursor holds nothing"
        );
        outcome
    };
    let (rows, leased) = run(1 << 24).unwrap();
    assert_eq!(rows, 3);
    assert!(leased, "the rebuilt path is leased while it is lent");

    // The least storage bound that admits the whole read.
    let (mut low, mut high) = (0, 1_u64 << 24);
    while low + 1 < high {
        let middle = low + (high - low) / 2;
        if run(middle).is_ok() {
            high = middle;
        } else {
            low = middle;
        }
    }
    assert!(high > 0);
    assert_eq!(run(high).unwrap().0, 3);
    assert!(matches!(
        run(high - 1),
        Err(CheckedUseLocationReadError::Stopped(Stop::Physical(
            PhysicalStop::WorkspaceLimit { .. }
        )))
    ));

    let mut budget = NativeJoinBudget::new(u64::MAX, 1 << 24);
    let owner = budget.storage().clone();
    budget.bounds().cancel().cancel(CancelCause::Deadline);
    assert!(matches!(
        package.use_locations_with_budget(&root, &mut budget),
        Err(CheckedUseLocationReadError::Stopped(Stop::Cancelled {
            cause: CancelCause::Deadline
        }))
    ));
    assert_eq!(owner.live(), 0);

    let mut budget = NativeJoinBudget::new(u64::MAX, 1 << 24);
    let owner = budget.storage().clone();
    let bounds = budget.bounds().clone();
    {
        let mut cursor = package
            .use_locations_with_budget(&root, &mut budget)
            .unwrap();
        assert!(cursor.next_location().unwrap().is_some());
        bounds.cancel().cancel(CancelCause::Deadline);
        assert!(matches!(
            cursor.next_location(),
            Err(CheckedUseLocationReadError::Stopped(Stop::Cancelled { .. }))
        ));
        assert_eq!(owner.live(), 0, "the stopped cursor returns its leases");
        assert!(cursor.next_location().unwrap().is_none());
    }
}

/// The visits that `root`'s setup needs: the least visit limit at which the
/// cursor, or its typed non-limit failure, is reached.
fn setup_visits(package: &CheckedPackageV2, root: &CheckedUseLocationRoot) -> u64 {
    let mut high = 1_u64;
    while matches!(
        package
            .use_locations_with_budget(root, &mut limited(high))
            .err(),
        Some(CheckedUseLocationReadError::VisitLimit { .. })
    ) {
        high = high.checked_mul(2).expect("finite fixture setup visits");
    }
    let mut low = 0;
    while low + 1 < high {
        let middle = low + (high - low) / 2;
        if matches!(
            package
                .use_locations_with_budget(root, &mut limited(middle))
                .err(),
            Some(CheckedUseLocationReadError::VisitLimit { .. })
        ) {
            low = middle;
        } else {
            high = middle;
        }
    }
    high
}

#[test]
#[trace("FR-038-AC-660")]
fn tc495_setup_visit_denial_admits_the_prefix_and_names_the_refused_step() {
    let value = repeated_formula();
    let package = admitted(&value);
    let root = formula_root(&value);
    let needed = setup_visits(&package, &root);
    assert!(needed > 1, "setup is several discrete steps");
    for limit in 0..needed {
        let mut bounded = limited(limit);
        let error = package
            .use_locations_with_budget(&root, &mut bounded)
            .err()
            .expect("setup below its need is refused");
        assert!(matches!(
            error,
            CheckedUseLocationReadError::VisitLimit { .. }
        ));
        assert_eq!(bounded.visits(), limit, "every admitted step is kept");
        assert_eq!(
            bounded.visit_denial().map(|denial| denial.visits),
            Some(1),
            "the refused step is one visit"
        );
        assert!(bounded.denial_locus().is_some());
        assert_eq!(
            package
                .use_locations_with_budget(&root, &mut limited(limit))
                .err(),
            Some(error),
            "the same limit refuses at the same step"
        );
    }
    let mut enough = limited(needed);
    assert!(package
        .use_locations_with_budget(&root, &mut enough)
        .is_ok());
    assert_eq!(enough.visits(), needed);
}

#[test]
#[trace("FR-038-AC-660")]
fn tc495_setup_nonbudget_failures_are_typed_and_independent_of_the_visit_limit() {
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
        let needed = setup_visits(package, &root);
        assert!(needed > 0);
        for limit in [needed, u64::MAX] {
            let mut bounded = limited(limit);
            assert_eq!(
                package.use_locations_with_budget(&root, &mut bounded).err(),
                Some(error.clone())
            );
            assert_eq!(bounded.visits(), needed);
            assert_eq!(bounded.visit_denial(), None);
        }
        assert!(matches!(
            package
                .use_locations_with_budget(&root, &mut limited(needed - 1))
                .err(),
            Some(CheckedUseLocationReadError::VisitLimit { .. })
        ));
    }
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
    let mut budget = NativeJoinBudget::unlimited();
    let mut cursor = package
        .use_locations_with_budget(&root, &mut budget)
        .unwrap();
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
    let mut budget = NativeJoinBudget::unlimited();
    let mut cursor = package
        .use_locations_with_budget(&root, &mut budget)
        .unwrap();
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
        let mut budget = NativeJoinBudget::unlimited();
        let mut cursor = package
            .use_locations_with_budget(&root, &mut budget)
            .unwrap();
        let mut selected = Vec::new();
        while let Some(view) = cursor.next_location().unwrap() {
            if view.row.visit > 0 {
                selected.push(view.row.occurrence.ordinal);
            }
        }
        assert_eq!(selected, expected);
    }
}

fn interval_row(value: &Value) -> usize {
    rows(value)
        .iter()
        .position(|row| row["root"]["slot"]["kind"] == "temporal_interval")
        .expect("authored interval row")
}
fn interval_source(value: &Value, row: usize) -> usize {
    value["source_map"]
        .as_array()
        .unwrap()
        .iter()
        .position(|entry| {
            entry["node_id"] == rows(value)[row]["application"]
                && entry["role"] == rows(value)[row]["occurrence"]["role"]
                && entry["ordinal"] == rows(value)[row]["occurrence"]["ordinal"]
        })
        .unwrap()
}

#[test]
#[trace(
    "TC-495",
    "FR-038-AC-677",
    "FR-038-AC-678",
    "FSpec-FR-322-AC-662",
    "FSpec-FR-322-AC-664",
    "FSpec-FR-322-AC-666"
)]
fn tc495_interval_lends_original_pair_outside_identity_with_exact_and_one_short_visits() {
    let value = v2_all_families();
    let i = interval_row(&value);
    let j = interval_source(&value, i);
    let root: CheckedUseLocationRoot =
        serde_json::from_value(rows(&value)[i]["root"].clone()).unwrap();
    let package = admitted(&value);
    let mut setup_only = NativeJoinBudget::unlimited();
    drop(
        package
            .use_locations_with_budget(&root, &mut setup_only)
            .unwrap(),
    );
    let setup = setup_only.visits();
    let mut measured = NativeJoinBudget::unlimited();
    let pair = {
        let mut cursor = package
            .use_locations_with_budget(&root, &mut measured)
            .unwrap();
        let view = cursor.next_location().unwrap().unwrap();
        let pair = view
            .temporal_interval
            .expect("explicit pair is lent")
            .clone();
        assert_eq!(view.row.region, pair.region);
        assert_ne!(pair.region, pair.operator_region);
        assert_eq!(
            serde_json::to_value(&pair).unwrap(),
            value["source_map"][j]["temporal_intervals"][0]
        );
        assert!(view.path.is_empty());
        pair
    };
    let needed = measured.visits();
    assert!(needed > setup, "the pair's join admits visits of its own");
    let mut at_limit = limited(needed);
    assert_eq!(
        package
            .use_locations_with_budget(&root, &mut at_limit)
            .unwrap()
            .next_location()
            .unwrap()
            .unwrap()
            .temporal_interval
            .unwrap()
            .source_ordinal,
        pair.source_ordinal
    );
    let mut one_short = limited(needed - 1);
    {
        let mut short = package
            .use_locations_with_budget(&root, &mut one_short)
            .unwrap();
        assert!(matches!(
            short.next_location(),
            Err(CheckedUseLocationReadError::VisitLimit { .. })
        ));
        assert!(short.next_location().unwrap().is_none());
    }
    assert!(one_short.visits() >= setup);
    assert!(one_short.visits() <= one_short.visit_limit());
    let mut retry = limited(needed);
    assert_eq!(
        package
            .use_locations_with_budget(&root, &mut retry)
            .unwrap()
            .next_location()
            .unwrap()
            .unwrap()
            .row
            .region,
        pair.region
    );
    let mut changed = value.clone();
    changed["source_map"][j]["temporal_intervals"][0]["source_ordinal"] = json!(777);
    let changed_package = admitted(&changed);
    assert_eq!(package.structural_keys(), changed_package.structural_keys());
    assert_eq!(value["package_id"], changed["package_id"]);
}

#[test]
#[trace("TC-495", "FR-038-AC-677", "FSpec-FR-322-AC-665")]
fn tc495_interval_member_maps_and_rows_refuse_at_the_published_native_loci() {
    let value = v2_all_families();
    let i = interval_row(&value);
    let j = interval_source(&value, i);
    let row_path = format!("/checked_term_data/use_locations/{i}");
    let map_path = format!("/source_map/{j}/temporal_intervals");
    let invalid = |value: &Value, path: &str| {
        refusal(value, Code::InvalidPackage, Some(Cause::InvalidValue), path)
    };
    let mut missing = value.clone();
    missing["checked_term_data"]["use_locations"]
        .as_array_mut()
        .unwrap()
        .remove(i);
    invalid(&missing, "/checked_term_data/use_locations");
    let mut no_pair = value.clone();
    no_pair["source_map"][j]
        .as_object_mut()
        .unwrap()
        .remove("temporal_intervals");
    invalid(&no_pair, &map_path);
    let operator = value["source_map"][j]["temporal_intervals"][0]["operator_region"].clone();
    invalid(
        &mutate(&value, i, |row| row["region"] = operator.clone()),
        &format!("{row_path}/region"),
    );
    invalid(
        &mutate(&value, i, |row| row["visit"] = json!(1)),
        &format!("{row_path}/visit"),
    );
    invalid(
        &mutate(&value, i, |row| {
            row["root"]["slot"]["formula_ordinal"] = json!(999)
        }),
        &format!("{row_path}/root/slot"),
    );
    let mut equal = value.clone();
    equal["source_map"][j]["temporal_intervals"][0]["region"] = operator;
    invalid(&equal, &format!("{map_path}/0/region"));
    let mut duplicate = value.clone();
    duplicate["source_map"][j]["temporal_intervals"]
        .as_array_mut()
        .unwrap()
        .push(value["source_map"][j]["temporal_intervals"][0].clone());
    refusal(
        &duplicate,
        Code::InvalidPackage,
        Some(Cause::ConflictingDefinition),
        &format!("{map_path}/1"),
    );
    let mut nonmember = value.clone();
    nonmember["source_map"][j]["temporal_intervals"][0]["operator_region"]["end"] = json!(99999);
    invalid(&nonmember, &format!("{map_path}/0/operator_region"));
    let mut foreign = value.clone();
    foreign["source_map"][j]["temporal_intervals"][0]["region"]["source"]["identity"] =
        json!("another-source");
    invalid(&foreign, &format!("{map_path}/0/region"));
    let mut ineligible = value.clone();
    let other = ineligible["source_map"]
        .as_array()
        .unwrap()
        .iter()
        .position(|entry| entry["role"] != "expression")
        .unwrap();
    ineligible["source_map"][other]["temporal_intervals"] =
        value["source_map"][j]["temporal_intervals"].clone();
    invalid(
        &ineligible,
        &format!("/source_map/{other}/temporal_intervals"),
    );
    let mut unsafe_ordinal = value.clone();
    unsafe_ordinal["source_map"][j]["temporal_intervals"][0]["source_ordinal"] =
        json!(9_007_199_254_740_992_u64);
    refusal(
        &unsafe_ordinal,
        Code::MalformedWire,
        None,
        &format!("{map_path}/0/source_ordinal"),
    );
    let mut absent = value.clone();
    absent["source_map"][j]["temporal_intervals"][0]
        .as_object_mut()
        .unwrap()
        .remove("source_ordinal");
    refusal(
        &absent,
        Code::MalformedWire,
        None,
        &format!("{map_path}/0/source_ordinal"),
    );
    for field in ["operator_region", "region"] {
        let mut missing = value.clone();
        missing["source_map"][j]["temporal_intervals"][0]
            .as_object_mut()
            .unwrap()
            .remove(field);
        refusal(
            &missing,
            Code::MalformedWire,
            None,
            &format!("{map_path}/0/{field}"),
        );
    }
    let mut extra = value.clone();
    extra["source_map"][j]["temporal_intervals"][0]["extra"] = json!(true);
    refusal(
        &extra,
        Code::MalformedWire,
        None,
        &format!("{map_path}/0/extra"),
    );
    for ordinal in [json!(-1), json!(9_007_199_254_740_992_u64)] {
        let mut malformed = nonmember.clone();
        malformed["source_map"][j]["temporal_intervals"][0]["source_ordinal"] = ordinal;
        refusal(
            &malformed,
            Code::MalformedWire,
            None,
            &format!("{map_path}/0/source_ordinal"),
        );
    }
    for array in [Value::Null, json!([])] {
        let mut malformed = value.clone();
        malformed["source_map"][j]["temporal_intervals"] = array;
        refusal(&malformed, Code::MalformedWire, None, &map_path);
    }
    let missing_coordinate = mutate(&value, i, |row| {
        row["root"]["slot"]
            .as_object_mut()
            .unwrap()
            .remove("formula_ordinal");
    });
    refusal(
        &missing_coordinate,
        Code::MalformedWire,
        None,
        &format!("{row_path}/root/slot/formula_ordinal"),
    );
    let extra_coordinate = mutate(&value, i, |row| row["root"]["slot"]["index"] = json!(0));
    refusal(
        &extra_coordinate,
        Code::MalformedWire,
        None,
        &format!("{row_path}/root/slot/index"),
    );
}

#[test]
#[trace("TC-495", "FR-038-AC-678", "FSpec-FR-322-AC-666")]
fn tc495_interval_cursor_keeps_the_read_prefix_and_stops_on_visit_or_path_storage_limits() {
    use filament_contract_model::CheckedPackageV2BudgetedReadResult as Read;
    let mut value = v2_all_families();
    let i = interval_row(&value);
    value["checked_term_data"]["use_locations"][i]["location"] =
        json!({"up":0,"down":[7,"9007199254740992"]});
    let root: CheckedUseLocationRoot =
        serde_json::from_value(rows(&value)[i]["root"].clone()).unwrap();
    let bytes = canonical(&value);
    let evidence = evidence_for(&value);
    let read = |budget: &mut NativeJoinBudget| {
        let Read::Admitted(package) = CheckedPackageV2::read_with_budget(
            &bytes,
            CheckedPackageReadLimits::bounded(),
            &evidence,
            budget,
        ) else {
            panic!("prefix read must admit")
        };
        package
    };
    let mut measured = NativeJoinBudget::unlimited();
    let owner = measured.storage().clone();
    let package = read(&mut measured);
    let prefix_work = measured.visits();
    let retained = owner.live();
    assert!(
        prefix_work > 0 && retained > 0,
        "the admitted package holds a live lease"
    );
    let pair = {
        let mut cursor = package
            .use_locations_with_budget(&root, &mut measured)
            .unwrap();
        let view = cursor.next_location().unwrap().unwrap();
        assert_eq!(view.path.len(), 2);
        assert!(owner.live() > retained, "the lent path is leased");
        view.temporal_interval.unwrap().clone()
    };
    assert_eq!(owner.live(), retained, "the cursor returns its lease");
    let total_work = measured.visits();
    assert!(total_work > prefix_work);

    // One ledger for the read and the cursor: the read's prefix is unchanged
    // and one visit short stops the interval join.
    for (work, enough) in [(total_work, true), (total_work - 1, false)] {
        let mut budget = NativeJoinBudget::new(work, 1 << 30);
        let package = read(&mut budget);
        assert_eq!(budget.visits(), prefix_work);
        {
            let mut cursor = package
                .use_locations_with_budget(&root, &mut budget)
                .unwrap();
            if enough {
                assert_eq!(
                    cursor.next_location().unwrap().unwrap().temporal_interval,
                    Some(&pair)
                );
            } else {
                assert!(matches!(
                    cursor.next_location(),
                    Err(CheckedUseLocationReadError::VisitLimit { .. })
                ));
                assert!(cursor.next_location().unwrap().is_none());
            }
        }
        if enough {
            assert_eq!(budget.visits(), total_work);
            assert_eq!(budget.visit_denial(), None);
        } else {
            assert!(budget.visits() <= work);
            assert!(budget.denial_locus().is_some());
        }
    }

    // The cursor alone under its own storage owner.
    let attempt = |bound: u64| -> Result<_, CheckedUseLocationReadError> {
        let mut budget = NativeJoinBudget::new(u64::MAX, bound);
        let owner = budget.storage().clone();
        let outcome = (|| -> Result<_, CheckedUseLocationReadError> {
            let mut cursor = package.use_locations_with_budget(&root, &mut budget)?;
            let view = cursor.next_location()?.expect("the interval row");
            Ok(view.temporal_interval.cloned())
        })();
        assert_eq!(owner.live(), 0, "nothing stays leased after the read");
        outcome
    };
    let (mut low, mut high) = (0, 1_u64 << 24);
    while low + 1 < high {
        let middle = low + (high - low) / 2;
        if attempt(middle).is_ok() {
            high = middle;
        } else {
            low = middle;
        }
    }
    assert!(high > 0);
    assert_eq!(attempt(high).unwrap().as_ref(), Some(&pair));
    assert!(matches!(
        attempt(high - 1),
        Err(CheckedUseLocationReadError::Stopped(Stop::Physical(
            PhysicalStop::WorkspaceLimit { .. }
        )))
    ));
}

fn shared_intervals() -> Value {
    let mut value = v2_all_families();
    let nodes = value["semantic_graph"]["nodes"].as_array_mut().unwrap();
    let outer = nodes
        .iter()
        .position(|node| node["body"]["operation"]["identity"] == "filament.op.temporal.eventually")
        .unwrap();
    let mut child = crate::checked_package_v2_temporal::node_with_key(
        "authored-shared-interval",
        "temporal",
        "formula",
        nodes[outer]["body"].clone(),
    );
    child["semantic_type"] = nodes[outer]["semantic_type"].clone();
    child["occurrences"] = json!([{"role":"expression","ordinal":0}]);
    let target = child["node_id"].clone();
    nodes[outer]["body"]["operation"]["identity"] = json!("filament.op.temporal.and");
    nodes[outer]["body"]["operation"]["member"] = Value::Null;
    nodes[outer]["body"]["arguments"] =
        json!([{"term":"reference","target":target},{"term":"reference","target":target}]);
    nodes.push(child);
    settle(&mut value);
    value
}

#[test]
#[trace(
    "TC-495",
    "FR-038-AC-677",
    "FSpec-FR-322-AC-664",
    "FSpec-FR-322-AC-665"
)]
fn tc495_interval_repeated_reaches_retain_site_ordinals_and_distinct_sites_cannot_reuse_them() {
    let mut value = shared_intervals();
    let interval_rows: Vec<_> = rows(&value)
        .iter()
        .enumerate()
        .filter_map(|(i, row)| (row["root"]["slot"]["kind"] == "temporal_interval").then_some(i))
        .collect();
    assert_eq!(interval_rows.len(), 2);
    let i = interval_rows[0];
    let j = interval_source(&value, i);
    let package = admitted(&value);
    let mut got = Vec::new();
    for &i in &interval_rows {
        let root = serde_json::from_value(rows(&value)[i]["root"].clone()).unwrap();
        let mut budget = NativeJoinBudget::unlimited();
        let mut cursor = package
            .use_locations_with_budget(&root, &mut budget)
            .unwrap();
        got.push(
            cursor
                .next_location()
                .unwrap()
                .unwrap()
                .temporal_interval
                .unwrap()
                .source_ordinal,
        );
    }
    assert_eq!(got[0], got[1], "a repeated reach retains one captured site");
    let source = value["lock"]["sources"][0].clone();
    let operators = [
        json!({"source":source,"start":100,"end":110}),
        json!({"source":source,"start":120,"end":130}),
    ];
    let members = [
        json!({"source":source,"start":101,"end":105}),
        json!({"source":source,"start":121,"end":125}),
    ];
    value["source_map"][j]["regions"] = json!(operators);
    value["source_map"][j]["temporal_intervals"] = json!([
        {"operator_region":operators[0],"region":members[0],"source_ordinal":42},
        {"operator_region":operators[1],"region":members[1],"source_ordinal":17}
    ]);
    for name in value["temporal_clause_names"].as_array_mut().unwrap() {
        name["declaration_region"] = json!({"source":source,"start":0,"end":200});
    }
    let target = rows(&value)[i]["application"].clone();
    let mut reach = 0;
    for row in value["checked_term_data"]["use_locations"]
        .as_array_mut()
        .unwrap()
    {
        if row["root"]["slot"]["kind"] == "formula" && row["application"] == target {
            row["region"] = operators[reach].clone();
            reach += 1;
        }
    }
    for (reach, &i) in interval_rows.iter().enumerate() {
        value["checked_term_data"]["use_locations"][i]["region"] = members[reach].clone();
    }
    let distinct = admitted(&value);
    let mut descending = value.clone();
    descending["source_map"][j]["temporal_intervals"]
        .as_array_mut()
        .unwrap()
        .reverse();
    refusal(
        &descending,
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        &format!("/source_map/{j}/temporal_intervals/1"),
    );
    for (reach, &i) in interval_rows.iter().enumerate() {
        let root = serde_json::from_value(rows(&value)[i]["root"].clone()).unwrap();
        let mut budget = NativeJoinBudget::unlimited();
        let mut cursor = distinct
            .use_locations_with_budget(&root, &mut budget)
            .unwrap();
        assert_eq!(
            cursor
                .next_location()
                .unwrap()
                .unwrap()
                .temporal_interval
                .unwrap()
                .source_ordinal,
            [42, 17][reach]
        );
    }
    value["source_map"][j]["temporal_intervals"][1]["source_ordinal"] = json!(42);
    refusal(
        &value,
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        &format!("/source_map/{j}/temporal_intervals/1/source_ordinal"),
    );
}

#[test]
#[trace(
    "TC-495",
    "FR-038-AC-677",
    "FSpec-FR-322-AC-664",
    "FSpec-FR-322-AC-665"
)]
fn tc495_interval_authored_pair_survives_normalized_unbounded_semantics() {
    let mut value = v2_all_families();
    crate::checked_package_v2_temporal::select_profile(
        &mut value,
        crate::checked_package_v2_temporal::INFINITE,
    );
    let i = interval_row(&value);
    let j = interval_source(&value, i);
    let mut capture = value["source_map"][j]["temporal_intervals"][0].clone();
    let outer = value["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.temporal.eventually")
        .unwrap();
    outer["body"]["operation"]["member"]["interval"] = Value::Null;
    settle(&mut value);
    assert!(!rows(&value)
        .iter()
        .any(|row| row["root"]["slot"]["kind"] == "temporal_interval"));
    let formula = rows(&value)
        .iter()
        .find(|row| row["root"]["slot"]["kind"] == "formula" && row["visit"] == 0)
        .unwrap()
        .clone();
    let j = interval_source(
        &value,
        rows(&value).iter().position(|row| row == &formula).unwrap(),
    );
    capture["operator_region"] = formula["region"].clone();
    capture["operator_region"]["end"] = json!(formula["region"]["end"].as_u64().unwrap() + 1);
    value["source_map"][j]["regions"] = json!([capture["operator_region"]]);
    capture["region"] = formula["region"].clone();
    value["source_map"][j]["temporal_intervals"] = json!([capture]);
    for name in value["temporal_clause_names"].as_array_mut().unwrap() {
        name["declaration_region"]["end"] = capture["operator_region"]["end"].clone();
    }
    for row in value["checked_term_data"]["use_locations"]
        .as_array_mut()
        .unwrap()
    {
        if row == &formula {
            row["region"] = capture["operator_region"].clone()
        }
    }
    rebuild_use_locations(&mut value);
    let package = admitted(&value);
    let i = interval_row(&value);
    let root = serde_json::from_value(rows(&value)[i]["root"].clone()).unwrap();
    let mut budget = NativeJoinBudget::unlimited();
    assert!(package
        .use_locations_with_budget(&root, &mut budget)
        .unwrap()
        .next_location()
        .unwrap()
        .unwrap()
        .temporal_interval
        .is_some());
    let mut missing_formula = value.clone();
    missing_formula["checked_term_data"]["use_locations"]
        .as_array_mut()
        .unwrap()
        .retain(|row| !(row["root"]["slot"]["kind"] == "formula" && row["visit"] == 0));
    refusal(
        &missing_formula,
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        "/checked_term_data/use_locations",
    );
    let later = interval_row(&missing_formula);
    let wrong_visit = mutate(&missing_formula, later, |row| row["visit"] = json!(1));
    refusal(
        &wrong_visit,
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        &format!("/checked_term_data/use_locations/{later}/visit"),
    );
    let wrong_term = mutate(&missing_formula, later, |row| {
        row["term_ordinal"] = json!(1)
    });
    refusal(
        &wrong_term,
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        &format!("/checked_term_data/use_locations/{later}/term_ordinal"),
    );
}

#[test]
#[trace("TC-495", "FR-038-AC-677", "FSpec-FR-322-AC-665")]
fn tc495_interval_joins_exact_formula_application_and_expression_occurrence() {
    let mut value = shared_intervals();
    let child = value["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.temporal.eventually")
        .unwrap()
        .clone();
    let mut body = child["body"].clone();
    body["operation"]["member"]["interval"]["upper"] = json!("4");
    let mut second = crate::checked_package_v2_temporal::node_with_key(
        "second-authored-interval",
        "temporal",
        "formula",
        body,
    );
    second["semantic_type"] = child["semantic_type"].clone();
    second["occurrences"] = json!([{"role":"expression","ordinal":0}]);
    let id = second["node_id"].clone();
    let nodes = value["semantic_graph"]["nodes"].as_array_mut().unwrap();
    nodes
        .iter_mut()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.temporal.and")
        .unwrap()["body"]["arguments"][1] = json!({"term":"reference","target":id});
    nodes.push(second);
    settle(&mut value);
    admitted(&value);
    let indices: Vec<_> = rows(&value)
        .iter()
        .enumerate()
        .filter_map(|(i, row)| (row["root"]["slot"]["kind"] == "temporal_interval").then_some(i))
        .collect();
    let (first, second) = (indices[0], indices[1]);
    assert_ne!(
        rows(&value)[first]["application"],
        rows(&value)[second]["application"]
    );
    let wrong = mutate(&value, first, |row| {
        for field in ["application", "occurrence", "region"] {
            row[field] = rows(&value)[second][field].clone();
        }
    });
    refusal(
        &wrong,
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        &format!("/checked_term_data/use_locations/{first}/application"),
    );
    let mut other_occurrence = value.clone();
    let application = rows(&value)[first]["application"].clone();
    other_occurrence["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|node| node["node_id"] == application)
        .unwrap()["occurrences"]
        .as_array_mut()
        .unwrap()
        .push(json!({"role":"expression","ordinal":1}));
    let j = interval_source(&value, first);
    let mut entry = value["source_map"][j].clone();
    entry["ordinal"] = json!(1);
    other_occurrence["source_map"]
        .as_array_mut()
        .unwrap()
        .push(entry);
    other_occurrence["checked_term_data"]["use_locations"][first]["occurrence"]["ordinal"] =
        json!(1);
    refusal(
        &other_occurrence,
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        &format!("/checked_term_data/use_locations/{first}/occurrence"),
    );
}
