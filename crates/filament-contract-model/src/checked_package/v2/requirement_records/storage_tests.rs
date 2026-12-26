// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Each requirement-validation request is admitted before allocation.

use super::super::{CheckedJson, ClaimForm, ReadContext};
use super::*;
use crate::checked_package::common::storage_probe::{is_storage_failure, smallest_unstopped};
use ix_trace_rs::trace;

#[trace("FR-358-AC-12", "FR-358-AC-13", "FR-825-AC-8")]
#[test]
fn requirement_frame_uniqueness_uses_a_reserved_index_and_keeps_the_first_duplicate() {
    let id = CheckedNodeId {
        package: "p".into(),
        path: vec![CheckedNodePathSegment::Name("guard".into())],
        ordinal: 0,
    };
    let occurrence = CheckedOccurrence {
        role: CheckedOccurrenceRole::Expression,
        ordinal: 0,
    };
    let nodes = [RawSemanticNodeV2 {
        node_id: id.clone(),
        schema_version: "filament.checked-semantic-graph/v2".into(),
        node_tag: "value".into(),
        semantic_form: "parameter".into(),
        semantic_type: id.clone(),
        dependencies: Vec::new(),
        occurrences: vec![occurrence.clone()],
        recursion_group: None,
        declaration: None,
        owner: None,
        owner_model: None,
        check_mode: None,
        body: CheckedJson::from_serializable(&serde_json::json!({})).expect("body"),
    }];
    let mut guard_nodes = nodes.to_vec();
    let type_id = CheckedNodeId {
        package: "p".into(),
        path: vec![CheckedNodePathSegment::Name("boolean".into())],
        ordinal: 0,
    };
    guard_nodes[0].semantic_type = type_id.clone();
    let guard_index = [(&id, 0), (&type_id, 1)].into_iter().collect();
    let kinds = [
        CheckedNodeKind::Value(ValueForm::Parameter),
        CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean),
    ];
    let frame = PathConditionFrameWire {
        parent: None,
        guard: PathConditionGuardWire {
            node: id.clone(),
            occurrence,
        },
        holds: true,
    };
    let frames = [frame.clone(), frame];
    let bounds = crate::checked_package::v2::test_unbounded_bounds();
    for repeated in [false, true] {
        let frames = &frames[..if repeated { 2 } else { 1 }];
        let run = |limit: u64| {
            let storage =
                filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, limit);
            let outcome = validate_frames(
                Some(frames),
                &guard_nodes,
                &kinds,
                &guard_index,
                &mut ReadContext::bounded(&bounds, &storage),
            );
            (outcome, storage)
        };
        let (outcome, storage) = run(u64::MAX);
        if repeated {
            let Err(ValidationFailure::Refused(refusal)) = outcome else {
                panic!("duplicate must refuse")
            };
            assert_eq!(refusal.cause, Some(Cause::ConflictingDefinition));
            assert_eq!(
                refusal.loci[0].path.as_ref().map(|path| path.as_str()),
                Some("/path_condition_frames/1")
            );
        } else {
            assert!(outcome.is_ok());
        }
        assert_eq!(storage.live(), 0, "repeated {repeated}");
        let needed =
            smallest_unstopped(|limit| run(limit).0.as_ref().is_err_and(is_storage_failure));
        assert!(needed > 0, "the index reserves live storage");
        assert_eq!(run(needed).0.is_ok(), !repeated);
        let (short, storage) = run(needed - 1);
        assert!(short.as_ref().is_err_and(is_storage_failure), "{short:?}");
        drop(short);
        assert_eq!(storage.live(), 0);
    }
}

#[trace("FR-358-AC-12", "FR-358-AC-13")]
#[test]
fn requirement_record_inspection_borrows_ids_lists_and_numeric_path_segments() {
    let id = serde_json::json!({"package":"p", "path":["type", {"node":0}], "ordinal":0});
    let reference = || serde_json::json!({"term":"reference", "target":id});
    let aggregate = |members: Vec<serde_json::Value>| serde_json::json!({"term":"aggregate", "members":members});
    let binding = |name: &str, value: serde_json::Value| serde_json::json!({"term":"binding", "name":name, "value":value});
    let integer = |value: u64| serde_json::json!({"term":"literal", "type":id, "value_kind":"integer", "value":value});
    let operation: CheckedTerm = serde_json::from_value(aggregate(vec![
        binding("claim", reference()),
        binding("occurrence", aggregate(vec![
            binding("role", serde_json::json!({"term":"literal", "type":id, "value_kind":"string", "value":"claim"})),
            binding("ordinal", integer(2)),
        ])),
        binding("result_bound", reference()),
        binding("invariant", serde_json::json!({"term":"literal", "type":id, "value_kind":"boolean", "value":true})),
        binding("operation", reference()),
        binding("model_objects", aggregate(vec![reference()])),
        binding("populations", aggregate(vec![aggregate(vec![
            binding("member_type", reference()), binding("ordinal", integer(3)), binding("maximum", integer(8)),
        ])])),
    ])).expect("operation contract");
    let value: CheckedTerm = serde_json::from_value(aggregate(vec![
        binding("owner", reference()),
        binding("application", reference()),
        binding("occurrence", integer(1)),
        binding("result_bound", reference()),
        binding("conversion", aggregate(vec![])),
        binding("path_condition", aggregate(vec![])),
        binding("extent_roots", aggregate(vec![reference()])),
        binding("objects", aggregate(vec![reference()])),
    ]))
    .expect("value-validity record");
    let mut visited = 0;
    let measured = allocation_counter::measure(|| {
        let record = record_views::operation_record(&operation).expect("operation projection");
        assert!(record.operation.is_some());
        visited += record.model_objects.iter().count() + record.populations.iter().count();
        let record = record_views::value_record(&value).expect("value projection");
        visited += record.extent_roots.iter().count() + record.objects.iter().count();
        assert!(path_check::decimal_matches(
            "18446744073709551615",
            u64::MAX
        ));
        assert!(!path_check::decimal_matches("00", 0));
        assert!(!path_check::decimal_matches("+1", 1));
    });
    assert_eq!(visited, 4);
    assert_eq!(
        measured.bytes_total, 0,
        "validation projections never own copies"
    );
}

#[trace("FR-358-AC-12", "FR-358-AC-13")]
#[test]
fn requirement_validation_indexes_are_reserved_before_the_first_invalid_record() {
    let bounds = crate::checked_package::v2::test_unbounded_bounds();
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
        let source_storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        let sources = super::super::source_map::validate_source_map_entries(
            std::iter::empty(),
            &[],
            &[],
            super::super::CheckedPackageReadLimits::bounded(),
            &mut ReadContext::bounded(&bounds, &source_storage),
        )
        .expect("no occurrences");
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        let mut context = ReadContext::bounded(&bounds, &storage);
        let outcome = validate(
            None,
            None,
            &nodes,
            &[CheckedNodeKind::Claim(form)],
            &[],
            &index,
            &[],
            &[],
            &[],
            &sources,
            &evidence,
            &mut context,
        );
        assert!(matches!(outcome, Err(ValidationFailure::Refused(_))));
        assert!(
            storage.live() > 0,
            "{form:?} the refusal diagnostic holds live storage"
        );
        drop(outcome);
        drop(context);
        assert_eq!(storage.live(), 0, "{form:?}");

        let zero_storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 0);
        let mut zero = ReadContext::bounded(&bounds, &zero_storage);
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
            &sources,
            &evidence,
            &mut zero,
        );
        assert!(
            matches!(
                result,
                Err(ValidationFailure::Stopped(filament_exact::Stop::Physical(
                    filament_exact::PhysicalStop::WorkspaceLimit { bound: 0, .. }
                )))
            ),
            "the record index must stop before invalid-record diagnostics: {result:?}"
        );
        assert_eq!(zero_storage.live(), 0);
    }
}

#[trace("FSpec-FR-208-AC-9")]
#[test]
fn operation_contract_population_admits_process_and_rejects_other_member_kinds() {
    fn id(name: &str) -> CheckedNodeId {
        CheckedNodeId {
            package: "p".into(),
            path: vec![CheckedNodePathSegment::Name(name.into())],
            ordinal: 0,
        }
    }

    fn node(
        node_id: &CheckedNodeId,
        node_tag: &str,
        semantic_form: &str,
        semantic_type: &CheckedNodeId,
        occurrences: Vec<CheckedOccurrence>,
    ) -> RawSemanticNodeV2 {
        serde_json::from_value(serde_json::json!({
            "node_id":node_id,
            "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":node_tag,
            "semantic_form":semantic_form,
            "semantic_type":semantic_type,
            "dependencies":[],
            "occurrences":occurrences,
            "body":{}
        }))
        .expect("validator fixture node")
    }

    /// The nodes, kinds, terms, operand rows and evidence of a validator fixture.
    type Fixture = (
        Vec<RawSemanticNodeV2>,
        Vec<CheckedNodeKind>,
        Vec<CheckedTerm>,
        Vec<Vec<CheckedOperandEntry>>,
        super::super::CheckedPackageEvidence,
    );

    fn fixture(member_kind: Option<ModelForm>) -> Fixture {
        let (claim_id, boolean_id, member_id) = (id("claim"), id("boolean"), id("member"));
        let generated = CheckedOccurrence {
            role: CheckedOccurrenceRole::Generated,
            ordinal: 0,
        };
        let claim_occurrence = CheckedOccurrence {
            role: CheckedOccurrenceRole::Claim,
            ordinal: 0,
        };
        let mut record_path = vec![
            CheckedNodePathSegment::Name("claim".into()),
            CheckedNodePathSegment::Name("operation_contract".into()),
            CheckedNodePathSegment::Index(1),
            CheckedNodePathSegment::Name("claim".into()),
            CheckedNodePathSegment::Name("0".into()),
            CheckedNodePathSegment::Name("bound".into()),
            CheckedNodePathSegment::Index(2),
            CheckedNodePathSegment::Name("invariant".into()),
            CheckedNodePathSegment::Name("true".into()),
            CheckedNodePathSegment::Name("operation".into()),
            CheckedNodePathSegment::Name("none".into()),
            CheckedNodePathSegment::Name("objects".into()),
            CheckedNodePathSegment::Name("0".into()),
            CheckedNodePathSegment::Name("populations".into()),
            CheckedNodePathSegment::Name("1".into()),
            CheckedNodePathSegment::Name("population".into()),
            CheckedNodePathSegment::Index(3),
            CheckedNodePathSegment::Name("0".into()),
            CheckedNodePathSegment::Name("none".into()),
            CheckedNodePathSegment::Name("extent".into()),
        ];
        let record_id = CheckedNodeId {
            package: "p".into(),
            path: std::mem::take(&mut record_path),
            ordinal: 0,
        };
        let mut nodes = vec![
            node(
                &record_id,
                "claim",
                "operation_contract",
                &boolean_id,
                vec![generated.clone()],
            ),
            node(
                &claim_id,
                "state",
                "state_clause",
                &boolean_id,
                vec![claim_occurrence],
            ),
            node(&boolean_id, "scalar_type", "boolean", &boolean_id, vec![]),
        ];
        let mut kinds = vec![
            CheckedNodeKind::Claim(ClaimForm::OperationContract),
            CheckedNodeKind::State(super::super::StateForm::StateClause),
            CheckedNodeKind::ScalarType(super::super::ScalarTypeForm::Boolean),
        ];
        if let Some(form) = member_kind {
            nodes.push(node(
                &member_id,
                "model",
                "model_member",
                &member_id,
                vec![generated],
            ));
            kinds.push(CheckedNodeKind::Model(form));
        }

        let reference =
            |target: &CheckedNodeId| serde_json::json!({"term":"reference","target":target});
        let binding =
            |name: &str, value| serde_json::json!({"term":"binding","name":name,"value":value});
        let integer = |value| serde_json::json!({"term":"literal","type":boolean_id,"value_kind":"integer","value":value});
        let occurrence = serde_json::json!({
            "term":"aggregate","members":[
                binding("role", serde_json::json!({"term":"literal","type":boolean_id,"value_kind":"string","value":"claim"})),
                binding("ordinal", integer(0)),
            ]
        });
        let population = serde_json::json!({
            "term":"aggregate","members":[
                binding("member_type", reference(&member_id)),
                binding("ordinal", integer(0)),
                binding("maximum", serde_json::json!({"term":"aggregate","members":[]})),
            ]
        });
        let operation_record = serde_json::json!({
            "term":"aggregate","members":[
                binding("claim", reference(&claim_id)),
                binding("occurrence", occurrence),
                binding("result_bound", reference(&boolean_id)),
                binding("invariant", serde_json::json!({"term":"literal","type":boolean_id,"value_kind":"boolean","value":true})),
                binding("operation", serde_json::json!({"term":"aggregate","members":[]})),
                binding("model_objects", serde_json::json!({"term":"aggregate","members":[]})),
                binding("populations", serde_json::json!({"term":"aggregate","members":[population]})),
            ]
        });
        let term = serde_json::from_value(operation_record).expect("operation-contract term");
        let row = vec![
            CheckedOperandEntry::Node(1),
            CheckedOperandEntry::Node(2),
            CheckedOperandEntry::Node(3),
        ];
        (
            nodes,
            kinds,
            vec![term],
            vec![row],
            super::super::CheckedPackageEvidence::new(),
        )
    }

    let run = |form| {
        let (nodes, kinds, terms, operand_rows, evidence) = fixture(form);
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        let mut cx = ReadContext::bounded(&bounds, &storage);
        let index = GraphIndex::build(nodes.iter().map(|node| &node.node_id), &mut cx)
            .expect("fixture graph index");
        let result = validate_operation_contract_node(
            0,
            &nodes,
            &kinds,
            &terms,
            &index,
            &operand_rows,
            &evidence,
            &mut cx,
        );
        (result, nodes[0].node_id.clone())
    };

    let (result, _) = run(Some(ModelForm::Process));
    assert!(
        result.is_ok(),
        "a Process population member admits: {result:?}"
    );
    for form in [ModelForm::StateMachine, ModelForm::RecordValueType] {
        let (result, _) = run(Some(form));
        let Err(ValidationFailure::Refused(refusal)) = result else {
            panic!("{form:?} is not an operation-contract population member type");
        };
        assert_eq!(refusal.cause, Some(Cause::InvalidValue));
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().as_str(),
            "/semantic_graph/nodes/0/body/members/6/value/members/0"
        );
    }

    let (result, _) = run(None);
    let Err(ValidationFailure::Refused(refusal)) = result else {
        panic!("a missing population member node refuses");
    };
    assert_eq!(refusal.cause, Some(Cause::InvalidSemanticGraph));
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        "/semantic_graph/nodes/0/node_id/path"
    );
}
