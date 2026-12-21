// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Child of the real admitted-package model-field fixture module.

use super::*;
use filament_contract_model::{
    CheckedMemberTypeView, CheckedModelFieldReadError, CheckedNativeTraversalBudget,
    CheckedNodeComparisonError, CheckedTraversalBudget, NativeJoinBudget, NativeJoinLocus,
    NativeJoinLocusSource,
};
use filament_exact::{
    Bounds, Cancel, CancelCause, PhysicalStop, Stop, StorageBudget, StorageClass,
};

fn at() -> NativeJoinLocus {
    NativeJoinLocus {
        source: NativeJoinLocusSource::Package,
        form: "original_fields",
    }
}

/// The caller's own error type: every stop the SDK reports reaches the caller
/// wrapped in it, unchanged.
#[derive(Debug, PartialEq)]
struct Original(Stop);
impl From<Stop> for Original {
    fn from(stop: Stop) -> Self {
        Self(stop)
    }
}

/// A caller budget: its own value bounds with cancellation and its own live
/// storage owner.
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
    fn with_text_limit(text_input_bytes: u64) -> Self {
        let mut limits = *filament_contract_model::exact_fixture::bounds().limits();
        limits.text_input_bytes = text_input_bytes;
        Self {
            bounds: Bounds::new(limits, Cancel::new()),
            storage: StorageBudget::new(StorageClass::Workspace, 1 << 30),
        }
    }
    fn cancelled(cause: CancelCause) -> Self {
        let ledger = Self::unlimited();
        ledger.bounds.cancel().cancel(cause);
        ledger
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

fn caller_stop(error: CheckedModelFieldReadError<Original>) -> Stop {
    match error {
        CheckedModelFieldReadError::Budget(Original(stop))
        | CheckedModelFieldReadError::Compare(CheckedNodeComparisonError::Budget(Original(stop))) => {
            stop
        }
        other => panic!("expected the caller's own stop, got {other:?}"),
    }
}

fn comparison_stop(error: CheckedNodeComparisonError<Original>) -> Stop {
    match error {
        CheckedNodeComparisonError::Budget(Original(stop)) => stop,
        other => panic!("expected the caller's own stop, got {other:?}"),
    }
}

fn workspace_limit(stop: &Stop, bound: u64) -> bool {
    matches!(stop, Stop::Physical(PhysicalStop::WorkspaceLimit { bound: limit, .. }) if *limit == bound)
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
    assert!(
        ledger.storage.live() > 0,
        "the borrowed field rows hold live storage while the view is held"
    );
    let mut cancelled_budget = Ledger::cancelled(CancelCause::Deadline);
    assert_eq!(
        integer.read(&mut cancelled_budget, at()).unwrap_err(),
        Original(Stop::Cancelled {
            cause: CancelCause::Deadline
        })
    );
    assert_eq!(cancelled_budget.storage.live(), 0);
    drop(view);
    assert_eq!(ledger.storage.live(), 0);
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
fn funded_field_views_hold_live_storage_until_dropped_and_release_scratch() {
    let package = object_fixture();
    let mut ledger = Ledger::unlimited();
    let view = package
        .model_object_fields_with_budget(&declaration_id("Leaf"), &mut ledger, at())
        .unwrap();
    assert_eq!(view.fields().len(), 2);
    let held = ledger.storage.live();
    assert!(
        held > 0,
        "the borrowed rows hold live storage while the view is held"
    );
    let second = package
        .model_object_fields_with_budget(&declaration_id("Leaf"), &mut ledger, at())
        .unwrap();
    assert_eq!(
        ledger.storage.live(),
        2 * held,
        "each view holds its own rows and no scratch survives the read"
    );
    drop(second);
    assert_eq!(ledger.storage.live(), held);
    drop(view);
    assert_eq!(ledger.storage.live(), 0);

    let (package, id) = record_fixture();
    let mut ledger = Ledger::unlimited();
    let view = package
        .model_record_fields_with_budget(&id, &mut ledger, at())
        .unwrap();
    assert_eq!(view.fields().len(), 5);
    assert!(ledger.storage.live() > 0);
    drop(view);
    assert_eq!(ledger.storage.live(), 0);
}

#[trace("FR-038-AC-669", "FR-038-AC-670", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn funded_fields_stop_on_every_storage_bound_below_the_need_and_on_cancellation() {
    let package = object_fixture();
    let node = declaration_id("Leaf");
    let mut measured = Ledger::unlimited();
    let expected = package
        .model_object_fields_with_budget(&node, &mut measured, at())
        .unwrap();
    let held = measured.storage.live();
    assert!(held > 0);
    let mut sufficient = None;
    for bound in 0..=(1u64 << 16) {
        let mut ledger = Ledger::bounded(bound);
        match package.model_object_fields_with_budget(&node, &mut ledger, at()) {
            Ok(view) => {
                assert_eq!(view, expected);
                assert!(bound >= held, "a result needs its rows live");
                drop(view);
                assert_eq!(ledger.storage.live(), 0);
                sufficient = Some(bound);
                break;
            }
            Err(error) => {
                assert!(workspace_limit(&caller_stop(error), bound));
                assert_eq!(ledger.storage.live(), 0, "a stop leaves nothing live");
            }
        }
    }
    assert!(sufficient.is_some(), "some bound admits the read");

    let mut cancelled = Ledger::cancelled(CancelCause::Deadline);
    let stop = caller_stop(
        package
            .model_object_fields_with_budget(&node, &mut cancelled, at())
            .unwrap_err(),
    );
    assert_eq!(
        stop,
        Stop::Cancelled {
            cause: CancelCause::Deadline
        }
    );
    assert_eq!(cancelled.storage.live(), 0);
}

#[trace("FR-038-AC-669", "FR-038-AC-670", "FR-038-AC-372")]
#[test]
fn funded_field_semantic_refusals_preserve_original_order_and_lease_diagnostic_copies() {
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
        let legacy = package.model_object_fields(&node).unwrap_err();
        match (&error, legacy) {
            (
                CheckedModelFieldReadError::MissingDeclaringNode { field_identity },
                CheckedModelFieldsError::MissingDeclaringNode {
                    field_identity: plain,
                },
            )
            | (
                CheckedModelFieldReadError::AmbiguousDeclaringNode { field_identity },
                CheckedModelFieldsError::AmbiguousDeclaringNode {
                    field_identity: plain,
                },
            ) => assert_eq!(&**field_identity, &*plain),
            (error, legacy) => panic!("semantic error {error:?} differs from plain {legacy:?}"),
        }
        assert!(
            ledger.storage.live() > 0,
            "the diagnostic text holds the copied field identity while the error is held"
        );
        drop(error);
        assert_eq!(ledger.storage.live(), 0);
        let mut first_publishing = None;
        for bound in 0..=(1u64 << 16) {
            let mut bounded = Ledger::bounded(bound);
            match package.model_object_fields_with_budget(&node, &mut bounded, at()) {
                Err(CheckedModelFieldReadError::Budget(Original(stop)))
                | Err(CheckedModelFieldReadError::Compare(CheckedNodeComparisonError::Budget(
                    Original(stop),
                ))) => {
                    assert!(workspace_limit(&stop, bound));
                    assert_eq!(bounded.storage.live(), 0);
                }
                Err(_) => {
                    first_publishing = Some(bound);
                    break;
                }
                Ok(_) => panic!("duplicate declaring nodes refuse"),
            }
        }
        assert!(
            first_publishing.is_some_and(|bound| bound > 0),
            "the semantic error appears only after its diagnostic copy is admitted"
        );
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
        Err(CheckedModelFieldReadError::AmbiguousObjectField(name)) if name.as_ref() == "x")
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
fn funded_field_native_adapter_returns_cancellation_as_the_stop() {
    let package = object_fixture();
    let node = declaration_id("Leaf");
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = StorageBudget::new(StorageClass::Workspace, 1_000_000);
    bounds.cancel().cancel(CancelCause::Deadline);
    let error = package
        .model_object_fields_with_budget(
            &node,
            &mut CheckedNativeTraversalBudget::new(&bounds, &storage),
            at(),
        )
        .unwrap_err();
    let native = match error {
        CheckedModelFieldReadError::Budget(native)
        | CheckedModelFieldReadError::Compare(CheckedNodeComparisonError::Budget(native)) => native,
        other => panic!("original cancellation required: {other:?}"),
    };
    assert_eq!(
        native,
        Stop::Cancelled {
            cause: CancelCause::Deadline
        }
    );
    assert_eq!(storage.live(), 0);
    let mut join = NativeJoinBudget::new(1_000_000, 1_000_000);
    join.bounds().cancel().cancel(CancelCause::Requested);
    let error = package
        .model_object_fields_with_budget(&node, &mut join, at())
        .unwrap_err();
    assert_eq!(
        caller_native(error),
        Stop::Cancelled {
            cause: CancelCause::Requested
        }
    );
    assert_eq!(join.visit_denial(), None);
    assert_eq!(join.storage().live(), 0);
}

fn caller_native(error: CheckedModelFieldReadError<Stop>) -> Stop {
    match error {
        CheckedModelFieldReadError::Budget(stop)
        | CheckedModelFieldReadError::Compare(CheckedNodeComparisonError::Budget(stop)) => stop,
        other => panic!("original native stop required: {other:?}"),
    }
}

#[trace("FR-038-AC-669", "FR-038-AC-670", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn funded_field_native_adapter_stops_on_a_small_storage_bound_and_matches_plain_otherwise() {
    let package = object_fixture();
    let node = declaration_id("Leaf");
    let bounds = filament_contract_model::exact_fixture::bounds();
    let measured_storage = StorageBudget::new(StorageClass::Workspace, 1_000_000);
    let expected = package
        .model_object_fields_with_budget(
            &node,
            &mut CheckedNativeTraversalBudget::new(&bounds, &measured_storage),
            at(),
        )
        .unwrap();
    let held = measured_storage.live();
    assert!(held > 0);
    for bound in [0, held - 1] {
        let storage = StorageBudget::new(StorageClass::Workspace, bound);
        let error = package
            .model_object_fields_with_budget(
                &node,
                &mut CheckedNativeTraversalBudget::new(&bounds, &storage),
                at(),
            )
            .unwrap_err();
        assert!(workspace_limit(&caller_native(error), bound));
        assert_eq!(storage.live(), 0);
    }
    let mut join = NativeJoinBudget::new(1_000_000, 1_000_000);
    assert_eq!(
        package
            .model_object_fields_with_budget(&node, &mut join, at())
            .unwrap(),
        expected
    );
    let mut small = NativeJoinBudget::new(1_000_000, held - 1);
    let error = package
        .model_object_fields_with_budget(&node, &mut small, at())
        .unwrap_err();
    assert!(workspace_limit(&caller_native(error), held - 1));
    assert_eq!(small.storage().live(), 0);
    assert_eq!(small.visit_denial(), None);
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
fn funded_fields_borrow_wide_declaring_ids_without_copying_payloads() {
    let mut held = Vec::new();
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
        held.push(ledger.storage.live());
        drop(view);
        assert_eq!(ledger.storage.live(), 0);
        if short.len() > 1024 {
            let mut narrow = Ledger::with_text_limit(1024);
            let stop = caller_stop(
                package
                    .model_object_fields_with_budget(&declaration_id("Leaf"), &mut narrow, at())
                    .unwrap_err(),
            );
            assert!(
                matches!(stop, Stop::ValueLimit { .. }),
                "the caller's text bound applies to the wider identity bytes: {stop:?}"
            );
            assert_eq!(narrow.storage.live(), 0);
        }
    }
    assert!(held[0] > 0);
    assert_eq!(held[0], held[1], "wide identities remain borrowed");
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
    let mut ledger = Ledger::bounded(0);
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
        ledger.storage.live(),
        0,
        "flat borrowed coordinate comparisons own no scratch container"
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
fn funded_native_getters_repeat_plain_results_hold_no_storage_and_stop_on_cancellation() {
    let package = getter_fixture();
    let query = declaration_id("Leaf");
    let queries = [query.clone(), query];
    let mut measured = Ledger::unlimited();
    let expected = getter_values(&package, &queries, &mut measured).unwrap();
    assert_eq!(
        measured.storage.live(),
        0,
        "borrowed reads own no temporary container"
    );
    let mut again = Ledger::bounded(0);
    assert_eq!(
        getter_values(&package, &queries, &mut again).unwrap(),
        expected
    );
    assert_eq!(again.storage.live(), 0);
    for (kind, key) in &expected {
        assert_eq!(*kind, package.node_kind(&queries[0]));
        assert_eq!(*key, package.structural_key(&queries[0]));
    }
    let mut cancelled = Ledger::cancelled(CancelCause::Deadline);
    assert_eq!(
        comparison_stop(getter_values(&package, &queries, &mut cancelled).unwrap_err()),
        Stop::Cancelled {
            cause: CancelCause::Deadline
        }
    );
    assert_eq!(cancelled.storage.live(), 0);
}

#[trace("FR-038-AC-666", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn funded_native_getters_use_the_native_budget_and_return_original_cancellation() {
    let package = getter_fixture();
    let query = declaration_id("Leaf");
    let run = |budget: &mut NativeJoinBudget| -> Result<_, CheckedNodeComparisonError<Stop>> {
        let kind = package.node_kind_with_budget(&query, budget, at())?;
        let key = package.structural_key_with_budget(&query, budget, at())?;
        Ok((kind, key))
    };
    let mut budget = NativeJoinBudget::new(1_000_000, 11);
    let expected = run(&mut budget).unwrap();
    assert_eq!(expected.0, package.node_kind(&query));
    assert_eq!(expected.1, package.structural_key(&query));
    assert_eq!(budget.storage().live(), 0);
    assert_eq!(budget.visit_denial(), None);
    assert_eq!(
        run(&mut NativeJoinBudget::new(1_000_000, 11)).unwrap(),
        expected
    );

    for structural in [false, true] {
        let cause = if structural {
            CancelCause::Requested
        } else {
            CancelCause::Deadline
        };
        let bounds = filament_contract_model::exact_fixture::bounds();
        bounds.cancel().cancel(cause);
        let storage = StorageBudget::new(StorageClass::Workspace, 11);
        let mut original = CheckedNativeTraversalBudget::new(&bounds, &storage);
        let error = if structural {
            package
                .structural_key_with_budget(&query, &mut original, at())
                .unwrap_err()
        } else {
            package
                .node_kind_with_budget(&query, &mut original, at())
                .unwrap_err()
        };
        let CheckedNodeComparisonError::Budget(stop) = error else {
            panic!("original native cancellation")
        };
        assert_eq!(stop, Stop::Cancelled { cause });
        assert_eq!(storage.live(), 0);
    }
}
