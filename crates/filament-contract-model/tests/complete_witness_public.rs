// SPDX-License-Identifier: AGPL-3.0-or-later
//! Public native acquisition and rebinding without optional model features.

use filament_contract_model::{
    compare_checked_node_ids, read_checked_node_id_with_budget, CheckedNodeComparisonError,
    CheckedNodeId, CheckedPackageEvidence, CheckedPackageReadLimits, CheckedPackageV2,
    CheckedPackageV2ReadResult, CheckedTraversalBudget, ExactTypeProjectionBoundedError,
    ExactTypeProjectionErrorCode, NativeJoinLocus, NativeJoinLocusSource, SelectedExactIdentities,
};
use filament_exact::{Bounds, Cancel, CancelCause, PhysicalStop, Stop, StorageBudget, StorageClass, ValueLimits};
use ix_trace_rs::trace;
use serde_json::json;

fn unbounded_bounds() -> Bounds {
    Bounds::new(
        ValueLimits {
            integer_bits: u64::MAX,
            decimal_digits: u64::MAX,
            scale_expansion: u64::MAX,
            text_input_bytes: u64::MAX,
            text_scalars: u64::MAX,
            normalized_scalars: u64::MAX,
            unit_edges: u64::MAX,
            value_occurrences: u64::MAX,
        },
        Cancel::new(),
    )
}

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
fn complete_witness_public_bounded_consumer_preserves_stops_and_storage() {
    let package = admitted();
    let bounds = unbounded_bounds();
    let storage = StorageBudget::new(StorageClass::Workspace, 1 << 20);
    let stage =
        SelectedExactIdentities::from_stage_rows_bounded(&package, [], [], &bounds, &storage)
            .unwrap();
    let selected = stage
        .with_admitted_type_rows_bounded(&package, &[], &[], &bounds, &storage)
        .unwrap()
        .with_source_union_rows_bounded(&package, [], &bounds, &storage)
        .unwrap()
        .with_source_record_rows_bounded(&package, [], &bounds, &storage)
        .unwrap()
        .with_source_tuple_rows_bounded(&package, [], &bounds, &storage)
        .unwrap()
        .with_source_enum_rows_bounded(&package, [], &bounds, &storage)
        .unwrap()
        .with_source_collection_rows_bounded(&package, [], &bounds, &storage)
        .unwrap();
    let rebound = selected
        .validate_and_rebind_bounded(&package, &bounds, &storage)
        .unwrap();
    assert_eq!(rebound, selected);
    assert_eq!(
        selected.validate_and_rebind_bounded(&package, &bounds, &storage),
        Ok(selected.clone())
    );
    let foreign = selected
        .validate_and_rebind_bounded(&admitted(), &bounds, &storage)
        .unwrap_err();
    assert!(matches!(
        &foreign,
        ExactTypeProjectionBoundedError::Refused(refusal)
            if refusal.code == ExactTypeProjectionErrorCode::ForeignNode
    ));
    drop((foreign, rebound, selected));
    assert_eq!(
        storage.live(),
        0,
        "every result releases its storage on drop"
    );

    bounds.cancel().cancel(CancelCause::Deadline);
    let cancelled =
        SelectedExactIdentities::from_stage_rows_bounded(&package, [], [], &bounds, &storage)
            .expect_err("a cancelled caller stops the join");
    assert!(matches!(
        &cancelled,
        ExactTypeProjectionBoundedError::Stopped(Stop::Cancelled {
            cause: CancelCause::Deadline
        })
    ));
    drop(cancelled);
    assert_eq!(storage.live(), 0);
}

/// The caller's own error type, built from the original kernel stop.
#[derive(Debug, PartialEq)]
struct CallerDenied(Stop);

impl From<Stop> for CallerDenied {
    fn from(stop: Stop) -> Self {
        Self(stop)
    }
}

struct Caller {
    bounds: Bounds,
    storage: StorageBudget,
}

impl Caller {
    fn new(bound: u64) -> Self {
        Self {
            bounds: unbounded_bounds(),
            storage: StorageBudget::new(StorageClass::Workspace, bound),
        }
    }
}

impl CheckedTraversalBudget for Caller {
    type Error = CallerDenied;
    fn bounds(&self) -> &Bounds {
        &self.bounds
    }
    fn storage(&self) -> &StorageBudget {
        &self.storage
    }
}

#[test]
#[trace("FR-038-AC-666", "FR-038-AC-669")]
fn public_checked_node_comparison_retains_original_caller_denial() {
    let left: CheckedNodeId =
        serde_json::from_str(r#"{"package":"p","path":["a",{"node":1}],"ordinal":0}"#).unwrap();
    let right: CheckedNodeId =
        serde_json::from_str(r#"{"package":"p","path":["b",{"node":1}],"ordinal":0}"#).unwrap();
    let locus = NativeJoinLocus {
        source: NativeJoinLocusSource::PreparationSelection(0),
        form: "public_id_comparison",
    };
    let mut caller = Caller::new(u64::MAX);
    assert_eq!(
        compare_checked_node_ids(&left, &right, &mut caller, locus).unwrap(),
        left.cmp(&right)
    );
    assert_eq!(
        compare_checked_node_ids(&left, &left, &mut caller, locus).unwrap(),
        std::cmp::Ordering::Equal
    );
    assert_eq!(caller.storage.live(), 0, "comparison scratch is released");

    let text = br#"{"package":"p","path":["a",{"node":1}],"ordinal":0}"#;
    let document = filament_canonical::read(text, 10_000).unwrap();
    let mut decode_owner = Caller::new(u64::MAX);
    let decoded = read_checked_node_id_with_budget(document.root(), &mut decode_owner, locus)
        .unwrap()
        .unwrap();
    assert_eq!(*decoded, left);
    assert!(
        decode_owner.storage.live() > 0,
        "the decoded ID holds its lease"
    );
    drop(decoded);
    assert_eq!(decode_owner.storage.live(), 0);

    // The smallest storage bound admitting the decode; every smaller bound
    // returns the caller's own error carrying the original workspace stop.
    let needed = (0..=1 << 16)
        .find(|&bound| {
            read_checked_node_id_with_budget(document.root(), &mut Caller::new(bound), locus)
                .is_ok()
        })
        .expect("a finite storage bound admits the decode");
    assert!(needed > 0);
    let mut short = Caller::new(needed - 1);
    assert!(matches!(
        read_checked_node_id_with_budget(document.root(), &mut short, locus),
        Err(CallerDenied(Stop::Physical(PhysicalStop::WorkspaceLimit { bound, .. })))
            if bound == needed - 1
    ));
    assert_eq!(short.storage.live(), 0);

    let malformed =
        filament_canonical::read(br#"{"package":"p","path":[],"ordinal":0}"#, 10_000).unwrap();
    assert!(
        read_checked_node_id_with_budget(malformed.root(), &mut decode_owner, locus)
            .unwrap()
            .is_none()
    );

    let mut denied = Caller::new(u64::MAX);
    denied.bounds.cancel().cancel(CancelCause::Requested);
    let cancelled = Stop::Cancelled {
        cause: CancelCause::Requested,
    };
    assert_eq!(
        compare_checked_node_ids(&left, &right, &mut denied, locus),
        Err(CheckedNodeComparisonError::Budget(CallerDenied(
            cancelled.clone()
        )))
    );
    assert_eq!(
        read_checked_node_id_with_budget(document.root(), &mut denied, locus)
            .map(|id| id.is_some()),
        Err(CallerDenied(cancelled))
    );
    assert_eq!(denied.storage.live(), 0);
}
