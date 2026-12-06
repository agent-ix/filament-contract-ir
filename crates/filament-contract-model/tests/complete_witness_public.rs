// SPDX-License-Identifier: AGPL-3.0-or-later
//! Public native acquisition and rebinding without optional model features.

use filament_contract_model::{
    CheckedPackageEvidence, CheckedPackageReadLimits, CheckedPackageV2, CheckedPackageV2ReadResult,
    ExactTypeProjectionErrorCode, NativeJoinBudget, SelectedExactIdentities,
};
use ix_trace_rs::trace;
use serde_json::json;

fn admitted() -> CheckedPackageV2 {
    let id = json!({"package":"complete-native", "path":["scalar_type","boolean"], "ordinal":0});
    let source = json!({"authority":"test","identity":"complete-native"});
    let wire = json!({
        "contract_version":"filament.checked-package/v2", "name":"complete-native",
        "lock":{"sources":[source],"edition":{"role":"edition","definition":{"authority":"test","identity":"edition"}},
            "profile_selections":[],"definition_selections":[],"required_features":[],"dependency_selections":[]},
        "semantic_graph":{"graph_version":"filament.checked-semantic-graph/v2","nodes":[{
            "node_id":id,"schema_version":"filament.checked-semantic-graph/v2","node_tag":"scalar_type","semantic_form":"boolean",
            "semantic_type":id,"dependencies":[],"occurrences":[{"role":"type","ordinal":0}],"body":{"term":"aggregate","members":[]}
        }],"operand_rows":[[]]},
        "source_map":[{"node_id":id,"role":"type","ordinal":0,"regions":[{"source":source,"start":0,"end":1}]}],
        "capability_report":[],"diagnostics":{"catalog":{"authority":"test","identity":"diagnostics"},"entries":[]}
    });
    match CheckedPackageV2::read(
        &serde_json::to_vec(&wire).unwrap(),
        CheckedPackageReadLimits::bounded(),
        &CheckedPackageEvidence::new(),
    ) {
        CheckedPackageV2ReadResult::Admitted(package) => *package,
        other => panic!("strict obligation-free package admits: {other:?}"),
    }
}

#[trace("TC-467", "FR-352-AC-22", "FR-352-AC-28")]
#[test]
fn complete_witness_public_default_feature_consumer_uses_the_shared_budget() {
    let package = admitted();
    let mut budget = NativeJoinBudget::new(10_000, 10_000);
    let stage = SelectedExactIdentities::from_stage_rows(&package, [], [], &mut budget).unwrap();
    assert_eq!(budget.consumed().storage, 24,
        "nine owned containers plus nine Arc handles, five uniqueness containers, one binding handle");
    let selected = stage
        .with_admitted_type_rows(&package, &[], &[], &mut budget)
        .unwrap()
        .with_source_union_rows(&package, [], &mut budget)
        .unwrap()
        .with_source_record_rows(&package, [], &mut budget)
        .unwrap()
        .with_source_tuple_rows(&package, [], &mut budget)
        .unwrap()
        .with_source_enum_rows(&package, [], &mut budget)
        .unwrap()
        .with_source_collection_rows(&package, [], &mut budget)
        .unwrap();
    let before = budget.consumed();
    let rebound = selected.validate_and_rebind(&package, &mut budget).unwrap();
    assert_eq!(rebound, selected);
    assert!(budget.consumed().work > before.work && budget.consumed().storage > before.storage);
    assert_eq!(
        selected.validate_and_rebind(&package.clone(), &mut budget),
        Ok(selected.clone())
    );
    assert_eq!(
        selected
            .validate_and_rebind(&admitted(), &mut budget)
            .unwrap_err()
            .code,
        ExactTypeProjectionErrorCode::ForeignNode
    );
}

#[test]
#[ix_trace_rs::trace("FR-038-AC-666", "FR-038-AC-669")]
fn public_checked_node_comparison_retains_original_caller_denial() {
    use filament_contract_model::{
        compare_checked_node_ids, read_checked_node_id_with_budget, CheckedNodeComparisonError,
        CheckedNodeId, CheckedTraversalBudget, CheckedTraversalCharge, NativeJoinLocus,
        NativeJoinLocusSource,
    };
    struct Caller {
        calls: usize,
        deny_at: usize,
    }
    impl CheckedTraversalBudget for Caller {
        type Error = usize;
        fn charge(&mut self, _: CheckedTraversalCharge) -> Result<(), usize> {
            self.calls += 1;
            if self.calls == self.deny_at {
                Err(73)
            } else {
                Ok(())
            }
        }
    }
    let left: CheckedNodeId =
        serde_json::from_str(r#"{"package":"p","path":["a",{"node":1}],"ordinal":0}"#).unwrap();
    let right: CheckedNodeId =
        serde_json::from_str(r#"{"package":"p","path":["b",{"node":1}],"ordinal":0}"#).unwrap();
    let locus = NativeJoinLocus {
        source: NativeJoinLocusSource::PreparationSelection(0),
        form: "public_id_comparison",
    };
    let mut caller = Caller {
        calls: 0,
        deny_at: usize::MAX,
    };
    assert_eq!(
        compare_checked_node_ids(&left, &right, &mut caller, locus).unwrap(),
        left.cmp(&right)
    );
    assert!(caller.calls > 0);
    assert_eq!(
        compare_checked_node_ids(&left, &left, &mut caller, locus).unwrap(),
        std::cmp::Ordering::Equal
    );
    let text = br#"{"package":"p","path":["a",{"node":1}],"ordinal":0}"#;
    let document = filament_canonical::read(text, 10_000).unwrap();
    let mut decode_owner = Caller {
        calls: 0,
        deny_at: usize::MAX,
    };
    let decoded = read_checked_node_id_with_budget(document.root(), &mut decode_owner, locus)
        .unwrap()
        .unwrap();
    assert_eq!(decoded, left);
    let paid_calls = decode_owner.calls;
    assert!(paid_calls > 1);
    for denied_at in 1..=paid_calls {
        let mut owner = Caller {
            calls: 0,
            deny_at: denied_at,
        };
        assert_eq!(
            read_checked_node_id_with_budget(document.root(), &mut owner, locus),
            Err(73)
        );
        assert_eq!(owner.calls, denied_at);
    }
    struct ReservationDenied;
    impl CheckedTraversalBudget for ReservationDenied {
        type Error = &'static str;
        fn charge(&mut self, event: CheckedTraversalCharge) -> Result<(), Self::Error> {
            match event {
                CheckedTraversalCharge::AllocationReservation { .. } => {
                    Err("original-reservation-denial")
                }
                _ => Ok(()),
            }
        }
    }
    assert_eq!(
        read_checked_node_id_with_budget(document.root(), &mut ReservationDenied, locus),
        Err("original-reservation-denial")
    );
    let malformed =
        filament_canonical::read(br#"{"package":"p","path":[],"ordinal":0}"#, 10_000).unwrap();
    assert!(
        read_checked_node_id_with_budget(malformed.root(), &mut decode_owner, locus)
            .unwrap()
            .is_none()
    );
    let mut denied = Caller {
        calls: 0,
        deny_at: 1,
    };
    assert!(matches!(
        compare_checked_node_ids(&left, &right, &mut denied, locus),
        Err(CheckedNodeComparisonError::Budget(73))
    ));
    assert_eq!(denied.calls, 1);
}
