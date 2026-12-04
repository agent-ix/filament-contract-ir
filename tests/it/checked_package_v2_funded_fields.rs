// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Child of the real admitted-package model-field fixture module.

use super::*;
use crate::support::funding_replay::{assert_observed_step_order, Replay};
use filament_contract_model::{
    CheckedBorrowedModelField, CheckedBorrowedModelRecordField, CheckedMemberTypeView,
    CheckedModelFieldReadError, CheckedNativeTraversalBudget, CheckedNodeComparisonError,
    CheckedTraversalBudget, CheckedTraversalBudgetError, CheckedTraversalCharge, NativeJoinBudget,
    NativeJoinChargeKind, NativeJoinLocus, NativeJoinLocusSource,
};
use filament_exact::funding_replay::{assert_deny_each, Gate};
use std::mem::size_of;

fn at() -> NativeJoinLocus {
    NativeJoinLocus {
        source: NativeJoinLocusSource::Package,
        form: "original_fields",
    }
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
            CheckedTraversalCharge::Work { units, locus } => {
                assert_eq!(locus, at());
                [units, 0, 0]
            }
            CheckedTraversalCharge::Storage { footprint, locus } => {
                assert_eq!(locus, at());
                [0, footprint.logical_units, footprint.owned_bytes]
            }
            CheckedTraversalCharge::AllocationReservation { locus, .. } => {
                assert_eq!(locus, at());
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
fn original(error: CheckedModelFieldReadError<&Original>) {
    let caller = match error {
        CheckedModelFieldReadError::Budget(caller)
        | CheckedModelFieldReadError::Compare(CheckedNodeComparisonError::Budget(caller)) => caller,
        other => panic!("expected original caller error, got {other:?}"),
    };
    assert!(std::ptr::eq(caller, &ORIGINAL));
}

fn object_fixture() -> CheckedPackageV2 {
    let selected = document(vec![
        thousand_type(),
        object("Base", &[], &[field("z", &orders("Thousand"))]),
        object("Other", &[], &[field("z", "ix://filament/native/String")]),
        object(
            "Leaf",
            &["Base"],
            &[field("own", "ix://filament/native/Boolean")],
        ),
    ]);
    admit(
        &selected,
        &[("Other", OBJECT), ("Leaf", OBJECT), ("Base", OBJECT)],
        &[],
    )
}

#[trace("FR-038-AC-669", "FR-038-AC-670", "FR-038-AC-370", "FR-038-AC-371")]
#[test]
fn funded_object_fields_keep_effective_order_redefinition_and_actual_declaring_nodes() {
    for redefine in [false, true] {
        let selected = document(vec![
            thousand_type(),
            value_type("Ten", "integer", Some(("0", "10"))),
            object("Base", &[], &[field("z", &orders("Thousand"))]),
            object("Other", &[], &[field("z", "ix://filament/native/String")]),
            object(
                "Left",
                &["Base"],
                &[field("left", "ix://filament/native/Boolean")],
            ),
            object(
                "Right",
                &["Base"],
                &[field("right", "ix://filament/native/Integer")],
            ),
            object(
                "Leaf",
                &["Right", "Left"],
                &if redefine {
                    vec![
                        field("z", &orders("Ten")).redefining(&format!("{}/z", orders("Base"))),
                        field("own", "ix://filament/native/String"),
                    ]
                } else {
                    vec![field("own", "ix://filament/native/String")]
                },
            ),
        ]);
        let package = admit(
            &selected,
            &[
                ("Other", OBJECT),
                ("Leaf", OBJECT),
                ("Left", OBJECT),
                ("Right", OBJECT),
                ("Base", OBJECT),
            ],
            &[],
        );
        let mut ledger = Ledger::unlimited();
        let view = package
            .model_object_fields_with_budget(&declaration_id("Leaf"), &mut ledger, at())
            .unwrap();
        let legacy = package
            .model_object_fields(&declaration_id("Leaf"))
            .unwrap();
        assert_eq!(
            view.fields()
                .iter()
                .map(|field| field.name())
                .collect::<Vec<_>>(),
            ["z", "right", "left", "own"]
        );
        for (field, old) in view.fields().iter().zip(legacy.fields()) {
            assert_eq!(field.name(), old.name());
            assert_eq!(field.declaring_node_id(), old.declaring_node_id());
        }
        assert_eq!(
            view.fields()[0].declaring_node_id(),
            &declaration_id(if redefine { "Leaf" } else { "Base" })
        );
        assert_eq!(
            view.fields()[0]
                .member_type()
                .unwrap()
                .read(&mut ledger, at())
                .unwrap(),
            CheckedMemberTypeView::IntRange {
                lower: 0,
                upper: if redefine { 10 } else { 1000 }
            }
        );
        let second = package
            .model_object_fields_with_budget(&declaration_id("Leaf"), &mut ledger, at())
            .unwrap();
        for (first, second) in view.fields().iter().zip(second.fields()) {
            assert!(
                std::ptr::eq(first.name(), second.name()),
                "names borrow the original field table"
            );
            assert!(
                std::ptr::eq(first.declaring_node_id(), second.declaring_node_id()),
                "declaring IDs borrow the actual retained declaration index"
            );
        }
    }
}

fn record_fixture() -> (CheckedPackageV2, CheckedNodeId) {
    let mut text = value_type("Code", "string", None);
    text["constraints"] = json!([
        {"keyword":"minLength", "operands":{"value":0}},
        {"keyword":"maxLength", "operands":{"value":64}},
        {"keyword":"format", "operands":{"name":"text-profile:nfc"}}
    ]);
    let mut selected = document(vec![
        text,
        json!({"identity":orders("OptInt"),"kind":"option","inner":"ix://filament/native/Integer"}),
        object("Other", &[], &[]),
        typed_object(
            "Receipt",
            "record",
            &[],
            &[
                field("link", &orders("Other")),
                field("note", "ix://filament/native/String").optional(),
                field("nested", &orders("OptInt")).many((0, Some(3), true, false)),
                field("code", &orders("Code")),
                field("unmapped", "ix://filament/native/Text"),
            ],
        ),
    ]);
    selected["constructs"].as_array_mut().unwrap().push(json!({
        "kind":{"module":IDENTITY,"name":"record"},
        "construct":{"meaning":"filament.meaning.model.record-value-type/v1"}
    }));
    let package = admit(
        &selected,
        &[("Receipt", "record_value_type"), ("Other", OBJECT)],
        &[],
    );
    let id =
        serde_json::from_value(node_id(&declaration_key("Receipt", "record_value_type"))).unwrap();
    (package, id)
}

#[trace("FR-038-AC-669", "FR-038-AC-670")]
#[test]
fn funded_record_fields_borrow_presence_nested_types_profiles_and_target_ids() {
    let (package, id) = record_fixture();
    let mut ledger = Ledger::unlimited();
    let view = package
        .model_record_fields_with_budget(&id, &mut ledger, at())
        .unwrap();
    let old = package.model_record_fields(&id).unwrap();
    for (field, old) in view.fields().iter().zip(old.fields()) {
        assert_eq!(
            (field.identity(), field.name(), field.optional()),
            (old.identity(), old.name(), old.optional())
        );
    }
    assert_eq!(view.fields().len(), 5);
    assert!(
        matches!(view.fields()[0].member_type().unwrap().read(&mut ledger, at()).unwrap(),
        CheckedMemberTypeView::Reference(target) if *target == declaration_id("Other"))
    );
    let CheckedMemberTypeView::Option(inner) = view.fields()[1]
        .member_type()
        .unwrap()
        .read(&mut ledger, at())
        .unwrap()
    else {
        panic!("optional string")
    };
    assert_eq!(
        inner.read(&mut ledger, at()).unwrap(),
        CheckedMemberTypeView::String
    );
    let CheckedMemberTypeView::Collection {
        kind,
        element,
        bounds,
    } = view.fields()[2]
        .member_type()
        .unwrap()
        .read(&mut ledger, at())
        .unwrap()
    else {
        panic!("ordered bounded collection")
    };
    assert_eq!(kind, CheckedCollectionKind::Sequence);
    assert_eq!(bounds, Some((0, 3)));
    let CheckedMemberTypeView::Option(integer) = element.read(&mut ledger, at()).unwrap() else {
        panic!("option element")
    };
    assert_eq!(
        integer.read(&mut ledger, at()).unwrap(),
        CheckedMemberTypeView::Integer
    );
    let code = view.fields()[3].member_type().unwrap();
    let CheckedMemberTypeView::TextBounds {
        lower,
        upper,
        profile,
    } = code.read(&mut ledger, at()).unwrap()
    else {
        panic!("profiled text")
    };
    assert_eq!((lower, upper, profile), (0, 64, "nfc"));
    let CheckedMemberTypeView::TextBounds { profile: again, .. } =
        code.read(&mut ledger, at()).unwrap()
    else {
        unreachable!()
    };
    assert!(std::ptr::eq(profile, again));
    assert!(view.fields()[4].member_type().is_none());
    let before = ledger.paid;
    let mut denied = Ledger::new([0, u128::MAX, u128::MAX]);
    assert!(std::ptr::eq(
        integer.read(&mut denied, at()).unwrap_err(),
        &ORIGINAL
    ));
    assert_eq!(denied.paid, [0; 3]);
    assert_eq!(ledger.paid, before);
}

#[trace(
    "FR-038-AC-669",
    "FR-038-AC-670",
    "FR-358-AC-2",
    "FR-358-AC-3",
    "FR-358-AC-21",
    "FR-358-AC-22"
)]
#[test]
fn funded_field_ownership_is_only_vector_header_and_initialized_borrowed_rows() {
    let package = object_fixture();
    let mut ledger = Ledger::unlimited();
    let view = package
        .model_object_fields_with_budget(&declaration_id("Leaf"), &mut ledger, at())
        .unwrap();
    assert_eq!(view.fields().len(), 2);
    assert_eq!(
        ledger.paid[1], 3,
        "one vector and two borrowed rows; no copied text/IDs/types"
    );
    assert_eq!(
        ledger.paid[2],
        (size_of::<Vec<CheckedBorrowedModelField<'_>>>()
            + 2 * size_of::<CheckedBorrowedModelField<'_>>()) as u128
    );
    let requests: Vec<_> = ledger
        .events
        .iter()
        .filter_map(|event| match event {
            CheckedTraversalCharge::AllocationReservation { bytes, .. } => Some(*bytes),
            _ => None,
        })
        .collect();
    assert_eq!(requests, [2 * size_of::<CheckedBorrowedModelField<'_>>()]);

    let (package, id) = record_fixture();
    let mut ledger = Ledger::unlimited();
    let view = package
        .model_record_fields_with_budget(&id, &mut ledger, at())
        .unwrap();
    assert_eq!(ledger.paid[1], 1 + view.fields().len() as u128);
    assert_eq!(
        ledger.paid[2],
        (size_of::<Vec<CheckedBorrowedModelRecordField<'_>>>()
            + std::mem::size_of_val(view.fields())) as u128
    );
}

#[trace("FR-038-AC-669", "FR-038-AC-670", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn funded_fields_keep_exact_original_remaining_bounds_and_every_denied_prefix() {
    let package = object_fixture();
    let node = declaration_id("Leaf");
    let preconsumed = [7, 11, 13];
    let mut measured = Ledger::unlimited();
    measured.paid = preconsumed;
    let expected = package
        .model_object_fields_with_budget(&node, &mut measured, at())
        .unwrap();
    let mut exact = Ledger::new(measured.paid);
    exact.paid = preconsumed;
    assert_eq!(
        package
            .model_object_fields_with_budget(&node, &mut exact, at())
            .unwrap(),
        expected
    );
    assert_eq!(exact.paid, measured.paid);
    for resource in 0..3 {
        for cap in [preconsumed[resource], measured.paid[resource] - 1] {
            let mut limits = measured.paid;
            limits[resource] = cap;
            let mut denied = Ledger::new(limits);
            denied.paid = preconsumed;
            original(
                package
                    .model_object_fields_with_budget(&node, &mut denied, at())
                    .unwrap_err(),
            );
            assert_eq!(denied.events, measured.events[..denied.events.len()]);
            let paid = denied.paid;
            let first = denied.denied;
            original(
                package
                    .model_object_fields_with_budget(&node, &mut denied, at())
                    .unwrap_err(),
            );
            assert_eq!(denied.paid, paid);
            assert_eq!(denied.denied, first);
        }
    }
    let owner = |gate: &mut Gate<'_, CheckedTraversalCharge>| {
        package
            .model_object_fields_with_budget(&node, &mut Replay(gate), at())
            .map(drop)
            .map_err(|error| match error {
                CheckedModelFieldReadError::Budget(index)
                | CheckedModelFieldReadError::Compare(CheckedNodeComparisonError::Budget(
                    index,
                )) => index,
                other => panic!("original caller denial required: {other:?}"),
            })
    };
    assert_deny_each(owner, |index| index);
    assert_observed_step_order(owner);
}

#[trace("FR-038-AC-669", "FR-038-AC-670", "FR-038-AC-372")]
#[test]
fn funded_field_semantic_refusals_preserve_original_order_and_pay_diagnostic_copies() {
    for supers in [["Base", "Other"], ["Other", "Base"]] {
        let selected = document(vec![
            thousand_type(),
            object("Base", &[], &[field("z", &orders("Thousand"))]),
            object("Other", &[], &[field("a", &orders("Thousand"))]),
            object("Leaf", &supers, &[]),
        ]);
        let (mut wire, evidence, _) =
            package(&selected, &[("Leaf", OBJECT), ("Base", OBJECT)], &[]);
        let nodes = wire["semantic_graph"]["nodes"].as_array_mut().unwrap();
        let mut duplicate = nodes
            .iter()
            .find(|node| node["owner"]["node"] == orders("Base"))
            .unwrap()
            .clone();
        duplicate["node_id"]["ordinal"] = json!(1);
        duplicate["semantic_type"] = duplicate["node_id"].clone();
        nodes.push(duplicate);
        settle(&mut wire);
        let package = match read_with(&wire, &evidence, CheckedPackageReadLimits::bounded()) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("distinct declaring ordinals admit: {other:?}"),
        };
        let node = declaration_id("Leaf");
        let mut ledger = Ledger::unlimited();
        let error = package
            .model_object_fields_with_budget(&node, &mut ledger, at())
            .unwrap_err();
        let CheckedModelFieldReadError::Object(error) = error else {
            panic!("original semantic error")
        };
        assert_eq!(Err(error), package.model_object_fields(&node));
        assert!(
            ledger.paid[1] > 1,
            "diagnostic string owns its copied field identity"
        );
        let diagnostic_at = ledger
            .events
            .iter()
            .position(|event| {
                matches!(event,
            CheckedTraversalCharge::Storage { footprint, .. } if footprint.logical_units > 1)
            })
            .unwrap();
        let mut denied = Ledger::unlimited();
        denied.deny_at = Some(diagnostic_at);
        original(
            package
                .model_object_fields_with_budget(&node, &mut denied, at())
                .unwrap_err(),
        );
        assert_eq!(denied.events, ledger.events[..diagnostic_at]);
    }
    let selected = document(vec![
        thousand_type(),
        object("Base", &[], &[field("x", &orders("Thousand"))]),
        object("Leaf", &["Base"], &[field("x", &orders("Thousand"))]),
    ]);
    let package = admit(&selected, &[("Leaf", OBJECT), ("Base", OBJECT)], &[]);
    let mut ledger = Ledger::unlimited();
    assert!(
        matches!(package.model_object_fields_with_budget(&declaration_id("Leaf"), &mut ledger, at()),
        Err(CheckedModelFieldReadError::Object(CheckedModelFieldsError::AmbiguousField(name))) if name.as_ref() == "x")
    );
    assert!(matches!(
        package.model_object_fields_with_budget(&declaration_id("Absent"), &mut ledger, at()),
        Err(CheckedModelFieldReadError::Object(
            CheckedModelFieldsError::UnknownNode
        ))
    ));
    assert!(matches!(
        package.model_record_fields_with_budget(&declaration_id("Base"), &mut ledger, at()),
        Err(CheckedModelFieldReadError::Record(
            CheckedModelRecordFieldsError::NotModelRecordType
        ))
    ));
}

#[trace("FR-038-AC-669", "FR-038-AC-670", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn funded_field_native_adapter_preserves_cancellation_cause_and_paid_prefix() {
    let package = object_fixture();
    let node = declaration_id("Leaf");
    let handle = std::sync::Arc::new(std::sync::OnceLock::<filament_exact::Cancel>::new());
    let observed = std::sync::Arc::downgrade(&handle);
    let polls = std::sync::atomic::AtomicUsize::new(0);
    let cancel = filament_exact::Cancel::observing(move || {
        if polls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 5 {
            observed
                .upgrade()
                .unwrap()
                .get()
                .unwrap()
                .cancel(filament_exact::CancelCause::Deadline);
        }
    });
    assert!(handle.set(cancel.clone()).is_ok());
    let mut budget = NativeJoinBudget::new(1_000_000, 1_000_000);
    let error = package
        .model_object_fields_with_budget(
            &node,
            &mut CheckedNativeTraversalBudget::new(&mut budget, &cancel),
            at(),
        )
        .unwrap_err();
    let native = match error {
        CheckedModelFieldReadError::Budget(native)
        | CheckedModelFieldReadError::Compare(CheckedNodeComparisonError::Budget(native)) => native,
        other => panic!("original cancellation required: {other:?}"),
    };
    let CheckedTraversalBudgetError::Cancelled { cause, paid, locus } = native else {
        panic!("cancellation must not become exhaustion")
    };
    assert_eq!(cause, filament_exact::CancelCause::Deadline);
    assert_eq!(paid, budget.consumed());
    assert_eq!(locus, at());
    assert!(paid.work > 0);
    assert_eq!(budget.first_unpaid(), None);
}

#[trace("FR-038-AC-669", "FR-038-AC-670", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn funded_field_native_adapter_uses_exact_remaining_work_and_logical_storage() {
    let package = object_fixture();
    let node = declaration_id("Leaf");
    let cancel = filament_exact::Cancel::new();
    let prepay = |budget: &mut NativeJoinBudget| {
        budget
            .accounted_charge(NativeJoinChargeKind::Work, 7, at())
            .unwrap();
        budget
            .accounted_charge(NativeJoinChargeKind::Storage, 11, at())
            .unwrap();
    };
    let mut measured = NativeJoinBudget::new(1_000_000, 1_000_000);
    prepay(&mut measured);
    let expected = package
        .model_object_fields_with_budget(
            &node,
            &mut CheckedNativeTraversalBudget::new(&mut measured, &cancel),
            at(),
        )
        .unwrap();
    let paid = measured.consumed();
    let mut exact = NativeJoinBudget::new(paid.work, paid.storage);
    prepay(&mut exact);
    assert_eq!(
        package
            .model_object_fields_with_budget(
                &node,
                &mut CheckedNativeTraversalBudget::new(&mut exact, &cancel),
                at()
            )
            .unwrap(),
        expected
    );
    assert_eq!(exact.consumed(), paid);
    assert_eq!(exact.read_storage_consumed(), 0);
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
            let error = package
                .model_object_fields_with_budget(
                    &node,
                    &mut CheckedNativeTraversalBudget::new(&mut budget, &cancel),
                    at(),
                )
                .unwrap_err();
            let native = match error {
                CheckedModelFieldReadError::Budget(native)
                | CheckedModelFieldReadError::Compare(CheckedNodeComparisonError::Budget(native)) => {
                    native
                }
                other => panic!("original native denial required: {other:?}"),
            };
            let CheckedTraversalBudgetError::Exhausted {
                denied,
                bound,
                paid,
                locus,
            } = native
            else {
                panic!("original work/logical exhaustion")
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
            assert_eq!(locus, at());
            assert_eq!(budget.first_unpaid(), Some(denied));
        }
    }
}

#[trace("FR-038-AC-669", "FR-038-AC-670")]
#[test]
fn funded_field_queries_keep_wire_slot_unknown_and_wrong_kind_precedence() {
    let selected = document(vec![
        thousand_type(),
        object("Leaf", &[], &[field("z", &orders("Thousand"))]),
    ]);
    let package = admit(
        &selected,
        &[("Leaf", OBJECT)],
        &[Read {
            owner: "Leaf",
            field: "z",
            ty: Ty::Range(0, 1000),
        }],
    );
    let slots: Vec<_> = package
        .graph()
        .nodes()
        .map(|node| node.to_owned_wire().node_id)
        .filter(|id| {
            id.path
                .iter()
                .any(|segment| matches!(segment, CheckedNodePathSegment::Operand(_)))
        })
        .collect();
    assert!(
        !slots.is_empty(),
        "real read fixture must hold wire-slot node IDs"
    );
    for id in slots {
        let mut ledger = Ledger::unlimited();
        let error = package
            .model_object_fields_with_budget(&id, &mut ledger, at())
            .unwrap_err();
        let CheckedModelFieldReadError::Object(error) = error else {
            panic!("wire-slot query semantic error")
        };
        assert_eq!(error, package.model_object_fields(&id).unwrap_err());
        let error = package
            .model_record_fields_with_budget(&id, &mut ledger, at())
            .unwrap_err();
        let CheckedModelFieldReadError::Record(error) = error else {
            panic!("wire-slot record query semantic error")
        };
        assert_eq!(error, package.model_record_fields(&id).unwrap_err());
    }
}

#[trace("FR-038-AC-669", "FR-038-AC-670", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn funded_fields_borrow_wide_declaring_ids_without_charging_copied_payloads() {
    let mut measures = Vec::new();
    for short in ["Base".to_owned(), format!("Base{}", "x".repeat(2048))] {
        let selected = document(vec![
            object(
                &short,
                &[],
                &[field("value", "ix://filament/native/Integer")],
            ),
            object("Leaf", &[&short], &[]),
        ]);
        let package = admit(&selected, &[("Leaf", OBJECT), (&short, OBJECT)], &[]);
        let mut ledger = Ledger::unlimited();
        let view = package
            .model_object_fields_with_budget(&declaration_id("Leaf"), &mut ledger, at())
            .unwrap();
        assert_eq!(
            view.fields()[0].declaring_node_id(),
            &declaration_id(&short)
        );
        assert_eq!(view.fields()[0].name(), "value");
        measures.push(ledger.paid);
    }
    assert_eq!(
        measures[0][1..],
        measures[1][1..],
        "wide identities remain borrowed"
    );
    assert!(
        measures[1][0] > measures[0][0],
        "original owner-name comparisons still inspect and fund the wider bytes"
    );
}

fn getter_fixture() -> CheckedPackageV2 {
    let selected = document(vec![
        thousand_type(),
        object("Leaf", &[], &[field("z", &orders("Thousand"))]),
    ]);
    admit(
        &selected,
        &[("Leaf", OBJECT)],
        &[Read {
            owner: "Leaf",
            field: "z",
            ty: Ty::Range(0, 1000),
        }],
    )
}

type GetterValue<'a> = (
    Option<filament_contract_model::CheckedNodeKind>,
    Option<&'a CheckedNodeId>,
);

fn getter_values<'a, B: CheckedTraversalBudget + ?Sized>(
    package: &'a CheckedPackageV2,
    queries: &[CheckedNodeId],
    ledger: &mut B,
) -> Result<Vec<GetterValue<'a>>, CheckedNodeComparisonError<B::Error>> {
    queries
        .iter()
        .map(|query| {
            Ok((
                package.node_kind_with_budget(query, ledger, at())?,
                package.structural_key_with_budget(query, ledger, at())?,
            ))
        })
        .collect()
}

fn original_comparison(error: CheckedNodeComparisonError<&Original>) {
    assert!(
        matches!(error, CheckedNodeComparisonError::Budget(original) if std::ptr::eq(original, &ORIGINAL))
    );
}

#[trace("FR-038-AC-666", "FR-038-AC-669")]
#[test]
fn funded_native_getters_match_actual_admitted_coordinates_and_borrow_original_keys() {
    let package = getter_fixture();
    let mut queries: Vec<_> = package
        .resolved_graph()
        .nodes
        .iter()
        .map(|node| node.node_id.clone())
        .collect();
    let wire: Vec<_> = package
        .graph()
        .nodes()
        .map(|node| node.to_owned_wire().node_id)
        .collect();
    assert!(
        wire.iter().any(|id| id
            .path
            .iter()
            .any(|segment| matches!(segment, CheckedNodePathSegment::Operand(_)))),
        "genuine read fixture must expose wire-slot coordinates"
    );
    queries.extend(wire);
    let mut foreign_count = 0;
    for node in &package.resolved_graph().nodes {
        let mut query = node.node_id.clone();
        let mut changed = false;
        for segment in &mut query.path {
            if let CheckedNodePathSegment::Index(position) = segment {
                *segment = CheckedNodePathSegment::Dependency {
                    package: package.name().into(),
                    node: *position,
                };
                changed = true;
            }
        }
        if changed {
            let mut foreign_package = query.clone();
            for segment in &mut foreign_package.path {
                if let CheckedNodePathSegment::Dependency { package: owner, .. } = segment {
                    *owner = IDENTITY.into();
                }
            }
            assert_eq!(
                package.node_kind(&foreign_package),
                None,
                "a selected model's package is not this graph's dependency coordinate owner"
            );
            queries.push(query);
            queries.push(foreign_package);
            foreign_count += 1;
        }
    }
    assert!(
        foreign_count > 0,
        "foreign coordinates derive only from actual admitted graph positions"
    );
    let canonical = declaration_id("Leaf");
    assert!(package.node_kind(&canonical).is_some());
    let mut unknown = canonical.clone();
    unknown.ordinal = package
        .resolved_graph()
        .nodes
        .iter()
        .filter(|node| {
            node.node_id.package == canonical.package && node.node_id.path == canonical.path
        })
        .map(|node| node.node_id.ordinal)
        .max()
        .unwrap()
        .checked_add(1)
        .unwrap();
    assert_eq!(package.node_kind(&unknown), None);
    queries.push(unknown);
    // This is the real importing package name, while the declaration belongs
    // to its selected model. No guessed node path or graph index is introduced.
    let mut wrong_package = canonical;
    wrong_package.package = package.name().into();
    assert_eq!(package.node_kind(&wrong_package), None);
    queries.push(wrong_package);
    let mut ledger = Ledger::new([u128::MAX, 0, 0]);
    for query in queries {
        let kind = package
            .node_kind_with_budget(&query, &mut ledger, at())
            .unwrap();
        assert_eq!(
            kind,
            package.node_kind(&query),
            "node-kind coordinate {query:?}"
        );
        let key = package
            .structural_key_with_budget(&query, &mut ledger, at())
            .unwrap();
        let old = package.structural_key(&query);
        assert_eq!(key, old, "structural-key coordinate {query:?}");
        match (key, old) {
            (Some(key), Some(original)) => assert!(
                std::ptr::eq(key, original),
                "return the original retained key"
            ),
            (None, None) => {}
            _ => unreachable!(),
        }
    }
    assert_eq!(
        ledger.paid[1..],
        [0, 0],
        "flat borrowed coordinate comparisons own no scratch container"
    );
    assert!(
        ledger
            .events
            .iter()
            .all(|event| matches!(event, CheckedTraversalCharge::Work { .. })),
        "a flat lookup must not reserve a temporary Vec"
    );
}

#[trace(
    "FR-038-AC-666",
    "FR-038-AC-669",
    "FR-358-AC-2",
    "FR-358-AC-3",
    "FR-358-AC-21"
)]
#[test]
fn funded_native_getters_compose_on_exact_original_allowance_and_keep_denied_prefixes() {
    let package = getter_fixture();
    let query = declaration_id("Leaf");
    let queries = [query.clone(), query];
    let preconsumed = [7, 11, 13];
    let mut measured = Ledger::unlimited();
    measured.paid = preconsumed;
    let expected = getter_values(&package, &queries, &mut measured).unwrap();
    assert_eq!(
        measured.paid[1..],
        preconsumed[1..],
        "borrowed reads must not own temporary empty Vec headers"
    );
    let mut exact = Ledger::new(measured.paid);
    exact.paid = preconsumed;
    assert_eq!(
        getter_values(&package, &queries, &mut exact).unwrap(),
        expected
    );
    assert_eq!(exact.paid, measured.paid);
    assert_eq!(exact.events, measured.events);
    for limit in [preconsumed[0], measured.paid[0] - 1] {
        let mut limits = measured.paid;
        limits[0] = limit;
        let mut denied = Ledger::new(limits);
        denied.paid = preconsumed;
        original_comparison(getter_values(&package, &queries, &mut denied).unwrap_err());
        assert_eq!(denied.events, measured.events[..denied.events.len()]);
        let paid = denied.paid;
        let first = denied.denied;
        original_comparison(getter_values(&package, &queries, &mut denied).unwrap_err());
        assert_eq!(denied.paid, paid);
        assert_eq!(denied.denied, first);
    }
    assert_deny_each(
        |gate| {
            getter_values(&package, &queries, &mut Replay(gate))
                .map(drop)
                .map_err(|error| match error {
                    CheckedNodeComparisonError::Budget(index) => index,
                    other => panic!("original caller denial required: {other:?}"),
                })
        },
        |index| index,
    );
}

#[trace("FR-038-AC-666", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn funded_native_getters_preserve_native_remaining_budget_and_original_cancellation() {
    let package = getter_fixture();
    let query = declaration_id("Leaf");
    let cancel = filament_exact::Cancel::new();
    let prepay = |budget: &mut NativeJoinBudget| {
        budget
            .accounted_charge(NativeJoinChargeKind::Work, 7, at())
            .unwrap();
        budget
            .accounted_charge(NativeJoinChargeKind::Storage, 11, at())
            .unwrap();
    };
    let run = |budget: &mut NativeJoinBudget| -> Result<_, CheckedNodeComparisonError<CheckedTraversalBudgetError>> {
        let mut original = CheckedNativeTraversalBudget::new(budget, &cancel);
        let kind = package.node_kind_with_budget(&query, &mut original, at())?;
        let key = package.structural_key_with_budget(&query, &mut original, at())?;
        Ok((kind, key))
    };
    let mut measured = NativeJoinBudget::new(1_000_000, 11);
    prepay(&mut measured);
    let expected = run(&mut measured).unwrap();
    let paid = measured.consumed();
    assert_eq!(paid.storage, 11);
    let mut exact = NativeJoinBudget::new(paid.work, paid.storage);
    prepay(&mut exact);
    assert_eq!(run(&mut exact).unwrap(), expected);
    assert_eq!(exact.consumed(), paid);
    for work in [7, paid.work - 1] {
        let mut budget = NativeJoinBudget::new(work, 11);
        prepay(&mut budget);
        let CheckedNodeComparisonError::Budget(CheckedTraversalBudgetError::Exhausted {
            denied,
            bound,
            paid,
            locus,
        }) = run(&mut budget).unwrap_err()
        else {
            panic!("original native work denial")
        };
        assert_eq!(denied.kind, NativeJoinChargeKind::Work);
        assert_eq!(bound, work);
        assert_eq!(paid, budget.consumed());
        assert_eq!(locus, at());
        assert_eq!(budget.first_unpaid(), Some(denied));
    }
    let handle = std::sync::Arc::new(std::sync::OnceLock::<filament_exact::Cancel>::new());
    let observed = std::sync::Arc::downgrade(&handle);
    let polls = std::sync::atomic::AtomicUsize::new(0);
    let during = filament_exact::Cancel::observing(move || {
        if polls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 3 {
            observed
                .upgrade()
                .unwrap()
                .get()
                .unwrap()
                .cancel(filament_exact::CancelCause::Deadline);
        }
    });
    assert!(handle.set(during.clone()).is_ok());
    for structural in [false, true] {
        let cancel = if structural {
            let cancel = filament_exact::Cancel::new();
            cancel.cancel(filament_exact::CancelCause::Requested);
            cancel
        } else {
            during.clone()
        };
        let mut budget = NativeJoinBudget::new(1_000_000, 11);
        prepay(&mut budget);
        let mut original = CheckedNativeTraversalBudget::new(&mut budget, &cancel);
        let error = if structural {
            package
                .structural_key_with_budget(&query, &mut original, at())
                .unwrap_err()
        } else {
            package
                .node_kind_with_budget(&query, &mut original, at())
                .unwrap_err()
        };
        let CheckedNodeComparisonError::Budget(CheckedTraversalBudgetError::Cancelled {
            cause,
            paid,
            locus,
        }) = error
        else {
            panic!("original native cancellation")
        };
        assert_eq!(
            cause,
            if structural {
                filament_exact::CancelCause::Requested
            } else {
                filament_exact::CancelCause::Deadline
            }
        );
        assert_eq!(paid, budget.consumed());
        assert_eq!(locus, at());
        assert_eq!(budget.first_unpaid(), None);
        assert_eq!(paid.storage, 11);
        if structural {
            assert_eq!(
                paid.work, 7,
                "pre-cancelled lookup keeps only its original paid prefix"
            );
        } else {
            assert!(
                paid.work > 7,
                "cancellation during lookup preserves work already admitted"
            );
        }
    }
}
