// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

use std::sync::Arc;

use ix_trace_rs::trace;
use serde_json::json;

use super::{ApplicationOperator, CheckedApplicationOperation, CheckedOperationAnchorBody};
use crate::{
    CheckedArtifactRef, CheckedNodeId, CheckedNodePathSegment, CheckedTerm, RefinementField,
    RefinementHistory, RefinementHistoryUpdate, RefinementKey, RefinementObject, RefinementStep,
    RefinementStepArgument, RefinementStepTarget,
};

fn selected_definition() -> CheckedArtifactRef {
    CheckedArtifactRef {
        authority: "test".into(),
        identity: "drop-fixture".into(),
    }
}

fn reference(target: &CheckedNodeId) -> CheckedTerm {
    CheckedTerm::Reference {
        target: target.clone(),
    }
}

/// Use every refinement term position as a link in the deep chain.
fn refine(term: CheckedTerm, owner: &CheckedNodeId, position: usize) -> CheckedTerm {
    let key = || RefinementKey::Local(owner.clone());
    let mut objects = Vec::new();
    let mut steps = Vec::new();
    let mut histories = Vec::new();
    match position {
        0 => objects.push(RefinementObject {
            abstract_type: key(),
            concrete_type: owner.clone(),
            fields: vec![RefinementField {
                name: "field".into(),
                expression: term,
            }],
        }),
        1..=3 => {
            let target = match position {
                1 => RefinementStepTarget::Operation {
                    operation: key(),
                    target_type: key(),
                    receiver: Box::new(term),
                    arguments: Vec::new(),
                },
                2 => RefinementStepTarget::Operation {
                    operation: key(),
                    target_type: key(),
                    receiver: Box::new(reference(owner)),
                    arguments: vec![RefinementStepArgument::Term(Box::new(term))],
                },
                _ => RefinementStepTarget::ProtocolStep {
                    class: "finish".into(),
                    node: Some(key()),
                    arguments: vec![RefinementStepArgument::Term(Box::new(term))],
                },
            };
            steps.push(RefinementStep {
                source_class: "finish".into(),
                source_node: Some(owner.clone()),
                target,
            });
        }
        4 => histories.push(RefinementHistory {
            concrete_type: owner.clone(),
            name: "history".into(),
            type_id: owner.clone(),
            initial: term,
            updates: Vec::new(),
        }),
        _ => histories.push(RefinementHistory {
            concrete_type: owner.clone(),
            name: "history".into(),
            type_id: owner.clone(),
            initial: reference(owner),
            updates: vec![RefinementHistoryUpdate {
                operation: owner.clone(),
                expression: term,
            }],
        }),
    }
    CheckedTerm::Refinement {
        name: "refine".into(),
        abstract_key: Box::new(key()),
        profile: selected_definition(),
        populations: Vec::new(),
        objects,
        steps,
        histories,
        assume: Vec::new(),
        ensure: Vec::new(),
        protocol: None,
        abstract_internal: None,
        class_catalog: None,
    }
}

/// Destruction uses the same stack allowance regardless of term nesting.
#[trace("FR-349-AC-5")]
#[test]
fn a_deep_checked_term_drops_on_a_small_stack() {
    std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(|| {
            let witness = Arc::new(CheckedNodeId {
                package: "drop-fixture".into(),
                path: vec![CheckedNodePathSegment::Name("witness".into())],
                ordinal: 0,
            });
            let owner = CheckedNodeId {
                package: "drop-fixture".into(),
                path: vec![CheckedNodePathSegment::Node(Arc::clone(&witness))],
                ordinal: 0,
            };
            let baseline = Arc::strong_count(&witness);
            let operation: CheckedApplicationOperation = serde_json::from_value(json!({
                "identity": "filament.op.test", "laws": [], "mode": null,
                "member": null, "leaves": []
            }))
            .expect("application fixture");
            let mut term = reference(&owner);
            for depth in 0..100_000 {
                term = match depth % 11 {
                    0 => CheckedTerm::Application {
                        operator: ApplicationOperator::Call,
                        operation: operation.clone(),
                        result_type: owner.clone(),
                        arguments: vec![term],
                        temporal_profile: None,
                    },
                    1 => CheckedTerm::aggregate(vec![reference(&owner), term]),
                    2 => CheckedTerm::binding("nested", term),
                    3 => CheckedTerm::ExtensionForm {
                        definition: selected_definition(),
                        node_kind: "extension".into(),
                        clauses: vec![term],
                    },
                    4 => CheckedTerm::OperationAnchorBody(Box::new(CheckedOperationAnchorBody {
                        members: [reference(&owner), term, reference(&owner)],
                        execution_point: None,
                    })),
                    position => refine(term, &owner, position - 5),
                };
            }
            assert!(Arc::strong_count(&witness) > 100_000);
            drop(term);
            assert_eq!(Arc::strong_count(&witness), baseline);
        })
        .expect("small-stack thread starts")
        .join()
        .expect("deep checked terms drop without overflowing the native stack");
}
