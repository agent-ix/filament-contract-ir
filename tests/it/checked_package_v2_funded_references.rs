// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Bounded reference-only traversal shares the original iterative term owner.

use filament_contract_model::{
    ApplicationOperator, CheckedApplicationOperation, CheckedArtifactRef, CheckedDeclaredNodeId,
    CheckedDimensionOperand, CheckedJson, CheckedNativeTraversalBudget, CheckedNodeId,
    CheckedNodePathSegment, CheckedOperationAnchorBody, CheckedPackageNodeRef, CheckedRational,
    CheckedReferenceTraversalError, CheckedTerm, CheckedTraversalBudget, DimensionTerm,
    LiteralKind, NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource, NominalBody,
    RefinementField, RefinementHistory, RefinementHistoryUpdate, RefinementKey, RefinementObject,
    RefinementOpen, RefinementStep, RefinementStepArgument, RefinementStepTarget,
};
use filament_exact::{Bounds, CancelCause, PhysicalStop, Stop, StorageBudget, StorageClass};
use ix_trace_rs::trace;
use serde_json::json;

fn id(label: &str) -> CheckedNodeId {
    CheckedNodeId {
        package: "references".into(),
        path: vec![CheckedNodePathSegment::Name(label.into())],
        ordinal: 0,
    }
}
fn reference(label: &str) -> CheckedTerm {
    CheckedTerm::reference(id(label))
}
fn map_reference_pair() -> CheckedTerm {
    // MapValue carries ordered key/value pairs in the existing aggregate grammar.
    CheckedTerm::aggregate(vec![CheckedTerm::aggregate(vec![
        reference("map-key"),
        reference("map-value"),
    ])])
}
fn locus() -> NativeJoinLocus {
    NativeJoinLocus {
        source: NativeJoinLocusSource::Package,
        form: "original_references",
    }
}
fn artifact() -> CheckedArtifactRef {
    CheckedArtifactRef {
        authority: "test".into(),
        identity: "selected".into(),
    }
}
fn ratio() -> CheckedRational {
    CheckedRational {
        numerator: "1".into(),
        denominator: "1".into(),
    }
}
fn foreign() -> CheckedDimensionOperand {
    CheckedDimensionOperand::Package(CheckedPackageNodeRef {
        package: "foreign".into(),
        node: CheckedDeclaredNodeId::try_new(CheckedNodeId {
            package: "foreign".into(),
            path: vec![CheckedNodePathSegment::Name("foreign-dimension".into())],
            ordinal: 0,
        })
        .unwrap(),
    })
}
fn equivalence(local: bool) -> CheckedTerm {
    CheckedTerm::NominalBody(Box::new(
        NominalBody::try_dimension_equivalence(
            [
                if local {
                    CheckedDimensionOperand::Local(id("equivalence-local"))
                } else {
                    foreign()
                },
                foreign(),
            ],
            ratio(),
        )
        .unwrap(),
    ))
}
fn open() -> RefinementStepArgument {
    RefinementStepArgument::Open(RefinementOpen {
        term: "open".into(),
    })
}
fn argument(label: &str) -> RefinementStepArgument {
    RefinementStepArgument::Term(Box::new(reference(label)))
}
fn refinement() -> CheckedTerm {
    CheckedTerm::Refinement {
        name: "mapping".into(),
        abstract_key: Box::new(RefinementKey::Local(id("excluded-abstract"))),
        profile: artifact(),
        populations: vec![],
        objects: vec![RefinementObject {
            abstract_type: RefinementKey::Local(id("excluded-type")),
            concrete_type: id("excluded-concrete"),
            fields: vec![
                RefinementField {
                    name: "first".into(),
                    expression: reference("object-first"),
                },
                RefinementField {
                    name: "second".into(),
                    expression: reference("object-second"),
                },
            ],
        }],
        steps: vec![
            RefinementStep {
                source_class: "operation".into(),
                source_node: Some(id("excluded-step")),
                target: RefinementStepTarget::Operation {
                    operation: RefinementKey::Local(id("excluded-operation")),
                    target_type: RefinementKey::Local(id("excluded-target")),
                    receiver: Box::new(reference("receiver")),
                    arguments: vec![open(), argument("operation-argument"), open()],
                },
            },
            RefinementStep {
                source_class: "protocol".into(),
                source_node: None,
                target: RefinementStepTarget::ProtocolStep {
                    class: "step".into(),
                    node: Some(RefinementKey::Local(id("excluded-protocol"))),
                    arguments: vec![open(), argument("protocol-argument")],
                },
            },
            RefinementStep {
                source_class: "stutter".into(),
                source_node: None,
                target: RefinementStepTarget::Stutter,
            },
            RefinementStep {
                source_class: "any".into(),
                source_node: None,
                target: RefinementStepTarget::Any,
            },
        ],
        histories: vec![RefinementHistory {
            concrete_type: id("excluded-history-owner"),
            name: "history".into(),
            type_id: id("excluded-history-type"),
            initial: reference("history-initial"),
            updates: vec![RefinementHistoryUpdate {
                operation: id("excluded-update"),
                expression: reference("history-update"),
            }],
        }],
        assume: vec![],
        ensure: vec![],
        protocol: None,
        abstract_internal: None,
        class_catalog: None,
    }
}
fn all_forms() -> CheckedTerm {
    // The operation record is intentionally not admitted. Reference-only
    // traversal follows its argument without reading operation-member IDs.
    let operation: CheckedApplicationOperation = serde_json::from_value(json!({
        "identity":"unadmitted", "laws":[], "mode":null, "member":null,"leaves":[],
    }))
    .unwrap();
    CheckedTerm::aggregate(vec![
        CheckedTerm::binding_with_binder("binding", id("binder"), reference("binding-value")),
        CheckedTerm::Application {
            operator: ApplicationOperator::Call,
            operation,
            result_type: id("excluded-result"),
            arguments: vec![reference("argument")],
            temporal_profile: None,
        },
        CheckedTerm::OperationAnchorBody(Box::new(CheckedOperationAnchorBody {
            members: [
                reference("anchor-context"),
                reference("anchor-operation"),
                reference("anchor-frame"),
            ],
            execution_point: None,
        })),
        CheckedTerm::ExtensionForm {
            definition: artifact(),
            node_kind: "kind".into(),
            clauses: vec![reference("extension-first"), reference("extension-second")],
        },
        CheckedTerm::NominalBody(Box::new(
            NominalBody::try_enum(false, vec!["Case".into()]).unwrap(),
        )),
        CheckedTerm::NominalBody(Box::new(
            NominalBody::try_dimension(
                false,
                vec![DimensionTerm {
                    dimension_node_id: id("dimension"),
                    exponent: "1".into(),
                }],
            )
            .unwrap(),
        )),
        CheckedTerm::NominalBody(Box::new(
            NominalBody::try_unit(
                id("unit-dimension"),
                Some(id("unit-target")),
                ratio(),
                ratio(),
            )
            .unwrap(),
        )),
        equivalence(true),
        refinement(),
        CheckedTerm::Literal {
            type_id: id("excluded-literal-type"),
            value_kind: LiteralKind::Integer,
            value: CheckedJson::from_serializable(&json!("42")).unwrap(),
        },
        CheckedTerm::DependencyReference {
            package: "dependency".into(),
            node: id("excluded-dependency"),
        },
        CheckedTerm::Frame {
            modifies: vec![],
            creates: vec![id("excluded-create")],
            deletes: vec![id("excluded-delete")],
            deletes_scoped: vec![],
        },
        CheckedTerm::AbstractionRelation {
            objects: vec![],
            populations: vec![],
            frames: vec![],
            relationships: vec![],
        },
        CheckedTerm::ModelCorrespondence {
            literal_types: vec![id("excluded-correspondence-type")],
            members: vec![],
        },
        CheckedTerm::ImplementationGuarantee {
            clause: id("excluded-clause"),
            relation: id("excluded-relation"),
            initial: vec![],
            progress: vec![],
            environment: vec![],
        },
        CheckedTerm::ComponentComposition {
            rule: "rule".into(),
            composition_profile: None,
            components: vec![],
            guarantees: vec![],
            relies: vec![],
            liveness_dependencies: vec![],
            supplies: vec![],
            environment: vec![],
        },
        map_reference_pair(),
        reference("repeated"),
        reference("repeated"),
    ])
}

/// The caller's own error type: every stop reaches the caller wrapped in it.
#[derive(Debug, PartialEq)]
struct Original(Stop);
impl From<Stop> for Original {
    fn from(stop: Stop) -> Self {
        Self(stop)
    }
}

/// A caller budget with its own value bounds, cancellation and storage owner.
struct Ledger {
    bounds: Bounds,
    storage: StorageBudget,
}
impl Ledger {
    fn bounded(storage_bound: u64) -> Self {
        Self {
            bounds: filament_contract_model::exact_fixture::bounds(),
            storage: StorageBudget::new(StorageClass::Workspace, storage_bound),
        }
    }
    fn unlimited() -> Self {
        Self::bounded(1 << 30)
    }
}
impl CheckedTraversalBudget for Ledger {
    type Error = Original;
    fn bounds(&self) -> &Bounds {
        &self.bounds
    }
    fn storage(&self) -> &StorageBudget {
        &self.storage
    }
}
fn collect<'a, B: CheckedTraversalBudget + ?Sized>(
    term: &'a CheckedTerm,
    ledger: &mut B,
) -> Result<Vec<&'a CheckedNodeId>, CheckedReferenceTraversalError<B::Error>> {
    let mut targets = Vec::new();
    term.visit_reference_targets_with_budget(ledger, locus(), |target, _| {
        targets.push(target);
        Ok(())
    })?;
    Ok(targets)
}
fn caller_stop(error: CheckedReferenceTraversalError<Original>) -> Stop {
    match error {
        CheckedReferenceTraversalError::Budget(Original(stop)) => stop,
        other => panic!("expected the caller's own stop, got {other:?}"),
    }
}
fn native_stop(error: CheckedReferenceTraversalError<Stop>) -> Stop {
    match error {
        CheckedReferenceTraversalError::Budget(stop) => stop,
        other => panic!("expected the caller's own stop, got {other:?}"),
    }
}
fn workspace_limit(stop: &Stop, bound: u64) -> bool {
    matches!(stop, Stop::Physical(PhysicalStop::WorkspaceLimit { bound: limit, .. }) if *limit == bound)
}

#[trace("FR-038-AC-667", "FR-038-AC-669")]
#[test]
fn funded_reference_targets_preserve_all_closed_specialized_orders_and_exclusions() {
    let term = all_forms();
    let expected: Vec<_> = [
        "binder",
        "binding-value",
        "argument",
        "anchor-context",
        "anchor-operation",
        "anchor-frame",
        "extension-first",
        "extension-second",
        "dimension",
        "unit-dimension",
        "unit-target",
        "equivalence-local",
        "object-first",
        "object-second",
        "receiver",
        "operation-argument",
        "protocol-argument",
        "history-initial",
        "history-update",
        "map-key",
        "map-value",
        "repeated",
        "repeated",
    ]
    .into_iter()
    .map(id)
    .collect();
    let mut ledger = Ledger::unlimited();
    let actual = collect(&term, &mut ledger).unwrap();
    assert_eq!(actual, expected.iter().collect::<Vec<_>>());
    assert_eq!(actual, term.reference_targets());
    let CheckedTerm::Aggregate { members, .. } = &term else {
        unreachable!()
    };
    let CheckedTerm::Reference { target } = &members[members.len() - 2] else {
        unreachable!()
    };
    assert!(std::ptr::eq(actual[21], target));
}

#[trace(
    "FR-038-AC-667",
    "FR-038-AC-669",
    "FR-358-AC-2",
    "FR-358-AC-3",
    "FR-358-AC-21",
    "FR-358-AC-22"
)]
#[test]
fn funded_reference_targets_stop_on_every_storage_bound_below_the_need_with_a_callback_prefix() {
    let term = CheckedTerm::aggregate(vec![
        reference("first"),
        map_reference_pair(),
        CheckedTerm::aggregate(vec![reference("second"), reference("first")]),
    ]);
    let mut measured = Ledger::unlimited();
    let expected = collect(&term, &mut measured).unwrap();
    assert_eq!(expected, term.reference_targets());
    assert_eq!(measured.storage.live(), 0);
    let mut sufficient = None;
    for bound in 0..=(1u64 << 16) {
        let mut ledger = Ledger::bounded(bound);
        let mut prefix = Vec::new();
        let result = term.visit_reference_targets_with_budget(&mut ledger, locus(), |target, _| {
            prefix.push(target);
            Ok(())
        });
        assert_eq!(
            ledger.storage.live(),
            0,
            "nothing stays live after the walk"
        );
        match result {
            Ok(()) => {
                assert_eq!(prefix, expected);
                sufficient = Some(bound);
                break;
            }
            Err(error) => {
                assert!(workspace_limit(&caller_stop(error), bound));
                assert_eq!(prefix, expected[..prefix.len()]);
                let mut again = Ledger::bounded(bound);
                assert!(workspace_limit(
                    &caller_stop(collect(&term, &mut again).unwrap_err()),
                    bound
                ));
            }
        }
    }
    assert!(sufficient.is_some_and(|bound| bound > 0));
}

#[trace("FR-038-AC-667", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn funded_reference_callback_uses_same_original_budget_and_stops_without_a_complete_result() {
    let term = CheckedTerm::aggregate(vec![
        reference("first"),
        reference("second"),
        reference("third"),
    ]);
    let mut original_ledger = Ledger::unlimited();
    let original_address = &original_ledger as *const Ledger;
    let mut seen = Vec::new();
    let refusal = Original(Stop::Cancelled {
        cause: CancelCause::Requested,
    });
    let error = term
        .visit_reference_targets_with_budget(&mut original_ledger, locus(), |target, caller| {
            assert_eq!(caller as *const Ledger, original_address);
            let lease = caller.storage().reserve(7)?;
            assert!(caller.storage().live() >= 7);
            drop(lease);
            if seen.len() == 1 {
                return Err(Original(Stop::Cancelled {
                    cause: CancelCause::Requested,
                }));
            }
            seen.push(target);
            Ok(())
        })
        .unwrap_err();
    assert!(
        matches!(error, CheckedReferenceTraversalError::Budget(ref callback) if *callback == refusal),
        "the callback's own error returns unchanged"
    );
    assert_eq!(seen, [&id("first")]);
    assert_eq!(original_ledger.storage.live(), 0);
}

#[trace("FR-038-AC-667", "FR-038-AC-669")]
#[test]
fn funded_reference_walk_is_iterative_and_revisits_repeated_shared_identity_edges() {
    let shared = std::sync::Arc::new(id("shared"));
    let target = CheckedNodeId {
        package: "references".into(),
        path: vec![CheckedNodePathSegment::Node(shared)],
        ordinal: 0,
    };
    let mut term = CheckedTerm::aggregate(vec![
        CheckedTerm::reference(target.clone()),
        CheckedTerm::reference(target.clone()),
    ]);
    for _ in 0..4096 {
        term = CheckedTerm::aggregate(vec![term]);
    }
    let mut ledger = Ledger::unlimited();
    assert_eq!(collect(&term, &mut ledger).unwrap(), [&target, &target]);
    assert_eq!(term.reference_targets(), [&target, &target]);
    assert_eq!(ledger.storage.live(), 0);
    // Drain the deep fixture iteratively too; the test does not depend on
    // Rust's recursive destructor stack to dispose of its authored input.
    loop {
        match term {
            CheckedTerm::Aggregate { mut members, .. } if members.len() == 1 => {
                term = members.pop().unwrap()
            }
            _ => break,
        }
    }
}

#[trace(
    "FR-038-AC-667",
    "FR-038-AC-669",
    "FR-358-AC-2",
    "FR-358-AC-3",
    "FR-358-AC-21"
)]
#[test]
fn funded_reference_skipped_nominal_foreign_and_open_argument_forms_match_plain_and_observe_cancel()
{
    let term = equivalence(false);
    let mut ledger = Ledger::unlimited();
    assert!(collect(&term, &mut ledger).unwrap().is_empty());
    assert!(term.reference_targets().is_empty());
    let mut cancelled = Ledger::unlimited();
    cancelled.bounds.cancel().cancel(CancelCause::Deadline);
    assert_eq!(
        caller_stop(collect(&term, &mut cancelled).unwrap_err()),
        Stop::Cancelled {
            cause: CancelCause::Deadline
        }
    );
    let mut term = refinement();
    let mut with_open = Ledger::unlimited();
    let targets = collect(&term, &mut with_open).unwrap().len();
    assert_eq!(targets, term.reference_targets().len());
    let CheckedTerm::Refinement { steps, .. } = &mut term else {
        unreachable!()
    };
    let RefinementStepTarget::Operation { arguments, .. } = &mut steps[0].target else {
        unreachable!()
    };
    arguments.retain(|argument| matches!(argument, RefinementStepArgument::Term(_)));
    let mut without_open = Ledger::unlimited();
    assert_eq!(
        collect(&term, &mut without_open).unwrap().len(),
        targets,
        "open arguments add no reference target"
    );
    assert_eq!(with_open.storage.live(), 0);
    assert_eq!(without_open.storage.live(), 0);
}

#[trace("FR-038-AC-667", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn funded_reference_native_adapter_stops_on_a_small_storage_bound_and_returns_original_cancel_cause(
) {
    let term = all_forms();
    let bounds = filament_contract_model::exact_fixture::bounds();
    let measured_storage = StorageBudget::new(StorageClass::Workspace, 1 << 30);
    let mut expected = Vec::new();
    term.visit_reference_targets_with_budget(
        &mut CheckedNativeTraversalBudget::new(&bounds, &measured_storage),
        locus(),
        |target, _| {
            expected.push(target);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(expected, term.reference_targets());
    assert_eq!(measured_storage.live(), 0);

    let small = StorageBudget::new(StorageClass::Workspace, 0);
    let error = term
        .visit_reference_targets_with_budget(
            &mut CheckedNativeTraversalBudget::new(&bounds, &small),
            locus(),
            |_, _| Ok(()),
        )
        .unwrap_err();
    assert!(workspace_limit(&native_stop(error), 0));
    assert_eq!(small.live(), 0);

    let mut budget = NativeJoinBudget::new(1_000_000, 0);
    let error = term
        .visit_reference_targets_with_budget(&mut budget, locus(), |_, _| Ok(()))
        .unwrap_err();
    assert!(workspace_limit(&native_stop(error), 0));
    assert_eq!(budget.visit_denial(), None);

    let during = filament_contract_model::exact_fixture::bounds();
    let storage = StorageBudget::new(StorageClass::Workspace, 1 << 30);
    let mut count = 0;
    let error = term
        .visit_reference_targets_with_budget(
            &mut CheckedNativeTraversalBudget::new(&during, &storage),
            locus(),
            |_, _| {
                count += 1;
                during.cancel().cancel(CancelCause::Deadline);
                Ok(())
            },
        )
        .unwrap_err();
    assert_eq!(
        native_stop(error),
        Stop::Cancelled {
            cause: CancelCause::Deadline
        }
    );
    assert_eq!(count, 1);
    assert_eq!(storage.live(), 0);
}

#[trace("FR-038-AC-667", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn funded_reference_stack_holds_live_storage_during_the_walk_and_releases_it() {
    let term = CheckedTerm::aggregate(vec![reference("first"), reference("second")]);
    let mut caller = Ledger::unlimited();
    let mut visited = 0;
    let mut peak = 0;
    term.visit_reference_targets_with_budget(&mut caller, locus(), |_, budget| {
        visited += 1;
        peak = peak.max(budget.storage.live());
        Ok(())
    })
    .unwrap();
    assert_eq!(visited, 2);
    assert!(
        peak > 0,
        "the pending stack holds live storage during the walk"
    );
    assert_eq!(caller.storage.live(), 0, "the stack releases on completion");
}
