// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Default reader controls for the distinct closed monitor-plan form.

use crate::support::checked_package::{
    canonical, evidence_for, rebuild_complete_source_map, refresh_identity, v2_all_families,
};
use filament_contract_model::{
    CheckedNodeKind, CheckedPackageReadLimits, CheckedPackageRefusalCode, CheckedPackageV2,
    CheckedPackageV2ReadResult, TemporalForm,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};

fn read(wire: &Value) -> CheckedPackageV2ReadResult {
    crate::read_and_account(
        &canonical(wire),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(wire),
    )
}
#[trace("TC-048", "FR-038-AC-426", "FR-019-AC-23")]
#[test]
fn monitor_plan_absence_is_an_empty_exact_size_iterator() {
    let wire = v2_all_families();
    let CheckedPackageV2ReadResult::Admitted(package) = read(&wire) else {
        panic!("ordinary supporting package admits")
    };
    assert_eq!(package.monitor_plans().len(), 0);
    assert!(package.monitor_plans().next().is_none());
    assert_eq!(
        CheckedNodeKind::decode(
            filament_contract_model::CheckedNodeTag::Temporal,
            "monitor_plan"
        ),
        Some(CheckedNodeKind::Temporal(TemporalForm::MonitorPlan))
    );
}
#[trace("TC-048", "FR-038-AC-422")]
#[test]
fn monitor_plan_empty_body_refuses_at_first_required_binding() {
    let mut wire = v2_all_families();
    let boolean = wire["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["semantic_form"] == "boolean")
        .unwrap()["node_id"]
        .clone();
    let root = wire["semantic_graph"]["nodes"].as_array().unwrap().len();
    let id = json!({"package":wire["name"],"path":["temporal","monitor_plan","empty"],"ordinal":0});
    wire["semantic_graph"]["nodes"].as_array_mut().unwrap().push(json!({
        "schema_version":"filament.checked-semantic-graph/v2","node_id":id,"node_tag":"temporal","semantic_form":"monitor_plan",
        "semantic_type":boolean,"body":{"term":"aggregate","members":[]},"dependencies":[boolean],"occurrences":[{"role":"generated","ordinal":0}]
    }));
    rebuild_complete_source_map(&mut wire);
    refresh_identity(&mut wire);
    let CheckedPackageV2ReadResult::Refused(refused) = read(&wire) else {
        panic!("empty plan must refuse")
    };
    assert_eq!(
        refused.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(refused.cause, None);
    assert_eq!(
        refused.loci[0].path.as_ref().unwrap().as_str(),
        format!("/semantic_graph/nodes/{root}/body/members/0")
    );
    assert_eq!(
        refused.locus,
        Some(
            serde_json::from_value(wire["semantic_graph"]["nodes"][root]["node_id"].clone())
                .unwrap()
        )
    );
}

#[trace("TC-048", "FR-038-AC-425")]
#[test]
fn anonymous_entry_support_keeps_model_and_source_owner_requirements() {
    for source in [false, true] {
        let mut wire = v2_all_families();
        let node = wire["semantic_graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .position(|n| n["node_tag"] == "function" && n["owner"]["kind"] == "source")
            .expect("existing declared function");
        if !source {
            wire["semantic_graph"]["nodes"][node]
                .as_object_mut()
                .unwrap()
                .remove("declaration");
            wire["semantic_graph"]["nodes"][node]["occurrences"][0]["role"] = json!("generated");
        }
        wire["semantic_graph"]["nodes"][node]
            .as_object_mut()
            .unwrap()
            .remove("owner");
        let CheckedPackageV2ReadResult::Refused(refused) = read(&wire) else {
            panic!("ordinary owner-bearing function cannot become an anonymous entry")
        };
        assert_eq!(refused.code, CheckedPackageRefusalCode::MalformedWire);
        assert_eq!(
            refused.loci[0].path.as_ref().unwrap().as_str(),
            format!("/semantic_graph/nodes/{node}")
        );
    }
}

/// A live storage bound below the strict read's need returns the typed
/// workspace stop with its first denied locus and leaves nothing live; the
/// smallest admitting bound returns the same package as the ordinary read.
#[trace("TC-472", "FR-038-AC-510")]
#[test]
fn graph_storage_denial_pointer_is_paid_once_through_the_public_reader() {
    use filament_contract_model::{CheckedPackageV2BudgetedReadResult, NativeJoinBudget};
    use filament_exact::{PhysicalStop, Stop};
    let wire = v2_all_families();
    let bytes = canonical(&wire);
    let evidence = evidence_for(&wire);
    let read_bounded = |bound| {
        let mut budget = NativeJoinBudget::new(u64::MAX, bound);
        let result = CheckedPackageV2::read_with_budget(
            &bytes,
            CheckedPackageReadLimits::bounded(),
            &evidence,
            &mut budget,
        );
        (result, budget)
    };
    let need = crate::native_join_budget::least_admitting_bound(1 << 16, |bound| {
        matches!(
            read_bounded(bound).0,
            CheckedPackageV2BudgetedReadResult::Admitted(_)
        )
    });
    assert!(need > 0);

    let (admitted, budget) = read_bounded(need);
    let storage = budget.storage().clone();
    let CheckedPackageV2BudgetedReadResult::Admitted(package) = admitted else {
        panic!("the measured bound admits: {admitted:?}");
    };
    let CheckedPackageV2ReadResult::Admitted(plain) = read(&wire) else {
        panic!("ordinary supporting package admits")
    };
    assert_eq!(package, plain);
    assert!(storage.live() > 0, "the admitted package holds its storage");
    drop((package, budget));
    assert_eq!(storage.live(), 0);

    for bound in [0, need / 2, need - 1] {
        let (short, budget) = read_bounded(bound);
        assert!(
            matches!(
                short,
                CheckedPackageV2BudgetedReadResult::Stopped(Stop::Physical(
                    PhysicalStop::WorkspaceLimit { bound: denied, .. }
                )) if denied == bound
            ),
            "a storage bound below the need is a typed stop: {short:?}"
        );
        assert!(
            budget.denial_locus().is_some(),
            "the denied request keeps its locus"
        );
        let storage = budget.storage().clone();
        drop((short, budget));
        assert_eq!(storage.live(), 0);
    }
}
