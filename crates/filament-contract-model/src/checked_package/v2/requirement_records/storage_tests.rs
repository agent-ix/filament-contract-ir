// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Each requirement-validation request is admitted before allocation.

use super::super::{CheckedJson, ClaimForm, NativeJoinBudget};
use super::*;
use ix_trace_rs::trace;

#[trace("FR-358-AC-12", "FR-358-AC-13")]
#[test]
fn requirement_validation_indexes_are_paid_before_the_first_invalid_record() {
    for form in [ClaimForm::ValueValidity, ClaimForm::OperationContract] {
        let id = CheckedNodeId {
            package: "p".into(),
            path: vec![CheckedNodePathSegment::Name("record".into())],
            ordinal: 0,
        };
        let nodes = [RawSemanticNodeV2 {
            node_id: id.clone(),
            schema_version: "filament.checked-semantic-graph/v2".into(),
            node_tag: "claim".into(),
            semantic_form: "operation_contract".into(),
            semantic_type: id.clone(),
            dependencies: Vec::new(),
            occurrences: Vec::new(),
            recursion_group: None,
            declaration: None,
            owner: None,
            owner_model: None,
            check_mode: None,
            body: CheckedJson::from_serializable(&serde_json::json!({})).expect("body"),
        }];
        let index = [(&id, 0)].into_iter().collect();
        let evidence = super::super::CheckedPackageEvidence::new();
        let mut budget = NativeJoinBudget::unlimited();
        let mut outcome = None;
        let measured = allocation_counter::measure(|| {
            outcome = Some(validate(
                None,
                None,
                &nodes,
                &[CheckedNodeKind::Claim(form)],
                &[],
                &index,
                &[],
                &[],
                &[],
                &evidence,
                &mut WorkMeter::over(&mut budget),
            ));
        });
        assert!(matches!(outcome, Some(Err(ValidationFailure::Refused(_)))));
        assert_eq!(
            measured.bytes_total,
            budget.read_storage_consumed(),
            "{form:?} validator allocations must all be prepaid"
        );

        let mut zero = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(0);
        let result = validate(
            None,
            None,
            &nodes,
            &[CheckedNodeKind::Claim(form)],
            &[],
            &index,
            &[],
            &[],
            &[],
            &evidence,
            &mut WorkMeter::over(&mut zero),
        );
        let Err(ValidationFailure::Budget(stop)) = result else {
            panic!("the record index must refuse before invalid-record diagnostics");
        };
        assert_eq!(stop.amount, std::mem::size_of::<usize>() as u128);
    }
}
