// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

use super::super::model_fields::{build_field_tables, RecordBinderTypes};
use super::*;
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::{
    CheckedPackageRefusalCause as Cause, CheckedPackageRefusalCode as Code,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::collections::BTreeSet;

/// Preserve the actual native converter's closed outputs and typed refusal.
#[trace("TC-460")]
#[test]
fn selected_model_intake_native_names_preserve_conversion_and_refusal() {
    for (name, expected) in [
        ("Boolean", NativeTypeRef::Boolean),
        ("Integer", NativeTypeRef::Integer),
        ("Rational", NativeTypeRef::Rational),
        ("Decimal", NativeTypeRef::Decimal),
        ("Float32", NativeTypeRef::Float32),
        ("Float64", NativeTypeRef::Float64),
        ("Text", NativeTypeRef::Text),
        ("String", NativeTypeRef::String),
        ("UUID", NativeTypeRef::Uuid),
        ("Timestamp", NativeTypeRef::Timestamp),
    ] {
        assert_eq!(NativeTypeRef::from_name(name), Some(expected), "{name}");
        assert_eq!(
            SelectedTypeRef::from_admitted_name(&format!("{NATIVE_PREFIX}{name}")),
            Some(SelectedTypeRef::Native(expected)),
            "{name}: selected reference retains the typed native variant"
        );
    }
    for unknown in ["", "Unknown", "integer", "Uuid"] {
        assert_eq!(NativeTypeRef::from_name(unknown), None, "{unknown:?}");
        assert_eq!(
            SelectedTypeRef::from_admitted_name(&format!("{NATIVE_PREFIX}{unknown}")),
            None,
            "{unknown:?}: no unknown native fallback"
        );
    }
}

/// Open unit and declaration identities remain owned strings in their variants.
#[trace("TC-460")]
#[test]
fn selected_model_intake_reference_classes_preserve_owned_values_and_empty_refusal() {
    let unit = "ix://filament/unit/metre";
    assert_eq!(
        SelectedTypeRef::from_admitted_name(unit),
        Some(SelectedTypeRef::Unit(unit.into()))
    );
    let declared = "ix://example/orders/Order";
    assert_eq!(
        SelectedTypeRef::from_admitted_name(declared),
        Some(SelectedTypeRef::Declared(declared.into()))
    );
    assert_eq!(SelectedTypeRef::from_admitted_name(""), None);
    let mut external = String::from("ix://example/orders/Mutable");
    let converted = SelectedTypeRef::from_admitted_name(&external);
    external.clear();
    assert_eq!(
        converted,
        Some(SelectedTypeRef::Declared(
            "ix://example/orders/Mutable".into()
        )),
        "conversion owns the caller's selected identity"
    );
}

/// FR-154 retains the exact failing field and member path privately, even
/// though the public lock refusal is necessarily located at the selection row.
#[trace("TC-463", "FR-068-AC-4")]
#[test]
fn record_wrong_kind_type_refs_retain_field_identity_and_type_ref_path() {
    const ADDRESS: &str = "ix://acme/orders/Address";
    const OTHER: &str = "ix://acme/orders/Other";
    const ACCOUNT: &str = "ix://acme/orders/Account";
    for (kind, meaning) in [
        ("event", "filament.meaning.model.event-type/v1"),
        ("process", "filament.meaning.model.process/v1"),
        ("machine", "filament.meaning.model.state-machine/v1"),
        (
            "persistence",
            "filament.meaning.model.persistence-interface/v1",
        ),
        ("namespace", "filament.meaning.model.namespace/v1"),
    ] {
        let mut record = object_type(ADDRESS, &[], vec![field(ADDRESS, "street", OTHER)]);
        record["kind"]["name"] = json!("record");
        let mut other = object_type(OTHER, &[], vec![]);
        other["kind"]["name"] = json!(kind);
        match kind {
            "event" => {
                other["fields"] = json!([field(OTHER, "at", "ix://filament/native/Timestamp")]);
                other["occurrenceField"] = json!(format!("{OTHER}/at"));
            }
            "process" => {
                other["fields"] = json!([field(OTHER, "run", "ix://filament/native/UUID")]);
                other["identityFields"] = json!([format!("{OTHER}/run")]);
                other["steps"] = json!([{"identity":format!("{OTHER}/advance"),
                    "name":"advance", "stepKind":"command", "consumes":[], "emits":[]}]);
            }
            "machine" => {
                other["operations"] =
                    json!([{"identity":format!("{OTHER}/toggle"), "name": "toggle", "params":[]}]);
                other["states"] = json!([{"identity":format!("{OTHER}/open"), "name":"open"}]);
                other["transitions"] = json!([{"identity":format!("{OTHER}/transition"),
                    "from":format!("{OTHER}/open"), "to":format!("{OTHER}/open"),
                    "trigger":format!("{OTHER}/toggle"), "emits":[]}]);
            }
            "persistence" => {
                other["operations"] =
                    json!([{"identity":format!("{OTHER}/save"), "name": "save", "params":[]}]);
                other["persists"] = json!([ACCOUNT]);
            }
            "namespace" => {
                other.as_object_mut().expect("namespace").remove("fields");
                other
                    .as_object_mut()
                    .expect("namespace")
                    .remove("operations");
                other["members"] = json!([ACCOUNT]);
                other["vocabulary"] = json!([{"term":"Account", "doc":"Account"}]);
            }
            _ => unreachable!(),
        }
        let mut account = object_type(
            ACCOUNT,
            &[],
            vec![field(ACCOUNT, "id", "ix://filament/native/UUID")],
        );
        account["identityFields"] = json!([format!("{ACCOUNT}/id")]);
        let mut selected = document(vec![record, other, account]);
        selected["constructs"]
            .as_array_mut()
            .expect("constructs")
            .extend([
                json!({"kind":{"module":"acme/orders","name":"record"},
                "construct":{"meaning":"filament.meaning.model.record-value-type/v1"}}),
                json!({"kind":{"module":"acme/orders","name":kind},
                "construct":{"meaning":meaning}}),
            ]);
        let mut cx = ReadContext::new(u64::MAX);
        let Err(SelectionFailure::Refused(refusal)) = read_semantic_ir(
            view_of(&selected),
            "checked",
            &mut Budget::new(&mut cx, 0, BYTES),
            &crate::checked_package::v2::model_members::UnitRefs::default(),
        ) else {
            panic!("{kind}: wrong record field type must refuse");
        };
        assert_eq!(refusal.refusal, ModelRefusal::malformed(), "{kind}");
        assert_eq!(
            refusal.declaration_identity.as_deref(),
            Some(format!("{ADDRESS}/street").as_str()),
            "{kind}"
        );
        assert_eq!(
            refusal.declaration_path,
            Some(SegPath::from_slice(&[
                Segment::Name("fields"),
                Segment::Index(0),
                Segment::Name("typeRef")
            ])),
            "{kind}"
        );
    }
}

/// A declaration of `short` whose construct is `kind`, of `acme/orders`, with
/// the members its meaning requires.
fn specializing(short: &str, kind: &str, supertypes: &[&str]) -> Value {
    let node = format!("ix://acme/orders/{short}");
    let mut declared = object_type(&node, supertypes, vec![]);
    declared["kind"]["name"] = json!(kind);
    match kind {
        "process" => {
            declared["fields"] = json!([field(&node, "run", "ix://filament/native/UUID")]);
            declared["identityFields"] = json!([format!("{node}/run")]);
            declared["steps"] = json!([{"identity": format!("{node}/advance"),
                "name": "advance", "stepKind": "command", "consumes": [], "emits": []}]);
        }
        "machine" => {
            declared["operations"] =
                json!([{"identity": format!("{node}/toggle"), "name": "toggle", "params": []}]);
            declared["states"] = json!([{"identity": format!("{node}/open"), "name": "open"}]);
            declared["transitions"] = json!([{"identity": format!("{node}/transition"),
                "from": format!("{node}/open"), "to": format!("{node}/open"),
                "trigger": format!("{node}/toggle"), "emits": []}]);
        }
        _ => {}
    }
    declared
}

/// `types` after the constructs [`specializing`] names.
fn specializing_document(types: Vec<Value>) -> Value {
    let mut selected = document(types);
    let constructs = selected["constructs"].as_array_mut().expect("constructs");
    for (name, meaning) in [
        ("record", "filament.meaning.model.record-value-type/v1"),
        ("event", "filament.meaning.model.event-type/v1"),
        ("process", "filament.meaning.model.process/v1"),
        ("machine", "filament.meaning.model.state-machine/v1"),
        ("interface", "filament.meaning.systems.interface/v1"),
    ] {
        constructs.push(json!({"kind": {"module": "acme/orders", "name": name},
            "construct": {"meaning": meaning}}));
    }
    selected
}

#[trace("TC-048", "FR-038-AC-681")]
#[test]
fn event_value_field_refusal_keeps_declaration_order() {
    let mut first = specializing("AlphaHolder", "entity", &[]);
    first["fields"] = json!([field(
        "ix://acme/orders/AlphaHolder",
        "held",
        "ix://acme/orders/EventSeq"
    )]);
    let mut last = specializing("ZetaHolder", "entity", &[]);
    last["fields"] = json!([field(
        "ix://acme/orders/ZetaHolder",
        "missing",
        "ix://acme/orders/Missing"
    )]);
    let selected = specializing_document(vec![
        first,
        specializing("Event", "event", &[]),
        json!({"identity": "ix://acme/orders/EventSeq", "kind": "sequence", "items": "ix://acme/orders/Event"}),
        last,
    ]);
    assert_eq!(
        located_refusal(&selected),
        (
            ModelRefusal::malformed(),
            "/types/0/fields/0/typeRef".to_owned()
        )
    );
}

#[trace("TC-048", "FR-038-AC-681")]
#[test]
fn event_value_field_closure_uses_the_original_work_budget() {
    let mut holder = specializing("ZetaHolder", "record", &[]);
    holder["fields"] = json!([field(
        "ix://acme/orders/ZetaHolder",
        "held",
        "ix://acme/orders/Chain"
    )]);
    let selected = specializing_document(vec![
        specializing("AlphaEvent", "event", &[]),
        json!({"identity": "ix://acme/orders/Chain", "kind": "sequence", "items": "ix://filament/native/Integer"}),
        holder,
    ]);
    let document = view_of(&selected);
    let read_at = |work| {
        let mut cx = ReadContext::new(work);
        let result = read_semantic_ir(
            document,
            "checked",
            &mut Budget::new(&mut cx, 2, BYTES),
            &UnitRefs::default(),
        );
        (result, cx.consumed())
    };
    let (result, used) = read_at(u64::MAX);
    result.expect("the named sequence holds no event");
    read_at(used)
        .0
        .expect("exact original work allowance admits");
    match read_at(used - 1).0 {
        Err(SelectionFailure::Limit(ValidationFailure::Incomplete(record))) => {
            assert_eq!(
                record.limit_kind,
                crate::checked_package::shared::CheckedPackageLimit::Work
            );
            assert_eq!(
                record.path.as_ref().map(|path| path.as_str()),
                Some("/semantic_graph/nodes/2/owner")
            );
        }
        other => panic!("the first unpaid closure step must refuse without a model: {other:?}"),
    }
}

#[trace("TC-048", "FR-038-AC-682")]
#[test]
fn rendered_collection_parameter_and_result_refs_are_malformed() {
    for result in [false, true] {
        for type_ref in [
            "ix://filament/native/Integer",
            "Map<Text, ix://filament/native/Integer>",
        ] {
            let slot = json!({"typeRef": type_ref, "multiplicity": multiplicity(1, Some(1))});
            let mut operation =
                json!({"identity": format!("{WIDGET}/act"), "name": "act", "params": []});
            if result {
                operation["returns"] = slot;
            } else {
                let mut parameter = slot;
                parameter["identity"] = json!(format!("{WIDGET}/act/n"));
                parameter["name"] = json!("n");
                parameter["presence"] = json!("required");
                operation["params"] = json!([parameter]);
            }
            let mut owner = object_type(WIDGET, &[], vec![]);
            owner["operations"] = json!([operation]);
            let selected = document(vec![owner]);
            if type_ref.starts_with("Map<") {
                let (refusal, pointer) = located_refusal(&selected);
                assert_eq!(refusal, ModelRefusal::malformed());
                assert_eq!(
                    pointer,
                    if result {
                        "/types/0/operations/0/returns/typeRef"
                    } else {
                        "/types/0/operations/0/params/0/typeRef"
                    }
                );
            } else {
                read(&selected).expect("a native reference remains admitted");
            }
        }
    }
}

/// The value definitions of one document, each named `short`: a sequence, a
/// map, an option and a reference.
fn value_definitions_named(short: &str) -> [Value; 4] {
    let identity = format!("ix://acme/orders/{short}");
    let integer = "ix://filament/native/Integer";
    [
        json!({"identity": identity, "kind": "sequence", "items": integer}),
        json!({"identity": identity, "kind": "map", "keys": integer, "values": integer,
            "bound": {"lower": 0}}),
        json!({"identity": identity, "kind": "option", "inner": integer}),
        json!({"identity": identity, "kind": "reference",
            "target": "ix://acme/orders/Target"}),
    ]
}

/// A supertype naming a value definition is a supertype of another meaning for
/// every declaration that can specialize, whether the definition sorts before
/// or after the declaration.
#[trace("TC-048", "FR-208-AC-12")]
#[test]
fn tc_048_a_supertype_naming_a_value_definition_is_malformed_in_either_order() {
    for kind in [
        "entity",
        "interface",
        "record",
        "event",
        "process",
        "machine",
    ] {
        for name in ["Alpha", "Zeta"] {
            for definition in value_definitions_named(name) {
                let form = definition["kind"].clone();
                let supertype = format!("ix://acme/orders/{name}");
                let selected = specializing_document(vec![
                    specializing("Holder", kind, &[&supertype]),
                    specializing("Target", "entity", &[]),
                    definition,
                ]);
                let (refusal, pointer) = located_refusal(&selected);
                assert_eq!(
                    (refusal, pointer.as_str()),
                    (ModelRefusal::malformed(), "/types/0/supertypes/0"),
                    "{kind} over the {form} {name}"
                );
            }
        }
        let admitted = specializing_document(vec![
            specializing("Holder", kind, &["ix://acme/orders/Zeta"]),
            specializing("Zeta", kind, &[]),
        ]);
        let mut cx = ReadContext::new(u64::MAX);
        assert!(
            read_semantic_ir(
                view_of(&admitted),
                "checked",
                &mut Budget::new(&mut cx, 0, BYTES),
                &UnitRefs::default(),
            )
            .is_ok(),
            "{kind} over its own meaning"
        );
    }
}

/// A relationship end naming a value definition names a type that is not an
/// object type, wherever the definition sorts.
#[trace("TC-048", "FR-038-AC-28")]
#[test]
fn tc_048_a_relationship_end_naming_a_value_definition_is_malformed_in_either_order() {
    for name in ["Alpha", "Zeta"] {
        for definition in value_definitions_named(name) {
            let form = definition["kind"].clone();
            let mut link = relationship();
            link["targetEnd"]["type"] = json!(format!("ix://acme/orders/{name}"));
            let mut selected = relationship_document(vec![link]);
            let types = selected["types"].as_array_mut().expect("types");
            types.push(specializing("Target", "entity", &[]));
            types.push(definition);
            let (refusal, _) = located_refusal(&selected);
            assert_eq!(refusal, ModelRefusal::malformed(), "{form} {name}");
        }
    }
}

/// Selected model declarations use the full authored path and package.
#[trace("TC-048", "TC-229", "FR-038-AC-176", "FR-038-AC-303", "FR-038-AC-307")]
#[test]
fn tc_048_model_declaration_ids_preserve_source_identity() {
    let first = declaration_id("acme/orders", DeclarationForm::ObjectType, WIDGET);
    let second = declaration_id("acme/orders", DeclarationForm::ObjectType, GADGET);
    assert_eq!(first.package.as_ref(), "acme/orders");
    assert_eq!(first.ordinal, 0);
    assert_eq!(first.path.len(), 3);
    assert_eq!(first.path[0], CheckedNodePathSegment::Name("model".into()));
    assert_eq!(
        first.path[1],
        CheckedNodePathSegment::Name("object_type".into())
    );
    assert_eq!(first.path[2], CheckedNodePathSegment::Name(WIDGET.into()));
    assert_ne!(
        first, second,
        "distinct selected declarations keep distinct paths"
    );
}

/// The byte limit these tests read under: far above any document here.
pub(in crate::checked_package::v2) const BYTES: u64 = 1 << 20;

/// Builtin and declared member types retain their exact structural IDs.
#[trace("TC-048", "FR-038-AC-89")]
#[test]
fn tc_048_member_type_ids_use_structural_paths() {
    let boolean = MemberType::Boolean.node_id("checked").expect("builtin ID");
    let integer = MemberType::Integer.node_id("checked").expect("builtin ID");
    assert_eq!(boolean.package.as_ref(), "checked");
    assert_eq!(
        boolean.path[0],
        CheckedNodePathSegment::Name("scalar_type".into())
    );
    assert_eq!(
        boolean.path[1],
        CheckedNodePathSegment::Name("boolean".into())
    );
    assert_ne!(boolean, integer);
    let selected = declaration_id("acme/orders", DeclarationForm::ObjectType, WIDGET);
    let reference = MemberType::Reference(selected.clone())
        .node_id("checked")
        .expect("reference ID");
    assert_eq!(
        reference.path[0],
        CheckedNodePathSegment::Name("composite_type".into())
    );
    assert_eq!(
        reference.path[1],
        CheckedNodePathSegment::Name("reference".into())
    );
    assert_eq!(
        reference.path[2],
        CheckedNodePathSegment::Node(std::sync::Arc::new(selected))
    );
}

/// A record owner adds one selected-row indexing charge, and the next lower
/// limit refuses at that row before a frame could read the owner.
#[trace("TC-056", "FR-040-AC-16")]
#[test]
fn tc_056_record_owner_index_uses_selected_row_work_budget() {
    let mut record = object_type("ix://acme/orders/Address", &[], vec![]);
    record["kind"]["name"] = json!("record");
    let mut selected = document(vec![object_type(WIDGET, &[], vec![]), record]);
    selected["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind": {"module": "acme/orders", "name": "record"},
            "construct": {"meaning": "filament.meaning.model.record-value-type/v1"},
        }));
    let model = read(&selected).expect("selected object and record");
    let row = || crate::checked_package::common::node_pointer(0).key("owner");
    let index = |limit| {
        let mut cx = ReadContext::new(limit);
        ModelOwners::new(
            std::slice::from_ref(&model),
            &[] as &[CheckedSemanticNodeV2<Value>],
            |_| cx.charge(1, row),
        )
    };
    assert!(index(2).is_ok(), "the two owner keys use exactly two units");
    match index(1) {
        Err(ValidationFailure::Incomplete(record)) => {
            assert_eq!(
                record.limit_kind,
                crate::checked_package::shared::CheckedPackageLimit::Work
            );
            assert_eq!(
                record.path.as_ref().map(|path| path.as_str()),
                Some("/semantic_graph/nodes/0/owner")
            );
        }
        other => panic!("one less owner-index unit must be incomplete: {other:?}"),
    }
}

/// [`read_semantic_ir`] under a work limit nothing reaches, with the field
/// tables the lock stage builds.
pub(in crate::checked_package::v2) fn read(document: &Value) -> Result<DomainModel, ModelRefusal> {
    read_with_unit_refs(
        document,
        &crate::checked_package::v2::model_members::UnitRefs::default(),
    )
}

/// Test intake with already resolved selected unit keys.
/// A unit table over `refs`, for fixtures.
pub(in crate::checked_package::v2) fn unit_refs_of(
    refs: BTreeMap<Box<str>, CheckedNodeId>,
) -> UnitRefs {
    Arc::new(SortedMap::from_sorted(refs.into_iter().collect()))
}

pub(in crate::checked_package::v2) fn read_with_unit_refs(
    document: &Value,
    unit_refs: &UnitRefs,
) -> Result<DomainModel, ModelRefusal> {
    let mut cx = ReadContext::new(u64::MAX);
    match read_semantic_ir(
        view_of(document),
        "checked",
        &mut Budget::new(&mut cx, 0, BYTES),
        unit_refs,
    ) {
        Ok(model) => {
            let mut models = [model];
            build_field_tables(&mut models, &mut cx).expect("no limit is reached");
            let [model] = models;
            Ok(model)
        }
        Err(SelectionFailure::Refused(refusal)) => Err(refusal.refusal),
        Err(SelectionFailure::Limit(_) | SelectionFailure::InexactNumber { .. }) => {
            panic!("no limit or inexact number is reached")
        }
    }
}

/// [`DomainModel::resolve`] under a work limit nothing reaches.
fn resolve<'m>(
    model: &'m DomainModel,
    node: &str,
    kind: MemberKind,
    name: &str,
) -> Result<Resolved<'m>, ModelRefusal> {
    let mut cx = ReadContext::new(u64::MAX);
    match model.resolve(node, kind, name, &mut Budget::new(&mut cx, 0, BYTES)) {
        Ok(resolved) => Ok(resolved),
        Err(ModelFailure::Refused(refusal)) => Err(refusal),
        Err(ModelFailure::Limit(_)) => panic!("no limit is reached"),
    }
}

const DIGIT: IntegerBounds = IntegerBounds { lower: 0, upper: 9 };

pub(in crate::checked_package::v2) fn multiplicity(lower: u64, upper: Option<u64>) -> Value {
    let mut value = json!({"lower": lower, "ordered": false, "unique": true});
    if let Some(upper) = upper {
        value["upper"] = json!(upper);
    }
    value
}

pub(in crate::checked_package::v2) fn field(owner: &str, name: &str, type_ref: &str) -> Value {
    json!({
        "identity": format!("{owner}/{name}"), "name": name, "typeRef": type_ref,
        "presence": "required", "nullable": false, "defaultKind": "none",
        "multiplicity": multiplicity(1, Some(1)),
    })
}

pub(in crate::checked_package::v2) fn object_type(
    node: &str,
    supertypes: &[&str],
    fields: Vec<Value>,
) -> Value {
    json!({
        "identity": node, "displayName": node, "kind": {"module": "acme/orders", "name": "entity"},
        "roles": [], "constraints": [], "extensions": [], "unknownPolicy": "reject",
        "supertypes": supertypes, "fields": fields, "operations": [],
    })
}

/// A Semantic IR 2.0.0 document of `acme/orders` `1.0.0` declaring `types`.
pub(in crate::checked_package::v2) fn document(types: Vec<Value>) -> Value {
    json!({
        "contractVersion": "2.0.0",
        "package": {"identity": "acme/orders", "version": "1.0.0"},
        "constructs": [
            {"kind": {"module": "acme/orders", "name": "entity"},
             "construct": {"meaning": "filament.meaning.model.object-type/v1"}},
            {"kind": {"module": "acme/orders", "name": "digit"},
             "construct": {"meaning": "filament.meaning.model.value-type/v1"}},
        ],
        "types": types,
    })
}

pub(in crate::checked_package::v2) const WIDGET: &str = "ix://acme/orders/Widget";
pub(in crate::checked_package::v2) const GADGET: &str = "ix://acme/orders/Gadget";
const LINK: &str = "ix://acme/orders/relationship/Widget-links-Gadget";

/// IR-1059 slice 1: local tuple order and variant payload retention.
/// The published TC-940 vector and full FR-069 matrix remain open.
#[test]
fn selected_tuple_positions_and_variant_payloads_are_retained() {
    const PAIR: &str = "ix://acme/orders/Pair";
    const MAYBE: &str = "ix://acme/orders/Maybe";
    let tuple = json!({
        "identity": PAIR, "kind": {"module": "acme/orders", "name": "tuple"},
        "positions": [
            {"identity": format!("{PAIR}/p0"), "typeRef": "ix://filament/native/Boolean"},
            {"identity": format!("{PAIR}/p1"), "typeRef": "ix://filament/native/Integer"},
        ]
    });
    let variant = json!({
        "identity": MAYBE, "kind": {"module": "acme/orders", "name": "variant"},
        "variants": [
            {"identity": format!("{MAYBE}/Some"), "name": "Some", "payloadType": PAIR},
            {"identity": format!("{MAYBE}/None"), "name": "None"},
        ]
    });
    let mut selected = document(vec![tuple.clone(), variant.clone()]);
    selected["constructs"]
        .as_array_mut()
        .expect("constructs")
        .extend([
            json!({"kind":{"module":"acme/orders","name":"tuple"},
            "construct":{"meaning":"filament.meaning.model.tuple-value-type/v1"}}),
            json!({"kind":{"module":"acme/orders","name":"variant"},
            "construct":{"meaning":"filament.meaning.model.variant-type/v1"}}),
        ]);
    let model = read(&selected).expect("selected tuple and payload variant");
    assert_eq!(
        model.tuple_types.get(PAIR).map(Vec::as_slice),
        Some(
            &[
                SelectedTypeRef::Native(NativeTypeRef::Boolean),
                SelectedTypeRef::Native(NativeTypeRef::Integer),
            ][..]
        )
    );
    let cases = model.variant_types.get(MAYBE).expect("selected variant");
    assert_eq!(
        cases.get("None").and_then(|case| case.payload.as_ref()),
        None
    );
    assert_eq!(cases.get("None").map(|case| case.position), Some(1));
    assert_eq!(
        cases.get("None").map(|case| case.identity.as_ref()),
        Some("ix://acme/orders/Maybe/None")
    );
    assert_eq!(
        cases.get("Some").and_then(|case| case.payload.as_ref()),
        Some(&SelectedTypeRef::Declared(PAIR.into()))
    );
    assert_eq!(cases.get("Some").map(|case| case.position), Some(0));

    selected["types"][0]["positions"][1]["identity"] = json!(format!("{PAIR}/p0"));
    assert_eq!(
        read(&selected).map(|_| ()),
        Err(ModelRefusal::new(
            Code::InvalidModelBinding,
            Cause::ConflictingBinding
        ))
    );
    selected["types"][0] = tuple;
    selected["types"][1]["variants"][1]["payloadType"] = json!("ix://acme/orders/Missing");
    assert_eq!(
        read(&selected).map(|_| ()),
        Err(ModelRefusal::new(
            Code::UnsupportedConstruct,
            Cause::DeclarationForm
        ))
    );

    selected["types"][1] = variant;
    selected["types"][0]["fields"] = json!([]);
    assert_eq!(read(&selected).map(|_| ()), Err(ModelRefusal::malformed()));
    selected["types"][0]
        .as_object_mut()
        .expect("tuple")
        .remove("fields");
    selected["types"][0]["positions"][1]["identity"] = json!(format!("{PAIR}/p2"));
    selected["types"][1]["variants"][1]["payloadType"] = json!("ix://acme/orders/Missing");
    assert_eq!(read(&selected).map(|_| ()), Err(ModelRefusal::malformed()));
}

#[trace("TC-048", "FR-038-AC-103")]
#[test]
fn operation_redefinitions_select_the_most_derived_member() {
    const CHILD: &str = "ix://acme/orders/Child";
    let mut types = vec![
        object_type(WIDGET, &[], vec![]),
        object_type(GADGET, &[WIDGET], vec![]),
        object_type(CHILD, &[GADGET], vec![]),
    ];
    for (position, owner) in [WIDGET, GADGET, CHILD].into_iter().enumerate() {
        let mut operation =
            json!({"identity": format!("{owner}/act"), "name": "act", "params": []});
        if owner != WIDGET {
            operation["redefines"] = json!(format!("{WIDGET}/act"));
        }
        types[position]["operations"] = json!([operation]);
    }
    let model = read(&document(types)).expect("operation declarations read");
    let resolved = resolve(&model, CHILD, MemberKind::Operation, "act")
        .expect("the most-derived operation is unambiguous");
    assert_eq!(resolved.identity(), "ix://acme/orders/Child/act");
}

/// Provenance: IR-874 inherited attempt operation binder join.
#[trace("TC-048", "FR-038-AC-573")]
#[test]
fn inherited_operation_binders_use_named_receiver_and_retained_result() {
    let mut parent = object_type(WIDGET, &[], vec![]);
    parent["operations"] = json!([{
        "identity": format!("{WIDGET}/act"), "name": "act",
        "params": [{
            "presence": "required",
            "typeRef": "ix://filament/native/Integer",
            "multiplicity": multiplicity(1, Some(1))
        }],
        "returns": {
            "typeRef": "ix://filament/native/Integer",
            "multiplicity": multiplicity(1, Some(1))
        }
    }]);
    let child = object_type(GADGET, &[WIDGET], vec![]);
    let model = read(&document(vec![parent, child])).expect("selected model");
    let mut cx = ReadContext::new(u64::MAX);
    let signature = model
        .effective_operation_binder_types_with(
            GADGET,
            "act",
            true,
            &mut Budget::new(&mut cx, 0, BYTES),
        )
        .expect("bounded resolution")
        .expect("inherited operation");
    let receiver = MemberType::Reference(declaration_id(
        &model.identity,
        DeclarationForm::ObjectType,
        GADGET,
    ));
    assert_eq!(signature.len(), 3);
    assert_eq!(
        signature[0],
        receiver
            .node_id(&model.checked_package)
            .expect("receiver ID")
    );
    let integer = MemberType::Integer
        .node_id(&model.checked_package)
        .expect("integer ID");
    assert_eq!(signature[1], integer);
    assert_eq!(signature[2], integer);
    // A `recommend` binder record has no `result` (FSpec FR-432-AC-24): the
    // same operation without it is the receiver and the parameter.
    let recommend = model
        .effective_operation_binder_types_with(
            GADGET,
            "act",
            false,
            &mut Budget::new(&mut ReadContext::new(u64::MAX), 0, BYTES),
        )
        .expect("bounded resolution")
        .expect("inherited operation");
    assert_eq!(recommend, signature[..2].to_vec());
    let run = |limit| {
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = filament_exact::StorageBudget::new(
            filament_exact::StorageClass::Workspace,
            limit,
        );
        let mut result = None;
        let mut charged = 0;
        let measured = allocation_counter::measure(|| {
            let mut cx = ReadContext::bounded(&bounds, &storage);
            result = Some(model.effective_operation_binder_types_with(
                GADGET,
                "act",
                true,
                &mut Budget::new(&mut cx, 0, BYTES),
            ));
            charged = cx.read_allocation_mark();
        });
        (result.expect("ran"), measured.bytes_total, charged)
    };
    let (actual, allocated, charged) = run(u64::MAX);
    assert_eq!(actual.expect("unlimited"), Some(signature.clone()));
    assert!(charged > 0);
    assert_eq!(allocated, charged);
    assert_eq!(run(charged).0.expect("exact limit"), Some(signature));
    assert!(run(charged - 1).0.is_err(), "one short");
}

/// Provenance: IR-874 effective record binder order.
#[trace("TC-048", "FR-038-AC-325")]
#[test]
fn record_binders_keep_field_declaration_order() {
    const RECORD: &str = "ix://acme/orders/Record";
    let mut record = object_type(
        RECORD,
        &[],
        vec![
            field(RECORD, "z", "ix://filament/native/Integer"),
            field(RECORD, "a", "ix://filament/native/Boolean"),
        ],
    );
    record["kind"]["name"] = json!("record");
    let mut source = document(vec![record]);
    source["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind": {"module": "acme/orders", "name": "record"},
            "construct": {"meaning": "filament.meaning.model.record-value-type/v1"}
        }));
    let model = read(&source).expect("selected record");
    let RecordBinderTypes::Known(binders) = model
        .record_binder_types(
            RECORD,
            &mut Budget::new(&mut ReadContext::new(u64::MAX), 0, BYTES),
        )
        .expect("budget")
        .expect("record signature")
    else {
        panic!("unambiguous record has a binder signature");
    };
    let integer = MemberType::Integer
        .node_id(&model.checked_package)
        .expect("integer ID");
    let boolean = MemberType::Boolean
        .node_id(&model.checked_package)
        .expect("boolean ID");
    assert_eq!(binders.len(), 2);
    assert_eq!(binders[0], integer);
    assert_eq!(binders[1], boolean);
}

#[trace("TC-048", "FR-038-AC-28")]
#[test]
fn operation_redefinitions_refuse_malformed_and_missing_targets() {
    for (target, parameter, expected) in [
        (
            Value::Null,
            json!({"presence":"required", "typeRef": "ix://acme/orders/Absent", "multiplicity": multiplicity(1, Some(1))}),
            ModelRefusal::malformed(),
        ),
        (
            json!("ix://acme/orders/Absent/act"),
            json!({"presence":"required", "typeRef": "ix://filament/native/Integer", "multiplicity": multiplicity(3, Some(1))}),
            ModelRefusal::missing_name(),
        ),
    ] {
        let mut declared = object_type(WIDGET, &[], vec![]);
        declared["operations"] = json!([
            {"identity": format!("{WIDGET}/act"), "name": "act", "params": [parameter], "redefines": target},
        ]);
        assert_eq!(read(&document(vec![declared])).map(|_| ()), Err(expected));
    }
}

#[trace("TC-225", "FR-346-AC-7")]
#[test]
fn operation_parameter_names_are_validated_at_selection() {
    let operation = format!("{WIDGET}/act");
    let parameter = |name: Value, identity: &str| {
        json!({"identity": identity, "name": name, "presence":"required",
            "typeRef": "ix://filament/native/Integer",
            "multiplicity": multiplicity(1, Some(1))})
    };
    for name in [
        Value::Null,
        json!(1),
        json!(""),
        json!("1n"),
        json!("n-1"),
        json!("other"),
    ] {
        let mut object = object_type(WIDGET, &[], vec![]);
        object["operations"] = json!([{"identity": operation, "name": "act", "params": [parameter(name, &format!("{operation}/n"))]}]);
        assert_eq!(
            read(&document(vec![object])).map(|_| ()),
            Err(ModelRefusal::malformed())
        );
    }
    let mut object = object_type(WIDGET, &[], vec![]);
    let mut missing = parameter(json!("n"), &format!("{operation}/n"));
    missing.as_object_mut().expect("parameter").remove("name");
    object["operations"] = json!([{"identity": operation, "name": "act", "params": [missing]}]);
    assert_eq!(
        read(&document(vec![object])).map(|_| ()),
        Err(ModelRefusal::malformed())
    );
    let mut object = object_type(WIDGET, &[], vec![]);
    object["operations"] = json!([{"identity": operation, "name": "act", "params": [
        parameter(json!(""), &format!("{operation}/n")),
        parameter(json!("n"), &format!("{operation}/n"))]}]);
    let repeated = document(vec![object]);
    assert_eq!(
        read(&repeated).map(|_| ()),
        Err(ModelRefusal::new(
            Code::InvalidModelBinding,
            Cause::ConflictingBinding
        ))
    );
    let mut cx = ReadContext::new(u64::MAX);
    let Err(SelectionFailure::Refused(refusal)) = read_semantic_ir(
        view_of(&repeated),
        "checked",
        &mut Budget::new(&mut cx, 0, BYTES),
        &crate::checked_package::v2::model_members::UnitRefs::default(),
    ) else {
        panic!("expected repeated parameter identity refusal");
    };
    assert_eq!(
        refusal.declaration_identity.as_deref(),
        Some(format!("{operation}/n").as_str())
    );
    assert_eq!(
        refusal.declaration_path,
        Some(SegPath::from_slice(&[
            Segment::Name("operations"),
            Segment::Index(0),
            Segment::Name("params"),
            Segment::Index(1),
        ]))
    );
    assert_eq!(refusal.declaration_origin, None);
    let mut object = object_type(WIDGET, &[], vec![]);
    object["operations"] = json!([{"identity": operation, "name": "act", "params": [
        parameter(json!("n"), &format!("{operation}/n")),
        parameter(json!("N"), &format!("{operation}/N"))]}]);
    assert!(read(&document(vec![object])).is_ok());
}

#[trace("TC-225", "FR-346-AC-7")]
#[test]
fn operation_parameter_name_refusal_retains_the_operation_origin() {
    let operation = format!("{WIDGET}/act");
    let mut object = object_type(WIDGET, &[], vec![]);
    object["operations"] = json!([{
        "identity": operation, "name": "act",
        "origin": {"source": {"sourceIdentity": WIDGET, "path": "Widget.md",
            "startLine": 3, "startColumn": 7}},
        "params": [{"identity": format!("{operation}/n"), "name": "other", "presence":"required",
            "typeRef": "ix://filament/native/Integer",
            "multiplicity": multiplicity(1, Some(1))}]
    }]);
    let mut cx = ReadContext::new(u64::MAX);
    let selection = read_semantic_ir(
        view_of(&document(vec![object])),
        "checked",
        &mut Budget::new(&mut cx, 0, BYTES),
        &crate::checked_package::v2::model_members::UnitRefs::default(),
    );
    let Err(SelectionFailure::Refused(refusal)) = selection else {
        panic!("expected a selected-document refusal");
    };
    assert_eq!(refusal.refusal, ModelRefusal::malformed());
    assert_eq!(
        refusal.declaration_path,
        Some(SegPath::from_slice(&[
            Segment::Name("operations"),
            Segment::Index(0),
            Segment::Name("params"),
            Segment::Index(0),
            Segment::Name("name"),
        ]))
    );
    assert_eq!(
        refusal.declaration_identity.as_deref(),
        Some(operation.as_str())
    );
    assert_eq!(
        refusal.declaration_origin,
        Some(IntakeDeclarationOrigin::Source {
            source_identity: WIDGET.into(),
            path: "Widget.md".into(),
            start_line: 3,
            start_column: 7,
            end_line: None,
            end_column: None,
        })
    );
}

pub(in crate::checked_package::v2) fn relationship() -> Value {
    json!({
        "identity": LINK,
        "category": "structural",
        "composite": false,
        "direction": "bidirectional",
        "sourceEnd": {"role": "links", "type": WIDGET, "multiplicity": multiplicity(0, Some(1))},
        "targetEnd": {"role": "linkedBy", "type": GADGET, "multiplicity": multiplicity(1, Some(1))},
        "origin": {"source": {"sourceIdentity": WIDGET, "path": "models/Widget.md", "startLine": 1, "startColumn": 1}},
    })
}

pub(in crate::checked_package::v2) fn relationship_document(relationships: Vec<Value>) -> Value {
    let mut widget = object_type(WIDGET, &[], vec![]);
    widget["relationships"] = json!(relationships);
    document(vec![widget, object_type(GADGET, &[], vec![])])
}

#[trace("TC-048", "FR-038-AC-165", "FR-038-AC-166", "FR-038-AC-173")]
#[test]
fn tc_048_relationship_roles_and_metadata_are_read_from_the_authored_declaration() {
    let mut declaration = relationship();
    let model = read(&relationship_document(vec![declaration.clone()])).expect("admitted");
    let selected = model
        .relationships
        .get(LINK)
        .expect("selected relationship");
    assert_eq!(selected.source.role.as_deref(), Some("links"));
    assert_eq!(selected.target.role.as_deref(), Some("linkedBy"));
    assert_eq!(selected.target.type_ref.as_ref(), GADGET);
    declaration["targetEnd"]
        .as_object_mut()
        .expect("end")
        .remove("role");
    let model = read(&relationship_document(vec![declaration.clone()])).expect("no inverse role");
    assert_eq!(
        model
            .relationships
            .get(LINK)
            .expect("relationship")
            .target
            .role,
        None
    );
    declaration["origin"] = json!({"generated": {
        "generatorIdentity": WIDGET, "generatorVersion": "1.0.0", "inputIdentities": [GADGET]
    }});
    assert!(read(&relationship_document(vec![declaration])).is_ok());
}

#[trace("TC-048", "FR-038-AC-165")]
#[test]
fn tc_048_relationship_slot_does_not_change_nested_field_operation_or_parameter_ids() {
    let mut document = relationship_document(vec![relationship()]);
    document["types"][0]["fields"] =
        json!([field(WIDGET, "count", "ix://filament/native/Integer")]);
    document["types"][0]["operations"] = json!([{
        "identity": format!("{WIDGET}/inspect"), "name": "inspect",
        "params": [{"identity": format!("{WIDGET}/inspect/item"), "name": "item", "presence":"required",
            "typeRef": "ix://filament/native/Integer",
            "multiplicity": multiplicity(1, Some(1))}],
    }]);
    assert!(read(&document).is_ok());
    let malformed = ModelRefusal::new(Code::InvalidModelBinding, Cause::MalformedDeclaration);
    for path in [
        "/types/0/fields/0/identity",
        "/types/0/operations/0/identity",
        "/types/0/operations/0/params/0/identity",
    ] {
        let mut moved = document.clone();
        let target = moved.pointer_mut(path).expect("member identity");
        *target = json!("ix://acme/orders/relationship/Widget-count-Gadget");
        assert_eq!(read(&moved).map(|_| ()), Err(malformed), "{path}");
    }
}

#[trace(
    "TC-048",
    "FR-038-AC-165",
    "FR-038-AC-166",
    "FR-038-AC-167",
    "FR-038-AC-168",
    "FR-038-AC-173"
)]
#[test]
fn tc_048_relationship_admission_refuses_bad_identity_shape_and_end_meaning() {
    let malformed = ModelRefusal::new(Code::InvalidModelBinding, Cause::MalformedDeclaration);
    let missing = ModelRefusal::new(Code::MissingDeclaration, Cause::MissingName);
    let reversed = ModelRefusal::new(Code::InvalidModelBinding, Cause::UnpreservedModelMeaning);
    let mut cases = Vec::new();
    for identity in [
        "ix://acme/orders/Widget/links",
        "ix://acme/billing/relationship/Widget-links-Gadget",
        "ix://acme/orders/clause/Widget-links-Gadget",
    ] {
        let mut relation = relationship();
        relation["identity"] = json!(identity);
        cases.push((relation, malformed));
    }
    for member in ["direction", "category", "composite", "origin", "sourceEnd"] {
        let mut relation = relationship();
        relation
            .as_object_mut()
            .expect("relationship")
            .remove(member);
        cases.push((relation, malformed));
    }
    for member in ["direction", "category", "composite", "origin"] {
        for replacement in [Value::Null, json!(42)] {
            let mut relation = relationship();
            relation[member] = replacement;
            cases.push((relation, malformed));
        }
    }
    for (member, replacement) in [
        ("direction", json!("diagonal")),
        ("category", json!("unknown")),
        ("origin", json!({})),
        ("origin", json!({"source": {}, "generated": {}})),
        (
            "origin",
            json!({"source": {"sourceIdentity": WIDGET, "path": "x"}}),
        ),
        (
            "origin",
            json!({"generated": {"generatorIdentity": WIDGET,
            "generatorVersion": "bad", "inputIdentities": [GADGET]}}),
        ),
    ] {
        let mut relation = relationship();
        relation[member] = replacement;
        cases.push((relation, malformed));
    }
    for end in ["sourceEnd", "targetEnd"] {
        for role in [Value::Null, json!(""), json!(7)] {
            let mut relation = relationship();
            relation[end]["role"] = role;
            cases.push((relation, malformed));
        }
    }
    let mut relation = relationship();
    relation["targetEnd"]["type"] = json!("ix://acme/orders/Ghost");
    cases.push((relation, missing));
    let mut relation = relationship();
    relation["targetEnd"]["type"] = json!(LINK);
    cases.push((relation, malformed));
    let mut relation = relationship();
    relation["sourceEnd"]["type"] = json!(GADGET);
    cases.push((relation, malformed));
    let mut relation = relationship();
    relation["targetEnd"]["multiplicity"]["lower"] = json!(2);
    cases.push((relation, reversed));
    for (relation, expected) in cases {
        assert_eq!(
            read(&relationship_document(vec![relation.clone()])).map(|_| ()),
            Err(expected),
            "{relation}"
        );
    }
    let mut mixed = relationship();
    mixed["targetEnd"]["type"] = json!("ix://acme/orders/Ghost");
    mixed["targetEnd"]["multiplicity"]["lower"] = json!(2);
    assert_eq!(
        read(&relationship_document(vec![mixed])).map(|_| ()),
        Err(missing)
    );
    let mut mixed = relationship();
    mixed["targetEnd"]["role"] = json!("");
    mixed["targetEnd"]["type"] = json!("ix://acme/orders/Ghost");
    assert_eq!(
        read(&relationship_document(vec![mixed])).map(|_| ()),
        Err(malformed)
    );
    let conflicting = ModelRefusal::new(Code::InvalidModelBinding, Cause::ConflictingBinding);
    assert_eq!(
        read(&relationship_document(vec![relationship(), relationship()])).map(|_| ()),
        Err(conflicting)
    );
}

#[trace("TC-048", "FR-038-AC-168")]
#[test]
fn tc_048_relationship_duplicates_follow_declaration_and_failure_row_order() {
    let malformed = ModelRefusal::new(Code::InvalidModelBinding, Cause::MalformedDeclaration);
    let missing = ModelRefusal::new(Code::MissingDeclaration, Cause::MissingName);
    let conflicting = ModelRefusal::new(Code::InvalidModelBinding, Cause::ConflictingBinding);
    let mut first = relationship();
    first["sourceEnd"]["type"] = json!(GADGET);
    let second = relationship();
    let with_owners = |first: Value, second: Value| {
        let mut gadget = object_type(GADGET, &[], vec![]);
        gadget["relationships"] = json!([first]);
        let mut widget = object_type(WIDGET, &[], vec![]);
        widget["relationships"] = json!([second]);
        document(vec![widget, gadget])
    };
    let mut bad_role = first.clone();
    bad_role["sourceEnd"]["role"] = json!("");
    assert_eq!(
        read(&with_owners(bad_role, second.clone())).map(|_| ()),
        Err(malformed)
    );
    let mut missing_end = first.clone();
    missing_end["targetEnd"]["type"] = json!("ix://acme/orders/Ghost");
    assert_eq!(
        read(&with_owners(missing_end, second.clone())).map(|_| ()),
        Err(missing)
    );
    assert_eq!(
        read(&with_owners(first.clone(), second.clone())).map(|_| ()),
        Err(conflicting)
    );
    let mut reversed_later = second.clone();
    reversed_later["targetEnd"]["multiplicity"]["lower"] = json!(2);
    assert_eq!(
        read(&with_owners(first, reversed_later)).map(|_| ()),
        Err(conflicting)
    );
    let mut malformed_first = relationship();
    malformed_first["sourceEnd"]["role"] = json!("");
    assert_eq!(
        read(&relationship_document(vec![
            malformed_first,
            relationship()
        ]))
        .map(|_| ()),
        Err(malformed),
    );
}

#[trace("TC-048", "FR-038-AC-170")]
#[test]
fn tc_048_relationship_destination_bounds_derive_the_canonical_navigation_type() {
    let mut relation = relationship();
    let cases = [
        (0, Some(1), true, "option"),
        (1, Some(1), true, "reference"),
        (0, Some(3), true, "set"),
        (0, Some(3), false, "bag"),
    ];
    for (lower, upper, unique, expected) in cases {
        relation["targetEnd"]["multiplicity"] = json!({
            "lower": lower, "upper": upper, "ordered": false, "unique": unique,
        });
        let model = read(&relationship_document(vec![relation.clone()])).expect("admitted");
        let declaration = model.relationships.get(LINK).expect("relationship");
        let type_key = declaration_id("acme/orders", DeclarationForm::ObjectType, GADGET);
        let result = declaration
            .navigation_type(true, type_key)
            .expect("navigation type");
        match (expected, result) {
            ("option", MemberType::Option(_))
            | ("reference", MemberType::Reference(_))
            | (
                "set",
                MemberType::Collection {
                    kind: CollectionKind::Set,
                    ..
                },
            )
            | (
                "bag",
                MemberType::Collection {
                    kind: CollectionKind::Bag,
                    ..
                },
            ) => {}
            (_, actual) => panic!("expected {expected}, got {actual:?}"),
        }
    }
    relation["targetEnd"]["multiplicity"] = json!({
        "lower": 0, "ordered": true, "unique": true,
    });
    let model = read(&relationship_document(vec![relation])).expect("admitted");
    let declaration = model.relationships.get(LINK).expect("relationship");
    assert_eq!(
        declaration.navigation_type(
            true,
            declaration_id("acme/orders", DeclarationForm::ObjectType, GADGET)
        ),
        Err(ModelRefusal::new(
            Code::UnsupportedConstruct,
            Cause::ExpressionForm
        ))
    );
}

#[trace("TC-048", "FR-038-AC-168")]
#[test]
fn tc_048_relationship_document_read_uses_the_exact_selected_row_work_budget() {
    let document = relationship_document(vec![relationship()]);
    let read_at = |work| {
        let mut cx = ReadContext::new(work);
        read_semantic_ir(
            view_of(&document),
            "checked",
            &mut Budget::new(&mut cx, 0, BYTES),
            &crate::checked_package::v2::model_members::UnitRefs::default(),
        )
    };
    let mut below = 0;
    let mut enough = 100;
    assert!(read_at(enough).is_ok());
    while below + 1 < enough {
        let middle = below + (enough - below) / 2;
        if read_at(middle).is_ok() {
            enough = middle;
        } else {
            below = middle;
        }
    }
    assert!(read_at(enough).is_ok());
    match read_at(enough - 1) {
        Err(SelectionFailure::Limit(ValidationFailure::Incomplete(incomplete))) => {
            assert_eq!(
                incomplete.limit_kind,
                crate::checked_package::shared::CheckedPackageLimit::Work
            );
            assert_eq!(
                incomplete.path.as_ref().map(ToString::to_string).as_deref(),
                Some("/semantic_graph/nodes/0/owner")
            );
        }
        other => panic!("expected selected-row work exhaustion, got {other:?}"),
    }
}

/// FR-154 over a Semantic IR document: an inherited field resolves on the
/// subtype and a subtype conforms to its supertype, decided in either order.
#[trace("TC-048", "FR-038-AC-29")]
#[test]
fn tc_048_a_semantic_ir_document_reads_inherited_members_and_conformance() {
    let model = read(&document(vec![
        object_type(
            WIDGET,
            &[],
            vec![field(WIDGET, "code", "ix://filament/native/Integer")],
        ),
        object_type(GADGET, &[WIDGET], vec![]),
    ]))
    .expect("the document reads");
    let Resolved::Field(code) =
        resolve(&model, GADGET, MemberKind::Field, "code").expect("code resolves on the subtype")
    else {
        panic!("a field");
    };
    assert_eq!(code.identity.as_ref(), "ix://acme/orders/Widget/code");
    assert_eq!(
        model.field_type(code.declaration),
        Some(MemberType::Integer)
    );
    let conforms = |a, b| {
        let mut cx = ReadContext::new(u64::MAX);
        model
            .conforms(a, b, &mut Budget::new(&mut cx, 0, BYTES))
            .expect("no limit is reached")
    };
    assert!(conforms(GADGET, WIDGET));
    assert!(
        conforms(WIDGET, GADGET),
        "conformance is decided in either order"
    );
    assert_eq!(
        resolve(&model, GADGET, MemberKind::Operation, "code").map(|_| ()),
        Err(ModelRefusal::ineligible())
    );
}

/// Native type references become closed selected metadata during the domain
/// document read; member typing does not reinterpret their wire spellings.
#[trace("TC-048", "FR-038-AC-29")]
#[test]
fn tc_048_selected_native_type_refs_are_retained_for_member_typing() {
    let model = read(&document(vec![object_type(
        WIDGET,
        &[],
        vec![
            field(WIDGET, "flag", "ix://filament/native/Boolean"),
            field(WIDGET, "count", "ix://filament/native/Integer"),
            field(WIDGET, "label", "ix://filament/native/String"),
            field(WIDGET, "key", "ix://filament/native/UUID"),
            field(WIDGET, "when", "ix://filament/native/Timestamp"),
            field(WIDGET, "ratio", "ix://filament/native/Rational"),
        ],
    )]))
    .expect("all declared native references admit");
    for (name, native, expected) in [
        ("flag", NativeTypeRef::Boolean, Some(MemberType::Boolean)),
        ("count", NativeTypeRef::Integer, Some(MemberType::Integer)),
        ("label", NativeTypeRef::String, Some(MemberType::String)),
        ("key", NativeTypeRef::Uuid, Some(MemberType::Uuid)),
        (
            "when",
            NativeTypeRef::Timestamp,
            Some(MemberType::Timestamp),
        ),
        ("ratio", NativeTypeRef::Rational, None),
    ] {
        let Resolved::Field(field) =
            resolve(&model, WIDGET, MemberKind::Field, name).expect("field resolves")
        else {
            panic!("expected a field");
        };
        assert_eq!(
            field.slot.type_ref,
            Some(SelectedTypeRef::Native(native)),
            "{name}"
        );
        assert_eq!(model.field_type(field.declaration), expected, "{name}");
    }
}

/// An FCD value type `scalar: integer` with `min` and `max` constraints is
/// the element type `Int[lo, hi]`.
#[trace("TC-048", "FR-038-AC-29")]
#[test]
fn tc_048_a_semantic_ir_integer_value_type_is_an_integer_range() {
    let digit = json!({
        "identity": "ix://acme/orders/Digit", "displayName": "Digit",
        "kind": {"module": "acme/orders", "name": "digit"}, "roles": [], "extensions": [],
        "unknownPolicy": "reject", "scalar": "integer",
        "constraints": [
            {"keyword": "min", "operands": {"value": 0}},
            {"keyword": "max", "operands": {"value": "9"}},
        ],
    });
    let model = read(&document(vec![
        digit,
        object_type(
            WIDGET,
            &[],
            vec![field(WIDGET, "digit", "ix://acme/orders/Digit")],
        ),
    ]))
    .expect("the document reads");
    let Resolved::Field(digit) =
        resolve(&model, WIDGET, MemberKind::Field, "digit").expect("digit")
    else {
        panic!("a field");
    };
    assert_eq!(
        model.field_type(digit.declaration),
        Some(MemberType::IntRange(DIGIT))
    );
}

/// FR-154's declaration refusals the reader draws, each for one defect.
#[trace("TC-048", "FR-038-AC-28")]
#[test]
fn tc_048_semantic_ir_declaration_defects_refuse_with_their_fr_154_cause() {
    let refused = |types| read(&document(types)).map(|_| ()).expect_err("refused");
    let widget = || object_type(WIDGET, &[], vec![]);
    assert_eq!(
        refused(vec![object_type(
            GADGET,
            &["ix://acme/orders/Nope"],
            vec![]
        )]),
        ModelRefusal::new(Code::MissingDeclaration, Cause::MissingName)
    );
    assert_eq!(
        refused(vec![object_type(
            WIDGET,
            &[],
            vec![field(WIDGET, "x", "ix://acme/orders/Nope")]
        )]),
        ModelRefusal::new(Code::MissingDeclaration, Cause::MissingName)
    );
    assert_eq!(
        refused(vec![object_type(
            WIDGET,
            &[],
            vec![field(WIDGET, "x", "ix://filament/native/Uuid")]
        )]),
        ModelRefusal::new(Code::InvalidModelBinding, Cause::MalformedDeclaration)
    );
    assert_eq!(
        refused(vec![widget(), widget()]),
        ModelRefusal::new(Code::InvalidModelBinding, Cause::ConflictingBinding)
    );
    assert_eq!(
        refused(vec![object_type("ix://acme/orders/-sys_pump", &[], vec![])]),
        ModelRefusal::new(Code::InvalidModelBinding, Cause::MalformedDeclaration)
    );
    let mut backwards = field(WIDGET, "x", "ix://filament/native/Integer");
    backwards["multiplicity"] = multiplicity(3, Some(1));
    assert_eq!(
        refused(vec![object_type(WIDGET, &[], vec![backwards])]),
        ModelRefusal::new(Code::InvalidModelBinding, Cause::UnpreservedModelMeaning)
    );
    let mut unknown_kind = widget();
    unknown_kind["kind"] = json!({"module": "acme/orders", "name": "nope"});
    assert_eq!(
        refused(vec![unknown_kind]),
        ModelRefusal::new(Code::InvalidModelBinding, Cause::MalformedDeclaration)
    );
}

/// FR-322 step 1 over a Semantic IR document: the document's own `package`
/// identity is compared with the selected identity; no version is read.
#[trace("TC-048", "FR-038-AC-27")]
#[test]
fn tc_048_a_selection_admits_only_the_document_it_names() {
    let document = document(vec![object_type(WIDGET, &[], vec![])]);
    let bytes = serde_json::to_vec(&document).expect("bytes");
    let mut evidence = CheckedPackageEvidence::new();
    evidence
        .insert_domain_package_document("acme/orders", bytes.clone())
        .expect("first domain evidence insertion succeeds");
    let admit = |identity: &str, evidence: &CheckedPackageEvidence| {
        let mut cx = ReadContext::new(u64::MAX);
        admit_selection(
            identity,
            "checked",
            evidence,
            &mut Budget::new(&mut cx, 0, BYTES),
            &crate::checked_package::v2::model_members::UnitRefs::default(),
        )
    };
    let (admitted, _) = admit("acme/orders", &evidence).expect("admitted");
    assert!(admitted.object_types.contains_key(WIDGET));
    let refusal =
        |identity: &str, evidence: &CheckedPackageEvidence| match admit(identity, evidence) {
            Err(SelectionFailure::Refused(refusal)) => *refusal,
            other => panic!("expected a refusal, got {other:?}"),
        };
    let mut other = CheckedPackageEvidence::new();
    other
        .insert_domain_package_document("acme/other", bytes)
        .expect("first domain evidence insertion succeeds");
    assert_eq!(
        refusal("acme/other", &other),
        SelectionRefusal::at(
            Code::InvalidModelBinding,
            Cause::WrongModelSelection,
            Some("identity")
        )
    );
    assert_eq!(
        refusal("acme/orders", &other),
        SelectionRefusal::at(
            Code::MissingImport,
            Cause::MissingSelection,
            Some("identity")
        )
    );
    let mut unreadable = CheckedPackageEvidence::new();
    unreadable
        .insert_domain_package_document("acme/orders", b"{".to_vec())
        .expect("first domain evidence insertion succeeds");
    assert_eq!(
        refusal("acme/orders", &unreadable),
        SelectionRefusal::at(Code::MalformedWire, Cause::MalformedJson, Some("identity"))
    );
}

const ZETA: &str = "ix://acme/orders/Zeta";
const BAD_ID: &str = "ix://acme/orders/sys.pump";

/// FSpec FR-154-AC-8: an artifact id outside `^[A-Za-z][A-Za-z0-9_-]*$` is
/// refused (hyphens are admitted; the `.` in `sys.pump` is not); a reference to
/// that node is not reported again as `missing-name`; the refused node's own
/// refusal stands, whether the referencing node is read before or after it.
#[trace("TC-048", "FR-038-AC-28")]
#[test]
fn tc_048_a_reference_to_a_refused_node_leaves_that_nodes_own_refusal() {
    let malformed = ModelRefusal::new(Code::InvalidModelBinding, Cause::MalformedDeclaration);
    let bad = || object_type(BAD_ID, &[], vec![]);
    // `sys.pump` sorts after `Gadget` and `Widget`, so each reference below is
    // read before the node it names.
    for referencing in [
        object_type(GADGET, &[BAD_ID], vec![]),
        object_type(GADGET, &[], vec![field(GADGET, "peer", BAD_ID)]),
        object_type(WIDGET, &[BAD_ID], vec![]),
    ] {
        assert_eq!(
            read(&document(vec![referencing, bad()])).map(|_| ()),
            Err(malformed)
        );
    }
    // A node refused for a duplicated identity stands for its references too.
    assert_eq!(
        read(&document(vec![
            object_type(GADGET, &[WIDGET], vec![]),
            object_type(WIDGET, &[], vec![]),
            object_type(WIDGET, &[], vec![]),
        ]))
        .map(|_| ()),
        Err(ModelRefusal::new(
            Code::InvalidModelBinding,
            Cause::ConflictingBinding
        ))
    );
}

/// FSpec FR-154: within one node the failures report in the declaration-refusal
/// table's order, so a dangling `typeRef` (`missing-name`) reports before a
/// multiplicity with `lower > upper` (`unpreserved-model-meaning`), and a
/// malformed member before either, wherever each sits in the node.
#[trace("TC-048", "FR-038-AC-28")]
#[test]
fn tc_048_one_nodes_failures_report_in_table_order() {
    let missing = ModelRefusal::new(Code::MissingDeclaration, Cause::MissingName);
    let unpreserved = ModelRefusal::new(Code::InvalidModelBinding, Cause::UnpreservedModelMeaning);
    let malformed = ModelRefusal::new(Code::InvalidModelBinding, Cause::MalformedDeclaration);
    let mut backwards = field(WIDGET, "a", "ix://filament/native/Integer");
    backwards["multiplicity"] = multiplicity(3, Some(1));
    let dangling = field(WIDGET, "b", "ix://acme/orders/Nope");
    for fields in [
        vec![backwards.clone(), dangling.clone()],
        vec![dangling.clone(), backwards.clone()],
    ] {
        assert_eq!(
            read(&document(vec![object_type(WIDGET, &[], fields)])).map(|_| ()),
            Err(missing)
        );
    }
    // The same field failing both rows: the reference reports first.
    let mut both = field(WIDGET, "a", "ix://acme/orders/Nope");
    both["multiplicity"] = multiplicity(3, Some(1));
    assert_eq!(
        read(&document(vec![object_type(WIDGET, &[], vec![both])])).map(|_| ()),
        Err(missing)
    );
    // The multiplicity alone is the last row.
    assert_eq!(
        read(&document(vec![object_type(
            WIDGET,
            &[],
            vec![backwards.clone()]
        )]))
        .map(|_| ()),
        Err(unpreserved)
    );
    // A malformed member reports before a dangling reference.
    let mut no_presence = field(WIDGET, "c", "ix://filament/native/Integer");
    no_presence["presence"] = json!("sometimes");
    assert_eq!(
        read(&document(vec![object_type(
            WIDGET,
            &[],
            vec![dangling, no_presence]
        )]))
        .map(|_| ()),
        Err(malformed)
    );
}

/// FR-154 row 3: a `typeRef` naming a relationship names a node of the wrong
/// meaning, whether the object type declaring the relationship is read before
/// or after the one naming it.
#[trace("TC-048", "FR-038-AC-28")]
#[test]
fn tc_048_a_type_ref_to_a_relationship_is_wrong_meaning_in_any_node_order() {
    let mut widget = object_type(WIDGET, &[], vec![]);
    widget["relationships"] = json!([relationship()]);
    let malformed = ModelRefusal::new(Code::InvalidModelBinding, Cause::MalformedDeclaration);
    for referencing in [GADGET, ZETA] {
        let holder = object_type(referencing, &[], vec![field(referencing, "owned", LINK)]);
        let mut types = vec![widget.clone(), holder];
        if referencing != GADGET {
            types.push(object_type(GADGET, &[], vec![]));
        }
        assert_eq!(
            read(&document(types)).map(|_| ()),
            Err(malformed),
            "{referencing} is read {} the relationship's owner",
            if referencing < WIDGET {
                "before"
            } else {
                "after"
            }
        );
    }
}

/// FSpec FR-154: two nodes that carry no identity share none; each is
/// malformed, not a `conflicting-binding`.
#[trace("TC-048", "FR-038-AC-28")]
#[test]
fn tc_048_nodes_with_no_identity_are_malformed_not_conflicting() {
    let mut nameless = object_type(WIDGET, &[], vec![]);
    nameless
        .as_object_mut()
        .expect("an object")
        .remove("identity");
    assert_eq!(
        read(&document(vec![nameless.clone(), nameless])).map(|_| ()),
        Err(ModelRefusal::new(
            Code::InvalidModelBinding,
            Cause::MalformedDeclaration
        ))
    );
}

/// FR-322 step 1: reading a document and resolving a member are charged to
/// the reader's `work` limit at the package's root owner; a
/// limit one below what a read used is `incomplete` there.
#[trace("TC-048", "FR-038-AC-30")]
#[test]
fn tc_048_reading_and_resolving_are_charged_to_the_work_limit() {
    let types = || {
        vec![
            object_type(
                WIDGET,
                &[],
                vec![field(WIDGET, "code", "ix://filament/native/Integer")],
            ),
            object_type(GADGET, &[WIDGET], vec![]),
        ]
    };
    let incomplete_at = |failure: ValidationFailure| match failure {
        ValidationFailure::Incomplete(record) => record.path.map(|path| path.to_string()),
        ValidationFailure::Refused(refusal) => panic!("a limit, not {refusal:?}"),
        ValidationFailure::Stopped(stop) => panic!("stage limit expected, got {stop:?}"),
    };
    // The read: exact work admits, one less is incomplete at the row.
    let document = document(types());
    let mut unlimited = ReadContext::new(u64::MAX);
    read_semantic_ir(
        view_of(&document),
        "checked",
        &mut Budget::new(&mut unlimited, 2, BYTES),
        &crate::checked_package::v2::model_members::UnitRefs::default(),
    )
    .expect("reads");
    let used = unlimited.consumed();
    assert!(used > 0, "a read is charged");
    let mut exact = ReadContext::new(used);
    read_semantic_ir(
        view_of(&document),
        "checked",
        &mut Budget::new(&mut exact, 2, BYTES),
        &crate::checked_package::v2::model_members::UnitRefs::default(),
    )
    .expect("exact work admits");
    let mut tight = ReadContext::new(used - 1);
    let Err(SelectionFailure::Limit(failure)) = read_semantic_ir(
        view_of(&document),
        "checked",
        &mut Budget::new(&mut tight, 2, BYTES),
        &crate::checked_package::v2::model_members::UnitRefs::default(),
    ) else {
        panic!("one unit less than the read used is a limit");
    };
    assert_eq!(
        incomplete_at(failure).as_deref(),
        Some("/semantic_graph/nodes/2/owner")
    );
    // Resolution: the same.
    let model = read(&document).expect("reads");
    let mut cx = ReadContext::new(u64::MAX);
    model
        .resolve(
            GADGET,
            MemberKind::Field,
            "code",
            &mut Budget::new(&mut cx, 1, BYTES),
        )
        .expect("resolves");
    let used = cx.consumed();
    assert!(used > 0, "a resolution is charged");
    let mut tight = ReadContext::new(used - 1);
    let Err(ModelFailure::Limit(failure)) = model.resolve(
        GADGET,
        MemberKind::Field,
        "code",
        &mut Budget::new(&mut tight, 1, BYTES),
    ) else {
        panic!("one unit less than the resolution used is a limit");
    };
    assert_eq!(
        incomplete_at(failure).as_deref(),
        Some("/semantic_graph/nodes/1/owner")
    );
}

/// One object type of a differential document: its short name, the short
/// names of its supertypes, and its fields as `(name, redefined member)`.
pub(in crate::checked_package::v2) type Declared<'a> =
    (&'a str, &'a [&'a str], &'a [(&'a str, Option<&'a str>)]);

pub(in crate::checked_package::v2) const ORDERS: &str = "ix://acme/orders/";

/// A document declaring `types`; a redefined member is written `Owner/name`.
pub(in crate::checked_package::v2) fn differential_document(types: &[Declared<'_>]) -> Value {
    document(
        types
            .iter()
            .map(|(short, supertypes, fields)| {
                let node = format!("{ORDERS}{short}");
                let supertypes: Vec<String> = supertypes
                    .iter()
                    .map(|supertype| format!("{ORDERS}{supertype}"))
                    .collect();
                let supertypes: Vec<&str> = supertypes.iter().map(String::as_str).collect();
                let fields = fields
                    .iter()
                    .map(|(name, redefines)| {
                        let mut declared = field(&node, name, "ix://filament/native/Integer");
                        if let Some(target) = redefines {
                            declared["redefines"] = json!(format!("{ORDERS}{target}"));
                        }
                        declared
                    })
                    .collect();
                object_type(&node, &supertypes, fields)
            })
            .collect(),
    )
}

/// For each type of `types`, the field names that resolve on it (and to
/// which member), or are ambiguous, in name order, as `resolve` answers them:
/// `Type: name=Owner/name name=ambiguous`.
fn resolutions(label: &str, types: &[Declared<'_>]) -> Vec<String> {
    let model = read(&differential_document(types)).expect("the document reads");
    let names: BTreeSet<&str> = types
        .iter()
        .flat_map(|(_, _, fields)| fields.iter().map(|(name, _)| *name))
        .collect();
    types
        .iter()
        .map(|(short, _, _)| {
            let node = format!("{ORDERS}{short}");
            let answers: Vec<String> = names
                .iter()
                .filter_map(
                    |name| match resolve(&model, &node, MemberKind::Field, name) {
                        Ok(resolved) => Some(format!(
                            "{name}={}",
                            resolved.identity().trim_start_matches(ORDERS)
                        )),
                        Err(refusal) if refusal == ModelRefusal::ambiguous() => {
                            Some(format!("{name}=ambiguous"))
                        }
                        Err(_) => None,
                    },
                )
                .collect();
            format!("{label}/{short}: {}", answers.join(" "))
        })
        .collect()
}

/// The documents whose resolutions are recorded below, each with cyclic or
/// redefining declarations.
pub(in crate::checked_package::v2) fn differential_documents(
) -> Vec<(&'static str, Vec<Declared<'static>>)> {
    vec![
        ("self_cycle", vec![("A", &["A"], &[("f", None)])]),
        (
            "two_cycle",
            vec![("A", &["B"], &[("a", None)]), ("B", &["A"], &[("b", None)])],
        ),
        (
            "self_cycle_redefinition",
            vec![("A", &["A"], &[("f", None), ("g", Some("A/f"))])],
        ),
        (
            "extends_cycle",
            vec![("A", &["A"], &[("f", None)]), ("C", &["A"], &[("c", None)])],
        ),
        (
            "cycle_over_base",
            vec![
                ("P", &[], &[("x", None)]),
                ("A", &["A", "P"], &[("f", Some("P/x")), ("h", None)]),
                ("C", &["A"], &[("c", None)]),
            ],
        ),
        (
            "two_cycle_shared_target",
            vec![
                ("P", &[], &[("x", None)]),
                ("A", &["B"], &[("a", Some("P/x"))]),
                ("B", &["A", "P"], &[("b", Some("P/x"))]),
                ("C", &["A"], &[("c", None)]),
            ],
        ),
        (
            "diamond",
            vec![
                ("Base", &[], &[("x", None), ("z", None)]),
                ("L", &["Base"], &[("x", Some("Base/x"))]),
                ("R", &["Base"], &[("x", Some("Base/x"))]),
                ("M", &["L"], &[("x", Some("L/x"))]),
                ("Bottom", &["M", "R"], &[("y", None)]),
                ("Both", &["L", "R"], &[]),
            ],
        ),
        (
            "ambiguity",
            vec![
                ("T1", &[], &[("x", None)]),
                ("T2", &[], &[("x", None)]),
                ("T3", &["T1", "T2"], &[("y", None)]),
            ],
        ),
        (
            "redefining_chain",
            vec![
                ("C0", &[], &[("f", None), ("g", None)]),
                ("C1", &["C0"], &[("f", Some("C0/f"))]),
                ("C2", &["C1"], &[("f", Some("C1/f"))]),
                ("C3", &["C2"], &[]),
            ],
        ),
        (
            "branch_dominance",
            vec![
                ("Base", &[], &[("x", None)]),
                ("L", &["Base"], &[("x", Some("Base/x"))]),
                ("M", &["L"], &[("x2", Some("Base/x"))]),
                ("X", &["M", "L"], &[]),
                ("Y", &["L", "M"], &[("y", None)]),
            ],
        ),
    ]
}

/// The values `DomainModel::resolve` returned for each document of
/// [`differential_documents`] before IR-628 changed it, recorded by running
/// that function and pasted here; the field tables of IR-628 are compared
/// with them, not with a reading of the code.
pub(in crate::checked_package::v2) const RECORDED: [&str; 31] = [
    "self_cycle/A: f=A/f",
    "two_cycle/A: a=A/a b=B/b",
    "two_cycle/B: a=A/a b=B/b",
    "self_cycle_redefinition/A: ",
    "extends_cycle/A: f=A/f",
    "extends_cycle/C: c=C/c f=A/f",
    "cycle_over_base/P: x=P/x",
    "cycle_over_base/A: h=A/h",
    "cycle_over_base/C: c=C/c h=A/h",
    "two_cycle_shared_target/P: x=P/x",
    "two_cycle_shared_target/A: ",
    "two_cycle_shared_target/B: ",
    "two_cycle_shared_target/C: c=C/c",
    "diamond/Base: x=Base/x z=Base/z",
    "diamond/L: x=L/x z=Base/z",
    "diamond/R: x=R/x z=Base/z",
    "diamond/M: x=M/x z=Base/z",
    "diamond/Bottom: x=ambiguous y=Bottom/y z=Base/z",
    "diamond/Both: x=ambiguous z=Base/z",
    "ambiguity/T1: x=T1/x",
    "ambiguity/T2: x=T2/x",
    "ambiguity/T3: x=ambiguous y=T3/y",
    "redefining_chain/C0: f=C0/f g=C0/g",
    "redefining_chain/C1: f=C1/f g=C0/g",
    "redefining_chain/C2: f=C2/f g=C0/g",
    "redefining_chain/C3: f=C2/f g=C0/g",
    "branch_dominance/Base: x=Base/x",
    "branch_dominance/L: x=L/x",
    "branch_dominance/M: x2=M/x2",
    "branch_dominance/X: x2=M/x2",
    "branch_dominance/Y: x2=M/x2 y=Y/y",
];

/// `resolve` over the field tables answers as the pre-change `resolve` did,
/// for supertype cycles, redefinitions, a diamond and an ambiguous name.
#[trace("TC-227", "FR-038-AC-144")]
#[test]
fn tc_227_resolve_answers_match_the_values_recorded_before_the_field_tables() {
    let actual: Vec<String> = differential_documents()
        .iter()
        .flat_map(|(label, types)| resolutions(label, types))
        .collect();
    assert_eq!(actual, RECORDED);
}

mod budgeted_charge;
mod intake_retention;
mod map_types;

/// Runtime helper ownership is charged before scalar, unit, alias and wrapper copies.
#[trace("TC-470", "FR-360-AC-2", "FR-360-AC-3", "FR-360-AC-5")]
#[test]
fn runtime_member_helpers_precharge_each_owned_layer_and_unit_handle() {
    fn check(
        expected: MemberType,
        mut read: impl FnMut(
            &filament_exact::Bounds,
            &filament_exact::StorageBudget,
        ) -> Result<Option<super::super::native_join_storage::Leased<MemberType>>, filament_exact::Stop>,
    ) {
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let ample = filament_exact::StorageBudget::new(
            filament_exact::StorageClass::Workspace,
            u64::MAX,
        );
        let result = read(&bounds, &ample).unwrap();
        assert_eq!(result.as_deref(), Some(&expected));
        let live = ample.live();
        drop(result);
        assert_eq!(ample.live(), 0);
        let exact = filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, live);
        assert_eq!(read(&bounds, &exact).unwrap().as_deref(), Some(&expected));
        for storage in 0..live {
            let short = filament_exact::StorageBudget::new(
                filament_exact::StorageClass::Workspace,
                storage,
            );
            assert!(
                read(&bounds, &short).is_err(),
                "storage {storage} must refuse before ownership"
            );
            assert_eq!(short.live(), 0);
        }
    }

    let unit_node = |name: &str| CheckedNodeId {
        package: "acme/units".into(),
        path: vec![
            CheckedNodePathSegment::Name("scalar_type".into()),
            CheckedNodePathSegment::Name("unit".into()),
            CheckedNodePathSegment::Name(name.into()),
        ],
        ordinal: 0,
    };
    let unit = unit_node("metre");
    let second = unit_node("second");
    let unit_refs = unit_refs_of(BTreeMap::from([
        (Box::from("ix://filament/unit/metre"), unit.clone()),
        (
            format!("{DURATION_RESOLVED_PREFIX}ix://filament/unit/s").into_boxed_str(),
            second.clone(),
        ),
    ]));
    let mut many = field(WIDGET, "values", "ix://filament/native/Integer");
    many["multiplicity"] = multiplicity(0, Some(3));
    let model = read_with_unit_refs(&document(vec![
        object_type(WIDGET, &[], vec![many]),
        json!({"identity":"ix://acme/orders/Units", "kind":"sequence", "items":"ix://filament/unit/metre"}),
        json!({"identity":"ix://acme/orders/MaybeUnits", "kind":"option", "inner":"ix://acme/orders/Units"}),
        json!({"identity":"ix://acme/orders/ClockRef", "kind":"reference", "target":"ix://filament/native/Clock"}),
        json!({"identity":"ix://acme/orders/MaybeClockRef", "kind":"option", "inner":"ix://acme/orders/ClockRef"}),
    ]), &unit_refs).unwrap();
    let bounds = crate::checked_package::v2::test_unbounded_bounds();
    let no_key_storage = filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 0);
    let mut no_key_cost = BoundedMemberTypeCost::new(&bounds, &no_key_storage).unwrap();
    model
        .duration_unit_node(&mut no_key_cost)
        .expect_err("the canonical duration lookup key needs paid temporary text storage");
    assert_eq!(no_key_storage.live(), 0);
    for (type_ref, expected) in [
        (
            SelectedTypeRef::Declared("ix://acme/orders/ClockRef".into()),
            MemberType::ClockReference,
        ),
        (
            SelectedTypeRef::Declared("ix://acme/orders/MaybeClockRef".into()),
            MemberType::Option(Box::new(MemberType::ClockReference)),
        ),
        (
            SelectedTypeRef::Native(NativeTypeRef::Integer),
            MemberType::Integer,
        ),
        (
            SelectedTypeRef::Native(NativeTypeRef::Duration),
            MemberType::Quantity(second),
        ),
        (
            SelectedTypeRef::Unit("ix://filament/unit/metre".into()),
            MemberType::Quantity(unit.clone()),
        ),
        (
            SelectedTypeRef::Declared("ix://acme/orders/MaybeUnits".into()),
            MemberType::Option(Box::new(MemberType::Collection {
                kind: CollectionKind::Sequence,
                element: Box::new(MemberType::Quantity(unit)),
                bounds: None,
            })),
        ),
    ] {
        check(expected, |bounds, storage| {
            model.element_type_runtime_bounded(&type_ref, bounds, storage)
        });
    }
    let slot = &model.object_types[WIDGET].fields[0].slot;
    check(
        MemberType::Collection {
            kind: CollectionKind::Set,
            element: Box::new(MemberType::Integer),
            bounds: Some((0, 3)),
        },
        |bounds, storage| model.slot_type_runtime_bounded(slot, bounds, storage),
    );
}

/// One shared slot decision table preserves ordinary and runtime multiplicities.
#[trace("TC-470", "FR-360-AC-4", "FR-360-AC-5")]
#[test]
fn runtime_and_ordinary_slots_share_all_multiplicity_decisions() {
    for (lower, upper, ordered, unique, expected) in [
        (1, Some(1), false, true, Some(MemberType::Integer)),
        (
            0,
            None,
            false,
            true,
            Some(MemberType::Collection {
                kind: CollectionKind::Set,
                element: Box::new(MemberType::Integer),
                bounds: None,
            }),
        ),
        (1, None, false, true, None),
        (
            0,
            Some(3),
            false,
            true,
            Some(MemberType::Collection {
                kind: CollectionKind::Set,
                element: Box::new(MemberType::Integer),
                bounds: Some((0, 3)),
            }),
        ),
        (
            0,
            Some(3),
            true,
            true,
            Some(MemberType::Collection {
                kind: CollectionKind::OrderedSet,
                element: Box::new(MemberType::Integer),
                bounds: Some((0, 3)),
            }),
        ),
        (
            0,
            Some(3),
            false,
            false,
            Some(MemberType::Collection {
                kind: CollectionKind::Bag,
                element: Box::new(MemberType::Integer),
                bounds: Some((0, 3)),
            }),
        ),
        (
            0,
            Some(3),
            true,
            false,
            Some(MemberType::Collection {
                kind: CollectionKind::Sequence,
                element: Box::new(MemberType::Integer),
                bounds: Some((0, 3)),
            }),
        ),
    ] {
        let mut field = field(WIDGET, "values", "ix://filament/native/Integer");
        field["multiplicity"] = multiplicity(lower, upper);
        field["multiplicity"]["ordered"] = json!(ordered);
        field["multiplicity"]["unique"] = json!(unique);
        let model = read(&document(vec![object_type(WIDGET, &[], vec![field])])).unwrap();
        let slot = &model.object_types[WIDGET].fields[0].slot;
        assert_eq!(model.slot_type(slot), expected);
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = filament_exact::StorageBudget::new(
            filament_exact::StorageClass::Workspace,
            u64::MAX,
        );
        assert_eq!(
            model
                .slot_type_runtime_bounded(slot, &bounds, &storage)
                .unwrap()
                .as_deref(),
            expected.as_ref()
        );
    }
}

#[trace("TC-470", "FR-360-AC-2", "FR-360-AC-4", "FR-360-AC-5")]
#[test]
fn runtime_duration_lookup_preserves_exact_owner_and_global_selection() {
    let node = |owner: &str| CheckedNodeId {
        package: owner.into(),
        path: vec![CheckedNodePathSegment::Name("second".into())],
        ordinal: 0,
    };
    let own_node = node("acme/orders");
    let foreign_node = node("foreign/orders");
    let global_node = node("filament/global");
    let own_key = "ix://filament/unit/acme/orders/s";
    let foreign_key = "ix://filament/unit/foreign/orders/s";
    let global_key = "ix://filament/unit/s";
    let mut own_document = document(vec![]);
    own_document["dimensions"] = json!([{"identity":"ix://acme/orders/dimension/Time","name":"Time","base":true,"terms":[]}]);
    own_document["units"] = json!([{"identity":own_key,"name":"s","dimension":"ix://acme/orders/dimension/Time","scale":"1","offset":"0"}]);
    let duration = SelectedTypeRef::Native(NativeTypeRef::Duration);
    for (owns_seconds, provide_own, provide_global, expected) in [
        (true, true, true, Some(own_node.clone())),
        (true, false, true, None),
        (false, true, true, Some(global_node.clone())),
        (false, true, false, None),
    ] {
        let mut refs = BTreeMap::from([
            (Box::from(own_key), own_node.clone()),
            (
                format!("{DURATION_RESOLVED_PREFIX}{foreign_key}").into_boxed_str(),
                foreign_node.clone(),
            ),
        ]);
        if provide_own {
            refs.insert(
                format!("{DURATION_RESOLVED_PREFIX}{own_key}").into_boxed_str(),
                own_node.clone(),
            );
        }
        if provide_global {
            refs.insert(
                format!("{DURATION_RESOLVED_PREFIX}{global_key}").into_boxed_str(),
                global_node.clone(),
            );
        }
        let source = if owns_seconds {
            own_document.clone()
        } else {
            document(vec![])
        };
        let model = read_with_unit_refs(&source, &unit_refs_of(refs)).unwrap();
        assert_eq!(model.own_seconds_declared, owns_seconds);
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = filament_exact::StorageBudget::new(
            filament_exact::StorageClass::Workspace,
            u64::MAX,
        );
        assert_eq!(
            model
                .element_type_runtime_bounded(&duration, &bounds, &storage)
                .unwrap()
                .as_deref(),
            expected.clone().map(MemberType::Quantity).as_ref()
        );
        assert_eq!(
            model.element_type(&duration),
            expected.map(MemberType::Quantity)
        );
    }
}

#[trace("TC-472", "FR-038-AC-504")]
#[test]
fn selected_member_type_parsers_reserve_every_owned_byte() {
    let mut values = field(WIDGET, "values", WIDGET);
    values["multiplicity"] = multiplicity(0, Some(3));
    let model = read(&document(vec![
        object_type(WIDGET, &[], vec![values]),
        json!({"identity":"ix://acme/orders/Items", "kind":"sequence", "items":WIDGET}),
        json!({"identity":"ix://acme/orders/MaybeItems", "kind":"option", "inner":"ix://acme/orders/Items"}),
    ])).expect("selected model");
    let references = [
        SelectedTypeRef::Declared(WIDGET.into()),
        SelectedTypeRef::Declared("ix://acme/orders/MaybeItems".into()),
    ];
    let mut field = model.object_types[WIDGET].fields[0].clone();
    field.optional = true;
    for case in [0, 1, 2, 3] {
        let expected = match case {
            0 | 1 => model.element_type(&references[case]),
            2 => model.slot_type(&field.slot),
            _ => model.field_type(&field),
        };
        let run = |limit| {
            let bounds = crate::checked_package::v2::test_unbounded_bounds();
            let storage = filament_exact::StorageBudget::new(
                filament_exact::StorageClass::Workspace,
                limit,
            );
            let mut result = None;
            let mut charged = 0;
            let measured = allocation_counter::measure(|| {
                let mut cx = ReadContext::bounded(&bounds, &storage);
                let mut budget = Budget::new(&mut cx, 0, u64::MAX);
                result = Some(match case {
                    0 | 1 => model.element_type_in(&references[case], &mut budget),
                    2 => model.slot_type_charged(&field.slot, false, &mut budget, "member_type"),
                    _ => model.field_type_charged(&field, &mut budget, "member_type"),
                });
                charged = cx.read_allocation_mark();
            });
            (result.expect("ran"), measured.bytes_total, charged)
        };
        let (actual, allocated, charged) = run(u64::MAX);
        assert_eq!(actual.expect("unlimited"), expected);
        assert!(charged > 0);
        assert_eq!(allocated, charged, "case {case}");
        assert_eq!(run(charged).0.expect("exact limit admits"), expected);
        assert!(run(charged - 1).0.is_err(), "one short: {case}");
    }
}

#[trace("TC-472", "FR-038-AC-504")]
#[test]
fn selected_type_bounds_allocate_only_reserved_storage() {
    let digit = json!({
        "identity":"ix://acme/orders/Digit", "displayName":"Digit",
        "kind":{"module":"acme/orders","name":"digit"}, "roles":[],"extensions":[],
        "unknownPolicy":"reject","scalar":"integer",
        "constraints":[{"keyword":"min","operands":{"value":0}},
                       {"keyword":"max","operands":{"value":"9"}}]
    });
    let model = read(&document(vec![digit])).expect("model");
    let id = MemberType::IntRange(IntegerBounds { lower: 0, upper: 9 })
        .node_id(&model.checked_package)
        .expect("range ID");
    use super::super::{CheckedTerm, LiteralKind};
    let members = [("min", "0"), ("max", "9")]
        .into_iter()
        .map(|(name, value)| CheckedTerm::Binding {
            name: name.into(),
            binder: None,
            value: Box::new(CheckedTerm::Literal {
                type_id: id.clone(),
                value_kind: LiteralKind::Integer,
                value: crate::CheckedJson::from_serializable(&json!(value))
                    .expect("integer payload"),
            }),
        })
        .collect();
    let terms = [
        Some(CheckedTerm::Aggregate {
            members,
            temporal_profile: None,
        }),
        None,
    ];
    let mut keys = vec![std::sync::Arc::new(id)];
    let CheckedNodePathSegment::Node(integer) = &keys[0].path[3] else {
        panic!("integer operand");
    };
    keys.push(std::sync::Arc::clone(integer));
    use crate::checked_package::common::storage_probe::{is_storage_failure, smallest_unstopped};
    let run = |limit| {
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = filament_exact::StorageBudget::new(
            filament_exact::StorageClass::Workspace,
            limit,
        );
        let mut result = None;
        let measured = allocation_counter::measure(|| {
            let mut cx = ReadContext::bounded(&bounds, &storage);
            result = Some(cx.with_validation_scratch(|cx| {
                super::super::structural::validate_selected_type_bounds(
                    std::slice::from_ref(&model),
                    &terms,
                    &keys,
                    cx,
                )
            }));
        });
        (result.expect("ran"), measured.bytes_max, storage)
    };
    let (actual, peak, storage) = run(u64::MAX);
    actual.expect("valid selected bounds");
    assert_eq!(storage.live(), 0, "validation scratch is released");
    let needed = smallest_unstopped(|limit| run(limit).0.as_ref().is_err_and(is_storage_failure));
    assert!(needed > 0);
    assert!(
        peak <= needed,
        "the live heap stays within the reserved peak: {peak} > {needed}"
    );
    run(needed).0.expect("exact limit");
    let (short, _, storage) = run(needed - 1);
    assert!(
        short.as_ref().is_err_and(is_storage_failure),
        "one short: {short:?}"
    );
    drop(short);
    assert_eq!(storage.live(), 0, "a stopped read leaves nothing live");
}

#[trace("TC-472", "FR-038-AC-504")]
#[test]
fn selected_clock_rendering_and_duration_lookup_reserve_owned_storage() {
    #[derive(Debug, PartialEq)]
    enum Output {
        Clock(Option<String>),
        DurationAbsent(bool),
    }
    let model=read(&document(vec![
        object_type(WIDGET,&[],vec![]),
        json!({"identity":"ix://acme/orders/Items","kind":"sequence","items":WIDGET}),
        json!({"identity":"ix://acme/orders/MaybeItems","kind":"option","inner":"ix://acme/orders/Items"}),
    ])).expect("selected model");
    let refs = [
        SelectedTypeRef::Declared("ix://acme/orders/Items".into()),
        SelectedTypeRef::Native(NativeTypeRef::Clock),
        SelectedTypeRef::Native(NativeTypeRef::Duration),
        SelectedTypeRef::Declared("ix://acme/orders/MaybeItems".into()),
    ];
    let expected = [
        Output::Clock(Some(format!("Sequence<{WIDGET}>"))),
        Output::Clock(Some("ix://filament/native/Clock".into())),
        Output::DurationAbsent(true),
        Output::Clock(None),
    ];
    for (case, expected) in expected.into_iter().enumerate() {
        let run = |limit| {
            let bounds = crate::checked_package::v2::test_unbounded_bounds();
            let storage = filament_exact::StorageBudget::new(
                filament_exact::StorageClass::Workspace,
                limit,
            );
            let mut outcome = None;
            let mut charged = 0;
            let measured = allocation_counter::measure(|| {
                let mut cx = ReadContext::bounded(&bounds, &storage);
                let mut budget = Budget::new(&mut cx, 0, BYTES);
                outcome = Some(if case == 2 {
                    model
                        .duration_unit_absent(&refs[case], &mut budget)
                        .map(Output::DurationAbsent)
                } else {
                    model
                        .clock_type_name_in(&refs[case], &mut budget)
                        .map(Output::Clock)
                });
                charged = cx.read_allocation_mark();
            });
            (outcome.expect("ran"), measured.bytes_total, charged)
        };
        let (actual, allocated, charged) = run(u64::MAX);
        assert_eq!(actual.expect("unlimited"), expected);
        assert!(charged > 0);
        assert_eq!(allocated, charged, "case {case}");
        assert_eq!(run(charged).0.expect("exact limit"), expected);
        assert!(run(charged - 1).0.is_err(), "one short: {case}");
    }
}

/// FR-154 "Clock reference types": a field typed by a `reference` type whose
/// `target` is `Clock`, an alias of it or a value type bound to it is a data
/// member of type `Reference<Clock>`, not a clock member.
#[trace("TC-234", "FR-154-AC-53", "TC-048", "FR-038-AC-591")]
#[test]
fn tc_234_a_reference_to_clock_is_a_data_member() {
    const CLOCK: &str = "ix://filament/native/Clock";
    let clock_ref = |identity: &str, target: &str| json!({"identity": identity, "kind": "reference", "target": target});
    let alias = json!({"identity": "ix://acme/orders/CA", "kind": "alias", "target": CLOCK});
    let bound = json!({
        "identity": "ix://acme/orders/CV", "displayName": "CV",
        "kind": {"module": "acme/orders", "name": "digit"}, "roles": [], "extensions": [],
        "unknownPolicy": "reject", "target": CLOCK, "constraints": [],
    });
    let mut optional = field(WIDGET, "o", "ix://acme/orders/ClockRef");
    optional["presence"] = json!("optional");
    let mut many = field(WIDGET, "m", "ix://acme/orders/ClockRef");
    many["multiplicity"] = json!({"lower": 0, "upper": 3, "ordered": true, "unique": false});
    let mut types = vec![
        object_type(
            WIDGET,
            &[],
            vec![
                field(WIDGET, "x", CLOCK),
                field(WIDGET, "r", "ix://acme/orders/ClockRef"),
                field(WIDGET, "a", "ix://acme/orders/AliasRef"),
                field(WIDGET, "v", "ix://acme/orders/BoundRef"),
                optional,
                many,
            ],
        ),
        clock_ref("ix://acme/orders/ClockRef", CLOCK),
        clock_ref("ix://acme/orders/AliasRef", "ix://acme/orders/CA"),
        clock_ref("ix://acme/orders/BoundRef", "ix://acme/orders/CV"),
        alias,
        bound,
    ];
    let model = read(&document(types.clone())).expect("admitted");
    let type_of = |name: &str| {
        let Resolved::Field(field) =
            resolve(&model, WIDGET, MemberKind::Field, name).expect("field resolves")
        else {
            panic!("expected a field");
        };
        model.field_type(field.declaration)
    };
    let one = Some(MemberType::ClockReference);
    assert_eq!(type_of("x"), Some(MemberType::Clock));
    for name in ["r", "a", "v"] {
        assert_eq!(type_of(name), one, "{name}");
    }
    assert_eq!(
        type_of("o"),
        Some(MemberType::Option(Box::new(MemberType::ClockReference)))
    );
    assert_eq!(
        type_of("m"),
        Some(MemberType::Collection {
            kind: CollectionKind::Sequence,
            element: Box::new(MemberType::ClockReference),
            bounds: Some((0, 3)),
        })
    );
    // The charged derivation the lock stage runs agrees with the plain one.
    for name in ["x", "r", "a", "v", "o", "m"] {
        let Resolved::Field(field) =
            resolve(&model, WIDGET, MemberKind::Field, name).expect("field resolves")
        else {
            panic!("expected a field");
        };
        let mut cx = ReadContext::new(u64::MAX);
        let charged = model
            .field_type_charged(
                field.declaration,
                &mut Budget::new(&mut cx, 0, BYTES),
                "member_type",
            )
            .expect("no limit is reached");
        assert_eq!(charged, model.field_type(field.declaration), "{name}");
    }
    let mut cx = ReadContext::new(u64::MAX);
    let id = MemberType::ClockReference
        .node_id_in(&model.checked_package, &mut Budget::new(&mut cx, 0, BYTES))
        .expect("no limit is reached");
    let expected = Some(CheckedNodeId {
        package: model.checked_package.clone(),
        path: vec![
            CheckedNodePathSegment::Name("scalar_type".into()),
            CheckedNodePathSegment::Name("clock_reference".into()),
        ],
        ordinal: 0,
    });
    assert_eq!(id, expected, "charged clock-reference identity");
    assert_eq!(
        MemberType::ClockReference.node_id(&model.checked_package),
        expected,
        "plain clock-reference identity"
    );

    // The native set holds no clock-reference name.
    let mut wrong = types.clone();
    wrong[0]["fields"][1]["typeRef"] = json!("ix://filament/native/ClockReference");
    assert_eq!(
        located_refusal(&document(wrong)),
        (
            ModelRefusal::malformed(),
            "/types/0/fields/1/typeRef".into()
        )
    );
    // A reference type is never a map key.
    types.push(json!({
        "identity": "ix://acme/orders/KeyedByRef", "kind": "map",
        "keys": "ix://acme/orders/ClockRef", "values": "ix://filament/native/Integer",
        "bound": {"lower": 0},
    }));
    let (refused, pointer) = located_refusal(&document(types));
    assert_eq!(
        refused,
        ModelRefusal::new(Code::IllTyped, Cause::OperatorIneligible)
    );
    assert_eq!(pointer, "/types/6/keys");
}

fn located_refusal(document: &Value) -> (ModelRefusal, String) {
    let mut cx = ReadContext::new(u64::MAX);
    match read_semantic_ir(
        view_of(document),
        "checked",
        &mut Budget::new(&mut cx, 0, BYTES),
        &UnitRefs::default(),
    ) {
        Err(SelectionFailure::Refused(refusal)) => (
            refusal.refusal,
            refusal.document_pointer.expect("located").to_string(),
        ),
        _ => panic!("must refuse"),
    }
}

#[trace("TC-2048", "FR-154-AC-51", "TC-048", "FR-038-AC-600")]
#[test]
fn native_target_values_validate_constraint_keywords() {
    const VALUE: &str = "ix://acme/orders/Bound";
    let bound = |native: &str, keywords: &[&str]| {
        json!({
            "identity": VALUE, "displayName": "Bound",
            "kind": {"module": "acme/orders", "name": "digit"},
            "roles": [], "extensions": [], "unknownPolicy": "reject",
            "target": format!("ix://filament/native/{native}"),
            "constraints": keywords.iter().map(|keyword| json!({
                "keyword": keyword, "appliesTo": VALUE, "operands": {"value": 3}
            })).collect::<Vec<_>>()
        })
    };
    for native in ["Clock", "Integer", "Boolean", "String"] {
        let mut optional = field(WIDGET, "optional", VALUE);
        optional["presence"] = json!("optional");
        let rows = vec![
            object_type(
                WIDGET,
                &[],
                vec![field(WIDGET, "required", VALUE), optional],
            ),
            bound(native, &[]),
        ];
        let model = read(&document(rows)).expect("bound native");
        let expected = match native {
            "Clock" => MemberType::Clock,
            "Integer" => MemberType::Integer,
            "Boolean" => MemberType::Boolean,
            "String" => MemberType::String,
            _ => unreachable!(),
        };
        for name in ["required", "optional"] {
            let Resolved::Field(field) =
                resolve(&model, WIDGET, MemberKind::Field, name).expect("resolves")
            else {
                panic!("field");
            };
            let expected = if name == "optional" {
                MemberType::Option(Box::new(expected.clone()))
            } else {
                expected.clone()
            };
            assert_eq!(model.field_type(field.declaration), Some(expected));
        }
    }
    for keyword in ["min", "max"] {
        read(&document(vec![bound("Clock", &[keyword])]))
            .expect("Clock bound admitted for checker");
    }
    for (native, keywords, index) in [
        ("Clock", vec!["max", "maxLength"], 1),
        ("Clock", vec!["pattern"], 0),
        ("Integer", vec!["min"], 0),
        ("Integer", vec!["max"], 0),
        ("Boolean", vec!["min"], 0),
    ] {
        assert_eq!(
            located_refusal(&document(vec![bound(native, &keywords)])),
            (
                ModelRefusal::malformed(),
                format!("/types/0/constraints/{index}/keyword")
            ),
            "{native} {keywords:?}"
        );
    }
}

#[trace("TC-2048", "FR-154-AC-51", "TC-048", "FR-038-AC-600")]
#[test]
fn native_target_object_kind_preserves_reference_and_fields() {
    let mut gadget = object_type(
        GADGET,
        &[],
        vec![field(GADGET, "n", "ix://filament/native/Integer")],
    );
    gadget["target"] = json!("ix://filament/native/Integer");
    let model = read(&document(vec![
        object_type(WIDGET, &[], vec![field(WIDGET, "g", GADGET)]),
        gadget,
    ]))
    .expect("object meaning remains object");
    let Resolved::Field(g) = resolve(&model, WIDGET, MemberKind::Field, "g").expect("object field")
    else {
        panic!("field");
    };
    assert!(
        matches!(
            model.field_type(g.declaration),
            Some(MemberType::Reference(_))
        ),
        "object reference retained"
    );
    let Resolved::Field(n) =
        resolve(&model, GADGET, MemberKind::Field, "n").expect("Gadget retains its fields")
    else {
        panic!("field");
    };
    assert_eq!(model.field_type(n.declaration), Some(MemberType::Integer));
}

#[trace("TC-2048", "FR-154-AC-51", "TC-048", "FR-038-AC-600")]
#[test]
fn native_target_numeric_and_undeclared_kinds_refuse() {
    for kind in [
        json!(42),
        json!({"module": "acme/orders", "name": "undeclared"}),
    ] {
        let row = json!({
            "identity": "ix://acme/orders/Bound", "displayName": "Bound", "kind": kind,
            "roles": [], "extensions": [], "unknownPolicy": "reject",
            "target": "ix://filament/native/Integer", "constraints": [],
        });
        assert_eq!(
            read(&document(vec![row])).map(|_| ()),
            Err(ModelRefusal::malformed())
        );
    }
}

/// FR-154 "Value types bound to a native by `target`": a `target` naming no
/// native refuses at `TypeDefinition.target`, a second binding by `scalar` at
/// `TypeDefinition.scalar`, and an option over a reference type is admitted
/// (FR-154 "Option value types": `inner` may name a reference type).
#[trace("TC-2048", "FR-154-AC-51", "TC-048", "FR-038-AC-600")]
#[test]
fn tc_234_bound_value_type_refusals_and_option_over_a_reference() {
    const CLOCK: &str = "ix://filament/native/Clock";
    let bound = |target: &str, scalar: Option<&str>| {
        let mut row = json!({
            "identity": "ix://acme/orders/CV", "displayName": "CV",
            "kind": {"module": "acme/orders", "name": "digit"}, "roles": [], "extensions": [],
            "unknownPolicy": "reject", "target": target, "constraints": [],
        });
        if let Some(scalar) = scalar {
            row["scalar"] = json!(scalar);
        }
        row
    };
    let pointer_of = |row: Value| {
        let mut cx = ReadContext::new(u64::MAX);
        let document = document(vec![object_type(WIDGET, &[], vec![]), row]);
        match read_semantic_ir(
            view_of(&document),
            "checked",
            &mut Budget::new(&mut cx, 0, BYTES),
            &UnitRefs::default(),
        ) {
            Err(SelectionFailure::Refused(refusal)) => (
                refusal.refusal,
                refusal.document_pointer.expect("located").to_string(),
            ),
            _ => panic!("must refuse"),
        }
    };
    let malformed = ModelRefusal::malformed();
    assert_eq!(
        pointer_of(bound("ix://filament/native/Int64", None)),
        (malformed, "/types/1/target".to_owned())
    );
    assert_eq!(
        pointer_of(bound(CLOCK, Some("integer"))),
        (malformed, "/types/1/scalar".to_owned())
    );

    // Option over a reference type, and over a reference to Clock.
    let model = read(&document(vec![
        object_type(
            WIDGET,
            &[],
            vec![
                field(WIDGET, "x", CLOCK),
                field(WIDGET, "o", "ix://acme/orders/MaybeRef"),
            ],
        ),
        json!({"identity": "ix://acme/orders/ClockRef", "kind": "reference", "target": CLOCK}),
        json!({"identity": "ix://acme/orders/MaybeRef", "kind": "option",
            "inner": "ix://acme/orders/ClockRef"}),
    ]))
    .expect("an option over a reference type is admitted");
    let Resolved::Field(field) =
        resolve(&model, WIDGET, MemberKind::Field, "o").expect("field resolves")
    else {
        panic!("expected a field");
    };
    assert_eq!(
        model.field_type(field.declaration),
        Some(MemberType::Option(Box::new(MemberType::ClockReference)))
    );
}

/// The decimal member type `Decimal[lo, hi; s, s; exact]` of FR-322 step 4.
fn decimal_member(lower: i128, upper: i128, scale: i128) -> Option<MemberType> {
    Some(MemberType::DecimalRange(DecimalBounds {
        coefficient_min: lower,
        coefficient_max: upper,
        scale_min: scale,
        scale_max: scale,
    }))
}

/// The document of FR-322-AC-478: the decimal value type `Soc`, the aliases
/// `Rate`, `Half` and `Quarter`, and `Widget` with a field per spelling of a
/// decimal subject.
fn decimal_walk_document(extra_fields: Vec<Value>) -> Value {
    let bound =
        |keyword: &str, value: &str| json!({"keyword": keyword, "operands": {"value": value}});
    let soc = json!({
        "identity": "ix://acme/orders/Soc", "displayName": "Soc",
        "kind": {"module": "acme/orders", "name": "digit"}, "roles": [], "extensions": [],
        "unknownPolicy": "reject", "scalar": "decimal", "decimal": {"precision": 5, "scale": 2},
        "constraints": [bound("min", "0"), bound("max", "1")],
    });
    let alias = |name: &str, target: &str, policy: Value, constraints: Value| {
        let mut alias = json!({
            "identity": format!("ix://acme/orders/{name}"), "kind": "alias", "target": target,
            "constraints": constraints,
        });
        if !policy.is_null() {
            alias["decimal"] = policy;
        }
        alias
    };
    let decimal = "ix://filament/native/Decimal";
    let soc_id = "ix://acme/orders/Soc";
    let mut fields = vec![];
    for (name, type_ref) in [
        ("soc", soc_id),
        ("rate", "ix://acme/orders/Rate"),
        ("half", "ix://acme/orders/Half"),
        ("quarter", "ix://acme/orders/Quarter"),
        ("plain", "ix://acme/orders/Plain"),
        ("bare", "ix://acme/orders/Bare"),
        ("clash", "ix://acme/orders/Clash"),
        ("reversed", "ix://acme/orders/Reversed"),
    ] {
        fields.push(field(WIDGET, name, type_ref));
    }
    fields.extend(extra_fields);
    document(vec![
        object_type(WIDGET, &[], fields),
        soc,
        alias(
            "Rate",
            decimal,
            json!({"precision": 7, "scale": 4}),
            json!([bound("min", "0.0001"), bound("max", "1")]),
        ),
        alias("Half", soc_id, Value::Null, json!([bound("max", "0.5")])),
        alias(
            "Quarter",
            "ix://acme/orders/Half",
            Value::Null,
            json!([bound("max", "0.25")]),
        ),
        alias("Plain", soc_id, Value::Null, json!([])),
        alias("Bare", decimal, Value::Null, json!([])),
        alias(
            "Clash",
            soc_id,
            json!({"precision": 3, "scale": 1}),
            json!([]),
        ),
        alias(
            "Reversed",
            decimal,
            json!({"precision": 5, "scale": 2}),
            json!([bound("min", "2"), bound("max", "1")]),
        ),
    ])
}

/// FR-322-AC-478: an alias that carries its own policy or bounds is a decimal
/// subject, and an alias of a decimal subject narrowed by its own bounds
/// names the narrower type; a walk with no policy, two policies or no room
/// keeps no type.
#[trace("TC-2056", "FR-322-AC-478")]
#[test]
fn a_decimal_alias_with_its_own_policy_or_bounds_derives_its_member_type() {
    let model = read(&decimal_walk_document(vec![])).expect("selected model");
    let type_of = |name: &str| {
        let Resolved::Field(field) =
            resolve(&model, WIDGET, MemberKind::Field, name).expect("field resolves")
        else {
            panic!("expected a field");
        };
        let mut cx = ReadContext::new(u64::MAX);
        let charged = model
            .field_type_charged(
                field.declaration,
                &mut Budget::new(&mut cx, 0, BYTES),
                "member_type",
            )
            .expect("no limit is reached");
        assert_eq!(charged, model.field_type(field.declaration), "{name}");
        charged
    };
    assert_eq!(type_of("soc"), decimal_member(0, 100, 2));
    assert_eq!(type_of("rate"), decimal_member(1, 10_000, 4));
    assert_eq!(type_of("half"), decimal_member(0, 50, 2));
    assert_eq!(type_of("quarter"), decimal_member(0, 25, 2));
    assert_eq!(type_of("plain"), decimal_member(0, 100, 2));
    assert_eq!(type_of("bare"), None);
    assert_eq!(type_of("clash"), None);
    assert_eq!(type_of("reversed"), None);
}

/// FR-322-AC-478: a field, an operation parameter and an operation result
/// typed `ix://filament/native/Decimal` that carry the policy themselves are
/// decimal subjects, and a policy on a member whose walk already passes one
/// keeps no type.
#[trace("TC-2056", "FR-322-AC-478")]
#[test]
fn a_decimal_policy_on_a_field_parameter_or_result_derives_its_member_type() {
    let decimal = "ix://filament/native/Decimal";
    let with_policy = |mut slot: Value, precision: u32, scale: u32| {
        slot["decimal"] = json!({"precision": precision, "scale": scale});
        slot
    };
    let fee = with_policy(field(WIDGET, "fee", decimal), 6, 2);
    let clashing = with_policy(field(WIDGET, "twice", "ix://acme/orders/Soc"), 6, 2);
    let aliased = with_policy(field(WIDGET, "viaalias", "ix://acme/orders/Bare"), 6, 2);
    let unpoliced = field(WIDGET, "unpoliced", decimal);
    let mut document = decimal_walk_document(vec![fee, clashing, aliased, unpoliced]);
    let slot =
        |type_ref: &str| json!({"typeRef": type_ref, "multiplicity": multiplicity(1, Some(1))});
    let named = |name: &str, mut slot: Value| {
        slot["name"] = json!(name);
        slot["presence"] = json!("required");
        slot["identity"] = json!(format!("{WIDGET}/act/{name}"));
        slot
    };
    document["types"][0]["operations"] = json!([{
        "identity": format!("{WIDGET}/act"), "name": "act",
        "params": [
            named("a", with_policy(slot(decimal), 5, 1)),
            named("b", slot(decimal)),
        ],
        "returns": with_policy(slot(decimal), 3, 1),
    }, {
        "identity": format!("{WIDGET}/noop"), "name": "noop",
        "params": [], "returns": slot(decimal),
    }]);
    let model = read(&document).expect("selected model");
    let field_type = |name: &str| {
        let Resolved::Field(field) =
            resolve(&model, WIDGET, MemberKind::Field, name).expect("field resolves")
        else {
            panic!("expected a field");
        };
        let mut cx = ReadContext::new(u64::MAX);
        let charged = model
            .field_type_charged(
                field.declaration,
                &mut Budget::new(&mut cx, 0, BYTES),
                "member_type",
            )
            .expect("no limit is reached");
        assert_eq!(charged, model.field_type(field.declaration), "{name}");
        charged
    };
    assert_eq!(field_type("fee"), decimal_member(-999_999, 999_999, 2));
    assert_eq!(field_type("twice"), None);
    assert_eq!(field_type("viaalias"), None);
    assert_eq!(field_type("unpoliced"), None);
    let operation = |name: &str| {
        model.object_types[WIDGET]
            .operations
            .iter()
            .find(|operation| operation.identity.ends_with(name))
            .expect("operation")
    };
    let act = operation("/act");
    let runtime = |slot: &TypedSlot| {
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = filament_exact::StorageBudget::new(
            filament_exact::StorageClass::Workspace,
            u64::MAX,
        );
        let element = model
            .slot_type_runtime_bounded(slot, &bounds, &storage)
            .expect("no limit");
        let expected = model.slot_type(slot);
        assert_eq!(element.as_deref(), expected.as_ref());
        expected
    };
    assert_eq!(
        runtime(&act.parameters[0]),
        decimal_member(-99_999, 99_999, 1)
    );
    assert_eq!(runtime(&act.parameters[1]), None);
    assert_eq!(
        runtime(act.result.as_ref().expect("result")),
        decimal_member(-999, 999, 1)
    );
    assert_eq!(
        runtime(operation("/noop").result.as_ref().expect("result")),
        None
    );
}

#[trace("FR-040-AC-40", "FSpec-FR-341-AC-28", "FR-038-AC-30")]
#[test]
fn clock_map_type_walk_charges_every_named_layer_on_clock_and_data_exit() {
    for leaf in ["ix://filament/native/Clock", "ix://filament/native/Integer"] {
        for depth in [0, 8] {
            let mut types = vec![object_type(WIDGET, &[], vec![])];
            let mut value = leaf.to_owned();
            for index in 0..depth {
                let identity = format!("ix://acme/orders/Layer{index}");
                types.push(json!({"identity":identity,"kind":"sequence","items":value}));
                value = identity;
            }
            let map = "ix://acme/orders/ClockMap";
            types.push(json!({"identity":map,"kind":"map","keys":"ix://filament/native/Integer","values":value,"bound":{"lower":0,"upper":3}}));
            let model = read(&document(types)).expect("selected map model");
            let selected = SelectedTypeRef::Declared(map.into());
            let run = |limit| {
                let mut cx = ReadContext::new(limit);
                let mut budget = Budget::new(&mut cx, 0, BYTES);
                let result = model
                    .bottom(&selected, &mut budget, "member_type")
                    .map(|_| ());
                (result, budget.work())
            };
            let (result, work) = run(u64::MAX);
            assert!(result.is_ok());
            assert_eq!(work, depth + 1);
            assert_eq!(
                run(1).0.is_ok(),
                depth == 0,
                "each named layer needs prepaid work, including a non-Clock exit"
            );
            let bounds = crate::checked_package::v2::test_unbounded_bounds();
            let storage = filament_exact::StorageBudget::new(
                filament_exact::StorageClass::Workspace,
                u64::MAX,
            );
            let result = model
                .element_type_runtime_bounded(&selected, &bounds, &storage)
                .unwrap();
            assert_eq!(
                result.as_deref(),
                if leaf.ends_with("/Clock") {
                    Some(&MemberType::Clock)
                } else {
                    None
                }
            );
        }
    }
}

#[trace("FR-040-AC-40", "FSpec-FR-154-AC-52")]
#[test]
fn operation_parameter_presence_is_retained_and_reports_after_name_and_type() {
    let operation = format!("{WIDGET}/act");
    let mut owner = object_type(WIDGET, &[], vec![]);
    owner["operations"] = json!([{"identity":operation,"name":"act","params":[field(&operation,"n","ix://filament/native/Integer")]}]);
    let valid = document(vec![owner]);
    for optional in [false, true] {
        let mut doc = valid.clone();
        doc["types"][0]["operations"][0]["params"][0]["presence"] =
            json!(if optional { "optional" } else { "required" });
        let model = read(&doc).unwrap();
        let parameter = &model.object_types[WIDGET].operations[0].parameters[0];
        assert_eq!(parameter.optional, optional);
        assert_eq!(
            model.slot_type(parameter),
            Some(if optional {
                MemberType::Option(Box::new(MemberType::Integer))
            } else {
                MemberType::Integer
            })
        );
    }
    for (name, type_ref, last) in [
        ("n", "ix://filament/native/Integer", "presence"),
        ("other", "ix://filament/native/Integer", "name"),
        ("n", "ix://acme/orders/Missing", "typeRef"),
    ] {
        let mut doc = valid.clone();
        let parameter = &mut doc["types"][0]["operations"][0]["params"][0];
        parameter["presence"] = json!("maybe");
        parameter["name"] = json!(name);
        parameter["typeRef"] = json!(type_ref);
        let mut cx = ReadContext::new(u64::MAX);
        let Err(SelectionFailure::Refused(refusal)) = read_semantic_ir(
            view_of(&doc),
            "checked",
            &mut Budget::new(&mut cx, 0, BYTES),
            &UnitRefs::default(),
        ) else {
            panic!("invalid original parameter must refuse")
        };
        assert_eq!(
            refusal.declaration_path,
            Some(SegPath::from_slice(&[
                Segment::Name("operations"),
                Segment::Index(0),
                Segment::Name("params"),
                Segment::Index(0),
                Segment::Name(last)
            ]))
        );
        if last == "presence" {
            assert_eq!(
                refusal.declaration_identity.as_deref(),
                Some(operation.as_str())
            );
        }
    }
    let mut double = valid.clone();
    double["types"].as_array_mut().unwrap().push(json!({"identity":"ix://acme/orders/OptInt","kind":"option","inner":"ix://filament/native/Integer"}));
    double["types"][0]["operations"][0]["params"][0]["presence"] = json!("optional");
    double["types"][0]["operations"][0]["params"][0]["typeRef"] = json!("ix://acme/orders/OptInt");
    assert_eq!(read(&double).map(|_| ()), Err(ModelRefusal::malformed()));
}
