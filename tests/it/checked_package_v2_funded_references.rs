// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Funded reference-only traversal shares the original iterative term owner.

use crate::support::funding_replay::{assert_observed_step_order, Replay};
use filament_contract_model::{
    ApplicationOperator, CheckedApplicationOperation, CheckedArtifactRef, CheckedDeclaredNodeId,
    CheckedDimensionOperand, CheckedJson, CheckedNativeTraversalBudget, CheckedNodeId,
    CheckedNodePathSegment, CheckedOperationAnchorBody, CheckedPackageNodeRef, CheckedRational,
    CheckedReferenceTraversalError, CheckedTerm, CheckedTraversalBudget,
    CheckedTraversalBudgetError, CheckedTraversalCharge, DimensionTerm, LiteralKind,
    NativeJoinBudget, NativeJoinChargeKind, NativeJoinLocus, NativeJoinLocusSource, NominalBody,
    RefinementField, RefinementHistory, RefinementHistoryUpdate, RefinementKey, RefinementObject,
    RefinementOpen, RefinementStep, RefinementStepArgument, RefinementStepTarget,
};
use filament_exact::funding_replay::assert_deny_each;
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

#[derive(Debug)]
struct Original;
static ORIGINAL: Original = Original;
struct Ledger {
    limits: [u128; 3],
    paid: [u128; 3],
    events: Vec<CheckedTraversalCharge>,
    denied: Option<CheckedTraversalCharge>,
    deny_at: Option<usize>,
}
impl Ledger {
    fn new(limits: [u128; 3]) -> Self {
        Self {
            limits,
            paid: [0; 3],
            events: vec![],
            denied: None,
            deny_at: None,
        }
    }
    fn unlimited() -> Self {
        Self::new([u128::MAX; 3])
    }
}
impl CheckedTraversalBudget for Ledger {
    type Error = &'static Original;
    fn charge(&mut self, event: CheckedTraversalCharge) -> Result<(), Self::Error> {
        let amounts = match event {
            CheckedTraversalCharge::Work { units, locus: at } => {
                assert_eq!(at, locus());
                [units, 0, 0]
            }
            CheckedTraversalCharge::Storage {
                footprint,
                locus: at,
            } => {
                assert_eq!(at, locus());
                [0, footprint.logical_units, footprint.owned_bytes]
            }
            CheckedTraversalCharge::AllocationReservation { locus: at, .. } => {
                assert_eq!(at, locus());
                [0; 3]
            }
        };
        if self.denied.is_some()
            || self.deny_at == Some(self.events.len())
            || (0..3).any(|index| amounts[index] > self.limits[index] - self.paid[index])
        {
            self.denied.get_or_insert(event);
            return Err(&ORIGINAL);
        }
        for (paid, amount) in self.paid.iter_mut().zip(amounts) {
            *paid += amount;
        }
        self.events.push(event);
        Ok(())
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
fn original(error: CheckedReferenceTraversalError<&Original>) {
    assert!(
        matches!(error, CheckedReferenceTraversalError::Budget(original) if std::ptr::eq(original, &ORIGINAL))
    );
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
fn funded_reference_targets_use_exact_remaining_original_bounds_and_paid_callback_prefixes() {
    let term = CheckedTerm::aggregate(vec![
        reference("first"),
        map_reference_pair(),
        CheckedTerm::aggregate(vec![reference("second"), reference("first")]),
    ]);
    let preconsumed = [7, 11, 13];
    let mut measured = Ledger::unlimited();
    measured.paid = preconsumed;
    let expected = collect(&term, &mut measured).unwrap();
    let mut exact = Ledger::new(measured.paid);
    exact.paid = preconsumed;
    assert_eq!(collect(&term, &mut exact).unwrap(), expected);
    assert_eq!(exact.paid, measured.paid);
    for resource in 0..3 {
        for cap in [preconsumed[resource], measured.paid[resource] - 1] {
            let mut limits = measured.paid;
            limits[resource] = cap;
            let mut denied = Ledger::new(limits);
            denied.paid = preconsumed;
            let mut prefix = Vec::new();
            original(
                term.visit_reference_targets_with_budget(&mut denied, locus(), |target, _| {
                    prefix.push(target);
                    Ok(())
                })
                .unwrap_err(),
            );
            assert_eq!(prefix, expected[..prefix.len()]);
            assert_eq!(denied.events, measured.events[..denied.events.len()]);
            assert!(denied.paid[resource] <= cap);
            let paid = denied.paid;
            let first = denied.denied;
            original(collect(&term, &mut denied).unwrap_err());
            assert_eq!(denied.paid, paid);
            assert_eq!(denied.denied, first);
        }
    }
    assert_deny_each(
        |gate| {
            let mut prefix = Vec::new();
            let result = term.visit_reference_targets_with_budget(
                &mut Replay(gate),
                locus(),
                |target, _| {
                    prefix.push(target);
                    Ok(())
                },
            );
            match result {
                Ok(()) => assert_eq!(prefix, expected),
                Err(_) => assert_eq!(prefix, expected[..prefix.len()]),
            }
            result.map_err(|error| match error {
                CheckedReferenceTraversalError::Budget(index) => index,
                other => panic!("original caller denial required: {other:?}"),
            })
        },
        |index| index,
    );
    assert_observed_step_order(|gate| {
        term.visit_reference_targets_with_budget(&mut Replay(gate), locus(), |_, _| Ok(()))
            .map_err(|error| match error {
                CheckedReferenceTraversalError::Budget(index) => index,
                other => panic!("original caller denial required: {other:?}"),
            })
    });
}

#[trace("FR-038-AC-667", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn funded_reference_callback_uses_same_original_meter_and_stops_without_a_complete_result() {
    let term = CheckedTerm::aggregate(vec![
        reference("first"),
        reference("second"),
        reference("third"),
    ]);
    let mut original_ledger = Ledger::unlimited();
    let original_address = &original_ledger as *const Ledger;
    let mut seen = Vec::new();
    original(
        term.visit_reference_targets_with_budget(
            &mut original_ledger,
            locus(),
            |target, caller| {
                assert_eq!(caller as *const Ledger, original_address);
                caller.charge(CheckedTraversalCharge::Work {
                    units: 7,
                    locus: locus(),
                })?;
                if seen.len() == 1 {
                    return Err(&ORIGINAL);
                }
                seen.push(target);
                Ok(())
            },
        )
        .unwrap_err(),
    );
    assert_eq!(seen, [&id("first")]);
    assert!(matches!(
        original_ledger.events.last(),
        Some(CheckedTraversalCharge::Work { units: 7, .. })
    ));
    assert!(
        original_ledger.denied.is_none(),
        "callback refusal stays distinct from ledger exhaustion"
    );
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
fn funded_reference_skipped_nominal_foreign_and_open_argument_inspections_are_paid() {
    let term = equivalence(false);
    let mut ledger = Ledger::unlimited();
    assert!(collect(&term, &mut ledger).unwrap().is_empty());
    let seen_denials = assert_deny_each(
        |gate| {
            collect(&term, &mut Replay(gate))
                .map(drop)
                .map_err(|error| match error {
                    CheckedReferenceTraversalError::Budget(index) => index,
                    other => panic!("original caller denial required: {other:?}"),
                })
        },
        |index| index,
    )
    .events
    .len();
    let empty = CheckedTerm::NominalBody(Box::new(
        NominalBody::try_enum(false, vec!["Case".into()]).unwrap(),
    ));
    let mut empty_ledger = Ledger::unlimited();
    assert!(collect(&empty, &mut empty_ledger).unwrap().is_empty());
    assert_eq!(
        ledger.paid[0] - empty_ledger.paid[0],
        2,
        "both skipped foreign operands are inspected"
    );
    assert!(seen_denials > 2);
    let mut term = refinement();
    let mut with_open = Ledger::unlimited();
    collect(&term, &mut with_open).unwrap();
    let CheckedTerm::Refinement { steps, .. } = &mut term else {
        unreachable!()
    };
    let RefinementStepTarget::Operation { arguments, .. } = &mut steps[0].target else {
        unreachable!()
    };
    arguments.retain(|argument| matches!(argument, RefinementStepArgument::Term(_)));
    let mut without_open = Ledger::unlimited();
    collect(&term, &mut without_open).unwrap();
    assert!(with_open.paid[0] > without_open.paid[0]);
    assert!(
        with_open.paid[1] > without_open.paid[1],
        "each resumed argument iterator entry is owned before storage"
    );
}

#[trace("FR-038-AC-667", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn funded_reference_native_adapter_preserves_exact_denials_and_original_cancel_cause() {
    let term = all_forms();
    let cancel = filament_exact::Cancel::new();
    let prepay = |budget: &mut NativeJoinBudget| {
        budget
            .accounted_charge(NativeJoinChargeKind::Work, 7, locus())
            .unwrap();
        budget
            .accounted_charge(NativeJoinChargeKind::Storage, 11, locus())
            .unwrap();
    };
    let run = |budget: &mut NativeJoinBudget| {
        term.visit_reference_targets_with_budget(
            &mut CheckedNativeTraversalBudget::new(budget, &cancel),
            locus(),
            |_, _| Ok(()),
        )
    };
    let mut measured = NativeJoinBudget::new(1_000_000, 1_000_000);
    prepay(&mut measured);
    run(&mut measured).unwrap();
    let paid = measured.consumed();
    let mut exact = NativeJoinBudget::new(paid.work, paid.storage);
    prepay(&mut exact);
    run(&mut exact).unwrap();
    assert_eq!(exact.consumed(), paid);
    for kind in [NativeJoinChargeKind::Work, NativeJoinChargeKind::Storage] {
        for zero in [false, true] {
            let (work, storage) = match kind {
                NativeJoinChargeKind::Work => (if zero { 7 } else { paid.work - 1 }, paid.storage),
                NativeJoinChargeKind::Storage => {
                    (paid.work, if zero { 11 } else { paid.storage - 1 })
                }
            };
            let mut budget = NativeJoinBudget::new(work, storage);
            prepay(&mut budget);
            let CheckedReferenceTraversalError::Budget(CheckedTraversalBudgetError::Exhausted {
                denied,
                bound,
                paid,
                locus: at,
            }) = run(&mut budget).unwrap_err()
            else {
                panic!("original denial")
            };
            assert_eq!(denied.kind, kind);
            assert_eq!(
                bound,
                if kind == NativeJoinChargeKind::Work {
                    work
                } else {
                    storage
                }
            );
            assert_eq!(paid, budget.consumed());
            assert_eq!(at, locus());
        }
    }
    let during = filament_exact::Cancel::new();
    let mut budget = NativeJoinBudget::new(1_000_000, 1_000_000);
    let mut count = 0;
    let error = term
        .visit_reference_targets_with_budget(
            &mut CheckedNativeTraversalBudget::new(&mut budget, &during),
            locus(),
            |_, _| {
                count += 1;
                during.cancel(filament_exact::CancelCause::Deadline);
                Ok(())
            },
        )
        .unwrap_err();
    let CheckedReferenceTraversalError::Budget(CheckedTraversalBudgetError::Cancelled {
        cause,
        paid,
        locus: at,
    }) = error
    else {
        panic!("original cancellation")
    };
    assert_eq!(cause, filament_exact::CancelCause::Deadline);
    assert_eq!(paid, budget.consumed());
    assert_eq!(at, locus());
    assert_eq!(count, 1);
}

#[trace("FR-038-AC-667", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn funded_reference_stack_owns_initialized_entries_separately_from_actual_reservations() {
    struct Counting {
        logical: u128,
        owned: u128,
        requested: usize,
        first_request: Option<usize>,
    }
    impl CheckedTraversalBudget for Counting {
        type Error = std::convert::Infallible;
        fn charge(&mut self, event: CheckedTraversalCharge) -> Result<(), Self::Error> {
            match event {
                CheckedTraversalCharge::Storage { footprint, .. } => {
                    self.logical += footprint.logical_units;
                    self.owned += footprint.owned_bytes;
                }
                CheckedTraversalCharge::AllocationReservation { bytes, .. } => {
                    self.first_request.get_or_insert(bytes);
                    self.requested += bytes;
                }
                CheckedTraversalCharge::Work { .. } => {}
            }
            Ok(())
        }
    }
    let term = CheckedTerm::aggregate(vec![reference("first"), reference("second")]);
    let mut caller = Counting {
        logical: 0,
        owned: 0,
        requested: 0,
        first_request: None,
    };
    let mut visited = 0;
    let measured = allocation_counter::measure(|| {
        term.visit_reference_targets_with_budget(&mut caller, locus(), |_, _| {
            visited += 1;
            Ok(())
        })
        .unwrap();
    });
    assert_eq!(visited, 2);
    // One initial term, one children iterator, and two iterator/child pairs:
    // six actual initialized pending entries plus the Vec container.
    assert_eq!(caller.logical, 7);
    let entry_bytes = caller.first_request.unwrap();
    assert_eq!(
        caller.owned,
        std::mem::size_of::<Vec<usize>>() as u128 + 6 * entry_bytes as u128
    );
    assert_eq!(
        measured.bytes_total, caller.requested as u64,
        "every physical stack growth uses its original reservation"
    );
    assert_ne!(
        caller.owned, caller.requested as u128,
        "initialized-entry ownership is not cumulative reserved capacity"
    );
}
