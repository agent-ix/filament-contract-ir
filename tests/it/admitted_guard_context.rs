// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! TC-450: admitted path guards retain their checked occurrences and polarity.

use crate::support::checked_package::{
    canonical, evidence_for, family_key, fixture_source, node_id, refresh_identity, settle,
    source_key, v2_all_families,
};
use filament_contract_model::{
    BoundedDomainForm, CheckedNodeId, CheckedNodeTag, CheckedOccurrenceRole,
    CheckedPackageReadLimits, CheckedPackageV2, CheckedPackageV2ReadResult,
    CompleteLoweringProfileV2, ContractDependencies, ContractDispositionV1,
    ContractGuardContextErrorV1, ContractGuardContextFailureCauseV1, ContractGuardContextViewV1,
    ContractOccurrenceKeyV1, ContractPackageReadResult, ContractPackageV1, ContractPackageWireV1,
    ContractPathGuardV1, ContractResultContextV1, ContractResultViewV1, LoweringProfileRef,
};
use ix_trace_rs::trace;
use serde_json::{Value, json};

fn body_at(term: &filament_contract_model::CheckedTerm, path: &str) -> Option<Value> {
    serde_json::to_value(term).ok()?.pointer(path).cloned()
}

fn typed_key(label: &str) -> CheckedNodeId {
    serde_json::from_value(node_id(label)).expect("structural node id")
}

fn operation(identity: &str) -> Value {
    json!({
        "identity": identity,
        "laws": [],
        "mode": null,
        "member": null,
        "leaves": [],
    })
}

fn reference(digest: &str) -> Value {
    json!({"term": "reference", "target": node_id(digest)})
}

fn application_node(
    digest: &str,
    form: &str,
    operator: &str,
    operation_value: Value,
    result_type: &str,
    arguments: Vec<Value>,
    dependencies: &[&str],
    occurrences: Value,
) -> Value {
    json!({
        "node_id": node_id(digest),
        "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": "expression",
        "semantic_form": form,
        "semantic_type": node_id(result_type),
        "dependencies": dependencies.iter().map(|key| node_id(key)).collect::<Vec<_>>(),
        "occurrences": occurrences,
        "body": {
            "term": "application",
            "operator": operator,
            "operation": operation_value,
            "result_type": node_id(result_type),
            "arguments": arguments,
        },
    })
}

fn guard_source() -> Value {
    let boolean = family_key("aaaa");
    let integer = family_key("a3a3");
    let mut source = v2_all_families();
    let nodes = source["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("fixture graph");
    let reference_guard = nodes
        .iter_mut()
        .find(|node| node["node_id"] == node_id(&family_key("eeee")))
        .expect("shared Boolean expression");
    reference_guard["body"]["target"] = node_id(&family_key("a4a4"));
    let mut reference_dependencies = [family_key("aaaa"), family_key("a4a4")];
    reference_dependencies.sort();
    reference_guard["dependencies"] = json!(
        reference_dependencies
            .iter()
            .map(|key| node_id(key))
            .collect::<Vec<_>>()
    );
    reference_guard["occurrences"] = json!([
        {"role": "expression", "ordinal": 0},
        {"role": "expression", "ordinal": 1},
        {"role": "generated", "ordinal": 0},
    ]);
    let boolean_type = nodes
        .iter_mut()
        .find(|node| node["node_id"] == node_id(&boolean))
        .expect("Boolean type");
    boolean_type["occurrences"] = json!([{"role": "expression", "ordinal": 0}]);
    let unrelated_value = nodes
        .iter_mut()
        .find(|node| node["node_id"] == node_id(&family_key("a2a2")))
        .expect("unrelated temporal node");
    unrelated_value["occurrences"] = json!([{"role": "expression", "ordinal": 0}]);

    let nested_guard = "guard/nested".to_owned();
    let application = "guard/application".to_owned();
    let integer_guard = "guard/integer".to_owned();
    let narrow = "guard/narrow".to_owned();
    nodes.extend([
        application_node(
            &nested_guard,
            "unary",
            "unary",
            operation("filament.op.boolean.not"),
            &boolean,
            vec![json!({"term": "literal", "type": node_id(&boolean),
                "value_kind": "boolean", "value": true})],
            &[],
            json!([{"role": "expression", "ordinal": 0}]),
        ),
        application_node(
            &application,
            "binary",
            "binary",
            operation("filament.op.boolean.and"),
            &boolean,
            vec![
                reference(&family_key("a4a4")),
                reference(&family_key("a4a4")),
            ],
            &[family_key("a4a4").as_str()],
            json!([
                {"role": "expression", "ordinal": 0},
                {"role": "expression", "ordinal": 1},
            ]),
        ),
        application_node(
            &integer_guard,
            "binary",
            "binary",
            operation("filament.op.integer.add"),
            &integer,
            vec![
                json!({"term": "literal", "type": node_id(&integer),
                    "value_kind": "integer", "value": "1"}),
                json!({"term": "literal", "type": node_id(&integer),
                    "value_kind": "integer", "value": "2"}),
            ],
            &[],
            json!([{"role": "expression", "ordinal": 0}]),
        ),
        application_node(
            &narrow,
            "conversion",
            "convert",
            json!({
                "identity": "filament.op.numeric.narrow",
                "laws": [],
                "mode": null,
                "member": {"kind": "type_argument", "declaration": node_id(&family_key("cccc"))},
                "leaves": [],
            }),
            &family_key("cccc"),
            vec![reference(&integer_guard)],
            &[integer_guard.as_str()],
            json!([{"role": "expression", "ordinal": 0}]),
        ),
    ]);
    settle(&mut source);
    let source_ref = fixture_source();
    let source_nodes = source["semantic_graph"]["nodes"].as_array().expect("nodes");
    let source_map = source_nodes
        .iter()
        .enumerate()
        .flat_map(|(position, node)| {
            let start = u64::try_from(position).expect("small fixture position");
            node["occurrences"]
                .as_array()
                .expect("occurrences")
                .iter()
                .map({
                    let source_ref = source_ref.clone();
                    move |occurrence| {
                        json!({
                            "node_id": node["node_id"],
                            "role": occurrence["role"],
                            "ordinal": occurrence["ordinal"],
                            "regions": [{"source": source_ref,
                                "start": start, "end": start + 2}],
                        })
                    }
                })
        })
        .collect::<Vec<_>>();
    source["source_map"] = json!(source_map);
    refresh_identity(&mut source);
    source
}

fn admit_source(value: &Value) -> CheckedPackageV2 {
    match CheckedPackageV2::read(
        &canonical(value),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(value),
    ) {
        CheckedPackageV2ReadResult::Admitted(package) => *package,
        other => panic!("FR-322 guard fixture must admit: {other:?}"),
    }
}

fn profile() -> CompleteLoweringProfileV2 {
    CompleteLoweringProfileV2 {
        reference: LoweringProfileRef {
            authority: "filament".into(),
            identity: "guard-context".into(),
        },
        required_source_selections: Vec::new(),
        supported_tags: CheckedNodeTag::ALL.iter().copied().collect(),
        require_bounds: false,
    }
}

fn package(source: &CheckedPackageV2, roots: &[CheckedNodeId]) -> ContractPackageV1 {
    let lowered = source
        .lower(
            roots,
            &profile(),
            &filament_exact::Bounds::unbounded(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    match ContractPackageWireV1::read(
        lowered.package.canonical_bytes().expect("FR-330 bytes"),
        CheckedPackageReadLimits::bounded(),
        &ContractDependencies::new(),
    ) {
        ContractPackageReadResult::Admitted(package) => *package,
        other => panic!("FR-330 guard package must admit: {other:?}"),
    }
}

fn node_with_operation(
    package: &CheckedPackageV2,
    identity: &str,
) -> filament_contract_model::CheckedSemanticNodeV2 {
    package
        .graph()
        .nodes()
        .find(|node| {
            body_at(&node.wire_body(), "/operation/identity")
                .as_ref()
                .and_then(Value::as_str)
                == Some(identity)
        })
        .map(|node| node.to_owned_wire())
        .expect("fixture operation")
}

fn reference_guard_node(
    package: &CheckedPackageV2,
) -> filament_contract_model::CheckedSemanticNodeV2 {
    package
        .graph()
        .nodes()
        .find(|node| {
            node.node_tag().as_ref() == "expression"
                && node.semantic_form().as_ref() == "reference"
                && body_at(&node.wire_body(), "/target") == Some(node_id(&family_key("a4a4")))
        })
        .map(|node| node.to_owned_wire())
        .expect("shared reference guard")
}

fn occurrence(
    node: &filament_contract_model::CheckedSemanticNodeV2,
    ordinal: u64,
) -> ContractOccurrenceKeyV1 {
    ContractOccurrenceKeyV1 {
        node_id: node.node_id.clone(),
        role: CheckedOccurrenceRole::Expression,
        ordinal,
    }
}

fn lowered<'a>(
    package: &'a ContractPackageV1,
    expression: &CheckedNodeId,
    application: &ContractOccurrenceKeyV1,
    guards: &[ContractPathGuardV1],
) -> Box<filament_contract_model::ContractLoweredGuardContextV1<'a>> {
    match package
        .guard_context(expression, application, guards)
        .expect("admitted guard query")
    {
        ContractGuardContextViewV1::Lowered(context) => context,
        other => panic!("application must be lowered: {other:?}"),
    }
}

fn path_guard(occurrence: ContractOccurrenceKeyV1, holds: bool) -> ContractPathGuardV1 {
    ContractPathGuardV1 { occurrence, holds }
}

#[trace("TC-450", "FR-050-AC-1", "FR-050-AC-2", "FR-050-AC-5")]
#[test]
fn tc_450_guard_context_preserves_order_polarity_identity_and_root_accounting() {
    let source = admit_source(&guard_source());
    let app = node_with_operation(&source, "filament.op.boolean.and");
    let integer_expression = node_with_operation(&source, "filament.op.integer.add");
    let direct_narrow = node_with_operation(&source, "filament.op.numeric.narrow");
    let shared_guard = reference_guard_node(&source);
    let nested_guard = node_with_operation(&source, "filament.op.boolean.not");
    let app_id = app.node_id.clone();
    let app_first = occurrence(&app, 0);
    let app_else = occurrence(&app, 1);
    let guard_outer = occurrence(&shared_guard, 0);
    let guard_inner = occurrence(&nested_guard, 0);
    let guard_repeat = occurrence(&shared_guard, 1);
    let integer_occurrence = occurrence(&integer_expression, 0);
    let narrow_occurrence = occurrence(&direct_narrow, 0);
    let application_only = package(&source, std::slice::from_ref(&app_id));
    let absent_application = typed_key("guard/absent-application");
    assert!(matches!(
        application_only.guard_context(&absent_application, &app_first, &[]),
        Ok(ContractGuardContextViewV1::Absent)
    ));
    let mut unsupported_application_profile = profile();
    unsupported_application_profile
        .supported_tags
        .remove(&CheckedNodeTag::Expression);
    let unsupported_application_lowering = source
        .lower(
            std::slice::from_ref(&app_id),
            &unsupported_application_profile,
            &filament_exact::Bounds::unbounded(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    let unsupported_application = match ContractPackageWireV1::read(
        unsupported_application_lowering
            .package
            .canonical_bytes()
            .expect("bytes"),
        CheckedPackageReadLimits::bounded(),
        &ContractDependencies::new(),
    ) {
        ContractPackageReadResult::Admitted(package) => *package,
        other => panic!("non-lowered application record admits: {other:?}"),
    };
    let ContractGuardContextViewV1::NonLowered(application_record) = unsupported_application
        .guard_context(&app_id, &app_first, &[])
        .expect("non-lowered application disposition")
    else {
        panic!("unsupported application retains its FR-035 disposition");
    };
    assert_eq!(
        application_record.disposition(),
        ContractDispositionV1::Unsupported
    );
    let plain_result_roots = package(
        &source,
        &[
            app_id.clone(),
            integer_expression.node_id.clone(),
            direct_narrow.node_id.clone(),
        ],
    );
    let contextual = package(
        &source,
        &[
            app_id.clone(),
            integer_expression.node_id.clone(),
            direct_narrow.node_id.clone(),
            shared_guard.node_id.clone(),
            nested_guard.node_id.clone(),
        ],
    );
    let first_guard = [path_guard(guard_outer.clone(), true)];
    let (first_guard_context, first_guard_work) =
        contextual.guard_context_with_work_for_test(&app_id, &app_first, &first_guard, u64::MAX);
    assert!(matches!(
        first_guard_context,
        Ok(ContractGuardContextViewV1::Lowered(_))
    ));
    let second_guard_source_count = contextual
        .wire()
        .source_map
        .nodes
        .iter()
        .find(|entry| entry.node_id == guard_inner.node_id)
        .expect("second distinct guard has admitted source entries")
        .occurrences
        .len() as u64;
    let second_root_budget = first_guard_work + 2 + second_guard_source_count;
    let two_distinct_guards = [
        path_guard(guard_outer.clone(), true),
        path_guard(guard_inner.clone(), false),
    ];
    let (over_budget, consumed) = contextual.guard_context_with_work_for_test(
        &app_id,
        &app_first,
        &two_distinct_guards,
        second_root_budget,
    );
    let Err(ContractGuardContextErrorV1::Guard(failure)) = over_budget else {
        panic!("work exhaustion must not return a partial guard context");
    };
    assert_eq!(failure.position, 1);
    assert!(matches!(
        failure.cause,
        ContractGuardContextFailureCauseV1::InvalidBody(
            filament_contract_model::ContractRootViewError::Incomplete(ref incomplete)
        ) if incomplete.limit_kind == filament_contract_model::CheckedPackageLimit::Work
            && incomplete.limit == second_root_budget
    ));
    assert_eq!(consumed, second_root_budget);
    assert!(contextual.wire().feature_accounting.iter().any(|record| {
        record.node_id() == &guard_outer.node_id
            && record.disposition() == ContractDispositionV1::Lowered
    }));
    assert!(contextual.wire().feature_accounting.iter().any(|record| {
        record.node_id() == &guard_inner.node_id
            && record.disposition() == ContractDispositionV1::Lowered
    }));
    assert_ne!(plain_result_roots.wire(), contextual.wire());
    assert_eq!(
        serde_json::to_value(contextual.wire())
            .expect("wire fields")
            .as_object()
            .expect("closed wire object")
            .len(),
        6
    );
    assert!(matches!(
        application_only.guard_context(
            &app_id,
            &app_first,
            &[path_guard(guard_outer.clone(), true)]
        ),
        Err(ContractGuardContextErrorV1::Guard(failure))
            if failure.position == 0
                && failure.cause == ContractGuardContextFailureCauseV1::AbsentRoot
                && failure.occurrence == guard_outer
    ));

    let before_wire = contextual.wire().clone();
    let before_closure = contextual
        .reached_closure(
            &filament_contract_model::ContractSourceKeyV1::from_structural(&app_id)
                .expect("structural source key"),
        )
        .expect("application closure")
        .clone();
    let then_guards = [
        path_guard(guard_outer.clone(), true),
        path_guard(guard_inner.clone(), true),
        path_guard(guard_repeat.clone(), false),
    ];
    let then_view = lowered(&contextual, &app_id, &app_first, &then_guards);
    assert_eq!(then_view.application, app_first);
    assert_eq!(then_view.provenance, &contextual.wire().package);
    assert_eq!(then_view.guards.len(), 3);
    assert_eq!(
        then_view
            .guards
            .iter()
            .map(|guard| (guard.occurrence.clone(), guard.holds))
            .collect::<Vec<_>>(),
        vec![
            (guard_outer.clone(), true),
            (guard_inner.clone(), true),
            (guard_repeat.clone(), false),
        ]
    );
    for guard in &then_view.guards {
        assert_eq!(guard.expression.node_id, guard.occurrence.node_id);
        assert!(guard.source.node_id == guard.occurrence.node_id);
        assert_eq!(guard.source.role, CheckedOccurrenceRole::Expression);
        assert_eq!(guard.source.ordinal, guard.occurrence.ordinal);
        assert!(guard.selected_references.is_empty());
    }

    let else_guards = [path_guard(guard_inner.clone(), false)];
    let else_view = lowered(&contextual, &app_id, &app_else, &else_guards);
    assert_eq!(else_view.application.ordinal, 1);
    assert_eq!(else_view.guards.len(), 1);
    assert!(!else_view.guards[0].holds);
    let unguarded = lowered(&contextual, &app_id, &app_first, &[]);
    assert!(unguarded.guards.is_empty());
    let repeated_guards = (0..65)
        .map(|position| path_guard(guard_outer.clone(), position % 2 == 0))
        .collect::<Vec<_>>();
    let repeated_view = lowered(&contextual, &app_id, &app_first, &repeated_guards);
    assert_eq!(repeated_view.guards.len(), repeated_guards.len());
    assert!(
        repeated_view
            .guards
            .iter()
            .zip(&repeated_guards)
            .all(
                |(actual, supplied)| actual.occurrence == supplied.occurrence
                    && actual.holds == supplied.holds
            )
    );
    let result_without_guards = match plain_result_roots
        .result_context(
            &source_key(&integer_expression.node_id),
            &integer_occurrence,
            Some(&narrow_occurrence),
            BoundedDomainForm::IntegerRange,
        )
        .expect("FR-049 query without guard roots")
    {
        ContractResultViewV1::Lowered(result) => result.context.clone(),
        other => panic!("integer result root is lowered: {other:?}"),
    };
    let result_with_guards = match contextual
        .result_context(
            &source_key(&integer_expression.node_id),
            &integer_occurrence,
            Some(&narrow_occurrence),
            BoundedDomainForm::IntegerRange,
        )
        .expect("FR-049 query with guard roots")
    {
        ContractResultViewV1::Lowered(result) => result.context.clone(),
        other => panic!("integer result root is lowered: {other:?}"),
    };
    assert_eq!(result_with_guards, result_without_guards);
    assert!(matches!(
        result_with_guards,
        ContractResultContextV1::Narrowed { .. }
    ));
    assert_eq!(contextual.wire(), &before_wire);
    assert_eq!(
        contextual
            .reached_closure(
                &filament_contract_model::ContractSourceKeyV1::from_structural(&app_id)
                    .expect("structural source key")
            )
            .expect("same closure"),
        before_closure
    );
}

#[trace("TC-450", "FR-050-AC-3")]
#[test]
fn tc_450_guard_context_charges_source_root_search_before_returning_a_prefix() {
    let source = admit_source(&guard_source());
    let app = node_with_operation(&source, "filament.op.boolean.and");
    let guard = reference_guard_node(&source);
    let app_id = app.node_id.clone();
    let app_occurrence = occurrence(&app, 0);
    let guard_occurrence = occurrence(&guard, 0);
    let context = package(&source, &[app_id.clone(), guard.node_id.clone()]);

    let (empty_context, empty_work) =
        context.guard_context_with_work_for_test(&app_id, &app_occurrence, &[], u64::MAX);
    assert!(matches!(
        empty_context,
        Ok(ContractGuardContextViewV1::Lowered(_))
    ));

    let guard_key = filament_contract_model::ContractSourceKeyV1::from_v2_request(
        &source,
        &guard_occurrence.node_id,
    )
    .expect("guard has a structural source key");
    let filament_contract_model::ContractRootViewV1::Lowered(reached) = context
        .reached_closure(&guard_key)
        .expect("guard reaches its admitted output root")
    else {
        panic!("guard root is lowered");
    };
    let mut output_roots = context
        .wire()
        .source_map
        .nodes
        .iter()
        .map(|entry| entry.node_id.clone())
        .collect::<Vec<_>>();
    output_roots.sort();
    let candidates = output_roots
        .iter()
        .position(|output| output == &reached.root.node_id)
        .expect("reached output root has a source-map row") as u64
        + 1;

    // The no-guard query accounts for the shared index/application prefix.
    // The extra one is the guard-entry charge; charging the first N-1 source
    // root candidates then reaches exactly this cap before the Nth comparison.
    let work_limit = empty_work + candidates;
    let (guard_context, consumed) = context.guard_context_with_work_for_test(
        &app_id,
        &app_occurrence,
        &[path_guard(guard_occurrence, true)],
    );
    let Err(ContractGuardContextErrorV1::Guard(failure)) = guard_context else {
        panic!("source-root search exhaustion must return no guard prefix");
    };
    assert_eq!(failure.position, 0);
    assert!(matches!(
        failure.cause,
        ContractGuardContextFailureCauseV1::InvalidBody(
            filament_contract_model::ContractRootViewError::Incomplete(ref incomplete)
        ) if incomplete.limit_kind == filament_contract_model::CheckedPackageLimit::Work
            && incomplete.limit == work_limit
            && incomplete.consumed == work_limit + 1
    ));
    assert_eq!(consumed, work_limit);
}

#[trace("TC-450", "FR-050-AC-3", "FR-050-AC-4")]
#[test]
fn tc_450_guard_context_refuses_first_bad_occurrence_without_a_prefix() {
    let source_value = guard_source();
    let source = admit_source(&source_value);
    let app = node_with_operation(&source, "filament.op.boolean.and");
    let reference_guard = reference_guard_node(&source);
    let nested_guard = node_with_operation(&source, "filament.op.boolean.not");
    let integer_guard = node_with_operation(&source, "filament.op.integer.add");
    let non_expression = source
        .graph()
        .nodes()
        .find(|node| *node.node_id == typed_key(&family_key("aaaa")))
        .map(|node| node.to_owned_wire())
        .expect("Boolean scalar node");
    let app_id = app.node_id.clone();
    let app_occurrence = occurrence(&app, 0);
    let good = occurrence(&reference_guard, 0);
    let context = package(
        &source,
        &[
            app_id.clone(),
            reference_guard.node_id.clone(),
            nested_guard.node_id.clone(),
            integer_guard.node_id.clone(),
            non_expression.node_id.clone(),
        ],
    );

    let absent = ContractOccurrenceKeyV1 {
        node_id: typed_key("guard/absent-guard"),
        role: CheckedOccurrenceRole::Expression,
        ordinal: 0,
    };
    let wrong_role = ContractOccurrenceKeyV1 {
        role: CheckedOccurrenceRole::Generated,
        ..good.clone()
    };
    let stale_ordinal = ContractOccurrenceKeyV1 {
        ordinal: 99,
        ..good.clone()
    };
    let non_boolean = occurrence(&integer_guard, 0);
    let wrong_form = occurrence(&non_expression, 0);
    for (occurrence, cause) in [
        (absent, ContractGuardContextFailureCauseV1::AbsentRoot),
        (
            wrong_role,
            ContractGuardContextFailureCauseV1::WrongOccurrenceRole,
        ),
        (
            stale_ordinal,
            ContractGuardContextFailureCauseV1::StaleOccurrenceOrdinal,
        ),
        (
            non_boolean,
            ContractGuardContextFailureCauseV1::NonBooleanExpression,
        ),
        (
            wrong_form,
            ContractGuardContextFailureCauseV1::WrongNodeForm,
        ),
    ] {
        let result = context.guard_context(
            &app_id,
            &app_occurrence,
            &[
                path_guard(good.clone(), true),
                path_guard(occurrence.clone(), false),
            ],
        );
        assert!(matches!(
            result,
            Err(ContractGuardContextErrorV1::Guard(failure))
                if failure.position == 1
                    && failure.occurrence == occurrence
                    && failure.cause == cause
        ));
    }

    let mut missing_source = context.clone();
    assert!(missing_source.fault_inject_missing_source_for_test(&good.node_id));
    assert!(matches!(
        missing_source.guard_context(
            &app_id,
            &app_occurrence,
            &[path_guard(good.clone(), true)]
        ),
        Err(ContractGuardContextErrorV1::Guard(failure))
            if failure.position == 0
                && failure.cause == ContractGuardContextFailureCauseV1::MissingSourceMapEntry
                && failure.source.is_none()
    ));

    let mut inconsistent_body = context.clone();
    assert!(inconsistent_body.fault_inject_invalid_body_for_test(&nested_guard.node_id));
    let invalid_body_result = inconsistent_body.guard_context(
        &app_id,
        &app_occurrence,
        &[
            path_guard(good.clone(), true),
            path_guard(occurrence(&nested_guard, 0), false),
        ],
    );
    assert!(
        matches!(
            &invalid_body_result,
            Err(ContractGuardContextErrorV1::Guard(failure))
                if failure.position == 1
                    && matches!(failure.cause,
                        ContractGuardContextFailureCauseV1::InvalidBody(_))
        ),
        "{invalid_body_result:?}"
    );

    let mut unsupported_profile = profile();
    unsupported_profile
        .supported_tags
        .remove(&CheckedNodeTag::Temporal);
    let unsupported_key = family_key("a2a2");
    let unsupported_lowering = source.lower(
        &[app_id.clone(), typed_key(&unsupported_key)],
        &unsupported_profile,
    );
    let unsupported_package = match ContractPackageWireV1::read(
        unsupported_lowering
            .package
            .canonical_bytes()
            .expect("bytes"),
        CheckedPackageReadLimits::bounded(),
        &ContractDependencies::new(),
    ) {
        ContractPackageReadResult::Admitted(package) => *package,
        other => panic!("unsupported root package admits: {other:?}"),
    };
    let unsupported_guard = ContractOccurrenceKeyV1 {
        node_id: typed_key(&unsupported_key),
        role: CheckedOccurrenceRole::Expression,
        ordinal: 0,
    };
    let unsupported_result = unsupported_package.guard_context(
        &app_id,
        &app_occurrence,
        &[path_guard(unsupported_guard.clone(), true)],
    );
    assert!(
        matches!(
            &unsupported_result,
            Err(ContractGuardContextErrorV1::Guard(failure))
                if failure.position == 0
                    && failure.occurrence == unsupported_guard
                    && failure.cause == ContractGuardContextFailureCauseV1::NonLoweredRoot {
                        disposition: ContractDispositionV1::Unsupported
                    }
        ),
        "{unsupported_result:?}"
    );
}

#[trace("TC-450", "FR-050-AC-3", "FR-050-AC-4")]
#[test]
fn tc_450_unrepresented_guard_key_cannot_gain_authority_from_its_body_position() {
    let source = admit_source(&guard_source());
    let app = node_with_operation(&source, "filament.op.boolean.and");
    let represented_parameter = source
        .graph()
        .nodes()
        .find(|node| *node.node_id == typed_key(&family_key("a4a4")))
        .map(|node| node.to_owned_wire())
        .expect("parameter in the application's ordinary forward closure");
    let app_id = app.node_id.clone();
    let app_occurrence = occurrence(&app, 0);
    let guard_occurrence = occurrence(&represented_parameter, 0);
    let application_only = package(&source, std::slice::from_ref(&app_id));
    assert!(
        application_only
            .wire()
            .semantic_graph
            .nodes
            .iter()
            .any(|node| node.node_id == guard_occurrence.node_id)
    );
    assert!(matches!(
        application_only.guard_context(
            &app_id,
            &app_occurrence,
            &[path_guard(guard_occurrence.clone(), true)]
        ),
        Err(ContractGuardContextErrorV1::Guard(failure))
            if failure.cause == ContractGuardContextFailureCauseV1::AbsentRoot
                && failure.occurrence == guard_occurrence
    ));

    let contextual = package(&source, &[app_id.clone(), guard_occurrence.node_id.clone()]);
    let plausible_but_unrepresented = ContractOccurrenceKeyV1 {
        node_id: typed_key("guard/plausible-caller"),
        role: CheckedOccurrenceRole::Expression,
        ordinal: 0,
    };
    assert!(matches!(
        contextual.guard_context(
            &app_id,
            &app_occurrence,
            &[path_guard(plausible_but_unrepresented.clone(), true)]
        ),
        Err(ContractGuardContextErrorV1::Guard(failure))
            if failure.cause == ContractGuardContextFailureCauseV1::AbsentRoot
                && failure.occurrence == plausible_but_unrepresented
    ));
}

#[trace("TC-450", "FR-050-AC-3")]
#[test]
fn tc_450_reader_refuses_a_lowered_guard_root_without_its_node() {
    let source = admit_source(&guard_source());
    let app = node_with_operation(&source, "filament.op.boolean.and");
    let guard = reference_guard_node(&source);
    let app_id = app.node_id.clone();
    let guard_id = guard.node_id.clone();
    let admitted = package(&source, &[app_id.clone(), guard_id.clone()]);
    let mut malformed = serde_json::to_value(admitted.wire()).expect("wire JSON");
    malformed["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .retain(|node| node["node_id"] != serde_json::to_value(&guard_id).expect("guard key"));
    malformed["source_map"]["nodes"]
        .as_array_mut()
        .expect("source nodes")
        .retain(|node| node["node_id"] != serde_json::to_value(&guard_id).expect("guard key"));
    let requested = malformed["source_map"]["requested_items"]
        .as_array_mut()
        .expect("requested items");
    if let Some(entry) = requested.iter_mut().find(|entry| {
        entry["requested_item"] == serde_json::to_value(&guard_id).expect("guard key")
    }) {
        entry["occurrences"] = json!([]);
    }
    let outcome = ContractPackageWireV1::read(
        &canonical(&malformed),
        CheckedPackageReadLimits::bounded(),
        &ContractDependencies::new(),
    );
    assert!(matches!(&outcome, ContractPackageReadResult::Refused(_)));
    assert!(!matches!(&outcome, ContractPackageReadResult::Admitted(_)));
}
