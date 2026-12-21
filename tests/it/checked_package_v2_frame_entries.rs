// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! TC-056: the V2 reader admits FSpec FR-340's frame `modifies` entries,
//! FR-342's operation anchor body and FR-341's state clause and parameter
//! bodies, and exactly FSpec's fifteen `model` forms, refusing every other
//! shape with the code, cause and locus FR-040 fixes, in reader order.
//!
//! Every case builds its package in-repo from this crate's public
//! vocabulary.

use crate::support::checked_package::{
    BOOLEAN_KEY, INTEGER_KEY, canonical, evidence_for, evidence_with_document, family_key,
    family_model_document, fixture_source, index_fixture_node_ids, node_id as fixture_node_id,
    reassign_node_id, rebuild_complete_source_map, rebuild_source_map, refresh_claim_names,
    recompute_declaration_regions, refresh_identity, resolve_operands, select_model, settle,
    sha256_hex, source_owner,
    structural_id, structural_key, typed_node_id, v2_all_families,
};
use filament_canonical::Limits;
use filament_contract_model::{
    CheckedApplicationOperation, CheckedCallableIdentity, CheckedCallableReadErrorCode,
    CheckedComparisonPath, CheckedComparisonRefusal, CheckedExecutionPointRefusal,
    CheckedFieldReadForm, CheckedMemberType, CheckedNodeId, CheckedNodeTag, CheckedOccurrence,
    CheckedOccurrenceRole, CheckedOperationAnchorBody, CheckedOperationMember,
    CheckedPackageEvidence, CheckedPackageLimit, CheckedPackageReadLimits, CheckedPackageRefusal,
    CheckedPackageRefusalCause, CheckedPackageRefusalCode, CheckedPackageSourceCorrespondenceRef,
    CheckedPackageV2, CheckedPackageV2ReadResult, CheckedStepRelationCapability, CheckedTerm,
    CompleteLoweringProfileV2, CompleteLoweringRecordV2, ExecutionPoint, ExecutionPointName,
    ModelForm, SelectedOperationIdentity, SelectedOperationMemberErrorCode,
    SelectedOperationMemberRow, SelectedOperationMembers, StateClauseKind,
    encode_checked_package_v2_with_requirement_items,
};
use ix_trace_rs::trace;
use serde_json::{Value, json};
use std::sync::LazyLock;

use CheckedPackageRefusalCause as Cause;
use CheckedPackageRefusalCode as Code;

fn node_id(label: &str) -> Value {
    if label == "model-scalar:integer" {
        return structural_id(
            "test/families",
            vec![json!("scalar_type"), json!("integer")],
            0,
        );
    }
    if let Some(model) = label.strip_prefix("model:") {
        let mut parts = model.splitn(3, ':');
        let form = parts.next().expect("model form");
        let identity = parts.next().expect("model package");
        let declaration = parts.next().expect("model declaration");
        return structural_id(
            identity,
            vec![json!("model"), json!(form), json!(declaration)],
            0,
        );
    }
    fixture_node_id(label)
}

fn rename_node(package: &mut Value, stale: &str, fresh: &str) {
    reassign_node_id(package, &node_id(stale), &node_id(fresh));
}

pub(super) fn read(value: &Value) -> CheckedPackageV2ReadResult {
    crate::read_and_account(
        &canonical(value),
        CheckedPackageReadLimits::bounded(),
        &step_relation_evidence(value),
    )
}

fn step_model_document() -> Value {
    let mut document = family_model_document();
    let mut low_field = document["types"][0]["fields"][0].clone();
    low_field["identity"] = json!(format!(
        "{}/l",
        document["types"][0]["identity"]
            .as_str()
            .expect("object identity")
    ));
    low_field["name"] = json!("l");
    document["types"][0]["fields"]
        .as_array_mut()
        .expect("fields")
        .push(low_field);
    document["types"][0]["operations"][0]["params"] = json!([{
        "name": "i", "presence": "required", "typeRef": "ix://filament/native/Integer",
        "multiplicity": {"lower": 1, "upper": 1, "ordered": false, "unique": true},
    }]);
    document
}

/// The evidence for `package`: the step model document when the package holds
/// the step execution binders `step_relation_package` adds, else the helper's
/// default document for each selected model.
pub(super) fn step_relation_evidence(package: &Value) -> CheckedPackageEvidence {
    let has_step_binder = nodes(package).iter().any(|node| {
        node["node_tag"] == "value"
            && node["semantic_form"] == "parameter"
            && node["body"]["members"][0]["value"]["value"] == "i"
    });
    if has_step_binder {
        evidence_with_document(package, "test/families", &step_model_document())
    } else {
        evidence_for(package)
    }
}

fn admits(value: &Value) {
    match read(value) {
        CheckedPackageV2ReadResult::Admitted(_) => {}
        other => panic!("expected admission, read {other:?}"),
    }
}

fn admitted_frame_body(value: &Value) -> Value {
    match read(value) {
        CheckedPackageV2ReadResult::Admitted(package) => serde_json::to_value(
            &package
                .graph()
                .nodes()
                .find(|node| {
                    node.node_tag().as_ref() == "state" && node.semantic_form().as_ref() == "frame"
                })
                .map(|node| node.to_owned_wire())
                .expect("admitted frame")
                .body,
        )
        .expect("typed frame body"),
        other => panic!("expected admission, read {other:?}"),
    }
}

fn refused(value: &Value) -> CheckedPackageRefusal {
    match read(value) {
        CheckedPackageV2ReadResult::Refused(refusal) => refusal,
        other => panic!("expected a refusal, read {other:?}"),
    }
}

/// Asserts the refusal's code, cause, pointer and complete structural locus.
fn expect(
    case: &str,
    value: &Value,
    code: Code,
    cause: Option<Cause>,
    path: &str,
    locus: Option<&str>,
) {
    let refusal = refused(value);
    assert_eq!(refusal.code, code, "{case}: {refusal:?}");
    assert_eq!(refusal.cause, cause, "{case}: {refusal:?}");
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(path),
        "{case}: {refusal:?}"
    );
    if let Some(locus) = locus {
        assert_eq!(
            refusal
                .locus
                .as_ref()
                .map(|id| serde_json::to_value(id).expect("refusal locus")),
            Some(node_id(locus)),
            "{case}: {refusal:?}"
        );
    }
}

fn nodes(value: &Value) -> &Vec<Value> {
    value["semantic_graph"]["nodes"].as_array().expect("nodes")
}

fn id_order(left: &Value, right: &Value) -> std::cmp::Ordering {
    let left: CheckedNodeId = serde_json::from_value(left.clone()).expect("left node id");
    let right: CheckedNodeId = serde_json::from_value(right.clone()).expect("right node id");
    left.cmp(&right)
}

fn position(value: &Value, tag: &str, form: &str) -> usize {
    nodes(value)
        .iter()
        .position(|node| node["node_tag"] == tag && node["semantic_form"] == form)
        .unwrap_or_else(|| panic!("a {tag}/{form} node"))
}

/// Restores the genuine selected Account declaration after a frame test has
/// minted a distinct source-declared key for its edited Account node.
fn select_other_protocol_owner(value: &mut Value) {
    let model = nodes(&v2_all_families())
        .iter()
        .find(|node| node["node_tag"] == "model" && node["semantic_form"] == "object_type")
        .expect("selected Account declaration")
        .clone();
    let owner = model["node_id"].clone();
    let source_account = structural_id("test/families", vec![json!("source"), json!("Account")], 0);
    reassign_node_id(value, &owner, &source_account);
    value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(model);
    let clause = position(value, "protocol", "protocol_clause");
    let owner_position = nodes(value).len() - 1;
    let unowned = value["semantic_graph"]["nodes"][clause]["node_id"].clone();
    let mut owned = unowned.clone();
    owned["path"]
        .as_array_mut()
        .expect("protocol clause path")
        .push(json!({"node": owner_position}));
    reassign_node_id(value, &unowned, &owned);
    value["semantic_graph"]["nodes"][clause]["owner_model"] = owner;
    let over =
        value["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]["target"].clone();
    let over_position = nodes(value)
        .iter()
        .position(|node| node["node_id"] == over)
        .expect("over parameter");
    let reference_body = json!({"term": "aggregate", "members": [
        {"term": "reference", "target": source_account}
    ]});
    let reference_key = structural_key("composite_type", "reference", None, &reference_body);
    let reference = fixture_node_id(&reference_key);
    value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": reference, "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "composite_type", "semantic_form": "reference",
            "semantic_type": reference, "dependencies": [source_account],
            "occurrences": [{"role": "type", "ordinal": 0}], "body": reference_body
        }));
    value["semantic_graph"]["nodes"][over_position]["semantic_type"] = reference;
    reassign_node_id(
        value,
        &over,
        &fixture_node_id("fixture/frame/protocol-object-over-parameter"),
    );
}

fn digest(value: &Value, position: usize) -> String {
    nodes(value)[position]["node_id"]["path"][0]
        .as_str()
        .expect("digest")
        .to_owned()
}

fn field(declaration: &str, name: &str) -> Value {
    json!({"kind": "field", "declaration": node_id(declaration), "name": name,
        "scope": "every-object"})
}

/// ACs: FR-040-AC-18, FR-040-AC-19, FR-040-AC-20
#[trace("TC-056", "FR-040-AC-18", "FR-040-AC-19", "FR-040-AC-20")]
#[test]
fn tc_056_scoped_frame_shape_refusals_precede_frame_semantics() {
    let base = v2_all_families();
    let frame = position(&base, "state", "frame");
    let mut missing = base.clone();
    missing["semantic_graph"]["nodes"][frame]["body"]
        .as_object_mut()
        .expect("body")
        .remove("deletes_scoped");
    refresh_identity(&mut missing);
    expect(
        "missing deletes_scoped",
        &missing,
        Code::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{frame}/body"),
        None,
    );
    for (case, entry) in [
        (
            "missing scope",
            json!({"kind": "field", "declaration": node_id(object_key()), "name": "balance"}),
        ),
        (
            "unknown scope",
            json!({"kind": "field", "declaration": node_id(object_key()), "name": "balance",
                "scope": "other"}),
        ),
        (
            "relationship scope",
            json!({"kind": "relationship", "declaration": node_id(relationship_key()),
                "scope": "receiver"}),
        ),
    ] {
        let mut package = base.clone();
        package["semantic_graph"]["nodes"][frame]["body"]["modifies"][0] = entry;
        refresh_identity(&mut package);
        expect(
            case,
            &package,
            Code::InvalidSemanticGraph,
            None,
            &format!("/semantic_graph/nodes/{frame}/body/modifies/0"),
            None,
        );
    }
    for entry in [
        json!({"kind": "other"}),
        json!({"kind": "parameter"}),
        json!({"kind": "receiver", "name": "x"}),
    ] {
        let mut package = base.clone();
        package["semantic_graph"]["nodes"][frame]["body"]["deletes_scoped"] = json!([entry]);
        refresh_identity(&mut package);
        expect(
            "invalid scoped delete",
            &package,
            Code::InvalidSemanticGraph,
            None,
            &format!("/semantic_graph/nodes/{frame}/body/deletes_scoped/0"),
            None,
        );
    }
    let mut repeated = base.clone();
    repeated["semantic_graph"]["nodes"][frame]["body"]["deletes_scoped"] =
        json!([{"kind": "receiver"}, {"kind": "receiver"}]);
    refresh_identity(&mut repeated);
    expect(
        "repeated scoped deletion",
        &repeated,
        Code::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{frame}/body/deletes_scoped/1"),
        None,
    );
}

/// ACs: FR-040-AC-17, FR-040-AC-21, FR-040-AC-22, FR-040-AC-23, FR-040-AC-24, FR-040-AC-25,
#[trace(
    "TC-056",
    "FR-040-AC-17",
    "FR-040-AC-21",
    "FR-040-AC-22",
    "FR-040-AC-23",
    "FR-040-AC-24",
    "FR-040-AC-25"
)]
#[test]
fn tc_056_scoped_frame_order_and_conflict() {
    let (empty, _) = frame_mutation(|frame| {
        frame["body"] = json!({"term": "frame", "modifies": [], "creates": [], "deletes": [],
            "deletes_scoped": []});
        frame["dependencies"] = json!([]);
    });
    admits(&empty);
    let (ordered, _) = frame_mutation(|frame| {
        frame["body"]["deletes_scoped"] = json!([{"kind": "receiver"}, {"kind": "parameter",
            "name": "a"}, {"kind": "parameter", "name": "b"}]);
    });
    admits(&ordered);
    let exposed = admitted_frame_body(&ordered);
    assert_eq!(exposed["deletes_scoped"][0]["kind"], "receiver");
    assert_eq!(exposed["deletes_scoped"][1]["kind"], "parameter");
    let (wrong_scoped, at) = frame_mutation(|frame| {
        frame["body"]["deletes_scoped"] =
            json!([{"kind": "parameter", "name": "a"}, {"kind": "receiver"}]);
    });
    expect(
        "receiver after parameter",
        &wrong_scoped,
        Code::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{at}/body"),
        Some(&digest(&wrong_scoped, at)),
    );
    let (wrong_parameter_order, at) = frame_mutation(|frame| {
        frame["body"]["deletes_scoped"] = json!([
            {"kind": "receiver"},
            {"kind": "parameter", "name": "b"},
            {"kind": "parameter", "name": "a"}
        ]);
    });
    expect(
        "parameter names descending",
        &wrong_parameter_order,
        Code::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{at}/body"),
        Some(&digest(&wrong_parameter_order, at)),
    );

    let (ordered_names, _) = frame_mutation(|frame| {
        frame["body"]["modifies"] =
            json!([field(object_key(), "balance"), field(object_key(), "total")]);
    });
    admits(&ordered_names);
    let (mixed_scopes, _) = frame_mutation(|frame| {
        frame["body"]["modifies"] = json!([
            {"kind": "field", "declaration": node_id(object_key()), "name": "balance",
                "scope": "receiver"},
            field(object_key(), "total")
        ]);
    });
    admits(&mixed_scopes);
    let mixed = admitted_frame_body(&mixed_scopes);
    assert_eq!(mixed["modifies"][0]["scope"], "receiver");
    assert_eq!(mixed["modifies"][0]["kind"], "field");
    assert_eq!(mixed["modifies"][1]["scope"], "every-object");
    let (wrong_names, at) = frame_mutation(|frame| {
        frame["body"]["modifies"] =
            json!([field(object_key(), "total"), field(object_key(), "balance")]);
    });
    expect(
        "reverse field names",
        &wrong_names,
        Code::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{at}/body"),
        Some(&digest(&wrong_names, at)),
    );

    let receiver = || {
        json!({"kind": "field", "declaration": node_id(object_key()),
        "name": "balance", "scope": "receiver"})
    };
    let every = || field(object_key(), "balance");
    for entries in [json!([every(), receiver()]), json!([receiver(), every()])] {
        let (package, frame) = frame_mutation(|node| node["body"]["modifies"] = entries);
        let receiver_index = nodes(&package)[frame]["body"]["modifies"]
            .as_array()
            .expect("entries")
            .iter()
            .position(|entry| entry["scope"] == "receiver")
            .expect("receiver");
        expect(
            "scope conflict",
            &package,
            Code::InvalidModelBinding,
            Some(Cause::ConflictingBinding),
            &format!("/semantic_graph/nodes/{frame}/body/modifies/{receiver_index}"),
            Some(object_key()),
        );
    }
    let (two_conflicts, frame) = frame_mutation(|node| {
        node["body"]["modifies"] = json!([
            field(object_key(), "total"),
            {"kind": "field", "declaration": node_id(object_key()),
                "name": "total", "scope": "receiver"},
            field(object_key(), "balance"),
            receiver()
        ]);
    });
    expect(
        "least order key conflict",
        &two_conflicts,
        Code::InvalidModelBinding,
        Some(Cause::ConflictingBinding),
        &format!("/semantic_graph/nodes/{frame}/body/modifies/3"),
        Some(object_key()),
    );
    let (other_defect, frame) = frame_mutation(|node| {
        node["body"]["modifies"] = json!([every(), receiver()]);
        node["body"]["creates"] = json!([node_id(&"ef".repeat(32))]);
    });
    expect(
        "meaning join before conflict",
        &other_defect,
        Code::MissingDeclaration,
        Some(Cause::MissingName),
        &format!("/semantic_graph/nodes/{frame}/body/creates/0"),
        Some(&"ef".repeat(32)),
    );
}

pub(super) fn relationship(declaration: &str) -> Value {
    json!({"kind": "relationship", "declaration": node_id(declaration)})
}

/// `v2_all_families()` with `edit` applied to its frame node, identity
/// re-derived.
pub(super) fn frame_mutation(edit: impl FnOnce(&mut Value)) -> (Value, usize) {
    let mut value = v2_all_families();
    let frame = position(&value, "state", "frame");
    edit(&mut value["semantic_graph"]["nodes"][frame]);
    rebuild_source_map(&mut value);
    refresh_identity(&mut value);
    (value, frame)
}

/// A join case: name, `modifies`, `creates`, `dependencies`, code, cause,
/// locus digest, member and entry index.
type JoinCase<'a> = (
    &'a str,
    Value,
    Value,
    Value,
    Code,
    Cause,
    &'a str,
    &'a str,
    usize,
);

/// An edit of one clause body.
type Edit = Box<dyn Fn(&mut Value)>;

/// FR-092/FR-094 keys computed here from the declared preimages, independent
/// of the shared fixture's `family_key` mapping and the reader.
fn fixture_key(tag: &str, form: &str, ty: Option<&str>, owner: Option<Value>) -> String {
    let mut preimage = json!({
        "version": "filament.structural-node/v1", "node_tag": tag,
        "semantic_form": form, "semantic_type": ty.map(node_id),
        "declaration": null, "recursion": null,
        "body": {"term": "aggregate", "members": []},
    });
    if let Some(owner) = owner {
        preimage["owner"] = owner;
    }
    sha256_hex(&canonical(&preimage))
}

pub(super) fn object_key() -> &'static str {
    "fixture/1515"
}

fn process_key() -> &'static str {
    static KEY: LazyLock<String> = LazyLock::new(|| family_key("1616"));
    &KEY
}

pub(super) fn relationship_key() -> &'static str {
    "fixture/2020"
}

fn namespace_key() -> &'static str {
    "fixture/1010"
}

/// ACs: FR-040-AC-1
#[trace("TC-056", "FR-040-AC-1")]
#[test]
fn tc_056_modifies_entries_admit_in_their_closed_shape_only() {
    // The base frame holds both kinds in FR-340 structural identity order.
    let base = v2_all_families();
    let frame = position(&base, "state", "frame");
    assert_eq!(
        id_order(&node_id(object_key()), &node_id(relationship_key())),
        std::cmp::Ordering::Less
    );
    assert_eq!(
        nodes(&base)[frame]["body"]["modifies"],
        json!([
            field(object_key(), "balance"),
            relationship(relationship_key())
        ])
    );
    admits(&base);
    let (empty, _) = frame_mutation(|frame| {
        frame["body"] = json!({"term": "frame", "modifies": [], "creates": [], "deletes": [],
            "deletes_scoped": []});
        frame["dependencies"] = json!([]);
    });
    admits(&empty);
    let entry = |value: Value| frame_mutation(move |frame| frame["body"]["modifies"][1] = value);
    for (case, value) in [
        ("a bare node key", node_id(relationship_key())),
        (
            "another kind",
            json!({"kind": "operation", "declaration": node_id(relationship_key())}),
        ),
        (
            "a field entry without name",
            json!({"kind": "field", "declaration": node_id(relationship_key())}),
        ),
        (
            "a relationship entry carrying name",
            json!({"kind": "relationship", "declaration": node_id(relationship_key()),
                "name": "x"}),
        ),
        (
            "an extra member",
            json!({"kind": "relationship", "declaration": node_id(relationship_key()), "at": 1}),
        ),
        (
            "a field name that is not an identifier",
            json!({"kind": "field", "declaration": node_id(object_key()), "name": "a b"}),
        ),
    ] {
        let (value, frame) = entry(value);
        expect(
            case,
            &value,
            Code::InvalidSemanticGraph,
            None,
            &format!("/semantic_graph/nodes/{frame}/body/modifies/1"),
            None,
        );
    }
}

/// ACs: FR-040-AC-2, FR-040-AC-5
#[trace("TC-056", "FR-040-AC-2", "FR-040-AC-5")]
#[test]
fn tc_056_frame_entries_and_semantic_type_join_declared_dependencies() {
    let at = |frame: usize, member: &str, entry: usize| {
        format!("/semantic_graph/nodes/{frame}/body/{member}/{entry}")
    };
    let cases: [JoinCase<'_>; 6] = [
        (
            "a relationship entry naming an object type",
            json!([relationship(object_key())]),
            json!([]),
            json!([node_id(object_key())]),
            Code::InvalidModelBinding,
            Cause::MalformedDeclaration,
            object_key(),
            "modifies",
            0,
        ),
        (
            "a field entry on a namespace",
            json!([field(namespace_key(), "x")]),
            json!([]),
            json!([node_id(namespace_key())]),
            Code::InvalidModelBinding,
            Cause::MalformedDeclaration,
            namespace_key(),
            "modifies",
            0,
        ),
        (
            "a field entry on a relationship",
            json!([field(relationship_key(), "x")]),
            json!([]),
            json!([node_id(relationship_key())]),
            Code::InvalidModelBinding,
            Cause::MalformedDeclaration,
            relationship_key(),
            "modifies",
            0,
        ),
        (
            "a creates entry naming a relationship",
            json!([]),
            json!([node_id(relationship_key())]),
            json!([node_id(relationship_key())]),
            Code::InvalidModelBinding,
            Cause::MalformedDeclaration,
            relationship_key(),
            "creates",
            0,
        ),
        (
            "an entry naming no declared dependency",
            json!([relationship(relationship_key())]),
            json!([]),
            json!([]),
            Code::MissingDeclaration,
            Cause::MissingName,
            relationship_key(),
            "modifies",
            0,
        ),
        (
            "an entry naming no node",
            json!([relationship(&"ab".repeat(32))]),
            json!([]),
            json!([node_id(&"ab".repeat(32))]),
            Code::MissingDeclaration,
            Cause::MissingName,
            &"ab".repeat(32),
            "modifies",
            0,
        ),
    ];
    for (case, modifies, creates, dependencies, code, cause, locus, member, entry) in cases {
        let (value, frame) = frame_mutation(|frame| {
            frame["body"] = json!({"term": "frame", "modifies": modifies, "creates": creates,
                "deletes": [], "deletes_scoped": []});
            frame["dependencies"] = dependencies;
        });
        expect(
            case,
            &value,
            code,
            Some(cause),
            &at(frame, member, entry),
            Some(locus),
        );
    }

    // A `semantic_type` that is not an operation-bearing type refuses before an entry
    // defect.
    let (value, frame) = frame_mutation(|frame| {
        frame["semantic_type"] = node_id(relationship_key());
        frame["body"]["modifies"] = json!([relationship(object_key())]);
    });
    expect(
        "semantic_type naming a relationship",
        &value,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{frame}/semantic_type"),
        Some(relationship_key()),
    );
    let (value, frame) = frame_mutation(|frame| frame["semantic_type"] = node_id(&"ab".repeat(32)));
    expect(
        "semantic_type naming no node",
        &value,
        Code::MissingDeclaration,
        Some(Cause::MissingName),
        &format!("/semantic_graph/nodes/{frame}/semantic_type"),
        Some(&"ab".repeat(32)),
    );
    // A frame occurrence of another role.
    let (value, frame) =
        frame_mutation(|frame| frame["occurrences"] = json!([{"role": "claim", "ordinal": 0}]));
    expect(
        "a claim-role frame occurrence",
        &value,
        Code::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{frame}/occurrences/0/role"),
        None,
    );
}

/// ACs: FR-040-AC-3, FR-040-AC-4
#[trace("TC-056", "FR-040-AC-3", "FR-040-AC-4")]
#[test]
fn tc_056_field_entries_order_by_declaration_then_name() {
    // Two field entries of one declaring node, ascending by name, admit;
    // descending refuses at the frame body, located at the frame.
    let (ascending, _) = frame_mutation(|frame| {
        frame["body"]["modifies"] =
            json!([field(object_key(), "balance"), field(object_key(), "total")]);
    });
    admits(&ascending);
    let (descending, frame) = frame_mutation(|frame| {
        frame["body"]["modifies"] =
            json!([field(object_key(), "total"), field(object_key(), "balance")]);
    });
    let frame_digest = digest(&descending, frame);
    expect(
        "descending names",
        &descending,
        Code::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{frame}/body"),
        Some(&frame_digest),
    );
    // A meaning-join defect in `deletes` outranks an order defect in
    // `modifies`, wherever each sits.
    let (both, frame) = frame_mutation(|frame| {
        frame["body"]["modifies"] =
            json!([field(object_key(), "total"), field(object_key(), "balance")]);
        frame["body"]["deletes"] = json!([node_id(relationship_key())]);
    });
    expect(
        "meaning join over order",
        &both,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{frame}/body/deletes/0"),
        Some(relationship_key()),
    );
    // The selected model owns this object, so an undeclared field name refuses.
    let (missing, frame) = frame_mutation(|frame| {
        frame["body"]["modifies"] = json!([field(object_key(), "anything")]);
    });
    expect(
        "a model-owned missing field",
        &missing,
        Code::MissingDeclaration,
        Some(Cause::MissingName),
        &format!("/semantic_graph/nodes/{frame}/body/modifies/0"),
        Some(object_key()),
    );
}

/// A source-declared record keeps unresolved frame names after selected
/// record field resolution is enabled.
#[trace("TC-056", "FR-040-AC-3", "FR-040-AC-16")]
#[test]
fn tc_056_record_source_declared_field_entries_admit_unresolved() {
    let base = v2_all_families();
    let record = nodes(&base)
        .iter()
        .position(|node| node["node_id"]["path"][0] == namespace_key())
        .expect("the namespace node");
    let with_record = |declared: bool| {
        let mut value = base.clone();
        let node = &mut value["semantic_graph"]["nodes"][record];
        node["semantic_form"] = json!("record_value_type");
        let mut preimage = json!({
            "version": "filament.structural-node/v1", "node_tag": "model",
            "semantic_form": "record_value_type", "semantic_type": node_id(BOOLEAN_KEY),
            "declaration": null, "recursion": null,
            "body": {"term": "aggregate", "members": []},
        });
        if declared {
            node["occurrences"] = json!([{"role": "declaration", "ordinal": 0}]);
            node["declaration"] = json!({"qualified_name": ["Example", "Address"]});
            node["owner"] = source_owner(&fixture_source());
            preimage["declaration"] = node["declaration"].clone();
            preimage["owner"] = node["owner"].clone();
        }
        let record_key = sha256_hex(&canonical(&preimage));
        rename_node(&mut value, namespace_key(), &record_key);
        let frame = position(&value, "state", "frame");
        let frame = &mut value["semantic_graph"]["nodes"][frame];
        frame["dependencies"]
            .as_array_mut()
            .expect("frame dependencies")
            .push(node_id(&record_key));
        let mut modifies = vec![
            field(&record_key, "street"),
            field(object_key(), "balance"),
            relationship(relationship_key()),
        ];
        modifies.sort_by(|left, right| id_order(&left["declaration"], &right["declaration"]));
        frame["body"]["modifies"] = json!(modifies);
        frame["dependencies"]
            .as_array_mut()
            .expect("frame dependencies")
            .sort_by(id_order);
        settle(&mut value);
        value
    };
    // Neither an anonymous nor a source-declared record has selected model
    // fields to resolve through.
    admits(&with_record(false));
    admits(&with_record(true));
}

/// ACs: FR-040-AC-6
#[trace("TC-056", "FR-040-AC-6")]
#[test]
fn tc_056_exactly_fifteen_model_forms_admit() {
    let base = v2_all_families();
    let model = nodes(&base)
        .iter()
        .position(|node| node["node_id"]["path"][0] == namespace_key())
        .expect("the namespace node");
    let with_form = |form: &str| {
        if matches!(form, "object_type" | "process" | "namespace") {
            // The shared fixture already holds these admitted forms.
            return base.clone();
        }
        let mut value = base.clone();
        value["semantic_graph"]["nodes"][model]["semantic_form"] = json!(form);
        if form == "event_type" {
            let source = value["lock"]["sources"][0].clone();
            let key = "qualified:Example/Deposited";
            rename_node(&mut value, namespace_key(), key);
            let node = &mut value["semantic_graph"]["nodes"][model];
            node["semantic_type"] = node_id(key);
            node["dependencies"] = json!([]);
            node["declaration"] = json!({"qualified_name": ["Example", "Deposited"]});
            node["occurrences"] = json!([{"role": "declaration", "ordinal": 0}]);
            node["owner"] = source_owner(&source);
        } else if form == "systems_interface" {
            let node = &mut value["semantic_graph"]["nodes"][model];
            node["owner"] = json!({
                "kind": "model", "identity": "test/families",
                "node": "ix://test/families/Interface",
            });
            let key = fixture_key("model", form, None, Some(node["owner"].clone()));
            rename_node(&mut value, namespace_key(), &key);
            value["semantic_graph"]["nodes"][model]["semantic_type"] = node_id(&key);
        } else {
            let key = fixture_key("model", form, Some(BOOLEAN_KEY), None);
            rename_node(&mut value, namespace_key(), &key);
        }
        rebuild_source_map(&mut value);
        refresh_identity(&mut value);
        value
    };
    for form in [
        "model_import",
        "object_type",
        "value_type",
        "variant_type",
        "record_value_type",
        "event_type",
        "process",
        "namespace",
        "systems_interface",
        "systems_part",
        "systems_port",
        "systems_connection",
        "systems_allocation",
    ] {
        admits(&with_form(form));
    }
    // A state machine is owner dependent: use a selected declaration rather
    // than changing only the form of the anonymous all-family node.
    let (mut state_machine, evidence) = crate::checked_package_v2_refinement::machine_package();
    index_fixture_node_ids(&mut state_machine);
    assert!(matches!(
        crate::read_and_account(
            &canonical(&state_machine),
            CheckedPackageReadLimits::bounded(),
            &evidence
        ),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    // Persistence interfaces also require an owner from a selected model.
    let (mut persistence, evidence) =
        crate::checked_package_v2_refinement::selected_forms_package();
    index_fixture_node_ids(&mut persistence);
    let result = crate::read_and_account(
        &canonical(&persistence),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    );
    let CheckedPackageV2ReadResult::Admitted(admitted) = result else {
        panic!("selected persistence interface must admit: {result:?}");
    };
    assert!(admitted.graph().nodes().any(|node| {
        node.node_tag().as_ref() == "model"
            && node.semantic_form().as_ref() == "persistence_interface"
    }));
    for form in [
        "field_declaration",
        "operation_declaration",
        "clause_member_declaration",
        "model_export",
    ] {
        expect(
            form,
            &with_form(form),
            Code::InvalidSemanticGraph,
            None,
            &format!("/semantic_graph/nodes/{model}/semantic_form"),
            None,
        );
    }
}

/// A package holding an operation anchor, an invariant and a precondition
/// over a source-declared object type, built in-repo on `v2_all_families()`:
/// the frame binds the anchor, a `Reference<Account>` type and a `self`
/// parameter bind both clauses, and each clause asserts the Boolean literal.
pub(super) struct StatePackage {
    pub(super) value: Value,
}

fn add_empty_clause_population_bounds(value: &mut Value, clause: &Value) {
    let uses_census = nodes(value).iter().any(|node| {
        node["node_id"] == *clause
            && (node["semantic_form"] == "temporal_clause"
                || (node["semantic_form"] == "state_clause"
                    && node["body"]["operation"]["member"]["clause"] == "constraint"))
    });
    let checked_term_data = &mut value["checked_term_data"];
    let bounds = checked_term_data["clause_population_bounds"]
        .as_array_mut()
        .expect("clause population bounds");
    if !bounds.iter().any(|row| row["clause"] == *clause) {
        bounds.push(json!({"clause":clause,
            "occurrence":{"role":"claim", "ordinal":0},
            "bounds":[]}));
    }
    if uses_census {
        let domains = checked_term_data["clause_population_domains"]
            .as_array_mut()
            .expect("clause population domains");
        if !domains.iter().any(|row| row["clause"] == *clause) {
            domains.push(json!({"clause":clause,
                "occurrence":{"role":"claim", "ordinal":0},
                "domains":[]}));
        }
    }
    sort_clause_population_evidence(value);
}

fn rekey_clause_population_evidence(value: &mut Value, replacements: &[(Value, Value)]) {
    for field in ["clause_population_bounds", "clause_population_domains"] {
        if let Some(rows) = value["checked_term_data"][field].as_array_mut() {
            for row in rows {
                if let Some((_, new_clause)) = replacements
                    .iter()
                    .find(|(old_clause, _)| row["clause"] == *old_clause)
                {
                    row["clause"] = new_clause.clone();
                }
            }
        }
    }
    sort_clause_population_evidence(value);
}

fn sort_clause_population_evidence(value: &mut Value) {
    for field in ["clause_population_bounds", "clause_population_domains"] {
        if let Some(rows) = value["checked_term_data"][field].as_array_mut() {
            rows.sort_by(|left, right| {
                id_order(&left["clause"], &right["clause"]).then_with(|| {
                    left["occurrence"]["ordinal"]
                        .as_u64()
                        .cmp(&right["occurrence"]["ordinal"].as_u64())
                })
            });
        }
    }
}

fn state_clause_fixture_key(node: &Value) -> (Value, Value) {
    (
        node["body"]["operation"]["member"]["clause"].clone(),
        node["body"]["operation"]["member"]["imported_operation"].clone(),
    )
}

fn operation_contract_claim(node: &Value) -> Option<(&Value, &Value, &Value)> {
    if node["semantic_form"] != "operation_contract" {
        return None;
    }
    let members = node["body"]["members"].as_array()?;
    let claim = members.iter().find(|member| member["name"] == "claim")?;
    let claim_id = claim.get("value")?.get("target")?;
    let occurrence = members
        .iter()
        .find(|member| member["name"] == "occurrence")?;
    let occurrence_members = occurrence["value"]["members"].as_array()?;
    let role = occurrence_members
        .iter()
        .find(|member| member["name"] == "role")?
        .get("value")?
        .get("value")?;
    let ordinal = occurrence_members
        .iter()
        .find(|member| member["name"] == "ordinal")?
        .get("value")?
        .get("value")?;
    Some((claim_id, role, ordinal))
}

fn held_operation_contract_record_id(value: &Value, position: usize) -> Value {
    let node = &value["semantic_graph"]["nodes"][position];
    let mut id = node["node_id"].clone();
    for segment in id["path"].as_array_mut().expect("operation-contract path") {
        let Some(slot) = segment["operand"].as_u64() else {
            continue;
        };
        let dependency = &node["dependencies"][usize::try_from(slot).expect("operand slot")];
        let dependency_position = nodes(value)
            .iter()
            .position(|candidate| candidate["node_id"] == *dependency)
            .expect("operation-contract dependency position");
        *segment = json!({"node":dependency_position});
    }
    id
}
fn add_clause_operation_contract_record(value: &mut Value, claim_position: usize) {
    add_clause_operation_contract_record_for_occurrence(value, claim_position, 0);
}

fn add_clause_operation_contract_record_for_occurrence(
    value: &mut Value,
    claim_position: usize,
    occurrence_ordinal: u64,
) {
    let prior_clauses: Vec<_> = nodes(value)
        .iter()
        .filter(|node| node["semantic_form"] == "state_clause")
        .map(|node| (state_clause_fixture_key(node), node["node_id"].clone()))
        .collect();
    let prior_items = value["requirement_items"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let target_key = state_clause_fixture_key(&nodes(value)[claim_position]);
    let target_old_id = nodes(value)[claim_position]["node_id"].clone();
    let target_occurrence = json!({"role":"claim", "ordinal":occurrence_ordinal});
    let mut operation_contract_input = value.clone();
    operation_contract_input["checked_term_data"]["clause_population_bounds"]
        .as_array_mut()
        .expect("clause population bounds")
        .retain(|row| {
            row["clause"] != target_old_id || row["occurrence"] != target_occurrence
        });
    let (mut updated, _) = crate::checked_package_v2_protocol_body::
        add_state_clause_operation_contract_record_for_occurrence(
            operation_contract_input,
            claim_position,
            occurrence_ordinal,
        );

    let mut replacements = Vec::new();
    for (key, old_id) in prior_clauses {
        let matching: Vec<_> = nodes(&updated)
            .iter()
            .filter(|node| {
                node["semantic_form"] == "state_clause" && state_clause_fixture_key(node) == key
            })
            .map(|node| node["node_id"].clone())
            .collect();
        if let [new_id] = matching.as_slice() {
            replacements.push((old_id, new_id.clone()));
        }
    }
    rekey_clause_population_evidence(&mut updated, &replacements);
    if let Some(source_rows) = updated["source_map"].as_array_mut() {
        for source in source_rows {
            if let Some((_, new_id)) = replacements
                .iter()
                .find(|(old_id, _)| source["node_id"] == *old_id)
            {
                source["node_id"] = new_id.clone();
            }
        }
    }
    let generated_items = updated["requirement_items"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let target_new_id = nodes(&updated)
        .iter()
        .find(|node| {
            node["semantic_form"] == "state_clause" && state_clause_fixture_key(node) == target_key
        })
        .map(|node| node["node_id"].clone())
        .expect("operation-contract claim remains in graph");
    let mut items = prior_items;
    for row in &mut items {
        if let Some((_, new_id)) = replacements
            .iter()
            .find(|(old_id, _)| row["claim"]["node"] == *old_id)
        {
            row["claim"]["node"] = new_id.clone();
        }
        let claim_id = &row["claim"]["node"];
        let occurrence = &row["claim"]["occurrence"];
        let contract_position = nodes(&updated).iter().position(|node| {
            operation_contract_claim(node).is_some_and(|(claim, role, ordinal)| {
                claim == claim_id
                    && role == &occurrence["role"]
                    && ordinal == &occurrence["ordinal"]
            })
        });
        if let Some(contract_position) = contract_position {
            let old_record = row["record"].clone();
            let new_record = held_operation_contract_record_id(&updated, contract_position);
            let generated_ordinal =
                nodes(&updated)[contract_position]["occurrences"][0]["ordinal"].clone();
            let claim_regions = updated["source_map"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|source| {
                    source["node_id"] == *claim_id
                        && source["role"] == occurrence["role"]
                        && source["ordinal"] == occurrence["ordinal"]
                })
                .map(|source| source["regions"].clone());
            row["record"] = new_record.clone();
            for source in updated["source_map"].as_array_mut().into_iter().flatten() {
                if source["node_id"] == old_record && source["role"] == "generated" {
                    source["node_id"] = new_record.clone();
                }
                if source["node_id"] == new_record
                    && source["role"] == "generated"
                    && source["ordinal"] == generated_ordinal
                {
                    if let Some(regions) = &claim_regions {
                        source["regions"] = regions.clone();
                    }
                }
            }
        }
    }
    items.retain(|row| {
        row["claim"]["node"] != target_old_id
            && row["claim"]["node"] != target_new_id
            || row["claim"]["occurrence"] != target_occurrence
    });
    items.extend(generated_items);
    updated["requirement_items"] = Value::Array(items);
    *value = updated;
}

fn add_local_state_operation_contract_records(value: &mut Value) {
    for clause_kind in ["invariant", "precondition", "postcondition"] {
        if let Some(claim_position) = nodes(value).iter().position(|node| {
            node["semantic_form"] == "state_clause"
                && node["body"]["operation"]["member"]["clause"] == clause_kind
        }) {
            add_clause_operation_contract_record(value, claim_position);
        }
    }
}

fn add_relation_state_operation_contract_records(value: &mut Value) {
    for clause_kind in ["invariant", "precondition", "postcondition"] {
        let claim_position = nodes(value)
            .iter()
            .position(|node| {
                node["semantic_form"] == "state_clause"
                    && node["body"]["operation"]["member"]["clause"] == clause_kind
            })
            .expect("relation state clause");
        add_clause_operation_contract_record(value, claim_position);
    }
    refresh_relation_operation_contract_records(value);
    refresh_relation_claim_source_map(value);
}

/// Re-keys the bounds evidence for fixture-local state clauses after the
/// edited graph is settled. Callers removing a clause must remove its rows
/// before settling instead.
fn settle_state_clause_fixture(value: &mut Value) {
    let prior: Vec<_> = nodes(value)
        .iter()
        .filter(|node| node["semantic_form"] == "state_clause")
        .map(|node| (state_clause_fixture_key(node), node["node_id"].clone()))
        .collect();
    let refresh_operation_contracts = prior.iter().any(|(_, old_id)| {
        value["requirement_items"]
            .as_array()
            .is_some_and(|rows| {
                rows.iter().any(|row| {
                    row["kind"] == "operation-contract" && row["claim"]["node"] == *old_id
                })
            })
    });
    settle(value);
    let mut replacements = Vec::new();
    for (key, old_clause_id) in prior {
        let matching: Vec<_> = nodes(value)
            .iter()
            .filter(|node| {
                node["semantic_form"] == "state_clause" && state_clause_fixture_key(node) == key
            })
            .map(|node| node["node_id"].clone())
            .collect();
        if let [new_clause_id] = matching.as_slice() {
            replacements.push((old_clause_id, new_clause_id.clone()));
        }
    }
    rekey_clause_population_evidence(value, &replacements);
    if refresh_operation_contracts {
        for row in value["requirement_items"]
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            if let Some((_, new_clause)) = replacements
                .iter()
                .find(|(old_clause, _)| row["claim"]["node"] == *old_clause)
            {
                row["claim"]["node"] = new_clause.clone();
            }
        }
        refresh_local_operation_contract_records(value);
    }
}

fn text_key() -> &'static str {
    static KEY: LazyLock<String> =
        LazyLock::new(|| crate::support::checked_package::family_key("a1a1"));
    &KEY
}

/// The derived key of the anonymous `Integer` node the fixture already holds.
const INTEGER: &str = INTEGER_KEY;

/// The derived key of the anonymous `Reference<target>` node (FR-038-AC-134).
fn reference_key(target: &str) -> String {
    format!("fixture/frame/reference/{target}")
}

fn plain(
    digest: &str,
    tag: &str,
    form: &str,
    ty: &str,
    deps: &[&str],
    role: &str,
    body: Value,
) -> Value {
    {
        let mut node = json!({
            "node_id": node_id(digest),
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": tag,
            "semantic_form": form,
            "semantic_type": node_id(ty),
            "dependencies": deps.iter().map(|d| node_id(d)).collect::<Vec<_>>(),
            "occurrences": [{"role": role, "ordinal": 0}],
            "body": body,
        });
        crate::support::checked_package::carry_check_mode(&mut node);
        node
    }
}

fn self_key() -> &'static str {
    "fixture/frame/self-parameter"
}

fn anchor_key() -> &'static str {
    "fixture/frame/deposit-anchor"
}

fn reference(digest: &str) -> Value {
    json!({"term": "reference", "target": node_id(digest)})
}

fn binding(name: &str, value: Value) -> Value {
    json!({"term": "binding", "name": name, "value": value})
}

fn text(value: &str) -> Value {
    json!({"term": "literal", "type": node_id(text_key()), "value_kind": "text", "value": value})
}

fn anchor_body(context: &str, operation: Value, frame: &str) -> Value {
    json!({"term": "aggregate", "members": [
        binding("context", reference(context)),
        binding("operation", operation),
        binding("frame", reference(frame)),
    ]})
}

/// A `filament.op.state.clause` application.
fn clause_body(clause: &str, parameters: &[&str], anchor: &str, condition: &str) -> Value {
    json!({
        "term": "application",
        "operator": "state_clause",
        "operation": {"identity": "filament.op.state.clause", "laws": [], "mode": null,
            "member": {"kind": "state_clause", "clause": clause}, "leaves": []},
        "result_type": node_id(&boolean()),
        "arguments": [
            {"term": "aggregate",
                "members": parameters.iter().map(|p| reference(p)).collect::<Vec<_>>()},
            reference(anchor),
            reference(condition),
        ],
    })
}

fn boolean() -> String {
    BOOLEAN_KEY.to_owned()
}

fn condition() -> String {
    crate::support::checked_package::family_key("dddd")
}

/// The dependency join of a clause body: its reference targets, ascending.
fn clause_dependencies(parameters: &[&str], anchor: &str) -> Vec<String> {
    let mut deps: Vec<String> = parameters
        .iter()
        .map(|p| (*p).to_owned())
        .chain([anchor.to_owned(), condition()])
        .collect();
    deps.sort();
    deps.dedup();
    deps
}

fn clause_node(clause: &str, parameters: &[&str], anchor: &str) -> Value {
    let deps = clause_dependencies(parameters, anchor);
    let deps: Vec<&str> = deps.iter().map(String::as_str).collect();
    let placeholder = match clause {
        "invariant" => "c1",
        "precondition" => "c2",
        "constraint" => "c7",
        _ => "c3",
    };
    plain(
        &placeholder.repeat(32),
        "state",
        "state_clause",
        &boolean(),
        &deps,
        "claim",
        clause_body(clause, parameters, anchor, &condition()),
    )
}

impl StatePackage {
    pub(super) fn new() -> Self {
        let mut value = v2_all_families();
        let frame = position(&value, "state", "frame");
        let frame_key = digest(&value, frame);
        let reference_type = reference_key(object_key());
        let added = [
            plain(
                &reference_type,
                "composite_type",
                "reference",
                &reference_type,
                &[object_key()],
                "type",
                json!({"term": "aggregate", "members": [reference(object_key())]}),
            ),
            plain(
                self_key(),
                "value",
                "parameter",
                &reference_type,
                &[],
                "expression",
                json!({"term": "aggregate", "members": [
                    binding("name", text("self")),
                    binding("level", json!({"term": "literal", "type": node_id(INTEGER),
                        "value_kind": "integer", "value": "0"})),
                ]}),
            ),
            plain(
                anchor_key(),
                "state",
                "operation_anchor",
                object_key(),
                &[object_key(), &frame_key],
                "anchor",
                anchor_body(object_key(), text("deposit"), &frame_key),
            ),
            clause_node("invariant", &[self_key()], object_key()),
            clause_node("precondition", &[self_key()], anchor_key()),
        ];
        value["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .extend(added);
        settle(&mut value);
        let local_clause_ids: Vec<_> = nodes(&value)
            .iter()
            .filter(|node| node["semantic_form"] == "state_clause")
            .map(|node| node["node_id"].clone())
            .collect();
        for declaration in local_clause_ids {
            add_empty_clause_population_bounds(&mut value, &declaration);
        }
        Self { value }
    }

    fn at(&self, tag: &str, form: &str) -> usize {
        position(&self.value, tag, form)
    }

    /// The clause of kind `clause`.
    pub(super) fn clause(&self, clause: &str) -> usize {
        nodes(&self.value)
            .iter()
            .position(|node| {
                node["semantic_form"] == "state_clause"
                    && node["body"]["operation"]["member"]["clause"] == clause
            })
            .unwrap_or_else(|| panic!("a {clause}"))
    }

    fn edit(mut self, position: usize, edit: impl FnOnce(&mut Value)) -> Self {
        edit(&mut self.value["semantic_graph"]["nodes"][position]);
        settle_state_clause_fixture(&mut self.value);
        self
    }

    fn digest(&self, position: usize) -> String {
        digest(&self.value, position)
    }
}

fn pointed_state_package(anchor_point: Option<Value>, clause_point: Option<Value>) -> StatePackage {
    let mut package = StatePackage::new();
    let anchor = package.at("state", "operation_anchor");
    let clause = package.clause("precondition");
    if let Some(point) = anchor_point {
        package.value["semantic_graph"]["nodes"][anchor]["body"]["members"]
            .as_array_mut()
            .expect("anchor members")
            .push(binding("execution_point", point));
    }
    if let Some(point) = clause_point {
        package.value["semantic_graph"]["nodes"][clause]["body"]["operation"]["member"]["execution_point"] =
            point;
    }
    settle_state_clause_fixture(&mut package.value);
    add_local_state_operation_contract_records(&mut package.value);
    package
}

fn with_postcondition(mut package: StatePackage, point: Option<Value>) -> StatePackage {
    let anchor = package.at("state", "operation_anchor");
    let mut node = clause_node("postcondition", &[self_key()], &package.digest(anchor));
    if let Some(point) = point {
        node["body"]["operation"]["member"]["execution_point"] = point;
    }
    package.value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(node);
    settle_state_clause_fixture(&mut package.value);
    let post = package.clause("postcondition");
    let post_id = nodes(&package.value)[post]["node_id"].clone();
    add_empty_clause_population_bounds(&mut package.value, &post_id);
    add_clause_operation_contract_record(&mut package.value, post);
    package
}

fn pointed_invariant(point: Value) -> StatePackage {
    let mut package = StatePackage::new();
    let clause = package.clause("invariant");
    package.value["semantic_graph"]["nodes"][clause]["body"]["operation"]["member"]["execution_point"] =
        point;
    settle_state_clause_fixture(&mut package.value);
    add_local_state_operation_contract_records(&mut package.value);
    package
}

fn pointed_constraint(point: Value) -> StatePackage {
    let mut package = StatePackage::new();
    let mut node = clause_node("constraint", &[self_key()], object_key());
    node["body"]["operation"]["member"]["execution_point"] = point;
    package.value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(node);
    settle_state_clause_fixture(&mut package.value);
    let constraint = package.clause("constraint");
    let constraint_id = nodes(&package.value)[constraint]["node_id"].clone();
    add_empty_clause_population_bounds(&mut package.value, &constraint_id);
    add_local_state_operation_contract_records(&mut package.value);
    package
}

fn state_clause_sequence(index_level: &str) -> Value {
    let mut package = StatePackage::new().value;
    let precondition = nodes(&package)
        .iter()
        .find(|node| {
            node["semantic_form"] == "state_clause"
                && node["body"]["operation"]["member"]["clause"] == "precondition"
        })
        .expect("precondition clause")["node_id"]
        .clone();
    remove_local_clause_population_evidence(&mut package, &precondition);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .retain(|node| {
            !(node["semantic_form"] == "state_clause"
                && node["body"]["operation"]["member"]["clause"] == "precondition")
        });
    settle_state_clause_fixture(&mut package);
    let sequence = crate::checked_package_v2_catalogue_differential::admitted_fixture(
        "filament.op.collection.seq",
    )
    .expect("sequence control");
    let sequence_nodes = sequence["semantic_graph"]["nodes"]
        .as_array()
        .expect("sequence nodes");
    let existing = nodes(&package)
        .iter()
        .map(|node| node["node_id"].clone())
        .collect::<Vec<_>>();
    let additions = sequence_nodes
        .iter()
        .filter(|node| {
            let relevant = match node["node_tag"].as_str() {
                Some("scalar_type" | "bounded_domain" | "composite_type" | "expression") => true,
                Some("value") if node["semantic_form"] == "literal" => true,
                Some("value") if node["semantic_form"] == "parameter" => {
                    node["body"]["members"][0]["value"]["value"] == "sequence_index"
                }
                _ => false,
            };
            relevant && !existing.contains(&node["node_id"])
        })
        .cloned()
        .collect::<Vec<_>>();
    let sequence_application = sequence_nodes
        .iter()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.collection.seq")
        .expect("sequence application")["node_id"]
        .clone();
    let sequence_index = additions
        .iter()
        .position(|node| {
            node["semantic_form"] == "parameter"
                && node["body"]["members"][0]["value"]["value"] == "sequence_index"
        })
        .expect("sequence index parameter");
    let mut additions = additions;
    let old_sequence_index = additions[sequence_index]["node_id"].clone();
    additions[sequence_index]["body"]["members"][1]["value"]["value"] = json!(index_level);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend(additions);
    let sequence_index_key = if index_level == "0" {
        "value/parameter/sequence_index".to_owned()
    } else {
        format!(
            "value/parameter/sequence_index/{index_level}/bounded/integer_range/sequence-control"
        )
    };
    reassign_node_id(
        &mut package,
        &old_sequence_index,
        &node_id(&sequence_index_key),
    );

    let size = crate::checked_package_v2_catalogue_differential::admitted_fixture(
        "filament.op.collection.size",
    )
    .expect("collection size control");
    let size_source = nodes(&size)
        .iter()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.collection.size")
        .expect("size application");
    let size_id = node_id("expression/application/state-clause-sequence-size");
    let mut size_node = size_source.clone();
    size_node["node_id"] = size_id.clone();
    size_node["dependencies"] = json!([sequence_application.clone()]);
    size_node["body"]["arguments"][0]["target"] = sequence_nodes
        .iter()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.collection.seq")
        .expect("sequence application")["node_id"]
        .clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(size_node);

    let lt = crate::checked_package_v2_catalogue_differential::simple_fixture(
        serde_json::from_str::<Value>(
            filament_verification_contracts::operation_catalog::CHECKED_OPERATION_CATALOG_V1,
        )
        .expect("catalogue JSON")["operations"]
            .as_array()
            .expect("operations")
            .iter()
            .find(|entry| entry["identity"] == "filament.op.integer.lt")
            .expect("integer comparison entry"),
    )
    .expect("integer comparison control");
    let lt_source = nodes(&lt)
        .iter()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.integer.lt")
        .expect("integer comparison application");
    let lt_id = node_id("expression/application/state-clause-sequence-condition");
    let mut lt_node = lt_source.clone();
    lt_node["node_id"] = lt_id.clone();
    lt_node["dependencies"] = json!([size_id.clone()]);
    lt_node["body"]["arguments"][0] =
        reference("expression/application/state-clause-sequence-size");
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(lt_node);

    let clause_position = nodes(&package)
        .iter()
        .enumerate()
        .find(|(_, node)| {
            node["semantic_form"] == "state_clause"
                && node["body"]["operation"]["member"]["clause"] == "invariant"
        })
        .map(|(position, _)| position)
        .expect("invariant clause");
    let clause = &mut package["semantic_graph"]["nodes"][clause_position];
    clause["body"]["arguments"][2] =
        reference("expression/application/state-clause-sequence-condition");
    clause["dependencies"] = json!([
        node_id(self_key()),
        clause["body"]["arguments"][1]["target"].clone(),
        lt_id.clone()
    ]);
    settle_state_clause_fixture(&mut package);
    let clause_position = nodes(&package)
        .iter()
        .position(|node| {
            node["semantic_form"] == "state_clause"
                && node["body"]["operation"]["member"]["clause"] == "invariant"
        })
        .expect("invariant clause");
    let clause_id = nodes(&package)[clause_position]["node_id"].clone();
    package["checked_term_data"]["clause_population_bounds"]
        .as_array_mut()
        .expect("clause population bounds")
        .retain(|row| row["clause"] != clause_id);
    add_clause_operation_contract_record(&mut package, clause_position);
    package
}

fn assert_pointed_writer_round_trip(package: &StatePackage, positions: &[usize]) {
    let admitted = match read(&package.value) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("pointed package refused: {other:?}"),
    };
    let encoded = encode_checked_package_v2_with_requirement_items(
        admitted.name(),
        admitted.lock(),
        &admitted.graph().to_owned_wire(),
        CheckedPackageSourceCorrespondenceRef {
            source_map: admitted.source_map(),
            refinement_step_rows: admitted.refinement_step_rows(),
        },
        filament_contract_model::CheckedPackageSidecarsRef {
            temporal_clause_names: admitted.temporal_clause_names(),
            claim_names: admitted.claim_names(),
            operation_effects: None,
            operation_bodies: None,
            checked_term_data: admitted.checked_term_data(),
            temporal_bindings: admitted.temporal_bindings(),
            schedulability_claims: None,
        },
        Some(admitted.requirement_items()),
        admitted.capability_report(),
        admitted.diagnostics(),
        Limits::new(u64::MAX),
    )
    .expect("encode admitted package");
    let encoded_json: Value = serde_json::from_slice(&encoded).expect("writer JSON");
    for &position in positions {
        assert_eq!(
            encoded_json["semantic_graph"]["nodes"][position]["body"],
            package.value["semantic_graph"]["nodes"][position]["body"]
        );
    }
    let read_back = match crate::read_and_account(
        &encoded,
        CheckedPackageReadLimits::bounded(),
        &evidence_for(&package.value),
    ) {
        CheckedPackageV2ReadResult::Admitted(read_back) => read_back,
        other => panic!("writer output refused: {other:?}"),
    };
    assert_eq!(read_back.name(), admitted.name());
    assert_eq!(read_back.graph(), admitted.graph());
}

fn dependency_reaches(package: &Value, source: &Value, target: &Value) -> bool {
    let graph = nodes(package);
    let mut pending = vec![source.clone()];
    let mut visited = Vec::new();
    while let Some(current) = pending.pop() {
        if current == *target {
            return true;
        }
        if visited.contains(&current) {
            continue;
        }
        visited.push(current.clone());
        if let Some(dependencies) = graph
            .iter()
            .find(|node| node["node_id"] == current)
            .and_then(|node| node["dependencies"].as_array())
        {
            pending.extend(dependencies.iter().cloned());
        }
    }
    false
}

#[trace("TC-056", "FR-040-AC-33", "FR-040-AC-34", "FR-066-AC-1", "FR-066-AC-4")]
#[test]
fn tc_056_model_clause_points_retain_name_and_structural_identity() {
    let mut absent = StatePackage::new();
    add_local_state_operation_contract_records(&mut absent.value);
    let CheckedPackageV2ReadResult::Admitted(absent_read) = read(&absent.value) else {
        panic!("unpointed invariant refused: {:?}", read(&absent.value));
    };
    let absent_clause = absent.clause("invariant");
    assert_eq!(
        serde_json::to_value(
            &absent_read
                .graph()
                .node(absent_clause)
                .expect("graph position exists")
                .to_owned_wire()
                .body
        )
        .expect("typed unpointed invariant"),
        absent.value["semantic_graph"]["nodes"][absent_clause]["body"]
    );
    assert_pointed_writer_round_trip(&absent, &[absent_clause]);
    let initialized = pointed_invariant(json!({"kind": "initialization", "name": "startup"}));
    let handled = pointed_invariant(json!({"kind": "handler", "name": "tick"}));
    for package in [&initialized, &handled] {
        let admitted = match read(&package.value) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("pointed invariant refused: {other:?}"),
        };
        let clause = package.clause("invariant");
        assert_eq!(
            serde_json::to_value(
                &admitted
                    .graph()
                    .node(clause)
                    .expect("graph position exists")
                    .to_owned_wire()
                    .body
            )
            .expect("typed clause"),
            package.value["semantic_graph"]["nodes"][clause]["body"]
        );
        assert_eq!(
            nodes(&absent.value)[absent.clause("invariant")]["node_id"],
            nodes(&package.value)[clause]["node_id"]
        );
        assert_ne!(
            nodes(&absent.value)[absent.clause("invariant")]["body"],
            nodes(&package.value)[clause]["body"]
        );
        assert_eq!(absent.value["name"], package.value["name"]);
        assert_pointed_writer_round_trip(package, &[clause]);
    }
    assert_eq!(
        digest(&initialized.value, initialized.clause("invariant")),
        digest(&handled.value, handled.clause("invariant"))
    );
    for point in [
        json!({"kind": "initialization", "name": "startup"}),
        json!({"kind": "handler", "name": "tick"}),
    ] {
        let package = pointed_constraint(point.clone());
        let clause = package.clause("constraint");
        let admitted = match read(&package.value) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("pointed constraint refused: {other:?}"),
        };
        assert_eq!(
            serde_json::to_value(
                &admitted
                    .graph()
                    .node(clause)
                    .expect("graph position exists")
                    .to_owned_wire()
                    .body
            )
            .expect("typed constraint")["operation"]["member"]["execution_point"],
            point
        );
        assert_pointed_writer_round_trip(&package, &[clause]);
    }
    let mut absent_constraint = StatePackage::new();
    absent_constraint.value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(clause_node("constraint", &[self_key()], object_key()));
    settle(&mut absent_constraint.value);
    let pointed = pointed_constraint(json!({"kind": "handler", "name": "tick"}));
    let constraint = pointed.clause("constraint");
    assert_eq!(
        nodes(&absent_constraint.value)[absent_constraint.clause("constraint")]["node_id"],
        nodes(&pointed.value)[constraint]["node_id"]
    );
    assert_ne!(
        nodes(&absent_constraint.value)[absent_constraint.clause("constraint")]["body"],
        nodes(&pointed.value)[constraint]["body"]
    );
    let wrong_constraint = pointed_constraint(json!({"kind": "pre", "operation": "deposit"}));
    let constraint = wrong_constraint.clause("constraint");
    expect(
        "operation point on constraint",
        &wrong_constraint.value,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{constraint}"),
        Some(&wrong_constraint.digest(constraint)),
    );
    let constraint = pointed.clause("constraint");
    let operation_anchor = pointed.digest(pointed.at("state", "operation_anchor"));
    let target = operation_anchor.clone();
    let wrong_anchor = StatePackage {
        value: pointed.value.clone(),
    }
    .edit(constraint, move |node| {
        node["body"]["arguments"][1]["target"] = node_id(&target);
    });
    expect(
        "constraint requires an object anchor",
        &wrong_anchor.value,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{constraint}/body/arguments/1/target"),
        Some(&operation_anchor),
    );
    let wrong_signature = pointed.edit(constraint, |node| {
        node["body"]["arguments"][0]["members"] =
            json!([reference(self_key()), reference(self_key())]);
    });
    expect(
        "constraint binds self alone",
        &wrong_signature.value,
        Code::IllTyped,
        Some(Cause::OperatorIneligible),
        &format!("/semantic_graph/nodes/{constraint}/body/arguments/0"),
        Some(&wrong_signature.digest(constraint)),
    );
    let wrong = pointed_invariant(json!({"kind": "pre", "operation": "deposit"}));
    let clause = wrong.clause("invariant");
    expect(
        "operation point on invariant",
        &wrong.value,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{clause}"),
        Some(&wrong.digest(clause)),
    );
    for malformed in [
        json!({"kind": "unknown", "name": "startup"}),
        json!({"kind": "handler", "name": ""}),
        json!({"kind": "handler", "name": "tick", "extra": true}),
    ] {
        let mut package = StatePackage::new();
        let clause = package.clause("invariant");
        package.value["semantic_graph"]["nodes"][clause]["body"]["operation"]["member"]["execution_point"] =
            malformed;
        settle_state_clause_fixture(&mut package.value);
        expect(
            "malformed clause point",
            &package.value,
            Code::InvalidSemanticGraph,
            None,
            &format!("/semantic_graph/nodes/{clause}/body/operation/member/execution_point"),
            Some(&package.digest(clause)),
        );
    }
}

#[trace("TC-056", "FR-066-AC-4")]
#[test]
fn tc_056_duplicate_clause_point_precedes_version_and_identity_checks() {
    let mut package = pointed_invariant(json!({"kind": "handler", "name": "tick"}));
    let clause = package.clause("invariant");
    package.value["contract_version"] = json!("wrong-version");
    let bytes = String::from_utf8(canonical(&package.value)).expect("canonical UTF-8");
    let member = r#""execution_point":{"kind":"handler","name":"tick"}"#;
    assert_eq!(
        bytes.matches(member).count(),
        1,
        "one clause point to duplicate"
    );
    let duplicate = bytes.replacen(member, &format!("{member},{member}"), 1);
    let refusal = match crate::read_and_account(
        duplicate.as_bytes(),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(&package.value),
    ) {
        CheckedPackageV2ReadResult::Refused(refusal) => refusal,
        other => panic!("duplicate point should refuse: {other:?}"),
    };
    assert_eq!(refusal.code, Code::DuplicateMember);
    assert_eq!(refusal.cause, None);
    let expected_path =
        format!("/semantic_graph/nodes/{clause}/body/operation/member/execution_point");
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(expected_path.as_str())
    );
}

#[trace(
    "TC-056",
    "FR-040-AC-31",
    "FR-040-AC-33",
    "FR-040-AC-36",
    "FR-066-AC-3"
)]
#[trace("TC-056", "FR-066-AC-1")]
#[test]
fn tc_056_execution_points_rekey_and_round_trip_as_bare_wire_objects() {
    let mut absent = pointed_state_package(None, None);
    settle_state_clause_fixture(&mut absent.value);
    admits(&absent.value);
    let mut pre = pointed_state_package(
        Some(json!({"kind": "pre", "operation": "deposit"})),
        Some(json!({"kind": "pre", "operation": "deposit"})),
    );
    settle_state_clause_fixture(&mut pre.value);
    let mut post = pointed_state_package(
        Some(json!({"kind": "post", "operation": "deposit"})),
        Some(json!({"kind": "post", "operation": "deposit"})),
    );
    settle_state_clause_fixture(&mut post.value);
    for (package, expected_point) in [
        (&absent, None),
        (
            &pre,
            Some(ExecutionPoint::Pre {
                operation: ExecutionPointName::new("deposit").unwrap(),
            }),
        ),
        (
            &post,
            Some(ExecutionPoint::Post {
                operation: ExecutionPointName::new("deposit").unwrap(),
            }),
        ),
    ] {
        let admitted = match read(&package.value) {
            CheckedPackageV2ReadResult::Admitted(admitted) => admitted,
            other => panic!("pointed package refused: {other:?}"),
        };
        let anchor = package.at("state", "operation_anchor");
        let clause = package.clause("precondition");
        let point = package.value["semantic_graph"]["nodes"][anchor]["body"]["members"]
            .as_array()
            .and_then(|members| members.get(3))
            .map(|member| &member["value"]);
        let CheckedTerm::OperationAnchorBody(typed_anchor) = &admitted
            .graph()
            .node(anchor)
            .expect("graph position exists")
            .to_owned_wire()
            .body
        else {
            panic!("admitted anchor must have one typed form");
        };
        assert_eq!(typed_anchor.execution_point, expected_point);
        let constructed_anchor =
            CheckedTerm::OperationAnchorBody(Box::new(CheckedOperationAnchorBody {
                members: typed_anchor.members.clone(),
                execution_point: expected_point.clone(),
            }));
        assert_eq!(
            constructed_anchor,
            admitted
                .graph()
                .node(anchor)
                .expect("graph position exists")
                .to_owned_wire()
                .body
        );
        let CheckedTerm::Application {
            operator,
            operation,
            result_type,
            arguments,
            ..
        } = &admitted
            .graph()
            .node(clause)
            .expect("graph position exists")
            .to_owned_wire()
            .body
        else {
            panic!("admitted clause must have a typed application");
        };
        assert_eq!(operation.execution_point(), expected_point.as_ref());
        let constructed = CheckedTerm::Application {
            operator: *operator,
            operation: CheckedApplicationOperation::state_clause(
                StateClauseKind::Precondition,
                expected_point.clone(),
            ),
            result_type: result_type.clone(),
            arguments: arguments.clone(),
            temporal_profile: None,
        };
        assert_eq!(
            constructed,
            admitted
                .graph()
                .node(clause)
                .expect("graph position exists")
                .to_owned_wire()
                .body
        );
        if let Some(point) = point {
            assert!(point.get("term").is_none(), "anchor point is not a term");
        }
        assert_eq!(
            serde_json::to_value(
                &admitted
                    .graph()
                    .node(anchor)
                    .expect("graph position exists")
                    .to_owned_wire()
                    .body
            )
            .expect("typed anchor"),
            package.value["semantic_graph"]["nodes"][anchor]["body"]
        );
        assert_eq!(
            serde_json::to_value(
                &admitted
                    .graph()
                    .node(clause)
                    .expect("graph position exists")
                    .to_owned_wire()
                    .body
            )
            .expect("typed clause"),
            package.value["semantic_graph"]["nodes"][clause]["body"]
        );
        assert_pointed_writer_round_trip(package, &[anchor, clause]);
    }
    for package in [&pre, &post] {
        let absent_anchor = &nodes(&absent.value)[absent.at("state", "operation_anchor")];
        let pointed_anchor = &nodes(&package.value)[package.at("state", "operation_anchor")];
        assert_eq!(absent_anchor["node_id"], pointed_anchor["node_id"]);
        assert_ne!(absent_anchor["body"], pointed_anchor["body"]);
        assert_eq!(absent.value["name"], package.value["name"]);
    }
    let pre_anchor = &nodes(&pre.value)[pre.at("state", "operation_anchor")];
    let post_anchor = &nodes(&post.value)[post.at("state", "operation_anchor")];
    assert_eq!(pre_anchor["node_id"], post_anchor["node_id"]);
    assert_ne!(pre_anchor["body"], post_anchor["body"]);
    assert_eq!(pre.value["name"], post.value["name"]);
    for point in [
        json!({"kind": "pre", "operation": "deposit"}),
        json!({"kind": "post", "operation": "deposit"}),
    ] {
        let package = with_postcondition(
            pointed_state_package(Some(point.clone()), Some(point.clone())),
            Some(point.clone()),
        );
        let clause = package.clause("postcondition");
        let admitted = match read(&package.value) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("postcondition with either operation point refused: {other:?}"),
        };
        assert_eq!(
            serde_json::to_value(
                &admitted
                    .graph()
                    .node(clause)
                    .expect("graph position exists")
                    .to_owned_wire()
                    .body
            )
            .expect("typed postcondition")["operation"]["member"]["execution_point"],
            point
        );
    }
}

#[trace("TC-056", "FR-040-AC-32", "FR-040-AC-35", "FR-066-AC-4")]
#[test]
fn tc_056_same_operation_admits_distinct_anchor_points() {
    let mut package = pointed_state_package(
        Some(json!({"kind": "pre", "operation": "deposit"})),
        Some(json!({"kind": "pre", "operation": "deposit"})),
    );
    let anchor = package.at("state", "operation_anchor");
    let mut second = package.value["semantic_graph"]["nodes"][anchor].clone();
    second["node_id"] = node_id(&"d9".repeat(32));
    second["body"]["members"][3]["value"]["kind"] = json!("post");
    package.value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(second);
    settle_state_clause_fixture(&mut package.value);
    admits(&package.value);
    let anchors = nodes(&package.value)
        .iter()
        .filter(|node| node["semantic_form"] == "operation_anchor")
        .collect::<Vec<_>>();
    assert_eq!(anchors.len(), 2);
    assert_ne!(anchors[0]["node_id"], anchors[1]["node_id"]);

    let mut duplicate = package.value.clone();
    let second = nodes(&duplicate)
        .iter()
        .position(|node| {
            node["semantic_form"] == "operation_anchor"
                && node["body"]["members"][3]["value"]["kind"] == "post"
        })
        .expect("post anchor");
    let frame = package.at("state", "frame");
    let mut alternate_frame = nodes(&duplicate)[frame].clone();
    let alternate_key = "da".repeat(32);
    alternate_frame["node_id"] = node_id(&alternate_key);
    alternate_frame["body"] = json!({"term": "frame", "modifies": [], "creates": [],
        "deletes": [], "deletes_scoped": []});
    alternate_frame["dependencies"] = json!([]);
    duplicate["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(alternate_frame);
    duplicate["semantic_graph"]["nodes"][second]["body"]["members"][2]["value"]["target"] =
        node_id(&alternate_key);
    duplicate["semantic_graph"]["nodes"][second]["dependencies"] =
        json!([node_id(object_key()), node_id(&alternate_key)]);
    duplicate["semantic_graph"]["nodes"][second]["body"]["members"][3]["value"]["kind"] =
        json!("pre");
    settle_state_clause_fixture(&mut duplicate);
    let later = nodes(&duplicate)
        .iter()
        .enumerate()
        .filter(|(_, node)| node["semantic_form"] == "operation_anchor")
        .map(|(position, _)| position)
        .max_by_key(|position| digest(&duplicate, *position))
        .expect("later anchor");
    expect(
        "duplicate context, operation and point",
        &duplicate,
        Code::AmbiguousDeclaration,
        Some(Cause::AmbiguousName),
        &format!("/semantic_graph/nodes/{later}"),
        Some(&digest(&duplicate, later)),
    );

    for node in duplicate["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .iter_mut()
        .filter(|node| node["semantic_form"] == "operation_anchor")
    {
        node["body"]["members"][3]["value"]["operation"] = json!("withdraw");
    }
    settle_state_clause_fixture(&mut duplicate);
    let first = nodes(&duplicate)
        .iter()
        .enumerate()
        .filter(|(_, node)| node["semantic_form"] == "operation_anchor")
        .map(|(position, _)| position)
        .min_by_key(|position| digest(&duplicate, *position))
        .expect("first anchor");
    expect(
        "anchor point applicability precedes duplicate tuple detection",
        &duplicate,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{first}"),
        Some(&digest(&duplicate, first)),
    );
}

#[trace(
    "TC-056",
    "FR-040-AC-32",
    "FR-040-AC-34",
    "FR-040-AC-35",
    "FR-066-AC-4"
)]
#[test]
fn tc_056_execution_point_shape_and_agreement_refuse_at_their_stage() {
    let anchor = StatePackage::new().at("state", "operation_anchor");
    for (case, edit) in [
        ("point binding in third position", 0_usize),
        ("extra fifth binding", 1_usize),
    ] {
        let mut package = StatePackage::new();
        let members = package.value["semantic_graph"]["nodes"][anchor]["body"]["members"]
            .as_array_mut()
            .expect("members");
        let point = binding(
            "execution_point",
            json!({"kind": "pre", "operation": "deposit"}),
        );
        if edit == 0 {
            members.insert(2, point);
        } else {
            members.push(point);
            members.push(binding("extra", reference(object_key())));
        }
        settle(&mut package.value);
        expect(
            case,
            &package.value,
            Code::InvalidSemanticGraph,
            None,
            &format!("/semantic_graph/nodes/{anchor}/body"),
            None,
        );
    }
    for nonpoint in [json!("pre"), json!(7), reference(object_key())] {
        let mut package = StatePackage::new();
        package.value["semantic_graph"]["nodes"][anchor]["body"]["members"]
            .as_array_mut()
            .expect("members")
            .push(binding("execution_point", nonpoint));
        settle(&mut package.value);
        expect(
            "non-point fourth value",
            &package.value,
            Code::InvalidSemanticGraph,
            None,
            &format!("/semantic_graph/nodes/{anchor}/body"),
            None,
        );
    }
    let mut nested = StatePackage::new();
    let members = nested.value["semantic_graph"]["nodes"][anchor]["body"]["members"]
        .as_array_mut()
        .expect("members");
    members.insert(
        2,
        binding(
            "execution_point",
            json!({"kind": "pre", "operation": "deposit"}),
        ),
    );
    members.push(binding(
        "extra",
        clause_body("precondition", &[self_key()], anchor_key(), &condition()),
    ));
    settle(&mut nested.value);
    expect(
        "nested state application precedes wrong point position",
        &nested.value,
        Code::MalformedWire,
        None,
        &format!("/semantic_graph/nodes/{anchor}/body/members/4/value"),
        None,
    );
    for malformed in [
        json!({"kind": "unknown", "operation": "deposit"}),
        json!({"kind": "pre", "operation": ""}),
        json!({"kind": "pre", "operation": "deposit", "extra": true}),
    ] {
        let mut package = StatePackage::new();
        package.value["semantic_graph"]["nodes"][anchor]["body"]["members"]
            .as_array_mut()
            .expect("members")
            .push(binding("execution_point", malformed));
        settle(&mut package.value);
        expect(
            "malformed anchor point",
            &package.value,
            Code::InvalidSemanticGraph,
            None,
            &format!("/semantic_graph/nodes/{anchor}/body/members/3/value"),
            None,
        );
    }
    let mut stale = pointed_state_package(
        Some(json!({"kind": "pre", "operation": "deposit"})),
        Some(json!({"kind": "pre", "operation": "deposit"})),
    );
    stale.value["semantic_graph"]["nodes"][anchor]["body"]["members"][3]["value"]["kind"] =
        json!("post");
    settle(&mut stale.value);
    let clause = stale.clause("precondition");
    expect(
        "changed anchor point is judged by state agreement",
        &stale.value,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{clause}"),
        None,
    );
    for point in [
        json!({"kind": "initialization", "name": "startup"}),
        json!({"kind": "handler", "name": "tick"}),
        json!({"kind": "pre", "operation": "withdraw"}),
        json!({"kind": "post", "operation": "withdraw"}),
    ] {
        let invalid = pointed_state_package(Some(point.clone()), Some(point));
        expect(
            "inapplicable or wrong-operation anchor point",
            &invalid.value,
            Code::InvalidModelBinding,
            Some(Cause::MalformedDeclaration),
            &format!("/semantic_graph/nodes/{anchor}"),
            Some(&invalid.digest(anchor)),
        );
    }
    let mismatch = pointed_state_package(
        Some(json!({"kind": "pre", "operation": "deposit"})),
        Some(json!({"kind": "post", "operation": "deposit"})),
    );
    let clause = mismatch.clause("precondition");
    expect(
        "clause-anchor point mismatch",
        &mismatch.value,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{clause}"),
        Some(&mismatch.digest(clause)),
    );
    for (case, anchor_point, clause_point) in [
        (
            "only anchor has point",
            Some(json!({"kind": "pre", "operation": "deposit"})),
            None,
        ),
        (
            "only clause has point",
            None,
            Some(json!({"kind": "pre", "operation": "deposit"})),
        ),
    ] {
        let package = pointed_state_package(anchor_point, clause_point);
        let clause = package.clause("precondition");
        expect(
            case,
            &package.value,
            Code::InvalidModelBinding,
            Some(Cause::MalformedDeclaration),
            &format!("/semantic_graph/nodes/{clause}"),
            Some(&package.digest(clause)),
        );
    }

    let mut stale_clause = pointed_state_package(
        Some(json!({"kind": "pre", "operation": "deposit"})),
        Some(json!({"kind": "pre", "operation": "deposit"})),
    );
    let clause = stale_clause.clause("precondition");
    stale_clause.value["semantic_graph"]["nodes"][clause]["body"]["operation"]["member"]["execution_point"]
        ["kind"] = json!("post");
    settle_state_clause_fixture(&mut stale_clause.value);
    expect(
        "changed clause point is judged by anchor agreement",
        &stale_clause.value,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{clause}"),
        None,
    );
}

#[trace("TC-056", "FR-040-AC-35", "FR-066-AC-4")]
#[test]
fn tc_056_point_checks_follow_anchor_joins_and_clause_signature() {
    let anchor = position(&ModelPackage::new().value, "state", "operation_anchor");
    let frame = ModelPackage::new().frame();
    let bad_operation = ModelPackage::new().edit(anchor, |node| {
        node["body"]["members"][1]["value"]["value"] = json!("missing");
        node["body"]["members"]
            .as_array_mut()
            .expect("anchor members")
            .push(binding(
                "execution_point",
                json!({"kind": "pre", "operation": "other"}),
            ));
    });
    model_expect(
        "operation resolution precedes point applicability",
        &bad_operation.value,
        Code::MissingDeclaration,
        Cause::MissingName,
        &format!("/semantic_graph/nodes/{anchor}/body/members/1"),
    );

    let pointed = ModelPackage::new().edit(anchor, |node| {
        node["body"]["members"]
            .as_array_mut()
            .expect("anchor members")
            .push(binding(
                "execution_point",
                json!({"kind": "pre", "operation": "other"}),
            ));
    });
    let bad_scoped_delete = pointed.edit(frame, |node| {
        node["body"]["deletes_scoped"] = json!([{"kind": "parameter", "name": "ghost"}]);
    });
    model_expect(
        "scoped deletes precede point applicability",
        &bad_scoped_delete.value,
        Code::MissingDeclaration,
        Cause::MissingName,
        &format!("/semantic_graph/nodes/{frame}"),
    );

    let precondition = ModelPackage::new().value["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["body"]["operation"]["member"]["clause"] == "precondition")
        .expect("precondition");
    let pointed = ModelPackage::new().edit(anchor, |node| {
        node["body"]["members"]
            .as_array_mut()
            .expect("anchor members")
            .push(binding(
                "execution_point",
                json!({"kind": "pre", "operation": "scaled"}),
            ));
    });
    let postcondition = nodes(&pointed.value)
        .iter()
        .position(|node| node["body"]["operation"]["member"]["clause"] == "postcondition")
        .expect("postcondition");
    let pointed = pointed.edit(postcondition, |node| {
        node["body"]["operation"]["member"]["execution_point"] =
            json!({"kind": "pre", "operation": "scaled"});
    });
    let self_parameter = pointed.parameter_key("self");
    let bad_signature = pointed.edit(precondition, move |node| {
        node["body"]["operation"]["member"]["execution_point"] =
            json!({"kind": "post", "operation": "scaled"});
        node["body"]["arguments"][0]["members"] = json!([reference(&self_parameter)]);
    });
    model_expect(
        "signature precedes clause-anchor point agreement",
        &bad_signature.value,
        Code::IllTyped,
        Cause::OperatorIneligible,
        &format!("/semantic_graph/nodes/{precondition}/body/arguments/0"),
    );
}

/// Shared admitted state-clause fixture for the operation-family reader controls.
pub(crate) fn state_operand_fixture() -> (Value, usize) {
    let package = StatePackage::new();
    let clause = package.clause("invariant");
    (package.value, clause)
}

/// ACs: FR-040-AC-7, FR-040-AC-28
#[trace("TC-056", "FR-040-AC-7", "FR-040-AC-28")]
#[test]
fn tc_056_operation_anchors_admit_their_three_bindings_and_joins() {
    let mut package = StatePackage::new();
    add_local_state_operation_contract_records(&mut package.value);
    admits(&package.value);
    let anchor = package.at("state", "operation_anchor");
    let frame = package.at("state", "frame");
    let frame_key = package.digest(frame);
    let body_at = format!("/semantic_graph/nodes/{anchor}/body");
    let shapes: [(&str, Value); 5] = [
        ("a root reference", reference(object_key())),
        (
            "reordered bindings",
            json!({"term": "aggregate", "members": [
                binding("operation", text("deposit")),
                binding("context", reference(object_key())),
                binding("frame", reference(&frame_key)),
            ]}),
        ),
        (
            "a non-text operation",
            anchor_body(
                object_key(),
                json!({"term": "literal", "type": node_id(INTEGER), "value_kind": "integer",
                    "value": "1"}),
                &frame_key,
            ),
        ),
        (
            "a missing binding",
            json!({"term": "aggregate", "members": [
                binding("context", reference(object_key())),
                binding("operation", text("deposit")),
            ]}),
        ),
        (
            "an extra binding",
            json!({"term": "aggregate", "members": [
                binding("context", reference(object_key())),
                binding("operation", text("deposit")),
                binding("frame", reference(&frame_key)),
                binding("extra", reference(object_key())),
            ]}),
        ),
    ];
    for (case, body) in shapes {
        let mut value = StatePackage::new()
            .edit(anchor, |node| node["body"] = body)
            .value;
        add_local_state_operation_contract_records(&mut value);
        expect(
            case,
            &value,
            Code::InvalidSemanticGraph,
            None,
            &body_at,
            None,
        );
    }
    let clause = package.clause("invariant");
    let clause_body = nodes(&package.value)[clause]["body"].clone();
    let mut value = StatePackage::new()
        .edit(anchor, |node| node["body"] = clause_body)
        .value;
    add_local_state_operation_contract_records(&mut value);
    expect(
        "a root state-clause application",
        &value,
        Code::InvalidSemanticGraph,
        None,
        &body_at,
        None,
    );
    let value = StatePackage::new()
        .edit(anchor, |node| {
            node["occurrences"] = json!([{"role": "expression", "ordinal": 0}]);
        })
        .value;
    expect(
        "an expression-role anchor occurrence",
        &value,
        Code::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{anchor}/occurrences/0/role"),
        None,
    );

    let target = |member: usize| format!("{body_at}/members/{member}/value/target");
    let value = StatePackage::new()
        .edit(anchor, |node| {
            node["body"] = anchor_body(&frame_key, text("deposit"), &frame_key);
        })
        .value;
    expect(
        "a context naming a frame",
        &value,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &target(0),
        Some(&frame_key),
    );
    let value = StatePackage::new()
        .edit(anchor, |node| {
            node["body"] = anchor_body(object_key(), text("deposit"), object_key())
        })
        .value;
    expect(
        "a frame naming an object type",
        &value,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &target(2),
        Some(object_key()),
    );
    let value = StatePackage::new()
        .edit(anchor, |node| {
            node["dependencies"] = json!([node_id(object_key())])
        })
        .value;
    expect(
        "a frame missing from dependencies",
        &value,
        Code::MissingDeclaration,
        Some(Cause::MissingName),
        &target(2),
        Some(&frame_key),
    );
    let value = StatePackage::new()
        .edit(anchor, |node| {
            node["semantic_type"] = node_id(process_key())
        })
        .value;
    expect(
        "an anchor typed at another node",
        &value,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{anchor}"),
        Some(digest(&value, anchor).as_str()),
    );

    // A duplicate (context, operation) pair refuses; distinct operations may
    // share one frame.
    for (case, operation) in [
        ("a duplicate pair", "deposit"),
        ("a shared frame", "withdraw"),
    ] {
        let mut package = StatePackage::new();
        let mut second = nodes(&package.value)[anchor].clone();
        second["node_id"] = node_id(&"z6".repeat(32));
        second["body"]["members"][1]["value"]["value"] = json!(operation);
        if case == "a duplicate pair" {
            let mut alternate_frame = nodes(&package.value)[frame].clone();
            let alternate_key = "b7".repeat(32);
            alternate_frame["node_id"] = node_id(&alternate_key);
            alternate_frame["body"] = json!({"term": "frame", "modifies": [], "creates": [],
                "deletes": [], "deletes_scoped": []});
            alternate_frame["dependencies"] = json!([]);
            second["body"]["members"][2]["value"]["target"] = node_id(&alternate_key);
            second["dependencies"] = json!([node_id(object_key()), node_id(&alternate_key)]);
            package.value["semantic_graph"]["nodes"]
                .as_array_mut()
                .expect("nodes")
                .push(alternate_frame);
        }
        package.value["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(second);
        settle(&mut package.value);
        add_local_state_operation_contract_records(&mut package.value);
        let second = nodes(&package.value)
            .iter()
            .position(|node| {
                node["semantic_form"] == "operation_anchor"
                    && node["node_id"] == node_id(&"z6".repeat(32))
            })
            .expect("second operation anchor after evidence settle");
        let second_key = digest(&package.value, second);
        if case == "a shared frame" {
            admits(&package.value);
        } else {
            expect(
                case,
                &package.value,
                Code::AmbiguousDeclaration,
                Some(Cause::AmbiguousName),
                &format!("/semantic_graph/nodes/{second}"),
                Some(&second_key),
            );
        }
    }
}

/// ACs: FR-040-AC-28
#[trace("TC-056", "FR-040-AC-28")]
#[test]
fn tc_056_shared_frame_checks_scoped_deletes_for_each_anchor() {
    let mut package = StatePackage::new().value;
    let anchor = position(&package, "state", "operation_anchor");
    let frame = position(&package, "state", "frame");
    let mut second = nodes(&package)[anchor].clone();
    second["node_id"] = node_id(&"b6".repeat(32));
    second["body"]["members"][1]["value"]["value"] = json!("withdraw");
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(second);
    package["semantic_graph"]["nodes"][frame]["body"]["deletes_scoped"] =
        json!([{"kind": "parameter", "name": "a"}]);
    // Remove the unrelated clause signature; the test concerns anchor joins.
    let precondition_id = nodes(&package)
        .iter()
        .find(|node| {
            node["semantic_form"] == "state_clause"
                && node["body"]["operation"]["member"]["clause"] == "precondition"
        })
        .expect("precondition clause")["node_id"]
        .clone();
    remove_local_clause_population_evidence(&mut package, &precondition_id);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .retain(|node| node["body"]["operation"]["member"]["clause"] != "precondition");
    settle_state_clause_fixture(&mut package);
    let mut anchors = nodes(&package)
        .iter()
        .filter(|node| node["semantic_form"] == "operation_anchor")
        .map(|node| {
            (
                node["node_id"]["path"][0].as_str().expect("key").to_owned(),
                node["body"]["members"][1]["value"]["value"]
                    .as_str()
                    .expect("operation")
                    .to_owned(),
            )
        })
        .collect::<Vec<_>>();
    anchors.sort_by(|left, right| left.0.cmp(&right.0));
    let mut document = family_model_document();
    let operations = document["types"][0]["operations"]
        .as_array_mut()
        .expect("operations");
    let valid = operations
        .iter_mut()
        .find(|operation| {
            operation["identity"]
                .as_str()
                .expect("identity")
                .ends_with(&anchors[0].1)
        })
        .expect("first operation");
    valid["params"] = json!([{
        "name": "a", "presence": "required", "typeRef": "ix://test/families/Account",
        "multiplicity": {"lower": 1, "upper": 1, "ordered": false, "unique": true}
    }]);
    refresh_identity(&mut package);
    add_local_state_operation_contract_records(&mut package);
    let read_custom = |value: &Value| {
        let evidence = evidence_with_document(value, "test/families", &document);
        crate::read_and_account(
            &canonical(value),
            CheckedPackageReadLimits::bounded(),
            &evidence,
        )
    };
    let mut first_only = package.clone();
    first_only["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .retain(|node| {
            node["semantic_form"] != "operation_anchor"
                || node["body"]["members"][1]["value"]["value"] == anchors[0].1
        });
    rebuild_source_map(&mut first_only);
    refresh_identity(&mut first_only);
    refresh_local_operation_contract_records(&mut first_only);
    let first_only_result = read_custom(&first_only);
    assert!(
        matches!(&first_only_result, CheckedPackageV2ReadResult::Admitted(_)),
        "the first anchor's reference parameter is valid: {first_only_result:?}"
    );
    let frame = position(&package, "state", "frame");
    match read_custom(&package) {
        CheckedPackageV2ReadResult::Refused(refusal) => assert_eq!(
            (
                refusal.code,
                refusal.cause,
                refusal.loci[0].path.as_ref().map(|path| path.as_str())
            ),
            (
                Code::MissingDeclaration,
                Some(Cause::MissingName),
                Some(format!("/semantic_graph/nodes/{frame}").as_str())
            )
        ),
        other => panic!("the second anchor must check the shared frame: {other:?}"),
    }
}

/// ACs: FR-040-AC-8, FR-040-AC-9
#[trace("TC-056", "FR-040-AC-37", "TC-048", "FR-038-AC-341")]
#[test]
fn tc_056_public_state_clause_kind_tracks_reader_admission() {
    let mut package = with_postcondition(StatePackage::new(), None);
    package.value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(clause_node("constraint", &[self_key()], object_key()));
    settle_state_clause_fixture(&mut package.value);
    let constraint = nodes(&package.value)
        .iter()
        .position(|node| {
            node["semantic_form"] == "state_clause"
                && node["body"]["operation"]["member"]["clause"] == "constraint"
        })
        .expect("local constraint clause");
    let constraint_id = nodes(&package.value)[constraint]["node_id"].clone();
    add_empty_clause_population_bounds(&mut package.value, &constraint_id);
    add_local_state_operation_contract_records(&mut package.value);
    let admitted = match read(&package.value) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("state clause fixture refused: {other:?}"),
    };
    for (name, expected) in [
        ("invariant", StateClauseKind::Invariant),
        ("constraint", StateClauseKind::Constraint),
        ("precondition", StateClauseKind::Precondition),
        ("postcondition", StateClauseKind::Postcondition),
    ] {
        let node = &admitted
            .graph()
            .node(package.clause(name))
            .expect("graph position exists")
            .to_owned_wire();
        let CheckedTerm::Application { operation, .. } = &node.body else {
            panic!("{name} clause is an application");
        };
        assert_eq!(
            operation.state_clause_kind().expect("admitted views"),
            Some(expected)
        );
    }
    let plain = admitted
        .graph()
        .nodes()
        .find_map(|node| match &node.resolved_node().body {
            CheckedTerm::Application { operation, .. }
                if operation.identity() != Some("filament.op.state.clause") =>
            {
                Some(operation)
            }
            _ => None,
        })
        .expect("fixture includes a non-clause operation");
    assert_eq!(plain.state_clause_kind().expect("admitted views"), None);
    let malformed = StatePackage::new().edit(package.clause("invariant"), |node| {
        node["body"]["operation"]["member"]["clause"] = json!("unknown");
    });
    assert!(matches!(
        read(&malformed.value),
        CheckedPackageV2ReadResult::Refused(_)
    ));
}

fn imported_clause_document() -> Value {
    let mut document = family_model_document();
    document["types"][0]["clauses"] = json!([
        {"identity":"ix://test/families/Account/A", "clauseId": "A", "language": "filament", "text": "true"},
        {"identity":"ix://test/families/Account/B", "clauseId": "B", "language": "filament", "text": "true"},
        {"identity":"ix://test/families/Account/Post", "clauseId": "Post", "language": "filament", "text": "true"},
        {"identity":"ix://test/families/Account/Foreign", "clauseId": "Foreign", "language": "ocl", "text": "false"},
    ]);
    let operation = document["types"][0]["operations"]
        .as_array_mut()
        .expect("operations")
        .iter_mut()
        .find(|operation| {
            operation["identity"]
                .as_str()
                .is_some_and(|id| id.ends_with("/deposit"))
        })
        .expect("deposit");
    operation["pre"] = json!(["B", "A"]);
    operation["post"] = json!(["Post"]);
    document
}

fn imported_read_with(value: &Value, document: &Value) -> CheckedPackageV2ReadResult {
    crate::read_and_account(
        &canonical(value),
        CheckedPackageReadLimits::bounded(),
        &evidence_with_document(value, "test/families", document),
    )
}

fn imported_read(value: &Value) -> CheckedPackageV2ReadResult {
    imported_read_with(value, &imported_clause_document())
}

fn remove_imported_names(value: &mut Value) {
    let imported: Vec<_> = nodes(value)
        .iter()
        .filter(|node| {
            node["body"]["operation"]["member"]
                .get("imported_operation")
                .is_some()
        })
        .map(|node| node["node_id"].clone())
        .collect();
    if let Some(rows) = value["claim_names"].as_array_mut() {
        rows.retain(|row| !imported.contains(&row["declaration"]));
        if rows.is_empty() {
            value
                .as_object_mut()
                .expect("package")
                .remove("claim_names");
        }
    }
    let imported: Vec<_> = nodes(value).iter().filter_map(|node| {
        let member = &node["body"]["operation"]["member"];
        let position = member.get("imported_operation")?.get("position")?.as_u64()?;
        let id = if member["clause"] == "postcondition" { "Post" } else if position == 0 { "B" } else { "A" };
        Some((node["node_id"].clone(), json!({"authority":"test/families", "identity":format!("ix://test/families/Account/{id}")})))
    }).collect();
    for (node, source) in imported {
        for row in value["source_map"].as_array_mut().expect("source map") {
            if row["node_id"] == node && row["role"] == "claim" {
                row["regions"] = json!([{"source":source, "start":0, "end":4}]);
            }
        }
        let sources = value["lock"]["sources"]
            .as_array_mut()
            .expect("locked sources");
        if !sources.contains(&source) {
            sources.push(source);
        }
        sources.sort_by(|a, b| {
            a["authority"]
                .as_str()
                .cmp(&b["authority"].as_str())
                .then(a["identity"].as_str().cmp(&b["identity"].as_str()))
        });
    }
}

fn imported_clause_package(positions: &[u64]) -> StatePackage {
    let mut package = with_postcondition(StatePackage::new(), None);
    let pre = package.clause("precondition");
    let original = package.value["semantic_graph"]["nodes"][pre].clone();
    let original_id = original["node_id"].clone();
    package.value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .remove(pre);
    for (index, authored) in positions.iter().enumerate() {
        let mut clause = original.clone();
        clause["node_id"] = fixture_node_id(&format!("imported-requires-{index}"));
        clause["body"]["operation"]["member"]["imported_operation"] = json!({"position": authored});
        package.value["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(clause);
    }
    // Imported-position clauses do not participate in clause population
    // checks. Remove only evidence owned by the deleted precondition; retain
    // population rows for every clause that remains in the fixture.
    for field in ["clause_population_bounds", "clause_population_domains"] {
        package.value["checked_term_data"][field]
            .as_array_mut()
            .expect("clause population rows")
            .retain(|row| row["clause"] != original_id);
    }
    let post = package.clause("postcondition");
    let post_id = nodes(&package.value)[post]["node_id"].clone();
    package.value["semantic_graph"]["nodes"][post]["body"]["operation"]["member"]["imported_operation"] =
        json!({"position": 0});
    for field in ["clause_population_bounds", "clause_population_domains"] {
        package.value["checked_term_data"][field]
            .as_array_mut()
            .expect("clause population rows")
            .retain(|row| row["clause"] != post_id);
    }
    settle_state_clause_fixture(&mut package.value);
    let invariant = package.clause("invariant");
    let invariant_id = nodes(&package.value)[invariant]["node_id"].clone();
    package.value["checked_term_data"]["clause_population_bounds"]
        .as_array_mut()
        .expect("clause population bounds")
        .retain(|row| row["clause"] != invariant_id);
    add_clause_operation_contract_record(&mut package.value, invariant);
    remove_imported_names(&mut package.value);
    package
}

fn remove_local_clause_population_evidence(value: &mut Value, clause: &Value) {
    if let Some(rows) = value["claim_names"].as_array_mut() {
        rows.retain(|row| row["declaration"] != *clause);
        if rows.is_empty() {
            value
                .as_object_mut()
                .expect("package object")
                .remove("claim_names");
        }
    }
    let remove_requirement_items = if let Some(rows) = value["requirement_items"].as_array_mut() {
        rows.retain(|row| row["claim"]["node"] != *clause);
        rows.is_empty()
    } else {
        false
    };
    if remove_requirement_items {
        value
            .as_object_mut()
            .expect("package object")
            .remove("requirement_items");
    }
    for field in ["clause_population_bounds", "clause_population_domains"] {
        if let Some(rows) = value["checked_term_data"][field].as_array_mut() {
            rows.retain(|row| row["clause"] != *clause);
        }
    }
}

fn refresh_local_operation_contract_records(value: &mut Value) {
    let claims: Vec<_> = value["requirement_items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["kind"] == "operation-contract")
        .filter_map(|row| {
            let claim = row["claim"]["node"].clone();
            nodes(value)
                .iter()
                .find(|node| node["semantic_form"] == "state_clause" && node["node_id"] == claim)
                .map(|node| (state_clause_fixture_key(node), claim))
        })
        .collect();
    let claim_ids: Vec<_> = claims.iter().map(|(_, claim)| claim.clone()).collect();
    let mut record_ids = Vec::new();
    for node in nodes(value)
        .iter()
        .filter(|node| node["semantic_form"] == "operation_contract")
    {
        if operation_contract_claim(node)
            .is_some_and(|(claim, _, _)| claim_ids.iter().any(|id| id == claim))
        {
            record_ids.push(node["node_id"].clone());
        }
    }
    let record_references: Vec<_> = value["requirement_items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| claim_ids.iter().any(|claim| row["claim"]["node"] == *claim))
        .map(|row| row["record"].clone())
        .collect();
    value["requirement_items"]
        .as_array_mut()
        .expect("operation-contract requirement items")
        .retain(|row| !claim_ids.iter().any(|claim| row["claim"]["node"] == *claim));
    value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .retain(|node| !record_ids.iter().any(|id| node["node_id"] == *id));
    value["source_map"]
        .as_array_mut()
        .expect("source map")
        .retain(|row| {
            !record_references.iter().any(|id| row["node_id"] == *id)
                && !record_ids.iter().any(|id| row["node_id"] == *id)
        });
    settle(value);
    for (key, _) in claims {
        if let Some(position) = nodes(value).iter().position(|node| {
            node["semantic_form"] == "state_clause" && state_clause_fixture_key(node) == key
        }) {
            add_clause_operation_contract_record(value, position);
        }
    }
}

fn encode_imported_package(admitted: &CheckedPackageV2) -> Vec<u8> {
    encode_checked_package_v2_with_requirement_items(
        admitted.name(),
        admitted.lock(),
        &admitted.graph().to_owned_wire(),
        CheckedPackageSourceCorrespondenceRef {
            source_map: admitted.source_map(),
            refinement_step_rows: admitted.refinement_step_rows(),
        },
        filament_contract_model::CheckedPackageSidecarsRef {
            temporal_clause_names: admitted.temporal_clause_names(),
            claim_names: admitted.claim_names(),
            operation_effects: None,
            operation_bodies: None,
            checked_term_data: admitted.checked_term_data(),
            temporal_bindings: admitted.temporal_bindings(),
            schedulability_claims: None,
        },
        Some(admitted.requirement_items()),
        admitted.capability_report(),
        admitted.diagnostics(),
        Limits::new(u64::MAX),
    )
    .expect("canonical imported package writer")
}

fn imported_application_package(imported_only: bool) -> (Value, Value) {
    let mut fixture = imported_clause_package(&[0, 1]);
    if imported_only {
        let invariant = fixture.clause("invariant");
        let invariant_id = nodes(&fixture.value)[invariant]["node_id"].clone();
        remove_local_clause_population_evidence(&mut fixture.value, &invariant_id);
        fixture.value["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .retain(|node| {
                node["node_tag"] != "claim"
                    && node["body"]["operation"]["member"]["clause"] != "invariant"
            });
    }
    let boolean = nodes(&fixture.value)
        .iter()
        .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == "boolean")
        .unwrap()["node_id"]
        .clone();
    let child = crate::checked_package_v2_use_locations::boolean_expression(
        &mut fixture.value,
        "filament.op.boolean.not",
        vec![json!({"term":"literal","type":boolean,"value_kind":"boolean","value":true})],
    );
    let outer = crate::checked_package_v2_use_locations::boolean_expression(
        &mut fixture.value,
        "filament.op.boolean.not",
        vec![json!({"term":"reference","target":child})],
    );
    let clause = nodes(&fixture.value)
        .iter()
        .position(|node| {
            node["body"]["operation"]["member"]["clause"] == "precondition"
                && node["body"]["operation"]["member"]["imported_operation"]["position"] == 0
        })
        .unwrap();
    fixture.value["semantic_graph"]["nodes"][clause]["body"]["arguments"][2] =
        json!({"term":"reference","target":outer});
    settle_state_clause_fixture(&mut fixture.value);
    if !imported_only {
        refresh_local_operation_contract_records(&mut fixture.value);
    }
    remove_imported_names(&mut fixture.value);
    let source = json!({"authority":"test/families","identity":"ix://test/families/Account/B"});
    let mut root = Value::Null;
    let mut applications = Vec::new();
    for node in nodes(&fixture.value) {
        if node["body"]["operation"]["member"]["clause"] == "precondition"
            && node["body"]["operation"]["member"]["imported_operation"]["position"] == 0
        {
            root = node["node_id"].clone();
        }
        if node["body"]["operation"]["identity"] == "filament.op.boolean.not" {
            let inner = node["body"]["arguments"][0]["term"] == "literal";
            applications.push((inner, node["node_id"].clone()));
        }
    }
    applications.sort_by_key(|(inner, _)| *inner);
    let root_region = json!({"source":source,"start":0,"end":12});
    let mut uses = Vec::new();
    for (visit, (inner, id)) in applications.iter().enumerate() {
        let region = json!({"source":source,"start":if *inner {4}else{0},"end":12});
        let entry = fixture.value["source_map"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|entry| entry["node_id"] == *id && entry["role"] == "expression")
            .unwrap();
        entry["regions"]
            .as_array_mut()
            .unwrap()
            .push(region.clone());
        uses.push(json!({"root":{"declaration":root,"occurrence":0,"slot":{"kind":"state_condition"}},
            "visit":visit,"application":id,"occurrence":{"role":"expression","ordinal":0},
            "term_ordinal":0,"region":region,"location":{"up":0,"down":if *inner {vec![0]}else{vec![]}}}));
    }
    fixture.value["source_map"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|entry| entry["node_id"] == root && entry["role"] == "claim")
        .unwrap()["regions"] = json!([root_region]);
    let rows = fixture.value["checked_term_data"]["use_locations"]
        .as_array_mut()
        .unwrap();
    rows.retain(|row| row["root"]["declaration"] != root);
    rows.extend(uses);
    let mut document = imported_clause_document();
    document["types"][0]["clauses"][1]["text"] = json!("not not true");
    (fixture.value, document)
}

#[trace("FSpec-FR-341-AC-21", "FSpec-FR-341-AC-24")]
#[test]
fn imported_operation_clauses_preserve_kind_local_positions_through_reader_and_writer() {
    let fixture = imported_clause_package(&[1, 0]);
    let admitted = match imported_read(&fixture.value) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("authored positions admit independent of graph order: {other:?}"),
    };
    let facts = |package: &CheckedPackageV2| {
        let mut facts = Vec::new();
        for node in package.graph().nodes() {
            let CheckedTerm::Application { operation, .. } = &node.resolved_node().body else {
                continue;
            };
            if let Some(imported) = operation
                .imported_operation_clause()
                .expect("admitted operation")
            {
                facts.push((
                    operation
                        .state_clause_kind()
                        .expect("clause kind")
                        .expect("state clause"),
                    imported.position,
                ));
            }
        }
        facts.sort_unstable();
        facts
    };
    assert_eq!(
        facts(&admitted),
        vec![
            (StateClauseKind::Precondition, 0),
            (StateClauseKind::Precondition, 1),
            (StateClauseKind::Postcondition, 0),
        ]
    );
    let encoded = encode_imported_package(&admitted);
    let again = match CheckedPackageV2::read(
        &encoded,
        CheckedPackageReadLimits::bounded(),
        &evidence_with_document(&fixture.value, "test/families", &imported_clause_document()),
    ) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("writer must preserve imported membership: {other:?}"),
    };
    assert_eq!(facts(&again), facts(&admitted));
}

#[trace("FSpec-FR-341-AC-24")]
#[test]
fn imported_operation_clauses_refuse_duplicate_positions_and_gaps() {
    for (positions, code, cause) in [
        (vec![0, 0], Code::AmbiguousDeclaration, Cause::AmbiguousName),
        (
            vec![0, 2],
            Code::InvalidModelBinding,
            Cause::MalformedDeclaration,
        ),
        (
            vec![1],
            Code::InvalidModelBinding,
            Cause::MalformedDeclaration,
        ),
        (
            vec![0],
            Code::InvalidModelBinding,
            Cause::MalformedDeclaration,
        ),
        (
            vec![],
            Code::InvalidModelBinding,
            Cause::MalformedDeclaration,
        ),
    ] {
        let fixture = imported_clause_package(&positions);
        match imported_read(&fixture.value) {
            CheckedPackageV2ReadResult::Refused(refusal) => {
                assert_eq!(refusal.code, code, "positions {positions:?}: {refusal:?}");
                assert_eq!(refusal.cause, Some(cause), "positions {positions:?}");
            }
            other => panic!("positions {positions:?} must refuse: {other:?}"),
        }
    }
}

#[trace("FSpec-FR-341-AC-24")]
#[test]
fn imported_operation_clauses_keep_foreign_gaps_and_reject_whole_missing_operations() {
    let fixture = imported_clause_package(&[1]);
    let mut document = imported_clause_document();
    let operation = document["types"][0]["operations"]
        .as_array_mut()
        .expect("operations")
        .iter_mut()
        .find(|operation| {
            operation["identity"]
                .as_str()
                .is_some_and(|id| id.ends_with("/deposit"))
        })
        .expect("deposit");
    operation["pre"] = json!(["Foreign", "A"]);
    assert!(
        matches!(
            imported_read_with(&fixture.value, &document),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "the authored index 1 is retained after skipping foreign entry 0"
    );
    let extra = imported_clause_package(&[0, 1]);
    match imported_read_with(&extra.value, &document) {
        CheckedPackageV2ReadResult::Refused(refusal) => {
            assert_eq!(refusal.code, Code::InvalidModelBinding);
            assert_eq!(refusal.cause, Some(Cause::MalformedDeclaration));
        }
        other => panic!("a row for foreign entry 0 must refuse: {other:?}"),
    }
    let mut absent = imported_clause_package(&[0, 1]).value;
    absent["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .retain(|node| {
            node["semantic_form"] != "operation_anchor"
                && node["body"]["operation"]["member"]
                    .get("imported_operation")
                    .is_none()
        });
    settle_state_clause_fixture(&mut absent);
    remove_imported_names(&mut absent);
    let root = position(&absent, "model", "model_root");
    match imported_read(&absent) {
        CheckedPackageV2ReadResult::Refused(refusal) => {
            assert_eq!(refusal.code, Code::InvalidModelBinding);
            assert_eq!(refusal.cause, Some(Cause::MalformedDeclaration));
            assert_eq!(
                refusal.loci[0].path.as_ref().map(|path| path.as_str()),
                Some(format!("/semantic_graph/nodes/{root}").as_str())
            );
        }
        other => {
            panic!("an absent operation group must refuse at its selected model root: {other:?}")
        }
    }
}

#[trace("FSpec-FR-341-AC-25")]
#[test]
fn imported_operation_clauses_have_direct_roots_without_requestable_claim_names() {
    let fixture = imported_clause_package(&[0, 1]);
    let admitted = match imported_read(&fixture.value) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("ordinary named and imported unnamed clauses coexist: {other:?}"),
    };
    let pre = fixture.clause("precondition");
    let pre_id =
        serde_json::from_value::<CheckedNodeId>(nodes(&fixture.value)[pre]["node_id"].clone())
            .expect("pre id");
    assert!(
        admitted
            .claim_names()
            .expect("ordinary names remain")
            .iter()
            .all(|row| row.declaration != pre_id)
    );
    let mut budget = filament_contract_model::NativeJoinBudget::unlimited();
    let mut cursor = admitted
        .use_locations_with_budget(
            &filament_contract_model::CheckedUseLocationRoot {
                declaration: pre_id.clone(),
                occurrence: 0,
                slot: filament_contract_model::CheckedUseLocationSlot::StateCondition,
            },
            &mut budget,
        )
        .expect("direct imported root is eligible without a name row");
    assert!(
        cursor
            .next_location()
            .expect("empty literal body walk")
            .is_none()
    );
    let mut only = fixture.value.clone();
    let invariant = nodes(&only)
        .iter()
        .position(|node| {
            node["semantic_form"] == "state_clause"
                && node["body"]["operation"]["member"]["clause"] == "invariant"
        })
        .expect("invariant");
    let invariant_id = nodes(&only)[invariant]["node_id"].clone();
    remove_local_clause_population_evidence(&mut only, &invariant_id);
    only["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .retain(|node| {
            node["node_tag"] != "claim"
                && node["body"]["operation"]["member"]["clause"] != "invariant"
        });
    settle_state_clause_fixture(&mut only);
    remove_imported_names(&mut only);
    assert!(
        only.get("claim_names").is_none(),
        "no unit claim is invented"
    );
    let only_result = imported_read(&only);
    assert!(
        matches!(&only_result, CheckedPackageV2ReadResult::Admitted(_)),
        "imported-only package needs no name rows: {only_result:?}"
    );
    let mut forged = fixture.value.clone();
    let mut row = forged["claim_names"][0].clone();
    row["declaration"] = nodes(&fixture.value)[pre]["node_id"].clone();
    row["occurrence"] = json!({"role":"claim","ordinal":0});
    forged["claim_names"]
        .as_array_mut()
        .expect("names")
        .insert(0, row);
    refresh_identity(&mut forged);
    match imported_read(&forged) {
        CheckedPackageV2ReadResult::Refused(refusal) => {
            assert_eq!(refusal.code, Code::InvalidPackage);
            assert_eq!(refusal.cause, Some(Cause::InvalidValue));
            assert!(
                refusal.loci[0]
                    .path
                    .as_ref()
                    .is_some_and(|path| path.as_str().starts_with("/claim_names/")
                        && path.as_str().ends_with("/declaration"))
            );
        }
        other => panic!("an imported clause cannot become requestable via a forged row: {other:?}"),
    }
}

#[trace("FSpec-FR-341-AC-26")]
#[test]
fn imported_operation_clauses_refuse_regions_outside_the_original_clause_text() {
    let fixture = imported_clause_package(&[0, 1]);
    assert!(
        matches!(
            imported_read(&fixture.value),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "exact four-byte true text admits"
    );
    let pre = fixture.clause("precondition");
    let pre_id = nodes(&fixture.value)[pre]["node_id"].clone();
    let source_index = fixture.value["source_map"]
        .as_array()
        .expect("source map")
        .iter()
        .position(|row| row["node_id"] == pre_id && row["role"] == "claim")
        .expect("imported source");
    for (start, end) in [(0, 5), (5, 6)] {
        let mut outside = fixture.value.clone();
        outside["source_map"][source_index]["regions"][0]["start"] = json!(start);
        outside["source_map"][source_index]["regions"][0]["end"] = json!(end);
        match imported_read(&outside) {
            CheckedPackageV2ReadResult::Refused(refusal) => {
                assert_eq!(refusal.code, Code::InvalidPackage, "{refusal:?}");
                assert_eq!(refusal.cause, Some(Cause::InvalidValue));
                assert_eq!(
                    refusal.loci[0].path.as_ref().map(|path| path.as_str()),
                    Some(format!("/source_map/{source_index}/regions/0").as_str())
                );
            }
            other => panic!("clause-text span {start}..{end} must refuse: {other:?}"),
        }
    }
    let mut wrong_source = fixture.value.clone();
    wrong_source["source_map"][source_index]["regions"][0]["source"] = fixture_source();
    match imported_read(&wrong_source) {
        CheckedPackageV2ReadResult::Refused(refusal) => assert_eq!(
            (refusal.code, refusal.cause),
            (Code::InvalidPackage, Some(Cause::InvalidValue))
        ),
        other => panic!("an ordinary unit source is not imported clause-text authority: {other:?}"),
    }
    let mut unicode = fixture.value.clone();
    let mut document = imported_clause_document();
    let text = "\"é\" = \"é\"";
    assert!(text.len() > text.chars().count());
    document["types"][0]["clauses"][1]["text"] = json!(text);
    let source_index = unicode["source_map"]
        .as_array()
        .unwrap()
        .iter()
        .position(|entry| {
            entry["role"] == "claim"
                && entry["regions"][0]["source"]["identity"] == "ix://test/families/Account/B"
        })
        .unwrap();
    unicode["source_map"][source_index]["regions"][0]["end"] = json!(text.len());
    assert!(
        matches!(
            imported_read_with(&unicode, &document),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "UTF-8 byte length, including bytes beyond character count, is admitted"
    );
    unicode["source_map"][source_index]["regions"][0]["end"] = json!(text.len() + 1);
    match imported_read_with(&unicode, &document) {
        CheckedPackageV2ReadResult::Refused(refusal) => {
            assert_eq!(
                (refusal.code, refusal.cause),
                (Code::InvalidPackage, Some(Cause::InvalidValue))
            );
            assert_eq!(
                refusal.loci[0].path.as_ref().unwrap().as_str(),
                format!("/source_map/{source_index}/regions/0")
            );
        }
        other => panic!("one byte beyond exact Unicode clause text refuses: {other:?}"),
    }
}

#[test]
#[trace("FSpec-FR-341-AC-25", "FSpec-FR-341-AC-26", "FR-038-AC-659")]
fn imported_operation_clauses_round_trip_real_state_condition_visits() {
    let (value, document) = imported_application_package(false);
    let admitted = match imported_read_with(&value, &document) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("real imported application fixture admits: {other:?}"),
    };
    let rows = value["checked_term_data"]["use_locations"]
        .as_array()
        .unwrap();
    let row_index = rows
        .iter()
        .position(|row| row["region"]["source"]["identity"] == "ix://test/families/Account/B")
        .unwrap();
    let row = &rows[row_index];
    let root = serde_json::from_value::<filament_contract_model::CheckedUseLocationRoot>(
        row["root"].clone(),
    )
    .unwrap();
    let encoded = encode_imported_package(&admitted);
    let reread = match CheckedPackageV2::read(
        &encoded,
        CheckedPackageReadLimits::bounded(),
        &evidence_with_document(&value, "test/families", &document),
    ) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("the real StateCondition package writer round trip admits: {other:?}"),
    };
    let mut original_budget = filament_contract_model::NativeJoinBudget::unlimited();
    let mut reread_budget = filament_contract_model::NativeJoinBudget::unlimited();
    let mut original_visits = admitted
        .use_locations_with_budget(&root, &mut original_budget)
        .unwrap();
    let mut reread_visits = reread
        .use_locations_with_budget(&root, &mut reread_budget)
        .unwrap();
    for _ in 0..2 {
        let original = original_visits.next_location().unwrap().unwrap();
        let decoded = reread_visits.next_location().unwrap().unwrap();
        assert_eq!(
            original.row, decoded.row,
            "both selected visit regions survive writing"
        );
        assert_eq!(
            original.path, decoded.path,
            "both independently rebuilt paths survive writing"
        );
    }
    assert!(original_visits.next_location().unwrap().is_none());
    assert!(reread_visits.next_location().unwrap().is_none());
    let mut setup_budget = filament_contract_model::NativeJoinBudget::unlimited();
    drop(
        admitted
            .use_locations_with_budget(&root, &mut setup_budget)
            .unwrap(),
    );
    let setup_work = setup_budget.visits();
    let mut first_budget = filament_contract_model::NativeJoinBudget::unlimited();
    {
        let mut first_cursor = admitted
            .use_locations_with_budget(&root, &mut first_budget)
            .unwrap();
        let first = first_cursor.next_location().unwrap().unwrap();
        assert_eq!(serde_json::to_value(first.row).unwrap(), *row);
        assert_eq!(first.path.len(), 0);
    }
    let first_work = first_budget.visits();
    assert!(
        first_work > setup_work,
        "the imported application visit is nontrivial"
    );
    let mut exact_budget = filament_contract_model::NativeJoinBudget::new(first_work, u64::MAX);
    let mut exact = admitted
        .use_locations_with_budget(&root, &mut exact_budget)
        .unwrap();
    assert!(exact.next_location().unwrap().is_some());
    drop(exact);
    let mut short_budget = filament_contract_model::NativeJoinBudget::new(first_work - 1, u64::MAX);
    let mut short = admitted
        .use_locations_with_budget(&root, &mut short_budget)
        .unwrap();
    assert!(
        matches!(
            short.next_location(),
            Err(filament_contract_model::CheckedUseLocationReadError::VisitLimit { .. })
        ),
        "one visit short refuses the actual application visit"
    );
    assert!(
        short.next_location().unwrap().is_none(),
        "the refused cursor is fused"
    );
    drop(short);
    let mut cursor_budget = filament_contract_model::NativeJoinBudget::unlimited();
    let mut cursor = admitted
        .use_locations_with_budget(&root, &mut cursor_budget)
        .unwrap();
    assert!(cursor.next_location().unwrap().is_some());
    let second = cursor.next_location().unwrap().unwrap();
    assert_eq!(serde_json::to_value(second.path).unwrap(), json!([0]));
    assert!(cursor.next_location().unwrap().is_none());
    let (only, only_document) = imported_application_package(true);
    assert!(only.get("claim_names").is_none());
    let only_package = match imported_read_with(&only, &only_document) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("imported-only real application roots admit: {other:?}"),
    };
    let only_root = serde_json::from_value(
        only["checked_term_data"]["use_locations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["region"]["source"]["identity"] == "ix://test/families/Account/B")
            .unwrap()["root"]
            .clone(),
    )
    .unwrap();
    let mut only_budget = filament_contract_model::NativeJoinBudget::unlimited();
    let mut only_cursor = only_package
        .use_locations_with_budget(&only_root, &mut only_budget)
        .unwrap();
    assert!(only_cursor.next_location().unwrap().is_some());
    assert_eq!(only_cursor.next_location().unwrap().unwrap().path.len(), 1);
    assert!(only_cursor.next_location().unwrap().is_none());
    for forged_ordinal in [false, true] {
        let mut invalid = value.clone();
        if forged_ordinal {
            invalid["checked_term_data"]["use_locations"][row_index]["root"]["occurrence"] =
                json!(1);
        } else {
            invalid["checked_term_data"]["use_locations"]
                .as_array_mut()
                .unwrap()
                .remove(row_index);
        }
        match imported_read_with(&invalid, &document) {
            CheckedPackageV2ReadResult::Refused(refusal) => {
                assert_eq!(
                    (refusal.code, refusal.cause),
                    (Code::InvalidPackage, Some(Cause::InvalidValue))
                );
                assert!(
                    refusal.loci[0]
                        .path
                        .as_ref()
                        .unwrap()
                        .as_str()
                        .starts_with("/checked_term_data/use_locations")
                );
            }
            other => panic!("missing or misbound required imported application refuses: {other:?}"),
        }
    }
    let other_claim = value["source_map"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| {
            entry["role"] == "claim"
                && entry["regions"][0]["source"]["identity"] == "ix://test/families/Account/A"
        })
        .unwrap();
    let mut wrong_role = value.clone();
    let forged = &mut wrong_role["checked_term_data"]["use_locations"][row_index];
    forged["application"] = other_claim["node_id"].clone();
    forged["occurrence"] = json!({"role":"claim","ordinal":0});
    forged["region"] = other_claim["regions"][0].clone();
    match imported_read_with(&wrong_role, &document) {
        CheckedPackageV2ReadResult::Refused(refusal) => {
            assert_eq!((refusal.code, refusal.cause), (Code::MalformedWire, None));
            assert_eq!(
                refusal.loci[0].path.as_ref().unwrap().as_str(),
                format!("/checked_term_data/use_locations/{row_index}/occurrence/role")
            );
        }
        other => panic!("a forged claim application is a row-shape refusal: {other:?}"),
    }
    let source_index = value["source_map"]
        .as_array()
        .unwrap()
        .iter()
        .position(|entry| entry["node_id"] == row["application"] && entry["role"] == "expression")
        .unwrap();
    let region_index = value["source_map"][source_index]["regions"]
        .as_array()
        .unwrap()
        .iter()
        .position(|region| *region == row["region"])
        .unwrap();
    for wrong_source in [false, true] {
        let mut invalid = value.clone();
        let mut region = row["region"].clone();
        if wrong_source {
            region["source"] =
                json!({"authority":"test/families","identity":"ix://test/families/Account/A"});
        } else {
            region["end"] = json!(13);
        }
        invalid["source_map"][source_index]["regions"][region_index] = region.clone();
        invalid["checked_term_data"]["use_locations"][row_index]["region"] = region;
        match imported_read_with(&invalid, &document) {
            CheckedPackageV2ReadResult::Refused(refusal) => {
                assert_eq!(
                    (refusal.code, refusal.cause),
                    (Code::InvalidPackage, Some(Cause::InvalidValue))
                );
                assert_eq!(
                    refusal.loci[0].path.as_ref().unwrap().as_str(),
                    format!("/source_map/{source_index}/regions/{region_index}")
                );
            }
            other => panic!("selected imported expression source must refuse: {other:?}"),
        }
    }
}

#[trace("FSpec-FR-341-AC-22", "FSpec-FR-341-AC-23")]
#[test]
fn imported_operation_clauses_refuse_missing_position_operation_and_wrong_kind() {
    let base = imported_clause_package(&[0, 1]);
    let pre = base.clause("precondition");
    assert!(matches!(
        imported_read(&base.value),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    for membership in [
        json!({}),
        json!({"position": -1}),
        json!({"position": 0.5}),
        json!({"position": 0, "extra": true}),
        json!(null),
    ] {
        let mut fixture = base.value.clone();
        fixture["semantic_graph"]["nodes"][pre]["body"]["operation"]["member"]["imported_operation"] =
            membership.clone();
        match imported_read(&fixture) {
            CheckedPackageV2ReadResult::Refused(refusal) => {
                assert_eq!(
                    refusal.code,
                    Code::MalformedWire,
                    "{membership}: {refusal:?}"
                );
                assert_eq!(refusal.cause, None);
                assert_eq!(
                    refusal.loci[0].path.as_ref().map(|path| path.as_str()),
                    Some(
                        format!(
                            "/semantic_graph/nodes/{pre}/body/operation/member/imported_operation"
                        )
                        .as_str()
                    )
                );
            }
            other => panic!("malformed membership {membership} must refuse: {other:?}"),
        }
    }
    let mut above_bound = base.value.clone();
    above_bound["semantic_graph"]["nodes"][pre]["body"]["operation"]["member"]["imported_operation"] =
        json!({"position":1e30});
    match imported_read(&above_bound) {
        CheckedPackageV2ReadResult::Refused(refusal) => {
            assert_eq!(
                refusal.code,
                Code::NoncanonicalWire,
                "FR-038's earlier numeric canonicalization rejects above-u64 numbers before membership wire validation"
            );
            assert_eq!(refusal.cause, None);
        }
        other => panic!("above-u64 numeric wire cannot admit: {other:?}"),
    }
    let mut missing = base.value.clone();
    let anchor = position(&missing, "state", "operation_anchor");
    missing["semantic_graph"]["nodes"][anchor]["body"]["members"][1]["value"]["value"] =
        json!("no_such_operation");
    settle_state_clause_fixture(&mut missing);
    remove_imported_names(&mut missing);
    match imported_read(&missing) {
        CheckedPackageV2ReadResult::Refused(refusal) => {
            assert_eq!(refusal.code, Code::MissingDeclaration);
            assert_eq!(refusal.cause, Some(Cause::MissingName));
            assert_eq!(
                refusal.loci[0].path.as_ref().unwrap().as_str(),
                format!("/semantic_graph/nodes/{anchor}/body/members/1")
            );
        }
        other => panic!("an absent operation must refuse at its anchor: {other:?}"),
    }
    let mut invariant = base.value.clone();
    let at = base.clause("invariant");
    invariant["semantic_graph"]["nodes"][at]["body"]["operation"]["member"]["imported_operation"] =
        json!({"position": 0});
    settle_state_clause_fixture(&mut invariant);
    remove_imported_names(&mut invariant);
    match imported_read(&invariant) {
        CheckedPackageV2ReadResult::Refused(refusal) => {
            assert_eq!(refusal.code, Code::InvalidModelBinding);
            assert_eq!(refusal.cause, Some(Cause::MalformedDeclaration));
            assert_eq!(
                refusal.loci[0].path.as_ref().unwrap().as_str(),
                format!("/semantic_graph/nodes/{at}")
            );
        }
        other => panic!("an imported invariant must refuse: {other:?}"),
    }
}

#[test]
#[trace("FSpec-FR-154-AC-12", "FSpec-FR-208-AC-11", "FSpec-FR-341-AC-24")]
fn imported_operation_clauses_authenticate_own_clause_declarations_before_language_filtering() {
    let fixture = imported_clause_package(&[0, 1]);
    assert!(matches!(
        imported_read(&fixture.value),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    for foreign_shadow in [false, true] {
        let mut document = imported_clause_document();
        document["types"][0]["clauses"][1]["identity"] = json!("ix://test/families/Account/Other");
        if foreign_shadow {
            document["types"][0]["clauses"][1]["language"] = json!("ocl");
            let mut original = imported_clause_document()["types"][0]["clauses"][1].clone();
            original["identity"] = json!("ix://test/families/Account/B");
            document["types"][0]["clauses"]
                .as_array_mut()
                .unwrap()
                .push(original);
        }
        match imported_read_with(&fixture.value, &document) {
            CheckedPackageV2ReadResult::Refused(refusal) => {
                assert_eq!(
                    (refusal.code, refusal.cause),
                    (Code::InvalidModelBinding, Some(Cause::MalformedDeclaration))
                );
                assert_eq!(
                    refusal.document_pointer.as_ref().unwrap().as_str(),
                    "/types/0/clauses/1/clauseId"
                );
            }
            other => panic!("mismatched or foreign-shadowed clause id refuses: {other:?}"),
        }
    }
    for member in ["pre", "post"] {
        for wrong_shape in [false, true] {
            let mut document = imported_clause_document();
            let operation = document["types"][0]["operations"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|operation| operation["name"] == "deposit")
                .unwrap();
            operation[member][0] = if wrong_shape {
                json!({"clauseId":"Absent"})
            } else {
                json!("Absent")
            };
            match imported_read_with(&fixture.value, &document) {
                CheckedPackageV2ReadResult::Refused(refusal) => {
                    assert_eq!(
                        (refusal.code, refusal.cause),
                        if wrong_shape {
                            (Code::InvalidModelBinding, Some(Cause::MalformedDeclaration))
                        } else {
                            (Code::MissingDeclaration, Some(Cause::MissingName))
                        }
                    );
                    assert!(
                        refusal
                            .document_pointer
                            .as_ref()
                            .unwrap()
                            .as_str()
                            .ends_with(&format!("/{member}/0"))
                    );
                }
                other => {
                    panic!("unresolved own {member} id or wrong-shaped entry refuses: {other:?}")
                }
            }
        }
        let mut document = imported_clause_document();
        document["types"][0]["supertypes"] = json!(["ix://test/families/Base"]);
        let kind = document["types"][0]["kind"].clone();
        document["types"].as_array_mut().unwrap().push(json!({
            "identity":"ix://test/families/Base", "kind":kind, "supertypes":[],
            "fields":[], "operations":[], "clauses":[{
                "identity":"ix://test/families/Base/AncestorOnly", "clauseId":"AncestorOnly",
                "language":"filament", "text":"true"
            }]
        }));
        document["types"][0]["operations"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|operation| operation["name"] == "deposit")
            .unwrap()[member][0] = json!("AncestorOnly");
        match imported_read_with(&fixture.value, &document) {
            CheckedPackageV2ReadResult::Refused(refusal) => {
                assert_eq!(
                    (refusal.code, refusal.cause),
                    (Code::MissingDeclaration, Some(Cause::MissingName))
                );
                assert!(
                    refusal
                        .document_pointer
                        .as_ref()
                        .unwrap()
                        .as_str()
                        .ends_with(&format!("/{member}/0"))
                );
            }
            other => panic!("ancestor-only {member} clause is not an own declaration: {other:?}"),
        }
    }
}

#[trace("TC-056", "FR-040-AC-8", "FR-040-AC-9")]
#[test]
fn tc_056_state_clauses_admit_their_body_and_join_anchor_and_parameters() {
    let package = StatePackage::new();
    let invariant = package.clause("invariant");
    let precondition = package.clause("precondition");
    let arguments = |clause: usize| format!("/semantic_graph/nodes/{clause}/body/arguments");

    // An invariant anchored at an operation anchor, and a precondition at an
    // object type, refuse at the anchor's target.
    for (case, clause, kind, anchor) in [
        (
            "an invariant at an operation anchor",
            invariant,
            "invariant",
            anchor_key(),
        ),
        (
            "a precondition at an object type",
            precondition,
            "precondition",
            object_key(),
        ),
    ] {
        let value = StatePackage::new()
            .edit(clause, |node| {
                *node = clause_node(kind, &[self_key()], anchor)
            })
            .value;
        let clause = StatePackage {
            value: value.clone(),
        }
        .clause(kind);
        expect(
            case,
            &value,
            Code::InvalidModelBinding,
            Some(Cause::MalformedDeclaration),
            &format!("{}/1/target", arguments(clause)),
            Some(anchor),
        );
    }
    // A parameter reference to a node that is not a parameter.
    let value = StatePackage::new()
        .edit(invariant, |node| {
            *node = clause_node("invariant", &[INTEGER], object_key())
        })
        .value;
    let clause = StatePackage {
        value: value.clone(),
    }
    .clause("invariant");
    expect(
        "a parameter that is not a value/parameter",
        &value,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!("{}/0/members/0/target", arguments(clause)),
        Some(INTEGER),
    );
    // Schema-level shapes refuse at the clause body.
    let shapes: [(&str, Edit); 7] = [
        (
            "another identity",
            Box::new(|body| body["operation"]["identity"] = json!("filament.op.claim.clause")),
        ),
        (
            "another operator class",
            Box::new(|body| body["operator"] = json!("claim")),
        ),
        (
            "another member kind",
            Box::new(|body| body["operation"]["member"]["kind"] = json!("profile_operator")),
        ),
        (
            "another clause value",
            Box::new(|body| body["operation"]["member"]["clause"] = json!("assertion")),
        ),
        (
            "a first argument that is not an aggregate",
            Box::new(|body| body["arguments"][0] = reference(self_key())),
        ),
        (
            "an empty parameter aggregate",
            Box::new(|body| body["arguments"][0]["members"] = json!([])),
        ),
        (
            "a second argument that is not a reference",
            Box::new(|body| {
                body["arguments"][1] =
                    json!({"term": "aggregate", "members": [reference(object_key())]});
            }),
        ),
    ];
    for (case, edit) in shapes {
        let value = StatePackage::new()
            .edit(invariant, |node| edit(&mut node["body"]))
            .value;
        let clause = nodes(&value)
            .iter()
            .position(|node| {
                node["semantic_form"] == "state_clause"
                    && node["body"]["arguments"][1] != reference(anchor_key())
            })
            .expect("the edited clause");
        expect(
            case,
            &value,
            Code::InvalidSemanticGraph,
            None,
            &format!("/semantic_graph/nodes/{clause}/body"),
            None,
        );
    }
    let value = StatePackage::new()
        .edit(invariant, |node| {
            node["occurrences"] = json!([{"role": "anchor", "ordinal": 0}])
        })
        .value;
    let clause = StatePackage {
        value: value.clone(),
    }
    .clause("invariant");
    expect(
        "an anchor-role clause occurrence",
        &value,
        Code::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{clause}/occurrences/0/role"),
        None,
    );

    // Signature: `self` of another object type, and an invariant binding a
    // second parameter, refuse at the clause.
    let mut other_self = StatePackage::new();
    let other_reference = reference_key(process_key());
    let other_self_key = "b8".repeat(32);
    let reference_node =
        nodes(&other_self.value)[other_self.at("composite_type", "reference")].clone();
    let self_node = nodes(&other_self.value)[other_self.at("value", "parameter")].clone();
    let mut other_reference_node = reference_node;
    other_reference_node["node_id"] = node_id(&other_reference);
    other_reference_node["semantic_type"] = node_id(&other_reference);
    other_reference_node["dependencies"] = json!([node_id(process_key())]);
    other_reference_node["body"] =
        json!({"term": "aggregate", "members": [reference(process_key())]});
    let mut other_self_node = self_node;
    other_self_node["node_id"] = node_id(&other_self_key);
    other_self_node["semantic_type"] = node_id(&other_reference);
    other_self.value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend([other_reference_node, other_self_node]);
    let other_self = other_self.edit(invariant, |node| {
        *node = clause_node("invariant", &[&other_self_key], object_key());
    });
    let clause = other_self.clause("invariant");
    expect(
        "a self of another type",
        &other_self.value,
        Code::IllTyped,
        Some(Cause::OperatorIneligible),
        &format!("{}/0", arguments(clause)),
        None,
    );
    let mut second = StatePackage::new();
    let mut extra = nodes(&second.value)[second.at("value", "parameter")].clone();
    let extra_key = "b9".repeat(32);
    extra["node_id"] = node_id(&extra_key);
    extra["body"]["members"][0]["value"]["value"] = json!("n");
    extra["body"]["members"][1]["value"]["value"] = json!("1");
    second.value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(extra);
    let second = second.edit(invariant, |node| {
        *node = clause_node("invariant", &[self_key(), &extra_key], object_key());
    });
    let clause = second.clause("invariant");
    expect(
        "an invariant binding a second parameter",
        &second.value,
        Code::IllTyped,
        Some(Cause::OperatorIneligible),
        &format!("{}/0", arguments(clause)),
        None,
    );
}

#[trace("TC-048")]
#[test]
fn tc_048_collection_seq_uses_state_clause_parameter_scope() {
    let admitted = state_clause_sequence("1");
    let sequence_id = nodes(&admitted)
        .iter()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.collection.seq")
        .expect("sequence application")["node_id"]
        .clone();
    let invariant = nodes(&admitted)
        .iter()
        .find(|node| {
            node["semantic_form"] == "state_clause"
                && node["body"]["operation"]["member"]["clause"] == "invariant"
        })
        .expect("invariant clause");
    let condition = invariant["body"]["arguments"][2]["target"].clone();
    assert!(dependency_reaches(&admitted, &condition, &sequence_id));
    assert!(
        !nodes(&admitted)
            .iter()
            .filter(|node| node["node_tag"] == "function")
            .any(|function| {
                function["dependencies"]
                    .as_array()
                    .is_some_and(|dependencies| {
                        dependencies.iter().any(|dependency| {
                            dependency_reaches(&admitted, dependency, &sequence_id)
                        })
                    })
            })
    );
    let result = read(&admitted);
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "bounds={:?}, clauses={:?}, result={result:?}",
        admitted["checked_term_data"]["clause_population_bounds"],
        nodes(&admitted)
            .iter()
            .filter(|node| node["semantic_form"] == "state_clause")
            .map(|node| (
                node["node_id"].clone(),
                node["body"]["operation"]["member"]["clause"].clone()
            ))
            .collect::<Vec<_>>()
    );

    let refused_package = state_clause_sequence("0");
    let refusal = refused(&refused_package);
    assert_eq!(refusal.code, Code::IllTyped);
    assert_eq!(
        refusal.cause,
        Some(Cause::OperatorIneligible),
        "the sequence index level must include the state clause parameter scope"
    );
    let sequence_position = nodes(&refused_package)
        .iter()
        .position(|node| node["body"]["operation"]["identity"] == "filament.op.collection.seq")
        .expect("sequence application");
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{sequence_position}"))
    );
}

/// ACs: FR-040-AC-10, FR-038-AC-114
#[trace("TC-056", "FR-040-AC-10", "FR-038-AC-114")]
#[test]
fn tc_056_a_state_clause_application_stands_only_as_a_clause_body_root() {
    let package = StatePackage::new();
    let invariant = package.clause("invariant");
    // Nested inside the invariant's own condition position: an application
    // outside the body grammar, `malformed_wire` at the nested application.
    let nested = StatePackage::new()
        .edit(invariant, |node| {
            let inner = node["body"].clone();
            node["body"]["arguments"][2] = inner;
        })
        .value;
    let clause = StatePackage {
        value: nested.clone(),
    }
    .clause("invariant");
    expect(
        "a nested clause application",
        &nested,
        Code::MalformedWire,
        None,
        &format!("/semantic_graph/nodes/{clause}/body/arguments/2"),
        None,
    );
    // The body root of a node that is not a state clause.
    let misplaced = StatePackage::new()
        .edit(invariant, |node| {
            node["node_tag"] = json!("claim");
            node["semantic_form"] = json!("verification_claim");
        })
        .value;
    let claim = nodes(&misplaced)
        .iter()
        .position(|node| {
            node["body"]["operation"]["identity"] == "filament.op.state.clause"
                && node["node_tag"] == "claim"
        })
        .expect("the misplaced clause");
    expect(
        "a clause application rooting a claim",
        &misplaced,
        Code::IllTyped,
        Some(Cause::OperatorIneligible),
        &format!("/semantic_graph/nodes/{claim}"),
        None,
    );
    // A non-Boolean condition refuses at the operation step.
    let non_boolean = StatePackage::new()
        .edit(invariant, |node| {
            node["body"]["arguments"][2] = reference(INTEGER);
            let deps = clause_dependencies(&[self_key()], object_key());
            let mut deps: Vec<String> = deps
                .into_iter()
                .filter(|d| *d != condition())
                .chain([INTEGER.to_owned()])
                .collect();
            deps.sort();
            node["dependencies"] = json!(deps.iter().map(|d| node_id(d)).collect::<Vec<_>>());
        })
        .value;
    let clause = StatePackage {
        value: non_boolean.clone(),
    }
    .clause("invariant");
    expect(
        "a non-Boolean condition",
        &non_boolean,
        Code::IllTyped,
        Some(Cause::OperatorIneligible),
        &format!("/semantic_graph/nodes/{clause}/body/arguments/2"),
        None,
    );
}

/// ACs: FR-040-AC-11
#[trace("TC-056", "FR-040-AC-11")]
#[test]
fn tc_056_parameter_bodies_admit_name_then_level_only() {
    let package = StatePackage::new();
    let parameter = package.at("value", "parameter");
    let body_at = format!("/semantic_graph/nodes/{parameter}/body");
    let level =
        json!({"term": "literal", "type": node_id(INTEGER), "value_kind": "integer", "value": "0"});
    let shapes: [(&str, Value); 4] = [
        (
            "reordered bindings",
            json!({"term": "aggregate", "members": [binding("level", level.clone()),
                binding("name", text("self"))]}),
        ),
        (
            "a non-text name",
            json!({"term": "aggregate", "members": [binding("name", level.clone()),
                binding("level", level.clone())]}),
        ),
        (
            "a non-integer level",
            json!({"term": "aggregate", "members": [binding("name", text("self")),
                binding("level", text("zero"))]}),
        ),
        (
            "a missing binding",
            json!({"term": "aggregate", "members": [binding("name", text("self"))]}),
        ),
    ];
    for (case, body) in shapes {
        let value = StatePackage::new()
            .edit(parameter, |node| node["body"] = body)
            .value;
        expect(
            case,
            &value,
            Code::InvalidSemanticGraph,
            None,
            &body_at,
            None,
        );
    }
    let value = StatePackage::new()
        .edit(parameter, |node| {
            node["occurrences"] = json!([{"role": "anchor", "ordinal": 0}])
        })
        .value;
    expect(
        "an anchor-role parameter occurrence",
        &value,
        Code::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{parameter}/occurrences/0/role"),
        None,
    );
}

/// ACs: FR-040-AC-12
#[trace("TC-056", "FR-040-AC-12")]
#[test]
fn tc_056_frame_state_and_operation_steps_report_in_reader_order() {
    let package = StatePackage::new();
    let frame = package.at("state", "frame");
    let anchor = package.at("state", "operation_anchor");
    let invariant = package.clause("invariant");
    let frame_defect =
        |node: &mut Value| node["body"]["deletes"] = json!([node_id(relationship_key())]);
    let anchor_defect = |node: &mut Value| node["semantic_type"] = node_id(process_key());
    let clause_defect =
        |node: &mut Value| *node = clause_node("invariant", &[INTEGER], object_key());
    let operation_defect = |node: &mut Value| node["body"]["result_type"] = node_id(INTEGER);

    let value = StatePackage::new()
        .edit(frame, frame_defect)
        .edit(anchor, anchor_defect)
        .value;
    assert_eq!(refused(&value).code, Code::InvalidModelBinding);
    assert_eq!(
        refused(&value).loci[0]
            .path
            .as_ref()
            .map(|path| path.as_str().to_owned()),
        Some(format!("/semantic_graph/nodes/{frame}/body/deletes/0")),
        "a frame defect before a state defect"
    );
    let value = StatePackage::new()
        .edit(anchor, anchor_defect)
        .edit(invariant, clause_defect)
        .value;
    assert_eq!(
        refused(&value).loci[0]
            .path
            .as_ref()
            .map(|path| path.as_str().to_owned()),
        Some(format!("/semantic_graph/nodes/{anchor}")),
        "an anchor defect before a clause defect"
    );
    // A state defect before an operation defect (the precondition's
    // `result_type`, checked at the operation step).
    let precondition = package.clause("precondition");
    let value = StatePackage::new()
        .edit(anchor, anchor_defect)
        .edit(precondition, operation_defect)
        .value;
    assert_eq!(
        refused(&value).loci[0]
            .path
            .as_ref()
            .map(|path| path.as_str().to_owned()),
        Some(format!("/semantic_graph/nodes/{anchor}")),
        "a state defect before an operation defect"
    );
    // The operation defect alone refuses at the operation step.
    let value = StatePackage::new()
        .edit(precondition, operation_defect)
        .value;
    let clause = StatePackage {
        value: value.clone(),
    }
    .clause("precondition");
    expect(
        "a non-Boolean result_type",
        &value,
        Code::IllTyped,
        Some(Cause::OperatorIneligible),
        &format!("/semantic_graph/nodes/{clause}/body/result_type"),
        None,
    );
}

// Model-owned resolution: a package whose lock selects a domain package
// document built here, holding model declaration nodes for its object types.

const ORDERS: &str = "acme/orders";
const ORDERS_VERSION: &str = "1.0.0";
/// A domain package identity the lock never selects.
const OTHER_PACKAGE: &str = "acme/other";
const ORDER_NODE: &str = "ix://acme/orders/Order";
const SUB_NODE: &str = "ix://acme/orders/Sub";
const LEFT_NODE: &str = "ix://acme/orders/Left";
const RIGHT_NODE: &str = "ix://acme/orders/Right";
const BOTH_NODE: &str = "ix://acme/orders/Both";
const ACCOUNT_NODE: &str = "ix://acme/orders/Account";
const ADDRESS_NODE: &str = "ix://acme/orders/Address";
const STREET_TEXT_NODE: &str = "ix://acme/orders/StreetText";
const NATIVE_INTEGER: &str = "ix://filament/native/Integer";

/// A member slot of type `type_ref` with the multiplicity `[1, 1]`.
fn slot(type_ref: &str) -> Value {
    json!({"typeRef": type_ref,
        "multiplicity": {"lower": 1, "upper": 1, "ordered": false, "unique": true}})
}

fn named_slot(type_ref: &str, name: &str) -> Value {
    let mut value = slot(type_ref);
    value["name"] = json!(name);
    value["presence"] = json!("required");
    value
}

fn domain_field(owner: &str, name: &str) -> Value {
    json!({
        "identity": format!("{owner}/{name}"), "name": name, "typeRef": NATIVE_INTEGER,
        "presence": "required", "nullable": false, "defaultKind": "none",
        "multiplicity": {"lower": 1, "upper": 1, "ordered": false, "unique": true},
    })
}

fn domain_type(node: &str, supertypes: &[&str], fields: Vec<Value>, operations: Value) -> Value {
    json!({
        "identity": node, "displayName": node,
        "kind": {"module": ORDERS, "name": "entity"},
        "roles": [], "constraints": [], "extensions": [], "unknownPolicy": "reject",
        "supertypes": supertypes, "fields": fields, "operations": operations,
    })
}

/// `Order { total; scaled(Integer): Integer; reset() }`, `Sub: Order`, and
/// `Both: Left, Right` where `Left` and `Right` each declare `shared`.
fn orders_document() -> Value {
    json!({
        "contractVersion": "2.0.0",
        "package": {"identity": ORDERS, "version": ORDERS_VERSION},
        "constructs": [{
            "kind": {"module": ORDERS, "name": "entity"},
            "construct": {"meaning": "filament.meaning.model.object-type/v1"},
        }],
        "types": [
            domain_type(ORDER_NODE, &[], vec![domain_field(ORDER_NODE, "total")], json!([
                {"identity": format!("{ORDER_NODE}/scaled"), "name": "scaled",
                    "params": [named_slot(NATIVE_INTEGER, "n")],
                 "returns": slot(NATIVE_INTEGER)},
                {"identity": format!("{ORDER_NODE}/reset"), "name": "reset", "params": []},
            ])),
            domain_type(SUB_NODE, &[ORDER_NODE], vec![], json!([])),
            domain_type(LEFT_NODE, &[], vec![domain_field(LEFT_NODE, "shared")], json!([])),
            domain_type(RIGHT_NODE, &[], vec![domain_field(RIGHT_NODE, "shared")], json!([])),
            domain_type(BOTH_NODE, &[LEFT_NODE, RIGHT_NODE], vec![], json!([])),
        ],
    })
}

/// A selected object with a record-valued field, and the record's own field.
fn records_document() -> Value {
    let mut document = orders_document();
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind": {"module": ORDERS, "name": "record"},
            "construct": {"meaning": "filament.meaning.model.record-value-type/v1"},
        }));
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind": {"module": ORDERS, "name": "text"},
            "construct": {"meaning": "filament.meaning.model.value-type/v1"},
        }));
    let mut street = domain_field(ADDRESS_NODE, "street");
    street["typeRef"] = json!(STREET_TEXT_NODE);
    let mut address = domain_type(ADDRESS_NODE, &[], vec![street], json!([]));
    address["kind"]["name"] = json!("record");
    let mut text_type = domain_type(STREET_TEXT_NODE, &[], vec![], json!([]));
    text_type["kind"]["name"] = json!("text");
    text_type["scalar"] = json!("text");
    text_type["constraints"] = json!([
        {"keyword": "min", "operands": {"value": 1}},
        {"keyword": "max", "operands": {"value": 80}},
        {"keyword": "profile", "operands": {"value": "unicode-scalars"}},
    ]);
    let mut account = domain_type(
        ACCOUNT_NODE,
        &[],
        vec![domain_field(ACCOUNT_NODE, "address")],
        json!([]),
    );
    account["fields"][0]["typeRef"] = json!(ADDRESS_NODE);
    document["types"]
        .as_array_mut()
        .expect("types")
        .extend([account, address]);
    document["types"]
        .as_array_mut()
        .expect("types")
        .push(text_type);
    document
}

fn record_key() -> String {
    record_key_for(ADDRESS_NODE)
}

fn record_key_for(node: &str) -> String {
    format!("model:record_value_type:{ORDERS}:{node}")
}

fn record_package() -> Value {
    let mut package = ModelPackage::new().value;
    let account = model_key(ACCOUNT_NODE);
    let address = record_key();
    for (key, form, owner) in [
        (&account, "object_type", ACCOUNT_NODE),
        (&address, "record_value_type", ADDRESS_NODE),
    ] {
        let mut node = plain(
            key,
            "model",
            form,
            key,
            &[],
            "type",
            json!({"term": "aggregate", "members": []}),
        );
        node["owner"] = json!({"kind": "model", "identity": ORDERS, "node": owner});
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(node);
    }
    let frame = position(&package, "state", "frame");
    let mut entries = vec![field(&account, "address"), field(&address, "street")];
    entries.sort_by(|a, b| id_order(&a["declaration"], &b["declaration"]));
    package["semantic_graph"]["nodes"][frame]["body"]["modifies"] = json!(entries);
    let mut deps = package["semantic_graph"]["nodes"][frame]["dependencies"]
        .as_array()
        .expect("deps")
        .clone();
    deps.extend([node_id(&account), node_id(&address)]);
    deps.sort_by(id_order);
    package["semantic_graph"]["nodes"][frame]["dependencies"] = json!(deps);
    let evidence_rows = relation_evidence_positions(&package);
    settle(&mut package);
    rekey_relation_evidence(&mut package, evidence_rows);
    refresh_relation_operation_contract_records(&mut package);
    package
}

fn read_record_package(package: &Value, document: &Value, work: u64) -> CheckedPackageV2ReadResult {
    let evidence = evidence_with_document(package, ORDERS, document);
    let mut limits = CheckedPackageReadLimits::bounded();
    limits.work = work;
    crate::read_and_account(&canonical(package), limits, &evidence)
}

/// The object field and the record's own field resolve against separate
/// selected owners. Replacing only the record name reaches the frame step.
#[trace("TC-056", "FR-040-AC-14")]
#[test]
fn tc_056_selected_record_frame_fields_resolve_their_own_names() {
    let package = record_package();
    let document = records_document();
    let admitted = match read_record_package(
        &package,
        &document,
        CheckedPackageReadLimits::bounded().work,
    ) {
        CheckedPackageV2ReadResult::Admitted(admitted) => admitted,
        other => panic!("selected record frame must admit: {other:?}"),
    };
    let account = node_id(&model_key(ACCOUNT_NODE));
    let fields = admitted
        .model_object_fields(&serde_json::from_value(account).expect("node id"))
        .expect("selected Account fields");
    assert!(matches!(
        fields.field("address").and_then(|field| field.member_type()),
        Some(CheckedMemberType::Record(target))
            if serde_json::to_value(target).expect("record identity") == node_id(&record_key())
    ));
    let mut ghost = package.clone();
    let frame = position(&ghost, "state", "frame");
    let entries = ghost["semantic_graph"]["nodes"][frame]["body"]["modifies"]
        .as_array_mut()
        .expect("modifies");
    let index = entries
        .iter()
        .position(|entry| entry["declaration"] == node_id(&record_key()))
        .expect("record entry");
    entries[index]["name"] = json!("ghost");
    settle(&mut ghost);
    refresh_relation_operation_contract_records(&mut ghost);
    match read_record_package(&ghost, &document, CheckedPackageReadLimits::bounded().work) {
        CheckedPackageV2ReadResult::Refused(refusal) => assert_eq!(
            (
                refusal.code,
                refusal.cause,
                refusal.loci[0].path.as_ref().map(|p| p.as_str())
            ),
            (
                Code::MissingDeclaration,
                Some(Cause::MissingName),
                Some(format!("/semantic_graph/nodes/{frame}/body/modifies/{index}").as_str())
            )
        ),
        other => panic!("unknown record field must refuse: {other:?}"),
    }
    let mut operation_name = package.clone();
    operation_name["semantic_graph"]["nodes"][frame]["body"]["modifies"][index]["name"] =
        json!("scaled");
    settle(&mut operation_name);
    refresh_relation_operation_contract_records(&mut operation_name);
    match read_record_package(
        &operation_name,
        &document,
        CheckedPackageReadLimits::bounded().work,
    ) {
        CheckedPackageV2ReadResult::Refused(refusal) => assert_eq!(
            (
                refusal.code,
                refusal.cause,
                refusal.loci[0].path.as_ref().map(|path| path.as_str())
            ),
            (
                Code::MissingDeclaration,
                Some(Cause::MissingName),
                Some(format!("/semantic_graph/nodes/{frame}/body/modifies/{index}").as_str())
            )
        ),
        other => panic!("an operation name cannot resolve as a record field: {other:?}"),
    }
}

/// An inherited collision remains ambiguous when the declaring frame owner
/// is a selected record; an unrelated object field cannot resolve it.
#[trace("TC-056", "FR-040-AC-14", "FR-040-AC-15")]
#[test]
fn tc_056_selected_record_frame_field_keeps_inherited_ambiguity() {
    let left = "ix://acme/orders/RecordLeft";
    let right = "ix://acme/orders/RecordRight";
    let both = "ix://acme/orders/RecordBoth";
    let mut document = records_document();
    for (node, supertypes, fields) in [
        (left, vec![], vec![domain_field(left, "shared")]),
        (right, vec![], vec![domain_field(right, "shared")]),
        (both, vec![left, right], vec![]),
    ] {
        let mut record = domain_type(node, &supertypes, fields, json!([]));
        record["kind"]["name"] = json!("record");
        document["types"]
            .as_array_mut()
            .expect("types")
            .push(record);
    }
    let mut package = record_package();
    let key = record_key_for(both);
    let mut owner = plain(
        &key,
        "model",
        "record_value_type",
        &key,
        &[],
        "type",
        json!({"term": "aggregate", "members": []}),
    );
    owner["owner"] = json!({"kind": "model", "identity": ORDERS, "node": both});
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(owner);
    let frame = position(&package, "state", "frame");
    let entries = package["semantic_graph"]["nodes"][frame]["body"]["modifies"]
        .as_array_mut()
        .expect("modifies");
    entries.push(field(&key, "shared"));
    entries.sort_by(|a, b| id_order(&a["declaration"], &b["declaration"]));
    let at = entries
        .iter()
        .position(|entry| entry["declaration"] == node_id(&key))
        .expect("ambiguous record entry");
    let deps = package["semantic_graph"]["nodes"][frame]["dependencies"]
        .as_array_mut()
        .expect("dependencies");
    deps.push(node_id(&key));
    deps.sort_by(id_order);
    settle(&mut package);
    match read_record_package(
        &package,
        &document,
        CheckedPackageReadLimits::bounded().work,
    ) {
        CheckedPackageV2ReadResult::Refused(refusal) => assert_eq!(
            (
                refusal.code,
                refusal.cause,
                refusal.loci[0].path.as_ref().map(|path| path.as_str())
            ),
            (
                Code::AmbiguousDeclaration,
                Some(Cause::AmbiguousName),
                Some(format!("/semantic_graph/nodes/{frame}/body/modifies/{at}").as_str())
            )
        ),
        other => panic!("record inherited ambiguity must refuse: {other:?}"),
    }
}

/// The whole reader admits at its exact work budget and returns typed
/// incomplete at the next lower budget. Its last charge is a later state
/// clause target; the selected-row charges are asserted beside the tables.
#[trace("TC-056", "FR-040-AC-16")]
#[test]
fn tc_056_selected_record_fields_obey_exact_work_limit() {
    let package = record_package();
    let document = records_document();
    let read = |work| read_record_package(&package, &document, work);
    let (mut low, mut high) = (0, CheckedPackageReadLimits::bounded().work);
    assert!(matches!(
        read(high),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    while low < high {
        let middle = low + (high - low) / 2;
        match read(middle) {
            CheckedPackageV2ReadResult::Admitted(_) => high = middle,
            CheckedPackageV2ReadResult::Incomplete(_) => low = middle + 1,
            other => panic!("expected admission or incomplete: {other:?}"),
        }
    }
    assert!(matches!(read(low), CheckedPackageV2ReadResult::Admitted(_)));
    match read(low - 1) {
        CheckedPackageV2ReadResult::Incomplete(record) => {
            assert_eq!(
                record.limit_kind,
                filament_contract_model::CheckedPackageLimit::Work
            );
            assert_eq!(
                record.path.as_ref().map(|path| path.as_str()),
                Some("/semantic_graph/nodes/25/owner")
            );
        }
        other => panic!("one unit below exact must be incomplete: {other:?}"),
    }
}

/// A record name defect is a frame meaning defect, before frame ordering;
/// a broken selected owner is decided before any frame entry.
#[trace("TC-056", "FR-040-AC-16")]
#[test]
fn tc_056_record_field_defects_keep_reader_precedence() {
    let document = records_document();
    let mut package = record_package();
    let frame = position(&package, "state", "frame");
    let entries = package["semantic_graph"]["nodes"][frame]["body"]["modifies"]
        .as_array_mut()
        .expect("modifies");
    let record = entries
        .iter()
        .position(|entry| entry["declaration"] == node_id(&record_key()))
        .expect("record entry");
    entries[record]["name"] = json!("ghost");
    entries.reverse();
    let reversed = entries.len() - 1 - record;
    settle(&mut package);
    match read_record_package(
        &package,
        &document,
        CheckedPackageReadLimits::bounded().work,
    ) {
        CheckedPackageV2ReadResult::Refused(refusal) => assert_eq!(
            (
                refusal.code,
                refusal.cause,
                refusal.loci[0].path.as_ref().map(|path| path.as_str())
            ),
            (
                Code::MissingDeclaration,
                Some(Cause::MissingName),
                Some(format!("/semantic_graph/nodes/{frame}/body/modifies/{reversed}").as_str())
            )
        ),
        other => panic!("record meaning defect must win: {other:?}"),
    }
    let record_node = nodes(&package)
        .iter()
        .position(|node| node["node_id"] == node_id(&record_key()))
        .expect("selected record node");
    package["semantic_graph"]["nodes"][record_node]["owner"]["identity"] = json!(OTHER_PACKAGE);
    // Keep the old key deliberately: the owner/key join must be checked before
    // the later frame name defect.
    refresh_identity(&mut package);
    match read_record_package(
        &package,
        &document,
        CheckedPackageReadLimits::bounded().work,
    ) {
        CheckedPackageV2ReadResult::Refused(refusal) => {
            assert_eq!(refusal.code, Code::MissingDeclaration);
            assert_eq!(refusal.cause, Some(Cause::MissingSelection));
            assert_eq!(
                refusal.loci[0].path.as_ref().map(|path| path.as_str()),
                Some(format!("/semantic_graph/nodes/{record_node}/node_id").as_str())
            );
        }
        other => panic!("owner join must precede frame: {other:?}"),
    }
    let mut stale = record_package();
    let stale_frame = position(&stale, "state", "frame");
    let stale_entry = stale["semantic_graph"]["nodes"][stale_frame]["body"]["modifies"]
        .as_array()
        .expect("modifies")
        .iter()
        .position(|entry| entry["declaration"] == node_id(&record_key()))
        .expect("record entry");
    stale["semantic_graph"]["nodes"][stale_frame]["body"]["modifies"][stale_entry]["name"] =
        json!("ghost");
    refresh_identity(&mut stale);
    match read_record_package(&stale, &document, CheckedPackageReadLimits::bounded().work) {
        CheckedPackageV2ReadResult::Refused(refusal) => assert_eq!(
            (
                refusal.code,
                refusal.cause,
                refusal.loci[0].path.as_ref().map(|path| path.as_str())
            ),
            (
                Code::MissingDeclaration,
                Some(Cause::MissingName),
                Some(
                    format!("/semantic_graph/nodes/{stale_frame}/body/modifies/{stale_entry}")
                        .as_str()
                )
            )
        ),
        other => panic!("record field name must refuse at its entry: {other:?}"),
    }
}

/// A name defect in each of two frames is reported from the lower-key frame,
/// even when the other frame occurs first in the graph array.
#[trace("TC-056", "FR-040-AC-16")]
#[test]
fn tc_056_record_name_defects_follow_frame_node_key_order() {
    let document = records_document();
    let mut package = record_package();
    let frame = position(&package, "state", "frame");
    let mut other_frame = package["semantic_graph"]["nodes"][frame].clone();
    let entry = |frame: &Value| {
        frame["body"]["modifies"]
            .as_array()
            .expect("modifies")
            .iter()
            .position(|entry| entry["declaration"] == node_id(&record_key()))
            .expect("record field entry")
    };
    let first_entry = entry(&other_frame);
    package["semantic_graph"]["nodes"][frame]["body"]["modifies"][first_entry]["name"] =
        json!("ghost_first");
    other_frame["body"]["modifies"][first_entry]["name"] = json!("ghost_second");
    other_frame["node_id"] = node_id(&"e".repeat(64));
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(other_frame);
    settle(&mut package);
    let frames: Vec<(usize, &Value)> = nodes(&package)
        .iter()
        .enumerate()
        .filter(|(_, node)| node["node_tag"] == "state" && node["semantic_form"] == "frame")
        .collect();
    assert_eq!(frames.len(), 2);
    let (earlier, _) = frames
        .into_iter()
        .min_by_key(|(_, node)| node["node_id"]["path"][0].as_str().expect("frame key"))
        .expect("the lower-key frame");
    match read_record_package(
        &package,
        &document,
        CheckedPackageReadLimits::bounded().work,
    ) {
        CheckedPackageV2ReadResult::Refused(refusal) => assert_eq!(
            (
                refusal.code,
                refusal.cause,
                refusal.loci[0].path.as_ref().map(|path| path.as_str())
            ),
            (
                Code::MissingDeclaration,
                Some(Cause::MissingName),
                Some(
                    format!("/semantic_graph/nodes/{earlier}/body/modifies/{first_entry}").as_str()
                )
            )
        ),
        other => panic!("the lower-key frame's record name must refuse: {other:?}"),
    }
}

/// The model declaration node key of `node` owned by the domain package
/// `identity`. The owner is content-only: it carries no package version.
fn model_key_in(identity: &str, node: &str) -> String {
    format!("model:object_type:{identity}:{node}")
}

/// The model declaration node key of `node` owned by the selected `acme/orders`.
fn model_key(node: &str) -> String {
    model_key_in(ORDERS, node)
}

/// The key of `ORDER_NODE` owned by a domain package the lock does not select.
fn unselected_key() -> String {
    model_key_in(OTHER_PACKAGE, ORDER_NODE)
}

/// Reads `value` with [`orders_document`] supplied under its identity.
fn read_model(value: &Value) -> CheckedPackageV2ReadResult {
    read_model_with_work(value, CheckedPackageReadLimits::bounded().work)
}

fn read_model_with_work(value: &Value, work: u64) -> CheckedPackageV2ReadResult {
    let document = orders_document();
    let evidence = evidence_with_document(value, ORDERS, &document);
    let mut limits = CheckedPackageReadLimits::bounded();
    limits.work = work;
    crate::read_and_account(&canonical(value), limits, &evidence)
}

fn model_admits(case: &str, value: &Value) {
    match read_model(value) {
        CheckedPackageV2ReadResult::Admitted(_) => {}
        other => panic!("{case}: expected admission, read {other:?}"),
    }
}

/// Asserts the refusal's code, cause and pointer.
fn model_expect(
    case: &str,
    value: &Value,
    code: Code,
    cause: Cause,
    path: &str,
) -> CheckedPackageRefusal {
    let refusal = match read_model(value) {
        CheckedPackageV2ReadResult::Refused(refusal) => refusal,
        other => panic!("{case}: expected a refusal, read {other:?}"),
    };
    assert_eq!(
        (
            refusal.code,
            refusal.cause,
            refusal.loci[0].path.as_ref().map(|path| path.as_str())
        ),
        (code, Some(cause), Some(path)),
        "{case}: {refusal:?}"
    );
    refusal
}

/// [`StatePackage`] over the selected `Order`: its frame and anchor bind
/// `Order` and `scaled`, `self` is a `Reference<Order>`, and a precondition
/// `[self, n]` and a postcondition `[self, result, n]` bind the anchor.
struct ModelPackage {
    value: Value,
}

const MODEL_INTEGER_PARAMETER: &str =
    "c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4";
const MODEL_RESULT_PARAMETER: &str =
    "c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5";
const MODEL_TEXT_PARAMETER: &str =
    "c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6";

fn model_parameter(key: &str, name: &str, level: &str, ty: &str) -> Value {
    plain(
        key,
        "value",
        "parameter",
        ty,
        &[],
        "expression",
        json!({"term": "aggregate", "members": [
            binding("name", text(name)),
            binding("level", json!({"term": "literal", "type": node_id(INTEGER),
                "value_kind": "integer", "value": level})),
        ]}),
    )
}

impl ModelPackage {
    fn new() -> Self {
        let order = model_key(ORDER_NODE);
        // Selected model slots name the exact derived Integer identity.
        let mut state = StatePackage::new();
        let frame = state.at("state", "frame");
        let frame_key = state.digest(frame);
        let value = &mut state.value;
        select_model(value, ORDERS);
        let empty = || json!({"term": "aggregate", "members": []});
        let mut added = Vec::new();
        for declared in [ORDER_NODE, SUB_NODE, LEFT_NODE, RIGHT_NODE, BOTH_NODE] {
            let key = model_key(declared);
            let mut node = plain(&key, "model", "object_type", &key, &[], "type", empty());
            node["owner"] = json!({"kind": "model", "identity": ORDERS, "node": declared});
            added.push(node);
        }
        added.push(plain(
            "model-scalar:integer",
            "scalar_type",
            "integer",
            "model-scalar:integer",
            &[],
            "type",
            json!({"term": "aggregate", "members": []}),
        ));
        added.push(model_parameter(
            MODEL_INTEGER_PARAMETER,
            "n",
            "1",
            "model-scalar:integer",
        ));
        added.push(model_parameter(
            MODEL_RESULT_PARAMETER,
            "result",
            "1",
            "model-scalar:integer",
        ));
        added.push(model_parameter(MODEL_TEXT_PARAMETER, "t", "1", text_key()));
        added.push(clause_node(
            "postcondition",
            &[self_key(), MODEL_RESULT_PARAMETER, MODEL_INTEGER_PARAMETER],
            anchor_key(),
        ));
        let graph_nodes = value["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes");
        for node in graph_nodes.iter_mut() {
            let key = node["node_id"]["path"][0].as_str().expect("key").to_owned();
            if key == reference_key(object_key()) {
                node["dependencies"] = json!([node_id(&order)]);
                node["body"] = json!({"term": "aggregate", "members": [reference(&order)]});
            } else if key == frame_key {
                node["semantic_type"] = node_id(&order);
                let mut deps = node["dependencies"].as_array().expect("deps").clone();
                deps.push(node_id(&order));
                deps.sort_by(id_order);
                node["dependencies"] = Value::Array(deps);
            } else if key == anchor_key() {
                let mut deps = [order.clone(), frame_key.clone()];
                deps.sort();
                node["semantic_type"] = node_id(&order);
                node["dependencies"] = json!(deps.iter().map(|d| node_id(d)).collect::<Vec<_>>());
                node["body"] = anchor_body(&order, text("scaled"), &frame_key);
            } else if node["body"]["operation"]["member"]["clause"] == "invariant" {
                *node = clause_node("invariant", &[self_key()], &order);
            } else if node["body"]["operation"]["member"]["clause"] == "precondition" {
                *node = clause_node(
                    "precondition",
                    &[self_key(), MODEL_INTEGER_PARAMETER],
                    anchor_key(),
                );
            }
        }
        graph_nodes.extend(added);
        // The `Reference` node now names the selected object type, so its
        // derived key changes with its body.
        rename_node(
            &mut state.value,
            &reference_key(object_key()),
            &reference_key(&order),
        );
        settle_state_clause_fixture(&mut state.value);
        let postcondition = nodes(&state.value)
            .iter()
            .find(|node| {
                node["semantic_form"] == "state_clause"
                    && node["body"]["operation"]["member"]["clause"] == "postcondition"
            })
            .expect("local postcondition")["node_id"]
            .clone();
        add_empty_clause_population_bounds(&mut state.value, &postcondition);
        add_local_state_operation_contract_records(&mut state.value);
        Self { value: state.value }
    }

    fn position_of(&self, key: &str) -> usize {
        nodes(&self.value)
            .iter()
            .position(|node| node["node_id"] == node_id(key))
            .unwrap_or_else(|| panic!("node {key}"))
    }

    fn frame(&self) -> usize {
        position(&self.value, "state", "frame")
    }

    fn parameter_key(&self, name: &str) -> String {
        nodes(&self.value)
            .iter()
            .find(|node| {
                node["semantic_form"] == "parameter"
                    && node["body"]["members"][0]["value"]["value"] == name
            })
            .and_then(|node| node["node_id"]["path"][0].as_str())
            .unwrap_or_else(|| panic!("parameter {name}"))
            .to_owned()
    }

    fn with_unselected_owner(mut self) -> Self {
        let key = unselected_key();
        let mut node = plain(
            &key,
            "model",
            "object_type",
            &key,
            &[],
            "type",
            json!({"term": "aggregate", "members": []}),
        );
        node["owner"] = json!({"kind": "model", "identity": OTHER_PACKAGE, "node": ORDER_NODE});
        self.value["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(node);
        rebuild_source_map(&mut self.value);
        refresh_identity(&mut self.value);
        self
    }

    /// Edits the node at `position`, then re-keys and re-derives identity.
    fn edit(mut self, position: usize, edit: impl FnOnce(&mut Value)) -> Self {
        edit(&mut self.value["semantic_graph"]["nodes"][position]);
        settle_state_clause_fixture(&mut self.value);
        self
    }

    /// Replaces the frame's `modifies` with one field entry of `declaring`,
    /// which joins the frame's dependencies.
    fn modifying(self, declaring: &str, name: &str) -> Self {
        let frame = self.frame();
        let declaring = declaring.to_owned();
        let name = name.to_owned();
        self.edit(frame, move |node| {
            node["body"]["modifies"] = json!([field(&declaring, &name)]);
            let mut deps = node["dependencies"].as_array().expect("deps").clone();
            if !deps.contains(&node_id(&declaring)) {
                deps.push(node_id(&declaring));
            }
            deps.sort_by(id_order);
            node["dependencies"] = Value::Array(deps);
        })
    }
}

/// ACs: FR-040-AC-27, FR-040-AC-29, FR-040-AC-30
#[trace("TC-056", "FR-040-AC-27", "FR-040-AC-29", "FR-040-AC-30")]
#[test]
fn tc_056_scoped_deletes_check_resolved_operation_after_frame_step() {
    let base = ModelPackage::new();
    let frame = base.frame();
    for name in ["n", "missing"] {
        let package = ModelPackage::new().edit(frame, |node| {
            node["body"]["deletes_scoped"] = json!([{"kind": "parameter", "name": name}]);
        });
        let refusal = model_expect(
            name,
            &package.value,
            Code::MissingDeclaration,
            Cause::MissingName,
            &format!("/semantic_graph/nodes/{frame}"),
        );
        assert_eq!(
            refusal
                .locus
                .as_ref()
                .map(|id| serde_json::to_value(id).expect("frame identity")),
            Some(nodes(&package.value)[frame]["node_id"].clone()),
            "{name}: frame-node locus"
        );
    }
    let package = ModelPackage::new().edit(frame, |node| {
        node["body"]["deletes_scoped"] = json!([{"kind": "parameter", "name": "missing"}]);
        node["body"]["modifies"] = json!([field(object_key(), "missing")]);
    });
    model_expect(
        "frame defect first",
        &package.value,
        Code::MissingDeclaration,
        Cause::MissingName,
        &format!("/semantic_graph/nodes/{frame}/body/modifies/0"),
    );
    let mut state = StatePackage::new();
    let object = state.at("model", "object_type");
    state.value["semantic_graph"]["nodes"][object]["owner"] = source_owner(&fixture_source());
    state.value["semantic_graph"]["nodes"][object]["declaration"] =
        json!({"qualified_name": ["Account"]});
    state.value["semantic_graph"]["nodes"][object]["occurrences"] =
        json!([{"role": "declaration", "ordinal": 0}]);
    select_other_protocol_owner(&mut state.value);
    settle(&mut state.value);
    let frame = position(&state.value, "state", "frame");
    let mut package = state.edit(frame, |node| {
        node["body"]["deletes_scoped"] = json!([{"kind": "parameter", "name": "missing"}]);
    });
    add_local_state_operation_contract_records(&mut package.value);
    admits(&package.value);
}

#[trace("TC-056", "FR-040-AC-27")]
#[test]
fn tc_056_scoped_delete_parameter_scan_charges_validation_work() {
    let frame = ModelPackage::new().frame();
    let parameter = ModelPackage::new().edit(frame, |node| {
        node["body"]["deletes_scoped"] = json!([{"kind": "parameter", "name": "n"}]);
    });
    let (mut low, mut high) = (0, CheckedPackageReadLimits::bounded().work);
    while low < high {
        let middle = low + (high - low) / 2;
        match read_model_with_work(&parameter.value, middle) {
            CheckedPackageV2ReadResult::Incomplete(_) => low = middle + 1,
            CheckedPackageV2ReadResult::Refused(refusal)
                if refusal.code == Code::MissingDeclaration
                    && refusal.cause == Some(Cause::MissingName) =>
            {
                high = middle;
            }
            other => panic!("expected a work limit or missing name: {other:?}"),
        }
    }
    let incomplete = match read_model_with_work(&parameter.value, low - 1) {
        CheckedPackageV2ReadResult::Incomplete(incomplete) => incomplete,
        other => panic!("expected work limit at scoped parameter scan, got {other:?}"),
    };
    assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
    assert_eq!(incomplete.consumed, low);
    assert_eq!(
        incomplete.path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{frame}/body").as_str())
    );
    let refusal = match read_model_with_work(&parameter.value, low) {
        CheckedPackageV2ReadResult::Refused(refusal) => refusal,
        other => panic!("expected missing-name after paying for scan, got {other:?}"),
    };
    assert_eq!(refusal.code, Code::MissingDeclaration);
    assert_eq!(refusal.cause, Some(Cause::MissingName));
}

impl ModelPackage {
    /// Binds the anchor, and the frame it names, to `context` and `operation`.
    fn anchored(self, context: &str, operation: &str) -> Self {
        let frame = self.frame();
        let anchor = position(&self.value, "state", "operation_anchor");
        let context = context.to_owned();
        let with_context = context.clone();
        let operation = operation.to_owned();
        let package = self.edit(frame, move |node| {
            node["semantic_type"] = node_id(&with_context);
            let mut deps = node["dependencies"].as_array().expect("deps").clone();
            if !deps.contains(&node_id(&with_context)) {
                deps.push(node_id(&with_context));
            }
            deps.sort_by(id_order);
            node["dependencies"] = Value::Array(deps);
        });
        let frame_key = digest(&package.value, frame);
        package.edit(anchor, move |node| {
            let mut deps = [context.clone(), frame_key.clone()];
            deps.sort();
            node["semantic_type"] = node_id(&context);
            node["dependencies"] = json!(deps.iter().map(|d| node_id(d)).collect::<Vec<_>>());
            node["body"] = anchor_body(&context, text(&operation), &frame_key);
        })
    }

    /// Replaces the parameters of the clause of kind `clause`.
    fn binding(self, clause: &str, parameters: &[&str]) -> Self {
        let clause_position = nodes(&self.value)
            .iter()
            .position(|node| node["body"]["operation"]["member"]["clause"] == clause)
            .unwrap_or_else(|| panic!("a {clause}"));
        let anchor = digest(
            &self.value,
            position(&self.value, "state", "operation_anchor"),
        );
        let replacement = clause_node(clause, parameters, &anchor);
        self.edit(clause_position, move |node| *node = replacement)
    }
}

/// ACs: FR-040-AC-3
#[trace("TC-056", "FR-040-AC-3")]
#[test]
fn tc_056_a_field_entry_resolves_among_the_selected_object_types_fields() {
    let order = model_key(ORDER_NODE);
    let sub = model_key(SUB_NODE);
    let both = model_key(BOTH_NODE);
    let unselected = unselected_key();
    model_admits("the base package", &ModelPackage::new().value);
    model_admits(
        "an own field",
        &ModelPackage::new().modifying(&order, "total").value,
    );
    model_admits(
        "an inherited field",
        &ModelPackage::new().modifying(&sub, "total").value,
    );
    for (case, declaring, name, code, cause) in [
        (
            "an undeclared name",
            &order,
            "missing",
            Code::MissingDeclaration,
            Cause::MissingName,
        ),
        (
            "an operation's name",
            &order,
            "scaled",
            Code::MissingDeclaration,
            Cause::MissingName,
        ),
        (
            "a name two supertypes expose",
            &both,
            "shared",
            Code::AmbiguousDeclaration,
            Cause::AmbiguousName,
        ),
    ] {
        let package = ModelPackage::new().modifying(declaring, name);
        let frame = package.frame();
        model_expect(
            case,
            &package.value,
            code,
            cause,
            &format!("/semantic_graph/nodes/{frame}/body/modifies/0"),
        );
    }
    // FR-038-AC-155: every owner joins before frame entry resolution.
    let package = ModelPackage::new()
        .with_unselected_owner()
        .modifying(&unselected, "total");
    let owner = package.position_of(&unselected);
    model_expect(
        "another domain package",
        &package.value,
        Code::MissingDeclaration,
        Cause::MissingSelection,
        &format!("/semantic_graph/nodes/{owner}/node_id"),
    );
}

/// A frame entry naming an inherited field is charged for the selected
/// subtype's whole field table by the package reader. `Sub` has two effective
/// fields here and `Order` has one. The subtype variant adds one graph
/// dependency edge as well; after that edge's unit is subtracted, its
/// admission budget differs by one field-table entry.
#[trace("TC-227", "FR-038-AC-144")]
#[test]
fn tc_227_a_frame_field_entry_charges_its_effective_table_end_to_end() {
    let mut document = orders_document();
    document["types"][1]["fields"] = json!([domain_field(SUB_NODE, "extra")]);
    let smallest = |declaring: &str| {
        let mut value = ModelPackage::new().modifying(declaring, "total").value;
        let frame = position(&value, "state", "frame");
        let dependencies = value["semantic_graph"]["nodes"][frame]["dependencies"]
            .as_array()
            .expect("frame dependencies")
            .len();
        settle_state_clause_fixture(&mut value);
        let evidence = evidence_with_document(&value, ORDERS, &document);
        let read = |work| {
            let mut limits = CheckedPackageReadLimits::bounded();
            limits.work = work;
            crate::read_and_account(&canonical(&value), limits, &evidence)
        };
        let (mut low, mut high) = (0, CheckedPackageReadLimits::bounded().work);
        assert!(matches!(
            read(high),
            CheckedPackageV2ReadResult::Admitted(_)
        ));
        while low < high {
            let middle = low + (high - low) / 2;
            match read(middle) {
                CheckedPackageV2ReadResult::Admitted(_) => high = middle,
                CheckedPackageV2ReadResult::Incomplete(_) => low = middle + 1,
                other => panic!("expected admission or work limit, got {other:?}"),
            }
        }
        assert!(matches!(
            read(low - 1),
            CheckedPackageV2ReadResult::Incomplete(_)
        ));
        (low, dependencies)
    };
    let (sub_work, sub_edges) = smallest(&model_key(SUB_NODE));
    let (order_work, order_edges) = smallest(&model_key(ORDER_NODE));
    assert_eq!(sub_edges, order_edges + 1);
    assert_eq!(sub_work - order_work - 1, 1, "one extra table entry");
}

/// ACs: FR-040-AC-7
#[trace("TC-056", "FR-040-AC-7")]
#[test]
fn tc_056_an_anchor_operation_resolves_to_one_its_context_declares() {
    let order = model_key(ORDER_NODE);
    let sub = model_key(SUB_NODE);
    let unselected = unselected_key();
    model_admits(
        "Order.scaled",
        &ModelPackage::new().anchored(&order, "scaled").value,
    );
    for (case, context, operation, code, cause) in [
        (
            "an undeclared name",
            &order,
            "missing",
            Code::MissingDeclaration,
            Cause::MissingName,
        ),
        (
            "a field's name",
            &order,
            "total",
            Code::MissingDeclaration,
            Cause::MissingName,
        ),
        (
            "an operation the context only inherits",
            &sub,
            "scaled",
            Code::InvalidModelBinding,
            Cause::MalformedDeclaration,
        ),
    ] {
        let package = ModelPackage::new().anchored(context, operation);
        let anchor = position(&package.value, "state", "operation_anchor");
        model_expect(
            case,
            &package.value,
            code,
            cause,
            &format!("/semantic_graph/nodes/{anchor}/body/members/1"),
        );
    }
    // FR-038-AC-155: the unselected owner refuses before anchor lookup.
    let package = ModelPackage::new()
        .with_unselected_owner()
        .anchored(&unselected, "scaled");
    let owner = package.position_of(&unselected);
    model_expect(
        "another domain package",
        &package.value,
        Code::MissingDeclaration,
        Cause::MissingSelection,
        &format!("/semantic_graph/nodes/{owner}/node_id"),
    );
}

/// ACs: FR-040-AC-8, FR-040-AC-9
#[trace("TC-056", "FR-040-AC-8", "FR-040-AC-9")]
#[test]
fn tc_056_a_clause_binds_self_the_result_and_the_operation_parameters() {
    // The base package's precondition `[self, n]` and postcondition
    // `[self, result, n]` over `Order.scaled(n: Integer): Integer` admit.
    model_admits("precondition and postcondition", &ModelPackage::new().value);
    let base = ModelPackage::new();
    let self_key = base.parameter_key("self");
    let integer_parameter = base.parameter_key("n");
    let text_parameter = base.parameter_key("t");
    for (case, clause, parameters) in [
        (
            "a missing operation parameter",
            "precondition",
            vec![self_key.as_str()],
        ),
        (
            "a missing result",
            "postcondition",
            vec![self_key.as_str(), integer_parameter.as_str()],
        ),
        (
            "a parameter of another type",
            "precondition",
            vec![self_key.as_str(), text_parameter.as_str()],
        ),
    ] {
        let package = ModelPackage::new().binding(clause, &parameters);
        let position = nodes(&package.value)
            .iter()
            .position(|node| node["body"]["operation"]["member"]["clause"] == clause)
            .expect("the clause");
        model_expect(
            case,
            &package.value,
            Code::IllTyped,
            Cause::OperatorIneligible,
            &format!("/semantic_graph/nodes/{position}/body/arguments/0"),
        );
    }
}

/// Trace: FR-040-AC-8, FR-040-AC-9, TC-056.
#[trace("TC-056", "FR-040-AC-8", "FR-040-AC-9")]
#[test]
fn tc_056_indexed_parameter_type_binds_a_derived_model_slot() {
    let mut package = ModelPackage::new().value;
    let order = model_key(ORDER_NODE);
    let flat_reference = node_id(&reference_key(&order));
    let derived_reference = structural_id(
        "test/families",
        vec![json!("composite_type"), json!("reference"), node_id(&order)],
        0,
    );
    reassign_node_id(&mut package, &flat_reference, &derived_reference);
    for node in package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("model nodes")
    {
        if node["semantic_form"] == "parameter"
            && matches!(
                node["body"]["members"][0]["value"]["value"].as_str(),
                Some("n" | "result")
            )
        {
            node["semantic_type"] = derived_reference.clone();
        }
    }
    settle_state_clause_fixture(&mut package);

    let mut document = orders_document();
    document["types"][0]["operations"][0]["params"][0]["typeRef"] = json!(ORDER_NODE);
    document["types"][0]["operations"][0]["returns"]["typeRef"] = json!(ORDER_NODE);
    let read = |authored: &Value| {
        let mut wire = authored.clone();
        index_fixture_node_ids(&mut wire);
        crate::read_and_account(
            &canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &evidence_with_document(&wire, ORDERS, &document),
        )
    };
    let admitted = read(&package);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "indexed derived slot must bind: {admitted:?}"
    );

    let precondition = nodes(&package)
        .iter()
        .position(|node| node["body"]["operation"]["member"]["clause"] == "precondition")
        .expect("precondition clause");
    let parameter = nodes(&package)
        .iter()
        .position(|node| {
            node["semantic_form"] == "parameter"
                && node["body"]["members"][0]["value"]["value"] == "n"
        })
        .expect("operation parameter");
    package["semantic_graph"]["nodes"][parameter]["semantic_type"] =
        node_id("model-scalar:integer");
    settle_state_clause_fixture(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("wrong indexed slot type must refuse");
    };
    assert_eq!(refusal.code, Code::IllTyped);
    assert_eq!(refusal.cause, Some(Cause::OperatorIneligible));
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{precondition}/body/arguments/0").as_str())
    );
}

#[trace("FR-038-AC-203", "FR-038-AC-205", "FR-038-AC-207")]
#[test]
fn tc_445_source_declared_operation_input_has_no_selected_model_range() {
    let mut source = StatePackage::new();
    let object = source.at("model", "object_type");
    source.value["semantic_graph"]["nodes"][object]["owner"] = source_owner(&fixture_source());
    source.value["semantic_graph"]["nodes"][object]["declaration"] =
        json!({"qualified_name": ["Account"]});
    source.value["semantic_graph"]["nodes"][object]["occurrences"] =
        json!([{"role": "declaration", "ordinal": 0}]);
    let input = "e1".repeat(32);
    let comparison = "e2".repeat(32);
    source.value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend([
            plain(
                &input,
                "value",
                "parameter",
                INTEGER,
                &[],
                "expression",
                json!({"term": "aggregate", "members": [
                    binding("name", text("delta")),
                    binding("level", json!({"term": "literal", "type": node_id(INTEGER),
                        "value_kind": "integer", "value": "0"})),
                ]}),
            ),
            plain(
                &comparison,
                "expression",
                "binary",
                &boolean(),
                &[&input],
                "expression",
                json!({"term": "application", "operator": "binary",
                    "operation": {"identity": "filament.op.integer.eq", "laws": [],
                        "mode": null, "member": null, "leaves": []},
                    "result_type": node_id(&boolean()),
                    "arguments": [reference(&input),
                        {"term": "literal", "type": node_id(INTEGER),
                            "value_kind": "integer", "value": "0"}]}),
            ),
        ]);
    let pre = source.clause("precondition");
    source.value["semantic_graph"]["nodes"][pre]["body"]["arguments"][0]["members"]
        .as_array_mut()
        .expect("parameter aggregate")
        .push(reference(&input));
    source.value["semantic_graph"]["nodes"][pre]["body"]["arguments"][2] = reference(&comparison);
    select_other_protocol_owner(&mut source.value);
    settle_state_clause_fixture(&mut source.value);
    // A replacement structural key can move an existing dependency in node-id order.
    for node in source.value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
    {
        node["dependencies"]
            .as_array_mut()
            .expect("dependencies")
            .sort_by(id_order);
    }
    settle_state_clause_fixture(&mut source.value);
    add_local_state_operation_contract_records(&mut source.value);
    let admitted = match read(&source.value) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("source-declared input fixture must admit: {other:?}"),
    };
    let clause: CheckedNodeId =
        serde_json::from_value(source.value["semantic_graph"]["nodes"][pre]["node_id"].clone())
            .expect("clause id");
    let node = admitted
        .graph()
        .nodes()
        .find(|node| *node.node_id == clause)
        .map(|node| node.to_owned_wire())
        .expect("admitted clause");
    let claim = node.occurrences.first().expect("authentic claim");
    let refusal = admitted
        .direct_integer_comparison(&clause, claim)
        .expect_err("no selected operation slot bound");
    assert_eq!(refusal.kind, CheckedComparisonRefusal::MissingRange);
    assert_eq!(refusal.path.clone(), CheckedComparisonPath::Operand(0));
    assert_eq!(refusal.clause, clause);
    assert_eq!(&refusal.claim, claim);
}

#[trace("TC-050", "FR-038-AC-6")]
#[test]
fn tc_050_admitted_frame_and_state_clause_nodes_lower_under_a_state_profile() {
    let mut package = StatePackage::new();
    add_local_state_operation_contract_records(&mut package.value);
    let value = package.value.clone();
    let frame = package.at("state", "frame");
    let clauses = [package.clause("invariant"), package.clause("precondition")];
    let admitted = match read(&value) {
        CheckedPackageV2ReadResult::Admitted(admitted) => *admitted,
        other => panic!("expected admission, read {other:?}"),
    };
    let profile = CompleteLoweringProfileV2 {
        reference: filament_contract_model::LoweringProfileRef {
            authority: "filament".into(),
            identity: "complete-v1".into(),
        },
        // Lowering needs every tag in a node's dependency closure supported,
        // so the profile admits each tag the package uses, state included.
        required_source_selections: Vec::new(),
        supported_tags: nodes(&value)
            .iter()
            .map(|node| {
                serde_json::from_value(node["node_tag"].clone()).expect("a checked node tag")
            })
            .collect(),
        require_bounds: false,
        work_limit: u64::MAX,
    };
    let anchor = package.at("state", "operation_anchor");
    let positions = [frame, anchor, clauses[0], clauses[1]];
    let requested = positions
        .iter()
        .map(|&at| typed_node_id(&digest(&value, at)))
        .collect::<Vec<_>>();
    let result = admitted.lower(&requested, &profile);
    assert_eq!(result.records.len(), positions.len());
    for (&at, record) in positions.iter().zip(&result.records) {
        let CompleteLoweringRecordV2::Lowered { node } = record else {
            panic!("node {at} did not lower: {record:?}");
        };
        assert_eq!(node.node_tag, CheckedNodeTag::State);
        assert_eq!(
            serde_json::to_value(&node.node).expect("node"),
            nodes(&value)[at]
        );
    }
}

/// Every applicable clause kind and point pair admits and the public accessor
/// returns the retained variant, including Post on a precondition and Pre on
/// a postcondition.
#[trace("TC-462", "FR-058-AC-8")]
#[test]
fn tc_462_clause_point_applicability_admits_all_eight_pairs() {
    let initialization = json!({"kind": "initialization", "name": "startup"});
    let handler = json!({"kind": "handler", "name": "tick"});
    let pre = json!({"kind": "pre", "operation": "deposit"});
    let post = json!({"kind": "post", "operation": "deposit"});
    let cases = [
        (
            pointed_invariant(initialization.clone()),
            "invariant",
            ExecutionPoint::Initialization {
                name: ExecutionPointName::new("startup").unwrap(),
            },
        ),
        (
            pointed_invariant(handler.clone()),
            "invariant",
            ExecutionPoint::Handler {
                name: ExecutionPointName::new("tick").unwrap(),
            },
        ),
        (
            pointed_constraint(initialization),
            "constraint",
            ExecutionPoint::Initialization {
                name: ExecutionPointName::new("startup").unwrap(),
            },
        ),
        (
            pointed_constraint(handler),
            "constraint",
            ExecutionPoint::Handler {
                name: ExecutionPointName::new("tick").unwrap(),
            },
        ),
        (
            pointed_state_package(Some(pre.clone()), Some(pre.clone())),
            "precondition",
            ExecutionPoint::Pre {
                operation: ExecutionPointName::new("deposit").unwrap(),
            },
        ),
        (
            pointed_state_package(Some(post.clone()), Some(post.clone())),
            "precondition",
            ExecutionPoint::Post {
                operation: ExecutionPointName::new("deposit").unwrap(),
            },
        ),
        (
            with_postcondition(
                pointed_state_package(Some(pre.clone()), Some(pre.clone())),
                Some(pre),
            ),
            "postcondition",
            ExecutionPoint::Pre {
                operation: ExecutionPointName::new("deposit").unwrap(),
            },
        ),
        (
            with_postcondition(
                pointed_state_package(Some(post.clone()), Some(post.clone())),
                Some(post),
            ),
            "postcondition",
            ExecutionPoint::Post {
                operation: ExecutionPointName::new("deposit").unwrap(),
            },
        ),
    ];
    for (source, kind, expected) in cases {
        let position = source.clause(kind);
        let admitted = match read(&source.value) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("{kind} point refused: {other:?}"),
        };
        let clause = &admitted
            .graph()
            .node(position)
            .expect("graph position exists")
            .to_owned_wire();
        let claim = clause.occurrences.first().expect("clause claim");
        assert_eq!(
            admitted.clause_execution_point(&clause.node_id, (&clause.node_id, claim)),
            Ok(expected),
            "{kind} point must retain its exact variant"
        );
    }
}

/// Well-formed inapplicable points refuse at the clause, with no admitted
/// package. Operation anchors remain valid so the clause check is reached.
#[trace("TC-462", "FR-058-AC-8")]
#[test]
fn tc_462_clause_point_applicability_refuses_all_eight_wrong_pairs() {
    let pre = json!({"kind": "pre", "operation": "deposit"});
    let post = json!({"kind": "post", "operation": "deposit"});
    let initialization = json!({"kind": "initialization", "name": "startup"});
    let handler = json!({"kind": "handler", "name": "tick"});
    let cases = [
        (pointed_invariant(pre.clone()), "invariant"),
        (pointed_invariant(post.clone()), "invariant"),
        (pointed_constraint(pre.clone()), "constraint"),
        (pointed_constraint(post.clone()), "constraint"),
        (
            pointed_state_package(Some(pre.clone()), Some(initialization.clone())),
            "precondition",
        ),
        (
            pointed_state_package(Some(pre.clone()), Some(handler.clone())),
            "precondition",
        ),
        (
            with_postcondition(
                pointed_state_package(Some(pre.clone()), Some(pre.clone())),
                Some(initialization),
            ),
            "postcondition",
        ),
        (
            with_postcondition(
                pointed_state_package(Some(post.clone()), Some(post)),
                Some(handler),
            ),
            "postcondition",
        ),
    ];
    for (source, kind) in cases {
        let clause = source.clause(kind);
        expect(
            kind,
            &source.value,
            Code::InvalidModelBinding,
            Some(Cause::MalformedDeclaration),
            &format!("/semantic_graph/nodes/{clause}"),
            Some(&source.digest(clause)),
        );
    }
}

/// The V2 point is returned from the admitted typed clause, including a name
/// that the authored-contract AnchorName grammar does not admit.
#[trace("TC-462", "FR-058-AC-5", "FR-058-AC-9")]
#[test]
fn tc_462_public_accessor_returns_exact_admitted_points_without_source_bytes() {
    fn cg_consumer(
        package: &CheckedPackageV2,
        clause: &CheckedNodeId,
        claim: (&CheckedNodeId, &CheckedOccurrence),
    ) -> Result<ExecutionPoint, CheckedExecutionPointRefusal> {
        package
            .clause_execution_point(clause, claim)
            .map_err(|error| match error.code {
                CheckedExecutionPointRefusal::UnknownClause => error.code,
                CheckedExecutionPointRefusal::NotStateClause => error.code,
                CheckedExecutionPointRefusal::MissingClaimOccurrence => error.code,
                CheckedExecutionPointRefusal::MissingExecutionPoint => error.code,
            })
    }

    let cases = [
        (
            pointed_invariant(json!({"kind": "initialization", "name": "startup"})),
            "invariant",
            ExecutionPoint::Initialization {
                name: ExecutionPointName::new("startup").unwrap(),
            },
        ),
        (
            pointed_constraint(json!({"kind": "handler", "name": "tick now"})),
            "constraint",
            ExecutionPoint::Handler {
                name: ExecutionPointName::new("tick now").unwrap(),
            },
        ),
        (
            pointed_state_package(
                Some(json!({"kind": "pre", "operation": "deposit"})),
                Some(json!({"kind": "pre", "operation": "deposit"})),
            ),
            "precondition",
            ExecutionPoint::Pre {
                operation: ExecutionPointName::new("deposit").unwrap(),
            },
        ),
        (
            pointed_state_package(
                Some(json!({"kind": "post", "operation": "deposit"})),
                Some(json!({"kind": "post", "operation": "deposit"})),
            ),
            "precondition",
            ExecutionPoint::Post {
                operation: ExecutionPointName::new("deposit").unwrap(),
            },
        ),
    ];
    for (source, clause_kind, expected) in cases {
        let position = source.clause(clause_kind);
        let admitted = match read(&source.value) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("pointed package refused: {other:?}"),
        };
        let clause = admitted
            .document_held_id(position)
            .expect("graph node")
            .clone();
        let claim = admitted
            .graph()
            .node(position)
            .expect("graph position exists")
            .occurrences()[0]
            .clone();
        let unchanged = admitted.clone();
        let identity = admitted.name().to_owned();
        drop(source);
        assert_eq!(
            cg_consumer(&admitted, &clause, (&clause, &claim)),
            Ok(expected.clone())
        );
        assert_eq!(
            cg_consumer(&admitted, &clause, (&clause, &claim)),
            Ok(expected.clone())
        );
        assert_eq!(
            cg_consumer(&unchanged, &clause, (&clause, &claim)),
            Ok(expected)
        );
        assert_eq!(admitted, unchanged);
        assert_eq!(admitted.name(), identity);
    }
}

/// Refusals are selected by node, form, authentic claim, then retained point.
#[trace("TC-462", "FR-058-AC-3", "FR-058-AC-4", "FR-058-AC-10")]
#[test]
fn tc_462_public_accessor_refuses_in_closed_precedence_order() {
    let source = pointed_invariant(json!({"kind": "handler", "name": "tick"}));
    let pointed = source.clause("invariant");
    let unpointed = source.clause("precondition");
    let anchor = source.at("state", "operation_anchor");
    let admitted = match read(&source.value) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("pointed package refused: {other:?}"),
    };
    let clause = admitted
        .document_held_id(pointed)
        .expect("graph node")
        .clone();
    let unpointed = admitted
        .document_held_id(unpointed)
        .expect("graph node")
        .clone();
    let anchor = admitted
        .document_held_id(anchor)
        .expect("graph node")
        .clone();
    let claim = admitted
        .graph()
        .node(pointed)
        .expect("graph position exists")
        .occurrences()[0]
        .clone();
    let other_claim = admitted
        .graph()
        .nodes()
        .find(|node| *node.node_id == unpointed)
        .and_then(|node| node.resolved_node().occurrences.first())
        .expect("other clause claim")
        .clone();
    assert_eq!(
        claim, other_claim,
        "colliding role and ordinal are required"
    );
    let wrong_role = CheckedOccurrence {
        role: CheckedOccurrenceRole::Expression,
        ordinal: claim.ordinal,
    };
    let wrong_ordinal = CheckedOccurrence {
        role: CheckedOccurrenceRole::Claim,
        ordinal: claim.ordinal + 1,
    };
    let absent = typed_node_id(&"ee".repeat(32));
    for (selected, owner, occurrence, expected) in [
        (
            &absent,
            &unpointed,
            &wrong_role,
            CheckedExecutionPointRefusal::UnknownClause,
        ),
        (
            &anchor,
            &unpointed,
            &wrong_role,
            CheckedExecutionPointRefusal::NotStateClause,
        ),
        (
            &clause,
            &clause,
            &wrong_role,
            CheckedExecutionPointRefusal::MissingClaimOccurrence,
        ),
        (
            &clause,
            &clause,
            &wrong_ordinal,
            CheckedExecutionPointRefusal::MissingClaimOccurrence,
        ),
        (
            &clause,
            &unpointed,
            &other_claim,
            CheckedExecutionPointRefusal::MissingClaimOccurrence,
        ),
        (
            &unpointed,
            &unpointed,
            &other_claim,
            CheckedExecutionPointRefusal::MissingExecutionPoint,
        ),
    ] {
        let error = admitted
            .clause_execution_point(selected, (owner, occurrence))
            .expect_err("selection must refuse");
        assert_eq!(error.code, expected);
        assert_eq!(&error.clause, selected);
        assert_eq!(&error.claim_owner, owner);
        assert_eq!(&error.claim, occurrence);
    }
    assert_eq!(
        admitted.clause_execution_point(&clause, (&clause, &claim)),
        Ok(ExecutionPoint::Handler {
            name: ExecutionPointName::new("tick").unwrap()
        })
    );
    for &code in CheckedExecutionPointRefusal::all() {
        assert_eq!(
            CheckedExecutionPointRefusal::from_code(code.as_str()),
            Some(code)
        );
    }
    assert_eq!(CheckedExecutionPointRefusal::from_code("unknown"), None);
}

/// Every authentic claim of one pointed node reads its one retained point.
#[trace("TC-462", "FR-058-AC-4", "FR-058-AC-10")]
#[test]
fn tc_462_multiple_claims_of_one_node_share_the_admitted_point() {
    let mut source = StatePackage::new();
    let position = source.clause("invariant");
    source.value["semantic_graph"]["nodes"][position]["body"]["operation"]["member"]["execution_point"] =
        json!({"kind": "handler", "name": "tick"});
    source.value["semantic_graph"]["nodes"][position]["occurrences"]
        .as_array_mut()
        .expect("clause occurrences")
        .push(json!({"role": "claim", "ordinal": 1}));
    settle(&mut source.value);
    rebuild_complete_source_map(&mut source.value);
    refresh_claim_names(&mut source.value);
    refresh_identity(&mut source.value);
    let position = source.clause("invariant");
    let claim_id = source.value["semantic_graph"]["nodes"][position]["node_id"].clone();
    let mut second_source = source.value["source_map"]
        .as_array()
        .expect("source map")
        .iter()
        .find(|entry| {
            entry["node_id"] == claim_id
                && entry["role"] == "claim"
                && entry["ordinal"] == 0
        })
        .expect("first claim source entry")
        .clone();
    second_source["ordinal"] = json!(1);
    source.value["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(second_source);
    add_clause_operation_contract_record_for_occurrence(&mut source.value, position, 0);
    let position = source.clause("invariant");
    let claim_id = source.value["semantic_graph"]["nodes"][position]["node_id"].clone();
    let mut second_source = source.value["source_map"]
        .as_array()
        .expect("source map")
        .iter()
        .find(|entry| {
            entry["node_id"] == claim_id
                && entry["role"] == "claim"
                && entry["ordinal"] == 0
        })
        .expect("first claim source entry after first record")
        .clone();
    second_source["ordinal"] = json!(1);
    source.value["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(second_source);
    add_clause_operation_contract_record_for_occurrence(&mut source.value, position, 1);
    for clause_kind in ["precondition", "postcondition"] {
        if let Some(position) = nodes(&source.value).iter().position(|node| {
            node["semantic_form"] == "state_clause"
                && node["body"]["operation"]["member"]["clause"] == clause_kind
        }) {
            add_clause_operation_contract_record(&mut source.value, position);
        }
    }
    let position = source.clause("invariant");
    let claim_id = source.value["semantic_graph"]["nodes"][position]["node_id"].clone();
    let claim_source = source.value["source_map"]
        .as_array()
        .expect("source map")
        .iter()
        .find(|entry| entry["node_id"] == claim_id && entry["role"] == "claim")
        .expect("claim source row after both records")
        .clone();
    let mut claim_sources = Vec::new();
    for ordinal in [0, 1] {
        let mut row = claim_source.clone();
        row["ordinal"] = json!(ordinal);
        claim_sources.push(row);
    }
    let source_map = source.value["source_map"]
        .as_array_mut()
        .expect("source map");
    source_map.retain(|entry| !(entry["node_id"] == claim_id && entry["role"] == "claim"));
    source_map.extend(claim_sources);
    let requirement_items = source.value["requirement_items"]
        .as_array()
        .expect("requirement items")
        .clone();
    let source_map = source.value["source_map"]
        .as_array_mut()
        .expect("source map");
    for item in requirement_items.iter().filter(|item| item["claim"]["node"] == claim_id) {
        let occurrence = &item["claim"]["occurrence"];
        let regions = source_map
            .iter()
            .find(|entry| {
                entry["node_id"] == claim_id
                    && entry["role"] == occurrence["role"]
                    && entry["ordinal"] == occurrence["ordinal"]
            })
            .expect("claim occurrence source row")["regions"]
            .clone();
        let record = source_map
            .iter_mut()
            .find(|entry| entry["node_id"] == item["record"] && entry["role"] == "generated")
            .expect("operation-contract source row");
        record["regions"] = regions;
    }
    refresh_claim_names(&mut source.value);
    source.value["requirement_items"]
        .as_array_mut()
        .expect("requirement items")
        .sort_by(|left, right| {
            id_order(&left["claim"]["node"], &right["claim"]["node"])
                .then_with(|| {
                    left["claim"]["occurrence"]["role"]
                        .as_str()
                        .cmp(&right["claim"]["occurrence"]["role"].as_str())
                })
                .then_with(|| {
                    left["claim"]["occurrence"]["ordinal"]
                        .as_u64()
                        .cmp(&right["claim"]["occurrence"]["ordinal"].as_u64())
                })
                .then_with(|| left["kind"].as_str().cmp(&right["kind"].as_str()))
        });
    let clause_position = source.clause("invariant");
    sort_clause_population_evidence(&mut source.value);
    let admitted = match read(&source.value) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("two-claim package refused: {other:?}"),
    };
    let clause = &admitted
        .graph()
        .node(clause_position)
        .expect("graph position exists")
        .to_owned_wire();
    assert_eq!(clause.occurrences.len(), 2);
    for claim in &clause.occurrences {
        assert_eq!(
            admitted.clause_execution_point(&clause.node_id, (&clause.node_id, claim)),
            Ok(ExecutionPoint::Handler {
                name: ExecutionPointName::new("tick").unwrap()
            })
        );
    }
}

/// A changed point changes the clause and package identity, and the accessor
/// follows the rekeyed node rather than the clause kind or shared anchor.
#[trace("TC-462", "FR-058-AC-9")]
#[test]
fn tc_462_point_change_rekeys_node_and_package_without_losing_accessor_value() {
    for (kind, initialized, handled, renamed) in [
        (
            "invariant",
            pointed_invariant(json!({"kind": "initialization", "name": "startup"})),
            pointed_invariant(json!({"kind": "handler", "name": "tick"})),
            pointed_invariant(json!({"kind": "handler", "name": "tock"})),
        ),
        (
            "constraint",
            pointed_constraint(json!({"kind": "initialization", "name": "startup"})),
            pointed_constraint(json!({"kind": "handler", "name": "tick"})),
            pointed_constraint(json!({"kind": "handler", "name": "tock"})),
        ),
    ] {
        let sources = [initialized, handled, renamed];
        let positions = std::array::from_fn::<_, 3, _>(|index| sources[index].clause(kind));
        let bodies = std::array::from_fn::<_, 3, _>(|index| {
            &sources[index].value["semantic_graph"]["nodes"][positions[index]]["body"]
        });
        assert_eq!(bodies[0]["arguments"], bodies[1]["arguments"]);
        assert_eq!(bodies[1]["arguments"], bodies[2]["arguments"]);
        let ids = std::array::from_fn::<_, 3, _>(|index| {
            sources[index].value["semantic_graph"]["nodes"][positions[index]]["node_id"].clone()
        });
        assert_eq!(ids[0], ids[1]);
        assert_eq!(ids[1], ids[2]);
        assert_ne!(bodies[0], bodies[1]);
        assert_ne!(bodies[1], bodies[2]);
        assert_eq!(sources[0].value["name"], sources[1].value["name"]);
        assert_eq!(sources[1].value["name"], sources[2].value["name"]);
        for (source, position, expected) in [
            (
                &sources[0],
                positions[0],
                ExecutionPoint::Initialization {
                    name: ExecutionPointName::new("startup").unwrap(),
                },
            ),
            (
                &sources[1],
                positions[1],
                ExecutionPoint::Handler {
                    name: ExecutionPointName::new("tick").unwrap(),
                },
            ),
            (
                &sources[2],
                positions[2],
                ExecutionPoint::Handler {
                    name: ExecutionPointName::new("tock").unwrap(),
                },
            ),
        ] {
            let admitted = match read(&source.value) {
                CheckedPackageV2ReadResult::Admitted(package) => package,
                other => panic!("pointed {kind} refused: {other:?}"),
            };
            let clause = &admitted
                .graph()
                .node(position)
                .expect("graph position exists")
                .to_owned_wire();
            let claim = clause.occurrences.first().expect("claim");
            assert_eq!(
                admitted.clause_execution_point(&clause.node_id, (&clause.node_id, claim)),
                Ok(expected)
            );
        }
    }
}

/// Settle a relation fixture and map its second occurrence to the same source.
fn settle_step_relation(package: &mut Value) {
    let evidence_rows = relation_evidence_positions(package);
    settle(package);
    rekey_relation_evidence(package, evidence_rows);
    let relation = position(package, "claim", "step_relation");
    package["semantic_graph"]["nodes"][relation]["dependencies"]
        .as_array_mut()
        .expect("relation dependencies")
        .sort_by(id_order);
    let evidence_rows = relation_evidence_positions(package);
    settle(package);
    rekey_relation_evidence(package, evidence_rows);
    refresh_identity(package);
    refresh_relation_operation_contract_records(package);
    refresh_relation_claim_source_map(package);
}

fn refresh_relation_claim_source_map(package: &mut Value) {
    let relation = position(package, "claim", "step_relation");
    let relation_id = package["semantic_graph"]["nodes"][relation]["node_id"].clone();
    let source_map = package["source_map"].as_array_mut().expect("source map");
    if !source_map.iter().any(|entry| entry["node_id"] == relation_id && entry["role"] == "claim") {
        let mut claim = source_map
            .iter()
            .find(|entry| entry["node_id"] == relation_id && entry["role"] == "declaration")
            .expect("declaration source entry")
            .clone();
        claim["role"] = json!("claim");
        source_map.push(claim);
    }
    recompute_declaration_regions(package);
}

/// Capture relation-fixture evidence keys by graph position so local settles
/// keep population rows and requirement claims attached after clauses rekey.
fn relation_evidence_positions(package: &Value) -> Vec<(Value, usize)> {
    let graph_nodes = nodes(package);
    let mut rows = Vec::new();
    for field in ["clause_population_bounds", "clause_population_domains"] {
        for row in package["checked_term_data"][field]
            .as_array()
            .into_iter()
            .flatten()
        {
            let Some(clause) = row.get("clause") else {
                continue;
            };
            if rows.iter().any(|(existing, _)| existing == clause) {
                continue;
            }
            if let Some(position) = graph_nodes
                .iter()
                .position(|node| node["node_id"] == *clause)
            {
                rows.push((clause.clone(), position));
            }
        }
    }
    for row in package["requirement_items"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let Some(claim) = row.get("claim").and_then(|claim| claim.get("node")) else {
            continue;
        };
        if rows.iter().any(|(existing, _)| existing == claim) {
            continue;
        }
        if let Some(position) = graph_nodes
            .iter()
            .position(|node| node["node_id"] == *claim)
        {
            rows.push((claim.clone(), position));
        }
    }
    rows
}

fn rekey_relation_evidence(package: &mut Value, rows: Vec<(Value, usize)>) {
    let graph_nodes = nodes(package);
    let replacements = rows
        .into_iter()
        .filter_map(|(old, position)| {
            graph_nodes
                .get(position)
                .map(|node| (old, node["node_id"].clone()))
        })
        .collect::<Vec<_>>();
    rekey_clause_population_evidence(package, &replacements);
    for row in package["requirement_items"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        if let Some((_, replacement)) = replacements
            .iter()
            .find(|(old, _)| row["claim"]["node"] == *old)
        {
            row["claim"]["node"] = replacement.clone();
        }
    }
    for node in package["semantic_graph"]["nodes"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .filter(|node| node["semantic_form"] == "operation_contract")
    {
        if let Some(claim) = node["body"]["members"]
            .as_array_mut()
            .and_then(|members| members.iter_mut().find(|member| member["name"] == "claim"))
            .and_then(|member| member["value"].get_mut("target"))
        {
            if let Some((_, replacement)) = replacements.iter().find(|(old, _)| *claim == *old) {
                *claim = replacement.clone();
            }
        }
        if let Some(dependencies) = node["dependencies"].as_array_mut() {
            for dependency in dependencies.iter_mut() {
                if let Some((_, replacement)) = replacements
                    .iter()
                    .find(|(old, _)| *dependency == *old)
                {
                    *dependency = replacement.clone();
                }
            }
            dependencies.sort_by(id_order);
        }
    }
    if let Some(items) = package["requirement_items"].as_array_mut() {
        items.sort_by(|left, right| {
            id_order(&left["claim"]["node"], &right["claim"]["node"])
                .then_with(|| {
                    left["claim"]["occurrence"]["role"]
                        .as_str()
                        .cmp(&right["claim"]["occurrence"]["role"].as_str())
                })
                .then_with(|| {
                    left["claim"]["occurrence"]["ordinal"]
                        .as_u64()
                        .cmp(&right["claim"]["occurrence"]["ordinal"].as_u64())
                })
                .then_with(|| left["kind"].as_str().cmp(&right["kind"].as_str()))
        });
    }
}

fn refresh_relation_operation_contract_records(package: &mut Value) {
    let graph_nodes = nodes(package).clone();
    let replacements = graph_nodes
        .iter()
        .filter(|node| node["semantic_form"] == "operation_contract")
        .map(|node| {
            let member = |name: &str| {
                node["body"]["members"]
                    .as_array()
                    .expect("operation-contract members")
                    .iter()
                    .find(|entry| entry["name"] == name)
                    .expect("operation-contract member")["value"]
                    .clone()
            };
            let claim = member("claim")["target"].clone();
            let occurrence = member("occurrence");
            let occurrence_members = occurrence["members"]
                .as_array()
                .expect("operation-contract occurrence members");
            let role = occurrence_members
                .iter()
                .find(|entry| entry["name"] == "role")
                .expect("occurrence role")["value"]["value"]
                .clone();
            let ordinal = occurrence_members
                .iter()
                .find(|entry| entry["name"] == "ordinal")
                .expect("occurrence ordinal")["value"]["value"]
                .as_u64()
                .expect("ordinal value");
            let result_bound = member("result_bound")["target"].clone();
            let claim_position = graph_nodes
                .iter()
                .position(|candidate| candidate["node_id"] == claim)
                .expect("operation-contract claim position");
            let bound_position = graph_nodes
                .iter()
                .position(|candidate| candidate["node_id"] == result_bound)
                .expect("operation-contract bound position");
            let path = json!([
                "claim", "operation_contract", {"node": claim_position}, role,
                ordinal.to_string(), "bound", {"node": bound_position}, "invariant", "true",
                "operation", "none", "objects", "0", "populations", "0", "extent", "bounded"
            ]);
            let expected = structural_id(
                package["name"].as_str().expect("package name"),
                path.as_array().expect("identity path").clone(),
                0,
            );
            (node["node_id"].clone(), expected, claim, role, ordinal)
        })
        .collect::<Vec<_>>();

    for (old, expected, claim, role, ordinal) in replacements {
        let old_position = nodes(package)
            .iter()
            .position(|node| node["node_id"] == old)
            .expect("operation-contract old position");
        let old_held = held_operation_contract_record_id(package, old_position);
        if old != expected {
            reassign_node_id(package, &old, &expected);
        }
        let current_position = nodes(package)
            .iter()
            .position(|node| node["node_id"] == expected)
            .expect("operation-contract current position");
        let current_held = held_operation_contract_record_id(package, current_position);
        let claim_regions = package["source_map"]
            .as_array()
            .expect("source map")
            .iter()
            .find(|entry| {
                entry["node_id"] == claim && entry["role"] == role && entry["ordinal"] == ordinal
            })
            .map(|entry| entry["regions"].clone());
        for item in package["requirement_items"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .filter(|item| item["claim"]["node"] == claim)
        {
            item["record"] = current_held.clone();
        }
        for entry in package["source_map"]
            .as_array_mut()
            .expect("source map")
            .iter_mut()
            .filter(|entry| {
                (entry["node_id"] == old_held || entry["node_id"] == expected)
                    && entry["role"] == "generated"
            })
        {
            entry["node_id"] = current_held.clone();
            if let Some(regions) = &claim_regions {
                entry["regions"] = regions.clone();
            }
        }
    }

    let updates = package["requirement_items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["kind"] == "operation-contract")
        .enumerate()
        .map(|(expected, item)| {
            let record = item["record"].clone();
            let graph_nodes = nodes(package);
            let position = graph_nodes
                .iter()
                .enumerate()
                .find(|(position, node)| {
                    node["semantic_form"] == "operation_contract"
                        && held_operation_contract_record_id(package, *position) == record
                })
                .map(|(position, _)| position)
                .expect("operation-contract record node");
            let old = graph_nodes[position]["occurrences"][0]["ordinal"]
                .as_u64()
                .expect("generated operation-contract ordinal");
            (
                record,
                old,
                u64::try_from(expected).expect("operation-contract ordinal fits u64"),
            )
        })
        .collect::<Vec<_>>();
    for (record, old, expected) in updates {
        let graph_nodes = nodes(package);
        let position = graph_nodes
            .iter()
            .enumerate()
            .find(|(position, node)| {
                node["semantic_form"] == "operation_contract"
                    && held_operation_contract_record_id(package, *position) == record
            })
            .map(|(position, _)| position)
            .expect("operation-contract record node");
        package["semantic_graph"]["nodes"][position]["occurrences"][0]["ordinal"] =
            json!(expected);
        for entry in package["source_map"]
            .as_array_mut()
            .expect("source map")
            .iter_mut()
            .filter(|entry| {
                entry["node_id"] == record
                    && entry["role"] == "generated"
                    && entry["ordinal"] == old
            })
        {
            entry["ordinal"] = json!(expected);
        }
    }
}

/// A source-declared relation over two executions of the selected Account operation.
pub(super) fn step_relation_package() -> Value {
    let mut package = with_postcondition(StatePackage::new(), None).value;
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(plain(
            "model-scalar:integer",
            "scalar_type",
            "integer",
            "model-scalar:integer",
            &[],
            "type",
            json!({"term": "aggregate", "members": []}),
        ));
    let self_position = nodes(&package)
        .iter()
        .position(|node| {
            node["node_tag"] == "value"
                && node["semantic_form"] == "parameter"
                && node["body"]["members"][0]["value"]["value"] == "self"
        })
        .expect("self binder");
    let first_self_node = package["semantic_graph"]["nodes"][self_position].clone();
    let mut second_self = first_self_node.clone();
    second_self["node_id"] = node_id(&"ef".repeat(32));
    second_self["body"]["members"][1]["value"]["value"] = json!("2");
    let mut first_i = first_self_node.clone();
    first_i["node_id"] = node_id(&"ed".repeat(32));
    first_i["semantic_type"] = node_id("model-scalar:integer");
    first_i["body"]["members"][0]["value"]["value"] = json!("i");
    first_i["body"]["members"][1]["value"]["value"] = json!("1");
    let mut second_i = first_i.clone();
    second_i["node_id"] = node_id(&"ee".repeat(32));
    second_i["body"]["members"][1]["value"]["value"] = json!("3");
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend([first_i, second_self, second_i]);
    settle_state_clause_fixture(&mut package);
    let binder = |package: &Value, name: &str, level: &str| {
        nodes(package)
            .iter()
            .find(|node| {
                node["node_tag"] == "value"
                    && node["semantic_form"] == "parameter"
                    && node["body"]["members"][0]["value"]["value"] == name
                    && node["body"]["members"][1]["value"]["value"] == level
            })
            .expect("execution binder")["node_id"]
            .clone()
    };
    let first_i = binder(&package, "i", "1");
    for clause in ["precondition", "postcondition"] {
        let at = nodes(&package)
            .iter()
            .position(|node| {
                node["semantic_form"] == "state_clause"
                    && node["body"]["operation"]["member"]["clause"] == clause
            })
            .expect("operation clause");
        package["semantic_graph"]["nodes"][at]["body"]["arguments"][0]["members"]
            .as_array_mut()
            .expect("clause parameters")
            .push(json!({"term": "reference", "target": first_i.clone()}));
    }
    settle_state_clause_fixture(&mut package);
    let model = nodes(&package)
        .iter()
        .find(|node| node["semantic_form"] == "model_root")
        .expect("selected model root")["node_id"]
        .clone();
    let anchor = node_id(&digest(
        &package,
        position(&package, "state", "operation_anchor"),
    ));
    let first_self = binder(&package, "self", "0");
    let first_i = binder(&package, "i", "1");
    let second_self = binder(&package, "self", "2");
    let second_i = binder(&package, "i", "3");
    let clause_id = |kind: &str| {
        nodes(&package)
            .iter()
            .find(|node| {
                node["semantic_form"] == "state_clause"
                    && node["body"]["operation"]["member"]["clause"] == kind
            })
            .expect("clause")["node_id"]
            .clone()
    };
    let invariant = clause_id("invariant");
    let pre = clause_id("precondition");
    let post = clause_id("postcondition");
    let object = nodes(&package)
        .iter()
        .find(|node| node["node_tag"] == "model" && node["semantic_form"] == "object_type")
        .expect("selected object")["node_id"]
        .clone();
    let operation = |identity: &str, member: Value| {
        json!({"identity": identity, "laws": [], "mode": null, "member": member,
            "leaves": []})
    };
    let application = |id: &str,
                       form: &str,
                       operator: &str,
                       identity: &str,
                       member: Value,
                       result: Value,
                       argument: Value| {
        json!({
            "node_id": node_id(id), "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "expression", "semantic_form": form,
            "semantic_type": result, "dependencies": [argument],
            "occurrences": [{"role": "expression", "ordinal": 0}],
            "body": {"term": "application", "operator": operator,
                "operation": operation(identity, member), "result_type": result,
                "arguments": [{"term": "reference", "target": argument}]},
        })
    };
    for (self_id, seed) in [(&first_self, "a1"), (&second_self, "a2")] {
        let deref = node_id(&seed.repeat(32));
        let field = node_id(&format!("{}{}", seed, "b1".repeat(31)));
        let pre_read = node_id(&format!("{}{}", seed, "c1".repeat(31)));
        let nodes = package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes");
        nodes.push(application(
            deref["path"][0].as_str().expect("deref digest"),
            "deref",
            "deref",
            "filament.op.model.deref",
            Value::Null,
            object.clone(),
            self_id.clone(),
        ));
        nodes.push(application(
            field["path"][0].as_str().expect("field digest"),
            "query",
            "query",
            "filament.op.record.project",
            json!({"kind": "field", "declaration": object, "name": "l",
                "read_form": "bare"}),
            node_id("model-scalar:integer"),
            deref,
        ));
        nodes.push(application(
            pre_read["path"][0].as_str().expect("pre digest"),
            "pre_read",
            "pre",
            "filament.op.state.pre",
            Value::Null,
            node_id("model-scalar:integer"),
            field,
        ));
    }
    let pre_reads = nodes(&package)
        .iter()
        .filter(|node| node["semantic_form"] == "pre_read")
        .map(|node| node["node_id"].clone())
        .collect::<Vec<_>>();
    let equality_body = json!({
        "term": "application", "operator": "binary",
        "operation": {"identity": "filament.op.integer.eq", "laws": [],
            "mode": null, "member": null, "leaves": []},
        "result_type": node_id(&boolean()),
        "arguments": [
            {"term": "reference", "target": pre_reads[0]},
            {"term": "reference", "target": pre_reads[1]},
        ],
    });
    let mut equality_deps = pre_reads;
    equality_deps.sort_by(id_order);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": node_id(&"ab".repeat(32)),
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "expression", "semantic_form": "binary",
            "semantic_type": node_id(&boolean()), "dependencies": equality_deps,
            "occurrences": [{"role": "expression", "ordinal": 0}],
            "body": equality_body,
        }));
    settle(&mut package);
    let expression = nodes(&package)
        .iter()
        .find(|node| {
            node["node_tag"] == "expression"
                && node["semantic_form"] == "binary"
                && node["body"]["operation"]["identity"] == "filament.op.integer.eq"
        })
        .expect("relation equality")["node_id"]
        .clone();
    let ref_id = |id: Value| json!({"term": "reference", "target": id});
    let agg = |members: Vec<Value>| json!({"term": "aggregate", "members": members});
    let execution = |variable: &str, self_id: Value, i_id: Value| {
        binding(
            variable,
            agg(vec![
                binding("alias", text("V")),
                binding("operation", ref_id(anchor.clone())),
                binding("parameters", agg(vec![ref_id(self_id), ref_id(i_id)])),
                binding("preconditions", agg(vec![ref_id(pre.clone())])),
                binding("postconditions", agg(vec![ref_id(post.clone())])),
                binding("implementation", agg(vec![])),
            ]),
        )
    };
    let body = agg(vec![
        binding("subjects", agg(vec![binding("V", ref_id(model.clone()))])),
        binding(
            "executions",
            agg(vec![
                execution("x", first_self.clone(), first_i.clone()),
                execution("y", second_self.clone(), second_i.clone()),
            ]),
        ),
        binding(
            "invariants",
            agg(vec![binding("V", agg(vec![ref_id(invariant.clone())]))]),
        ),
        binding("body", ref_id(expression.clone())),
    ]);
    let mut dependencies = vec![
        model,
        anchor,
        first_self,
        first_i,
        second_self,
        second_i,
        pre,
        post,
        invariant,
        expression,
    ];
    dependencies.sort_by(id_order);
    dependencies.dedup();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": node_id(&"cd".repeat(32)),
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "claim", "semantic_form": "step_relation",
            "semantic_type": node_id(&boolean()), "dependencies": dependencies,
            "declaration": {"qualified_name": ["Det"]},
            "owner": source_owner(&fixture_source()),
            "occurrences": [{"role": "declaration", "ordinal": 0}, {"role": "claim", "ordinal": 0}],
            "body": body,
        }));
    settle_step_relation(&mut package);
    add_relation_state_operation_contract_records(&mut package);
    package
}

/// Trace: FR-351-AC-1, FR-351-AC-2, FR-351-AC-3
#[trace("FR-351-AC-1", "FR-351-AC-2", "FR-351-AC-3")]
#[test]
fn step_relation_reader_retains_two_executions_and_roundtrips() {
    let package = step_relation_package();
    let swapped = rekey_step_relation(package.clone(), |node| {
        node["body"]["members"][1]["value"]["members"]
            .as_array_mut()
            .expect("executions")
            .swap(0, 1);
    });
    let original = position(&package, "claim", "step_relation");
    let swapped_at = position(&swapped, "claim", "step_relation");
    assert_eq!(
        package["semantic_graph"]["nodes"][original]["node_id"],
        swapped["semantic_graph"]["nodes"][swapped_at]["node_id"]
    );
    assert_ne!(
        package["semantic_graph"]["nodes"][original]["body"],
        swapped["semantic_graph"]["nodes"][swapped_at]["body"]
    );
    let admitted = match read(&package) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("step relation must admit: {other:?}"),
    };
    let relation = admitted
        .graph()
        .nodes()
        .find(|node| node.semantic_form().as_ref() == "step_relation")
        .map(|node| node.to_owned_wire())
        .expect("relation");
    let body = relation.step_relation_body().expect("typed relation");
    assert_eq!(body.subjects.len(), 1);
    assert_eq!(body.executions.len(), 2);
    assert_eq!(body.executions[0].variable.as_ref(), "x");
    assert_eq!(body.executions[1].variable.as_ref(), "y");
    for (execution, levels) in body.executions.iter().zip([["0", "1"], ["2", "3"]]) {
        assert_eq!(execution.parameters.len(), 2);
        for (id, (name, level)) in execution
            .parameters
            .iter()
            .zip(["self", "i"].into_iter().zip(levels))
        {
            let binder = admitted
                .parameter_declaration(id)
                .expect("execution binder");
            assert_eq!(binder.name.as_ref(), name);
            assert_eq!(binder.level.as_ref(), level);
        }
    }
    assert_ne!(
        body.executions[0].parameters[0],
        body.executions[1].parameters[0]
    );
    assert_ne!(
        body.executions[0].parameters[1],
        body.executions[1].parameters[1]
    );
    let expression = admitted
        .graph()
        .nodes()
        .find(|node| *node.node_id == body.body)
        .map(|node| node.to_owned_wire())
        .expect("Boolean relation expression");
    let CheckedTerm::Application {
        operation,
        arguments,
        ..
    } = &expression.body
    else {
        panic!("relation body must be an equality application");
    };
    assert_eq!(operation.identity(), Some("filament.op.integer.eq"));
    let read_self = |term: &CheckedTerm| {
        let CheckedTerm::Reference { target: pre_id } = term else {
            panic!("equality operand must reference a pre read");
        };
        let pre = admitted
            .graph()
            .nodes()
            .find(|node| *node.node_id == *pre_id)
            .map(|node| node.to_owned_wire())
            .expect("pre read");
        let CheckedTerm::Application {
            operation,
            arguments,
            ..
        } = &pre.body
        else {
            panic!("pre read must be an application");
        };
        assert_eq!(operation.identity(), Some("filament.op.state.pre"));
        let [CheckedTerm::Reference { target: field_id }] = arguments.as_slice() else {
            panic!("pre must read one field");
        };
        let field = admitted
            .graph()
            .nodes()
            .find(|node| *node.node_id == *field_id)
            .map(|node| node.to_owned_wire())
            .expect("field read");
        let CheckedTerm::Application {
            operation,
            arguments,
            ..
        } = &field.body
        else {
            panic!("field read must be an application");
        };
        assert_eq!(operation.identity(), Some("filament.op.record.project"));
        assert!(matches!(
            operation.read().expect("admitted projection").member,
            Some(CheckedOperationMember::Field {
                read_form: Some(CheckedFieldReadForm::Bare),
                ..
            })
        ));
        assert_eq!(
            operation
                .projection_field()
                .expect("admitted field")
                .expect("field member")
                .1,
            "l"
        );
        let [CheckedTerm::Reference { target: deref_id }] = arguments.as_slice() else {
            panic!("field must read one dereferenced receiver");
        };
        let deref = admitted
            .graph()
            .nodes()
            .find(|node| *node.node_id == *deref_id)
            .map(|node| node.to_owned_wire())
            .expect("deref");
        let CheckedTerm::Application {
            operation,
            arguments,
            ..
        } = &deref.body
        else {
            panic!("deref must be an application");
        };
        assert_eq!(operation.identity(), Some("filament.op.model.deref"));
        let [CheckedTerm::Reference { target: self_id }] = arguments.as_slice() else {
            panic!("deref must read one receiver binder");
        };
        self_id.clone()
    };
    assert_eq!(arguments.len(), 2);
    assert_eq!(read_self(&arguments[0]), body.executions[0].parameters[0]);
    assert_eq!(read_self(&arguments[1]), body.executions[1].parameters[0]);
    assert_ne!(read_self(&arguments[0]), read_self(&arguments[1]));
    assert!(!body.requests_code_claim());
    let model_only = relation
        .step_relation_obligations()
        .expect("model obligation");
    assert_eq!(model_only.len(), 1);
    assert_eq!(model_only[0].claim, relation.node_id);
    assert_eq!(
        model_only[0].capability,
        CheckedStepRelationCapability::TemporalSatisfaction
    );
    let bytes = encode_checked_package_v2_with_requirement_items(
        admitted.name(),
        admitted.lock(),
        &admitted.graph().to_owned_wire(),
        CheckedPackageSourceCorrespondenceRef {
            source_map: admitted.source_map(),
            refinement_step_rows: admitted.refinement_step_rows(),
        },
        filament_contract_model::CheckedPackageSidecarsRef {
            temporal_clause_names: admitted.temporal_clause_names(),
            claim_names: admitted.claim_names(),
            operation_effects: None,
            operation_bodies: None,
            checked_term_data: admitted.checked_term_data(),
            temporal_bindings: admitted.temporal_bindings(),
            schedulability_claims: None,
        },
        Some(admitted.requirement_items()),
        admitted.capability_report(),
        admitted.diagnostics(),
        Limits::new(u64::MAX),
    )
    .expect("canonical writer");
    match crate::read_and_account(
        &bytes,
        CheckedPackageReadLimits::bounded(),
        &step_relation_evidence(&package),
    ) {
        CheckedPackageV2ReadResult::Admitted(reloaded) => {
            let again = reloaded
                .graph()
                .nodes()
                .find(|node| node.semantic_form().as_ref() == "step_relation")
                .map(|node| node.to_owned_wire())
                .expect("relation");
            assert_eq!(again.step_relation_body(), Some(body));
            assert_eq!(again.node_id, relation.node_id);
            assert_eq!(reloaded.name(), admitted.name());
        }
        other => panic!("written package must read back: {other:?}"),
    }
}

/// Trace: FR-351-AC-3
#[trace("FR-351-AC-3")]
#[test]
fn step_relation_identity_tracks_effective_premises() {
    let base = step_relation_package();
    let relation = position(&base, "claim", "step_relation");
    let changed = |candidate: &Value| {
        let at = position(candidate, "claim", "step_relation");
        assert_eq!(
            base["semantic_graph"]["nodes"][relation]["node_id"],
            candidate["semantic_graph"]["nodes"][at]["node_id"]
        );
        assert_ne!(
            base["semantic_graph"]["nodes"][relation]["body"],
            candidate["semantic_graph"]["nodes"][at]["body"]
        );
        admits(candidate);
    };
    let mut precondition = base.clone();
    let clause = nodes(&precondition)
        .iter()
        .position(|node| {
            node["semantic_form"] == "state_clause"
                && node["body"]["operation"]["member"]["clause"] == "precondition"
        })
        .expect("precondition");
    precondition["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["target"] =
        node_id(&family_key("a4a4"));
    let original_clause = precondition["semantic_graph"]["nodes"][clause]["node_id"].clone();
    let changed_clause = structural_id(
        "test/families",
        vec![json!("state"), json!("precondition"), json!("changed")],
        0,
    );
    reassign_node_id(&mut precondition, &original_clause, &changed_clause);
    settle_step_relation(&mut precondition);
    changed(&precondition);

    let mut added = base.clone();
    let invariant = nodes(&added)
        .iter()
        .find(|node| {
            node["semantic_form"] == "state_clause"
                && node["body"]["operation"]["member"]["clause"] == "invariant"
        })
        .expect("invariant")
        .clone();
    let mut next = invariant;
    next["node_id"] = node_id(&"f3".repeat(32));
    next["body"]["arguments"][2]["target"] = node_id(&family_key("a4a4"));
    added["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(next);
    settle_step_relation(&mut added);
    let added_clause_position = nodes(&added)
        .iter()
        .position(|node| {
            node["semantic_form"] == "state_clause"
                && node["body"]["operation"]["member"]["clause"] == "invariant"
                && node["body"]["arguments"][2]["target"] == node_id(&family_key("a4a4"))
        })
        .expect("added local invariant");
    let existing_evidence = relation_evidence_positions(&added);
    let existing_items = added["requirement_items"]
        .as_array()
        .expect("existing requirement items")
        .clone();
    let (mut with_added_record, _) =
        crate::checked_package_v2_protocol_body::add_state_clause_operation_contract_record(
            added.clone(),
            added_clause_position,
        );
    let mut items = existing_items;
    items.extend(
        with_added_record["requirement_items"]
            .as_array()
            .expect("new operation-contract requirement item")
            .iter()
            .cloned(),
    );
    with_added_record["requirement_items"] = Value::Array(items);
    rekey_relation_evidence(&mut with_added_record, existing_evidence);
    refresh_relation_operation_contract_records(&mut with_added_record);
    refresh_relation_claim_source_map(&mut with_added_record);
    added = with_added_record;
    let mut ids = nodes(&added)
        .iter()
        .filter(|node| {
            node["semantic_form"] == "state_clause"
                && node["body"]["operation"]["member"]["clause"] == "invariant"
        })
        .map(|node| node["node_id"].clone())
        .collect::<Vec<_>>();
    ids.sort_by(id_order);
    let added = rekey_step_relation(added, |node| {
        node["body"]["members"][2]["value"]["members"][0]["value"]["members"] = json!(
            ids.into_iter()
                .map(|id| json!({"term": "reference", "target": id}))
                .collect::<Vec<_>>()
        );
    });
    changed(&added);
}

/// Trace: FR-351-AC-3 (TC-962 RN-06)
#[trace("FR-351-AC-3")]
#[test]
fn step_relation_source_correspondence_does_not_change_semantic_identity() {
    let base = step_relation_package();
    let relation = position(&base, "claim", "step_relation");
    let relation_id = &base["semantic_graph"]["nodes"][relation]["node_id"];
    let mut moved = base.clone();
    // The node's occurrences are one declaration (one region), so all of
    // them move together.
    let entries: Vec<_> = moved["source_map"]
        .as_array_mut()
        .expect("source map")
        .iter_mut()
        .filter(|entry| &entry["node_id"] == relation_id)
        .collect();
    assert!(!entries.is_empty(), "relation source correspondence");
    for entry in entries {
        entry["regions"][0]["start"] = json!(100);
        entry["regions"][0]["end"] = json!(101);
    }
    crate::support::checked_package::recompute_declaration_regions(&mut moved);
    assert_ne!(base["source_map"], moved["source_map"]);
    let admitted = |package: &Value| match read(package) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("source correspondence variant must admit: {other:?}"),
    };
    let original = admitted(&base);
    let moved = admitted(&moved);
    let original_relation = original
        .graph()
        .nodes()
        .find(|node| node.semantic_form().as_ref() == "step_relation")
        .map(|node| node.to_owned_wire())
        .expect("original relation");
    let moved_relation = moved
        .graph()
        .nodes()
        .find(|node| node.semantic_form().as_ref() == "step_relation")
        .map(|node| node.to_owned_wire())
        .expect("moved relation");
    assert_eq!(original_relation.node_id, moved_relation.node_id);
    assert_eq!(
        original_relation.step_relation_body(),
        moved_relation.step_relation_body()
    );
    assert_eq!(original.name(), moved.name());
}

fn rekey_step_relation(mut package: Value, edit: impl FnOnce(&mut Value)) -> Value {
    fn targets(term: &Value, found: &mut std::collections::BTreeSet<CheckedNodeId>) {
        if term["term"] == "reference" {
            if let Ok(target) = serde_json::from_value(term["target"].clone()) {
                found.insert(target);
            }
        }
        match term {
            Value::Array(values) => {
                for value in values {
                    targets(value, found);
                }
            }
            Value::Object(values) => {
                for value in values.values() {
                    targets(value, found);
                }
            }
            _ => {}
        }
    }
    let pos = position(&package, "claim", "step_relation");
    edit(&mut package["semantic_graph"]["nodes"][pos]);
    let mut refs = std::collections::BTreeSet::new();
    targets(&package["semantic_graph"]["nodes"][pos]["body"], &mut refs);
    package["semantic_graph"]["nodes"][pos]["dependencies"] = json!(refs);
    settle_step_relation(&mut package);
    package
}

/// Trace: FR-351-AC-4, FR-351-AC-5
#[trace("FR-351-AC-4", "FR-351-AC-5")]
#[test]
fn step_relation_reader_refuses_layout_alias_targets_and_premises() {
    let base = step_relation_package();
    let prefix = |package: &Value| {
        format!(
            "/semantic_graph/nodes/{}/body/members",
            position(package, "claim", "step_relation")
        )
    };
    let pos = position(&base, "claim", "step_relation");
    let malformed = rekey_step_relation(base.clone(), |node| {
        node["body"]["members"][1]["value"]["members"][0]["value"]["members"]
            .as_array_mut()
            .expect("execution bindings")
            .remove(5);
    });
    expect(
        "missing implementation",
        &malformed,
        Code::InvalidSemanticGraph,
        None,
        &format!("{}/1/value/members/0/value/members/5", prefix(&malformed)),
        None,
    );
    let unknown = rekey_step_relation(base.clone(), |node| {
        node["body"]["members"][1]["value"]["members"][0]["value"]["members"][0]["value"]["value"] =
            json!("W");
    });
    expect(
        "unknown alias",
        &unknown,
        Code::MissingDeclaration,
        Some(Cause::MissingName),
        &format!("{}/1/value/members/0/value/members/0", prefix(&unknown)),
        None,
    );
    let object = nodes(&base)
        .iter()
        .find(|node| node["node_tag"] == "model" && node["semantic_form"] == "object_type")
        .expect("object")["node_id"]
        .clone();
    let wrong_operation = rekey_step_relation(base.clone(), |node| {
        node["body"]["members"][1]["value"]["members"][0]["value"]["members"][1]["value"]["target"] =
            object;
    });
    expect(
        "wrong operation",
        &wrong_operation,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!("{}/1/value/members/0/value/members/1/value/target", prefix(&wrong_operation)),
        None,
    );
    let no_precondition = rekey_step_relation(base.clone(), |node| {
        node["body"]["members"][1]["value"]["members"][0]["value"]["members"][3]["value"]["members"] =
            json!([]);
    });
    expect(
        "missing precondition",
        &no_precondition,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!("{}/1/value/members/0/value/members/3/value", prefix(&no_precondition)),
        None,
    );
    let no_invariant = rekey_step_relation(base.clone(), |node| {
        node["body"]["members"][2]["value"]["members"][0]["value"]["members"] = json!([]);
    });
    expect(
        "missing invariant",
        &no_invariant,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!("{}/2/value/members/0/value", prefix(&no_invariant)),
        None,
    );
    let mut integer_package = base.clone();
    let mut integer_literal = nodes(&integer_package)
        .iter()
        .find(|node| node["node_tag"] == "value" && node["semantic_form"] == "literal")
        .expect("literal")
        .clone();
    integer_literal["node_id"] = node_id(&"f1".repeat(32));
    integer_literal["semantic_type"] = node_id(&family_key("a3a3"));
    integer_literal["dependencies"] = json!([]);
    integer_package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(integer_literal);
    settle_step_relation(&mut integer_package);
    let integer_literal = nodes(&integer_package)
        .iter()
        .find(|node| {
            node["node_tag"] == "value"
                && node["semantic_form"] == "literal"
                && node["semantic_type"] == node_id(&family_key("a3a3"))
        })
        .expect("integer literal")["node_id"]
        .clone();
    let mut integer_expression = nodes(&integer_package)
        .iter()
        .find(|node| node["node_tag"] == "expression" && node["semantic_form"] == "reference")
        .expect("reference expression")
        .clone();
    integer_expression["node_id"] = node_id(&"f2".repeat(32));
    integer_expression["semantic_type"] = node_id(&family_key("a3a3"));
    integer_expression["body"] = json!({"term": "reference", "target": integer_literal});
    integer_expression["dependencies"] = json!([node_id(&family_key("a3a3")), integer_literal]);
    integer_package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(integer_expression);
    settle_step_relation(&mut integer_package);
    let integer_expression = nodes(&integer_package)
        .iter()
        .find(|node| {
            node["node_tag"] == "expression"
                && node["semantic_form"] == "reference"
                && node["semantic_type"] == node_id(&family_key("a3a3"))
        })
        .expect("integer expression")["node_id"]
        .clone();
    let nonboolean = rekey_step_relation(integer_package, |node| {
        node["body"]["members"][3]["value"]["target"] = integer_expression;
    });
    expect(
        "integer body",
        &nonboolean,
        Code::IllTyped,
        Some(Cause::NonBooleanRoot),
        &format!("{}/3/value/target", prefix(&nonboolean)),
        None,
    );
    let first: Vec<Value> =
        base["semantic_graph"]["nodes"][pos]["body"]["members"][1]["value"]["members"][0]["value"]
            ["members"][2]["value"]["members"]
            .as_array()
            .expect("first binders")
            .iter()
            .map(|binder| binder["target"].clone())
            .collect();
    let reused = rekey_step_relation(base.clone(), |node| {
        for (binder, target) in node["body"]["members"][1]["value"]["members"][1]["value"]
            ["members"][2]["value"]["members"]
            .as_array_mut()
            .expect("second binders")
            .iter_mut()
            .zip(&first)
        {
            binder["target"] = target.clone();
        }
    });
    expect(
        "reused binder",
        &reused,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!("{}/1/value/members/1/value/members/2/value", prefix(&reused)),
        None,
    );
    let mut stale = base;
    stale["semantic_graph"]["nodes"][pos]["body"]["members"][1]["value"]["members"][1]["value"]["members"]
        [2]["value"]["members"][0]["target"] =
        stale["semantic_graph"]["nodes"][pos]["body"]["members"][1]["value"]["members"][0]["value"]
            ["members"][2]["value"]["members"][0]["target"]
            .clone();
    refresh_identity(&mut stale);
    assert_eq!(
        refused(&stale).code,
        Code::InvalidSemanticGraph,
        "stale key precedes binder join"
    );
}

fn bound_step_relation_package() -> Value {
    let mut package = step_relation_package();
    let object = nodes(&package)
        .iter()
        .find(|node| node["node_tag"] == "model" && node["semantic_form"] == "object_type")
        .expect("object")["node_id"]
        .clone();
    let body = json!({
        "term": "abstraction_relation",
        "objects": [{"type": object, "rust_type": ["domain", "Account"],
            "fields": [{"name": "balance", "rust_field": "balance",
                "view": {"type": node_id("model-scalar:integer"), "members": []}}]}],
        "populations": [],
        "frames": [{"context": object, "operation": "deposit",
            "function": ["domain", "deposit"], "receiver": "self",
            "parameters": [{"name": "i", "rust_parameter": "i",
                "view": {"type": node_id("model-scalar:integer"), "members": []}}],
            "result_view": null}],
    });
    let key = sha256_hex(&canonical(&json!({
        "version": "filament.abstraction-relation-node/v1", "body": body,
    })));
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": node_id(&key), "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "correspondence", "semantic_form": "abstraction_relation",
            "semantic_type": node_id(&key),
            "dependencies": [object, node_id("model-scalar:integer")],
            "occurrences": [{"role": "declaration", "ordinal": 0}], "body": body,
        }));
    settle_step_relation(&mut package);
    rekey_step_relation(package, |node| {
        for entry in node["body"]["members"][1]["value"]["members"]
            .as_array_mut()
            .expect("executions")
        {
            entry["value"]["members"][5]["value"] = reference(&key);
        }
    })
}

/// Trace: FR-351-AC-2, FR-351-AC-4, FR-346-AC-10
#[trace("FR-351-AC-2", "FR-351-AC-4", "FR-346-AC-10")]
#[test]
fn step_relation_bound_implementation_requests_code_claim_and_checks_frame() {
    let package = bound_step_relation_package();
    let admitted = match read(&package) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("bound relation must admit: {other:?}"),
    };
    let relation_node = admitted
        .graph()
        .nodes()
        .find(|node| node.semantic_form().as_ref() == "step_relation")
        .map(|node| node.to_owned_wire())
        .expect("relation");
    let body = relation_node.step_relation_body().expect("typed body");
    assert!(body.requests_code_claim());
    let obligations = relation_node
        .step_relation_obligations()
        .expect("two obligations");
    assert_eq!(obligations.len(), 2);
    assert_eq!(obligations[0].claim, relation_node.node_id);
    assert_eq!(obligations[1].claim, relation_node.node_id);
    assert_eq!(
        obligations[0].capability,
        CheckedStepRelationCapability::TemporalSatisfaction
    );
    assert_eq!(obligations[0].capability.as_str(), "temporal-satisfaction");
    assert_eq!(
        obligations[1].capability,
        CheckedStepRelationCapability::OperationContract
    );
    assert_eq!(obligations[1].capability.as_str(), "operation-contract");
    assert_ne!(obligations[0], obligations[1]);
    assert_eq!(
        body.executions[0].implementation,
        body.executions[1].implementation
    );
    let relation = position(&package, "claim", "step_relation");
    let mut unbound = package.clone();
    let abstraction = position(&package, "correspondence", "abstraction_relation");
    unbound["semantic_graph"]["nodes"][abstraction]["body"]["frames"] = json!([]);
    let new_body = unbound["semantic_graph"]["nodes"][abstraction]["body"].clone();
    let new_key = sha256_hex(&canonical(
        &json!({"version": "filament.abstraction-relation-node/v1", "body": new_body}),
    ));
    unbound["semantic_graph"]["nodes"][abstraction]["semantic_type"] = node_id(&new_key);
    rename_node(
        &mut unbound,
        package["semantic_graph"]["nodes"][abstraction]["node_id"]["path"][0]
            .as_str()
            .expect("key"),
        &new_key,
    );
    let unbound = rekey_step_relation(unbound, |_| {});
    expect(
        "frame missing",
        &unbound,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!(
            "/semantic_graph/nodes/{relation}/body/members/1/value/members/0/value/members/5/value/target"
        ),
        None,
    );
}

/// The public stage-row join uses admitted member identities.
#[trace("TC-056", "FR-352-AC-10")]
#[test]
fn selected_operation_member_rows_join_only_admitted_model_anchors() {
    let fixture = ModelPackage::new();
    let anchor_position = position(&fixture.value, "state", "operation_anchor");
    let admitted = match read_model(&fixture.value) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("expected selected model admission, got {other:?}"),
    };
    let anchor = admitted
        .document_held_id(anchor_position)
        .expect("graph node")
        .clone();
    let row = SelectedOperationMemberRow {
        anchor: anchor.clone(),
        selected_document: ORDERS.into(),
        declaring_form: ModelForm::ObjectType,
        original_model_identity: ORDER_NODE.into(),
        original_operation_identity: format!("{ORDER_NODE}/scaled").into(),
        selected_operation_identity: SelectedOperationIdentity::new(
            filament_contract_model::exact_fixture::effective(
                None,
                filament_contract_model::exact_fixture::original(ORDERS, ORDER_NODE),
            ),
            "scaled",
        ),
    };
    let selected = SelectedOperationMembers::from_stage_rows(&admitted, [row.clone()], 16)
        .expect("matching selected operation row");
    assert_eq!(
        selected.read(&admitted, &anchor).expect("admitted row"),
        &row
    );
    assert_eq!(
        selected
            .read(&admitted.clone(), &anchor)
            .expect_err("index belongs to one admission")
            .code,
        SelectedOperationMemberErrorCode::ForeignPackage
    );
    assert_eq!(
        SelectedOperationMembers::from_stage_rows(&admitted, [], 0)
            .expect("empty selection")
            .read(&admitted, &anchor)
            .expect_err("missing stage witness")
            .code,
        SelectedOperationMemberErrorCode::UnavailableWitness
    );

    let mut wrong_document = row.clone();
    wrong_document.selected_document = "foreign/orders".into();
    assert_eq!(
        SelectedOperationMembers::from_stage_rows(&admitted, [wrong_document], 16)
            .expect_err("wrong selected document")
            .code,
        SelectedOperationMemberErrorCode::MismatchedWitness
    );
    let mut wrong_form = row.clone();
    wrong_form.declaring_form = ModelForm::StateMachine;
    assert_eq!(
        SelectedOperationMembers::from_stage_rows(&admitted, [wrong_form], 16)
            .expect_err("wrong declaring form")
            .code,
        SelectedOperationMemberErrorCode::MismatchedWitness
    );
    let mut foreign_anchor = row.clone();
    foreign_anchor.anchor =
        serde_json::from_value(node_id(&"ee".repeat(32))).expect("foreign anchor identity");
    assert_eq!(
        SelectedOperationMembers::from_stage_rows(&admitted, [foreign_anchor], 16)
            .expect_err("foreign anchor")
            .code,
        SelectedOperationMemberErrorCode::UnknownAnchor
    );
    let mut wrong_member = row.clone();
    wrong_member.original_operation_identity = format!("{ORDER_NODE}/reset").into();
    assert_eq!(
        SelectedOperationMembers::from_stage_rows(&admitted, [wrong_member], 16)
            .expect_err("wrong original operation")
            .code,
        SelectedOperationMemberErrorCode::MismatchedWitness
    );
    let mut wrong_selected_name = row.clone();
    wrong_selected_name.selected_operation_identity.operation = "reset".into();
    assert_eq!(
        SelectedOperationMembers::from_stage_rows(&admitted, [wrong_selected_name], 16)
            .expect_err("wrong selected operation name")
            .code,
        SelectedOperationMemberErrorCode::MismatchedWitness
    );
    let mut wrong_selected_declaring = row.clone();
    wrong_selected_declaring
        .selected_operation_identity
        .declaring = filament_contract_model::exact_fixture::effective(
        None,
        filament_contract_model::exact_fixture::original(ORDERS, SUB_NODE),
    );
    assert_eq!(
        SelectedOperationMembers::from_stage_rows(&admitted, [wrong_selected_declaring], 16)
            .expect_err("wrong selected declaring type")
            .code,
        SelectedOperationMemberErrorCode::MismatchedWitness
    );
    assert_eq!(
        SelectedOperationMembers::from_stage_rows(&admitted, [row.clone(), row.clone()], 16)
            .expect_err("duplicate anchor witness")
            .code,
        SelectedOperationMemberErrorCode::ConflictingWitness
    );
    let exhausted = SelectedOperationMembers::from_stage_rows(&admitted, [row], 1)
        .expect_err("operation scan needs another work charge");
    assert_eq!(exhausted.code, SelectedOperationMemberErrorCode::WorkLimit);
    assert_eq!((exhausted.consumed_work, exhausted.attempted_work), (1, 1));

    let mut source = StatePackage::new();
    let object = source.at("model", "object_type");
    source.value["semantic_graph"]["nodes"][object]["owner"] = source_owner(&fixture_source());
    source.value["semantic_graph"]["nodes"][object]["declaration"] =
        json!({"qualified_name": ["Account"]});
    source.value["semantic_graph"]["nodes"][object]["occurrences"] =
        json!([{"role": "declaration", "ordinal": 0}]);
    select_other_protocol_owner(&mut source.value);
    settle_state_clause_fixture(&mut source.value);
    for node in source.value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
    {
        node["dependencies"]
            .as_array_mut()
            .expect("dependencies")
            .sort_by(id_order);
    }
    settle_state_clause_fixture(&mut source.value);
    add_local_state_operation_contract_records(&mut source.value);
    let source_anchor_position = source.at("state", "operation_anchor");
    let source_package = match read(&source.value) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("expected source operation admission, got {other:?}"),
    };
    let source_anchor = source_package
        .graph()
        .node(source_anchor_position)
        .expect("graph position exists")
        .node_id()
        .into_owned();
    assert_eq!(
        selected
            .read(&source_package, &source_anchor)
            .expect_err("foreign source package")
            .code,
        SelectedOperationMemberErrorCode::ForeignPackage
    );
    let source_row = SelectedOperationMemberRow {
        anchor: source_anchor,
        selected_document: ORDERS.into(),
        declaring_form: ModelForm::ObjectType,
        original_model_identity: ORDER_NODE.into(),
        original_operation_identity: format!("{ORDER_NODE}/scaled").into(),
        selected_operation_identity: SelectedOperationIdentity::new(
            filament_contract_model::exact_fixture::effective(
                None,
                filament_contract_model::exact_fixture::original(ORDERS, ORDER_NODE),
            ),
            "scaled",
        ),
    };
    assert_eq!(
        SelectedOperationMembers::from_stage_rows(&source_package, [source_row], 16)
            .expect_err("source anchor has no selected model member")
            .code,
        SelectedOperationMemberErrorCode::UnavailableWitness
    );
}

/// Trace: FR-354-AC-3, FR-354-AC-7.
#[trace("FR-352-AC-10", "FR-354-AC-3", "FR-354-AC-7")]
#[test]
fn model_operation_callable_joins_selected_body_and_frame() {
    let mut fixture = ModelPackage::new();
    let parameters = [fixture.parameter_key("self"), fixture.parameter_key("n")];
    let expression = nodes(&fixture.value)
        .iter()
        .find(|node| node["node_tag"] == "expression")
        .expect("fixture expression")
        .clone();
    let body_target = expression["node_id"].clone();
    let operation = format!("{ORDER_NODE}/scaled");
    let function_id = structural_id(
        ORDERS,
        vec![
            json!("function"),
            json!("pure_function"),
            json!(operation),
            json!("body"),
        ],
        0,
    );
    let mut dependencies = [
        node_id(&parameters[0]),
        node_id(&parameters[1]),
        body_target.clone(),
    ];
    dependencies.sort_by(id_order);
    let function = json!({
        "node_id": function_id,
        "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": "function", "semantic_form": "pure_function",
        "check_mode": "linked",
        "semantic_type": body_target,
        "dependencies": dependencies,
        "occurrences": [{"role": "expression", "ordinal": 0}],
        "owner": {"kind": "model", "identity": ORDERS, "node": operation},
        "body": {"term": "aggregate", "members": [
            binding("clause", text("body")),
            binding("parameters", json!({"term": "aggregate", "members": [
                reference(&parameters[0]), reference(&parameters[1])
            ]})),
            binding("body", json!({"term": "reference", "target": body_target})),
        ]},
    });
    fixture.value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(function);
    let first_anchor = position(&fixture.value, "state", "operation_anchor");
    let pre_point = json!({"kind": "pre", "operation": "scaled"});
    fixture.value["semantic_graph"]["nodes"][first_anchor]["body"]["members"]
        .as_array_mut()
        .expect("anchor members")
        .push(binding("execution_point", pre_point.clone()));
    let precondition = nodes(&fixture.value)
        .iter()
        .position(|node| node["body"]["operation"]["member"]["clause"] == "precondition")
        .expect("precondition clause");
    fixture.value["semantic_graph"]["nodes"][precondition]["body"]["operation"]["member"]["execution_point"] =
        pre_point;
    let mut second_anchor = nodes(&fixture.value)[first_anchor].clone();
    second_anchor["node_id"] = node_id(&"d9".repeat(32));
    second_anchor["body"]["members"][3]["value"]["kind"] = json!("post");
    fixture.value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(second_anchor);
    let postcondition = nodes(&fixture.value)
        .iter()
        .position(|node| node["body"]["operation"]["member"]["clause"] == "postcondition")
        .expect("postcondition clause");
    fixture.value["semantic_graph"]["nodes"][postcondition]["body"]["operation"]["member"]["execution_point"] =
        json!({"kind": "post", "operation": "scaled"});
    let second_id = node_id(&"d9".repeat(32));
    let original_id = nodes(&fixture.value)[first_anchor]["node_id"].clone();
    fixture.value["semantic_graph"]["nodes"][postcondition]["body"]["arguments"][1]["target"] =
        second_id.clone();
    for dependency in fixture.value["semantic_graph"]["nodes"][postcondition]["dependencies"]
        .as_array_mut()
        .expect("postcondition dependencies")
    {
        if *dependency == original_id {
            *dependency = second_id.clone();
        }
    }
    fixture.value["semantic_graph"]["nodes"][postcondition]["dependencies"]
        .as_array_mut()
        .expect("postcondition dependencies")
        .sort_by(id_order);
    settle_state_clause_fixture(&mut fixture.value);
    let admitted = match read_model(&fixture.value) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("body function fixture admission: {other:?}"),
    };
    let anchor = nodes(&fixture.value)
        .iter()
        .find(|node| node["semantic_form"] == "operation_anchor")
        .expect("anchor");
    let anchor_id: CheckedNodeId =
        serde_json::from_value(anchor["node_id"].clone()).expect("anchor id");
    let row = SelectedOperationMemberRow {
        anchor: anchor_id.clone(),
        selected_document: ORDERS.into(),
        declaring_form: ModelForm::ObjectType,
        original_model_identity: ORDER_NODE.into(),
        original_operation_identity: format!("{ORDER_NODE}/scaled").into(),
        selected_operation_identity: SelectedOperationIdentity::new(
            filament_contract_model::exact_fixture::effective(
                None,
                filament_contract_model::exact_fixture::original(ORDERS, ORDER_NODE),
            ),
            "scaled",
        ),
    };
    let other_anchor_id = admitted
        .graph()
        .nodes()
        .find(|node| {
            node.semantic_form().as_ref() == "operation_anchor" && *node.node_id != anchor_id
        })
        .map(|node| node.to_owned_wire())
        .expect("second execution point")
        .node_id
        .clone();
    let mut other_row = row.clone();
    other_row.anchor = other_anchor_id.clone();
    let selected =
        SelectedOperationMembers::from_stage_rows(&admitted, [row.clone(), other_row.clone()], 32)
            .expect("selected operation witness");
    let table = admitted
        .callable_table(&selected, 100_000)
        .expect("joined callables");
    let cloned = admitted.clone();
    let cloned_selected =
        SelectedOperationMembers::from_stage_rows(&cloned, [row.clone(), other_row.clone()], 32)
            .expect("clone witness");
    assert_eq!(
        admitted.callable_table(&selected, 100_000),
        cloned.callable_table(&cloned_selected, 100_000)
    );
    let one_under = admitted
        .callable_table(&selected, table.work() - 1)
        .expect_err("operation work one under");
    assert_eq!(one_under.code, CheckedCallableReadErrorCode::WorkLimit);
    assert_eq!(one_under.work, table.work());
    let missing = SelectedOperationMembers::from_stage_rows(&admitted, [], 0).unwrap();
    assert_eq!(
        admitted
            .callable_table(&missing, 100_000)
            .expect_err("missing row")
            .code,
        CheckedCallableReadErrorCode::UnavailableWitness
    );
    assert_eq!(
        admitted
            .callable_table(&cloned_selected, 100_000)
            .expect_err("foreign package witness")
            .code,
        CheckedCallableReadErrorCode::ForeignSelectedJoin
    );
    let operation_row = table.rows().iter().find(|row| {
        matches!(&row.identity, CheckedCallableIdentity::Operation { anchor, .. } if anchor == &anchor_id)
    }).expect("selected operation row");
    assert_eq!(
        operation_row.identity,
        CheckedCallableIdentity::Operation {
            anchor: anchor_id.clone(),
            member: row.original_operation_identity.clone(),
            selected: row.selected_operation_identity.clone(),
        }
    );
    assert_eq!(operation_row.parameters.len(), 2);
    let other_operation = table.rows().iter().find(|row| {
        matches!(&row.identity, CheckedCallableIdentity::Operation { anchor, .. } if anchor == &other_anchor_id)
    }).expect("second execution-point row");
    assert_eq!(other_operation.body, operation_row.body);
    assert_ne!(other_anchor_id, anchor_id);
    let frame = operation_row.frame.as_ref().expect("admitted frame handle");
    assert!(matches!(
        admitted.term(frame),
        Some(CheckedTerm::Frame { .. })
    ));
    assert!(admitted.term(&operation_row.body).is_some());

    let mut empty_frame = fixture.value.clone();
    let frame_at = position(&empty_frame, "state", "frame");
    empty_frame["semantic_graph"]["nodes"][frame_at]["body"] = json!({
        "term": "frame", "modifies": [], "creates": [],
        "deletes": [], "deletes_scoped": []
    });
    settle_state_clause_fixture(&mut empty_frame);
    let empty_admitted = match read_model(&empty_frame) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("empty frame fixture admission: {other:?}"),
    };
    let empty_selected = SelectedOperationMembers::from_stage_rows(
        &empty_admitted,
        [row.clone(), other_row.clone()],
        32,
    )
    .expect("empty frame witness");
    let empty_table = empty_admitted
        .callable_table(&empty_selected, 100_000)
        .expect("empty frame callable");
    let operation = empty_table.rows().iter().find(|row| {
        matches!(&row.identity, CheckedCallableIdentity::Operation { anchor, .. } if anchor == &anchor_id)
    }).expect("operation with empty frame");
    let empty_id = operation
        .frame
        .as_ref()
        .expect("empty frame remains present");
    assert!(
        matches!(empty_admitted.term(empty_id), Some(CheckedTerm::Frame {
        modifies, creates, deletes, deletes_scoped
    }) if modifies.is_empty() && creates.is_empty() && deletes.is_empty() && deletes_scoped.is_empty())
    );

    let mut bodyless = fixture.value.clone();
    let function_at = nodes(&bodyless)
        .iter()
        .position(|node| {
            node["node_tag"] == "function"
                && node["owner"]["node"] == format!("{ORDER_NODE}/scaled")
        })
        .expect("selected body function");
    bodyless["semantic_graph"]["nodes"][function_at]["body"]["members"] =
        json!([binding("clause", text("body"))]);
    bodyless["semantic_graph"]["nodes"][function_at]["dependencies"] = json!([]);
    settle_state_clause_fixture(&mut bodyless);
    let bodyless_admitted = match read_model(&bodyless) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("bodyless clause fixture admission: {other:?}"),
    };
    let bodyless_selected =
        SelectedOperationMembers::from_stage_rows(&bodyless_admitted, [row, other_row], 32)
            .expect("bodyless witness");
    assert_eq!(
        bodyless_admitted
            .callable_table(&bodyless_selected, 100_000)
            .expect_err("operation body is absent")
            .code,
        CheckedCallableReadErrorCode::MissingBody,
    );
}

/// A step relation that reads whole, and one whose execution alias is not text,
/// hold only leased storage: every bound below the read's live need stops on
/// storage with nothing live, and the least bound reads like an ample one; the
/// refusal is the step's own.
#[trace("TC-472", "FR-038-AC-511")]
#[test]
fn step_relation_reads_and_refusals_hold_only_leased_storage() {
    use crate::support::checked_package::read_under_storage_steps;
    use filament_contract_model::CheckedPackageV2BudgetedReadResult as Budgeted;
    let read = |package: &Value, evidence: &CheckedPackageEvidence| {
        read_under_storage_steps(
            &canonical(package),
            evidence,
            CheckedPackageReadLimits::bounded(),
        )
    };
    let package = step_relation_package();
    let relation = position(&package, "claim", "step_relation");
    let evidence = step_relation_evidence(&package);
    let result = read(&package, &evidence);
    assert!(
        matches!(result, Budgeted::Admitted(_)),
        "the relation admits"
    );
    let mut refused = package.clone();
    let alias = &mut refused["semantic_graph"]["nodes"][relation]["body"]["members"][1]["value"]["members"]
        [0]["value"]["members"][0]["value"];
    alias["value_kind"] = json!("boolean");
    alias["value"] = json!(true);
    settle_step_relation(&mut refused);
    let refused_relation = position(&refused, "claim", "step_relation");
    let result = read(&refused, &evidence);
    let Budgeted::Refused(refusal) = result else {
        panic!("an execution alias that is not text refuses: {result:?}");
    };
    assert!(
        refusal.loci[0].path.as_ref().is_some_and(|path| path
            .as_str()
            .starts_with(&format!("/semantic_graph/nodes/{refused_relation}/body"))),
        "the refusal is the step relation's own: {:?}",
        refusal.loci
    );
}

/// The step relation body step builds its alias, variable and binder tables,
/// its walk worklist and its seen-set on the caller's budget, each charged
/// before it is made at the relation's node (FR-038-AC-504).
#[trace("TC-472", "FR-038-AC-504")]
#[test]
fn step_relation_tables_are_charged_to_the_read_budget_at_the_relation_node() {
    use crate::checked_package_v2_graph_read_storage::{
        assert_exact_and_one_short, stage_requests,
    };
    let package = step_relation_package();
    let relation = position(&package, "claim", "step_relation");
    let evidence = step_relation_evidence(&package);
    let bytes = canonical(&package);
    let read = |budget: &mut filament_contract_model::NativeJoinBudget| {
        crate::fspec_read_proof::read_budget_and_account(
            &bytes,
            CheckedPackageReadLimits::bounded(),
            &evidence,
            budget,
        )
    };
    let requests = stage_requests(&read, filament_contract_model::PackageReadStage::Graph);
    let at_relation: Vec<_> = requests
        .iter()
        .filter(|request| request.index == relation && request.form == "claim")
        .collect();
    assert!(
        at_relation.len() >= 5,
        "the relation's tables are charged at its node: {at_relation:?}"
    );
    assert_exact_and_one_short(&read, &requests);
}

/// The relation's two aliases `V` and `W` over one model root, `V` first used
/// by `x` and `W` by `y`, carrying `declared` as its declaration order.
fn declaration_order_package(declared: Option<&[&str]>) -> Value {
    let base = step_relation_package();
    rekey_step_relation(base, |node| {
        let members = node["body"]["members"].as_array_mut().expect("body");
        let model = members[0]["value"]["members"][0]["value"]["target"].clone();
        members[0]["value"]["members"]
            .as_array_mut()
            .expect("subjects")
            .push(binding(
                "W",
                json!({"term": "reference", "target": model.clone()}),
            ));
        members[1]["value"]["members"][1]["value"]["members"][0]["value"]["value"] = json!("W");
        let invariant = members[2]["value"]["members"][0]["value"].clone();
        members[2]["value"]["members"]
            .as_array_mut()
            .expect("invariants")
            .push(binding("W", invariant));
        if let Some(declared) = declared {
            let entries = declared
                .iter()
                .map(|alias| binding(alias, json!({"term": "reference", "target": model})))
                .collect::<Vec<_>>();
            members.push(binding(
                "subject_declaration_order",
                json!({"term": "aggregate", "members": entries}),
            ));
        }
    })
}

fn admitted_relation(package: &Value) -> CheckedPackageV2 {
    match read(package) {
        CheckedPackageV2ReadResult::Admitted(package) => *package,
        other => panic!("baseline must admit: {other:?}"),
    }
}

fn declared_order(package: &CheckedPackageV2) -> Option<Vec<(String, CheckedNodeId)>> {
    let relation = package
        .graph()
        .nodes()
        .find(|node| node.semantic_form().as_ref() == "step_relation")
        .map(|node| node.to_owned_wire())
        .expect("relation");
    relation
        .step_relation_subject_declaration_order()
        .map(|order| {
            assert_eq!(order.len(), order.size_hint().0);
            order
                .map(|(alias, root)| (alias.to_owned(), root.clone()))
                .collect()
        })
}

/// Trace: FR-351-AC-8
#[trace("FR-351-AC-8")]
#[test]
fn step_relation_declaration_order_is_optional_and_legacy_four_binding_admits() {
    let legacy = step_relation_package();
    let relation = position(&legacy, "claim", "step_relation");
    assert_eq!(
        legacy["semantic_graph"]["nodes"][relation]["body"]["members"]
            .as_array()
            .expect("members")
            .len(),
        4
    );
    let admitted = admitted_relation(&legacy);
    assert_eq!(declared_order(&admitted), None);
    let with_member = declaration_order_package(Some(&["V", "W"]));
    let without_member = declaration_order_package(None);
    let (with_member, without_member) = (
        admitted_relation(&with_member),
        admitted_relation(&without_member),
    );
    assert_eq!(declared_order(&without_member), None);
    let body = |package: &CheckedPackageV2| {
        package
            .graph()
            .nodes()
            .find(|node| node.semantic_form().as_ref() == "step_relation")
            .and_then(|node| node.to_owned_wire().step_relation_body())
            .expect("typed body")
    };
    assert_eq!(body(&with_member), body(&without_member));
    assert_eq!(
        declared_order(&with_member).expect("present").len(),
        2,
        "the member is exposed once present"
    );
}

/// Trace: FR-351-AC-6, FR-351-AC-7
#[trace("FR-351-AC-6", "FR-351-AC-7")]
#[test]
fn step_relation_declaration_order_preserves_supplied_order_over_one_root_and_roundtrips() {
    let package = declaration_order_package(Some(&["W", "V"]));
    let relation = position(&package, "claim", "step_relation");
    let model = package["semantic_graph"]["nodes"][relation]["body"]["members"][0]["value"]
        ["members"][0]["value"]["target"]
        .clone();
    let model: CheckedNodeId = serde_json::from_value(model).expect("model root id");
    let admitted = admitted_relation(&package);
    let expected = vec![("W".to_owned(), model.clone()), ("V".to_owned(), model)];
    assert_eq!(declared_order(&admitted), Some(expected.clone()));
    let first_use = admitted
        .graph()
        .nodes()
        .find(|node| node.semantic_form().as_ref() == "step_relation")
        .and_then(|node| node.to_owned_wire().step_relation_body())
        .expect("typed body")
        .subjects
        .into_iter()
        .map(|(alias, _)| alias.to_string())
        .collect::<Vec<_>>();
    assert_eq!(first_use, ["V", "W"], "first-use subjects are unchanged");
    let bytes = encode_checked_package_v2_with_requirement_items(
        admitted.name(),
        admitted.lock(),
        &admitted.graph().to_owned_wire(),
        CheckedPackageSourceCorrespondenceRef {
            source_map: admitted.source_map(),
            refinement_step_rows: admitted.refinement_step_rows(),
        },
        filament_contract_model::CheckedPackageSidecarsRef {
            temporal_clause_names: admitted.temporal_clause_names(),
            claim_names: admitted.claim_names(),
            operation_effects: None,
            operation_bodies: None,
            checked_term_data: admitted.checked_term_data(),
            temporal_bindings: admitted.temporal_bindings(),
            schedulability_claims: None,
        },
        Some(admitted.requirement_items()),
        admitted.capability_report(),
        admitted.diagnostics(),
        Limits::new(u64::MAX),
    )
    .expect("canonical writer");
    match crate::read_and_account(
        &bytes,
        CheckedPackageReadLimits::bounded(),
        &step_relation_evidence(&package),
    ) {
        CheckedPackageV2ReadResult::Admitted(reloaded) => {
            assert_eq!(declared_order(&reloaded), Some(expected));
        }
        other => panic!("written package must read back: {other:?}"),
    }
}

/// Trace: FR-351-AC-9, FR-351-AC-11
#[trace("FR-351-AC-9", "FR-351-AC-11")]
#[test]
fn step_relation_declaration_order_refuses_each_defect_at_its_pointer() {
    admitted_relation(&declaration_order_package(Some(&["W", "V"])));
    let anchor = nodes(&step_relation_package())
        .iter()
        .find(|node| node["node_tag"] == "state" && node["semantic_form"] == "operation_anchor")
        .expect("anchor")["node_id"]
        .clone();
    let edit = |change: &dyn Fn(&mut Value)| {
        rekey_step_relation(declaration_order_package(Some(&["W", "V"])), |node| {
            change(&mut node["body"]["members"][4]);
        })
    };
    let check = |case: &str, package: &Value, tail: &str| {
        let at = position(package, "claim", "step_relation");
        expect(
            case,
            package,
            Code::InvalidSemanticGraph,
            None,
            &format!("/semantic_graph/nodes/{at}/body/members/4{tail}"),
            None,
        );
    };
    let model = declaration_order_package(None)["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "step_relation")
        .expect("claim")["body"]["members"][0]["value"]["members"][0]["value"]["target"]
        .clone();
    let reference = |target: &Value| json!({"term": "reference", "target": target});
    check(
        "wrong binding name",
        &edit(&|member| member["name"] = json!("declaration_order")),
        "",
    );
    check(
        "non-group value",
        &edit(&|member| member["value"] = text("W")),
        "/value",
    );
    check(
        "malformed entry",
        &edit(&|member| member["value"]["members"][1] = text("W")),
        "/value/members/1",
    );
    check(
        "duplicate alias",
        &edit(&|member| member["value"]["members"][1]["name"] = json!("W")),
        "/value/members/1/name",
    );
    check(
        "unknown alias",
        &edit(&|member| member["value"]["members"][1]["name"] = json!("Z")),
        "/value/members/1/name",
    );
    check(
        "non-reference value",
        &edit(&|member| member["value"]["members"][0]["value"] = text("W")),
        "/value/members/0/value/target",
    );
    check(
        "wrong root join",
        &edit(&|member| {
            member["value"]["members"][0]["value"] = reference(&anchor);
        }),
        "/value/members/0/value/target",
    );
    check(
        "omitted alias",
        &edit(&|member| {
            member["value"]["members"]
                .as_array_mut()
                .expect("entries")
                .pop();
        }),
        "/value/members/1",
    );
    check(
        "empty group omits the first slot",
        &edit(&|member| member["value"]["members"] = json!([])),
        "/value/members/0",
    );
    check(
        "supplied offender precedes the omitted alias",
        &edit(&|member| {
            member["value"]["members"] = json!([binding("Z", reference(&model))]);
        }),
        "/value/members/0/name",
    );
    check(
        "first supplied offender wins, shape or join",
        &edit(&|member| {
            member["value"]["members"][0]["value"] = reference(&anchor);
            member["value"]["members"][1] = text("W");
        }),
        "/value/members/0/value/target",
    );
    let sixth = rekey_step_relation(declaration_order_package(Some(&["W", "V"])), |node| {
        node["body"]["members"]
            .as_array_mut()
            .expect("members")
            .push(binding(
                "extra",
                json!({"term": "aggregate", "members": []}),
            ));
    });
    let at = position(&sixth, "claim", "step_relation");
    expect(
        "sixth binding",
        &sixth,
        Code::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{at}/body/members/5"),
        None,
    );
}

/// Trace: FR-351-AC-6
#[trace("FR-351-AC-6")]
#[test]
fn step_relation_first_use_subject_controls_survive_the_declaration_order() {
    let package = rekey_step_relation(declaration_order_package(Some(&["W", "V"])), |node| {
        node["body"]["members"][0]["value"]["members"]
            .as_array_mut()
            .expect("subjects")
            .swap(0, 1);
    });
    let at = position(&package, "claim", "step_relation");
    expect(
        "subjects must stay in first-use order",
        &package,
        Code::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{at}/body/members/0/value/members/0"),
        None,
    );
}

/// Two aliases over two distinct model roots, `V` over the relation's own
/// root and `W` over a second selected root, carrying `declared` as
/// `(alias, root)` pairs where root 0 is `V`'s and root 1 is `W`'s.
fn two_root_package(declared: &[(&str, usize)]) -> (Value, [Value; 2]) {
    let mut base = step_relation_package();
    select_model(&mut base, "test/other");
    let second = json!({"package": "test/other", "path": ["model", "model_root"], "ordinal": 0});
    let first = nodes(&base)
        .iter()
        .find(|node| node["semantic_form"] == "model_root" && node["node_id"] != second)
        .expect("relation root")["node_id"]
        .clone();
    let roots = [first, second];
    let package = rekey_step_relation(base, |node| {
        let members = node["body"]["members"].as_array_mut().expect("body");
        members[0]["value"]["members"]
            .as_array_mut()
            .expect("subjects")
            .push(binding(
                "A",
                json!({"term": "reference", "target": roots[1].clone()}),
            ));
        members[1]["value"]["members"][1]["value"]["members"][0]["value"]["value"] = json!("A");
        let invariant = members[2]["value"]["members"][0]["value"].clone();
        members[2]["value"]["members"]
            .as_array_mut()
            .expect("invariants")
            .push(binding("A", invariant));
        let entries = declared
            .iter()
            .map(|&(alias, root)| {
                binding(
                    alias,
                    json!({"term": "reference", "target": roots[root].clone()}),
                )
            })
            .collect::<Vec<_>>();
        members.push(binding(
            "subject_declaration_order",
            json!({"term": "aggregate", "members": entries}),
        ));
    });
    (package, roots)
}

/// Trace: FR-351-AC-10
#[trace("FR-351-AC-10")]
#[test]
fn step_relation_declaration_order_joins_each_alias_to_its_own_distinct_root() {
    let (swapped, roots) = two_root_package(&[("A", 0), ("V", 1)]);
    assert_ne!(roots[0], roots[1], "two distinct selected model roots");
    let at = position(&swapped, "claim", "step_relation");
    let pointer = format!("/semantic_graph/nodes/{at}/body/members/4/value/members");
    // Each target is a legitimate selected subject root, but the wrong alias's.
    expect(
        "both entries swapped",
        &swapped,
        Code::InvalidSemanticGraph,
        None,
        &format!("{pointer}/0/value/target"),
        None,
    );
    let (one_swapped, _) = two_root_package(&[("V", 1), ("A", 1)]);
    expect(
        "first alias joined to the other root",
        &one_swapped,
        Code::InvalidSemanticGraph,
        None,
        &format!("{pointer}/0/value/target"),
        None,
    );
    let (second_only, _) = two_root_package(&[("V", 0), ("A", 0)]);
    expect(
        "second alias joined to the other root",
        &second_only,
        Code::InvalidSemanticGraph,
        None,
        &format!("{pointer}/1/value/target"),
        None,
    );
    // The correct join passes the order check; the relation then stops at
    // the execution `y` whose operation anchor is not over `W`'s second root.
    let (joined, _) = two_root_package(&[("A", 1), ("V", 0)]);
    expect(
        "correct join reaches the later operation join",
        &joined,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!(
            "/semantic_graph/nodes/{at}/body/members/1/value/members/1/value/members/1/value/target"
        ),
        None,
    );
}

/// Trace: FR-351-AC-12
#[trace("FR-351-AC-12")]
#[test]
fn step_relation_declaration_order_has_one_stated_position_among_the_body_checks() {
    let object = nodes(&step_relation_package())
        .iter()
        .find(|node| node["node_tag"] == "model" && node["semantic_form"] == "object_type")
        .expect("object")["node_id"]
        .clone();
    let anchor = nodes(&step_relation_package())
        .iter()
        .find(|node| node["node_tag"] == "state" && node["semantic_form"] == "operation_anchor")
        .expect("anchor")["node_id"]
        .clone();
    let wrong_operation = |node: &mut Value| {
        node["body"]["members"][1]["value"]["members"][1]["value"]["members"][1]["value"]["target"] =
            object.clone();
    };
    let at = |package: &Value| position(package, "claim", "step_relation");
    let prefix = |package: &Value| format!("/semantic_graph/nodes/{}/body/members", at(package));
    // The operation defect alone is reported at the operation target.
    let operation_only = rekey_step_relation(
        declaration_order_package(Some(&["W", "V"])),
        wrong_operation,
    );
    expect(
        "operation defect alone",
        &operation_only,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!(
            "{}/1/value/members/1/value/members/1/value/target",
            prefix(&operation_only)
        ),
        None,
    );
    // Added to a declaration-order join defect, the order check comes first.
    let both = rekey_step_relation(declaration_order_package(Some(&["W", "V"])), |node| {
        wrong_operation(node);
        node["body"]["members"][4]["value"]["members"][0]["value"] =
            json!({"term": "reference", "target": anchor.clone()});
    });
    expect(
        "order join before operation target",
        &both,
        Code::InvalidSemanticGraph,
        None,
        &format!("{}/4/value/members/0/value/target", prefix(&both)),
        None,
    );
    // A wrong subject target is reported before any declaration-order defect.
    let subject = rekey_step_relation(declaration_order_package(Some(&["W", "V"])), |node| {
        node["body"]["members"][0]["value"]["members"][0]["value"] =
            json!({"term": "reference", "target": anchor.clone()});
    });
    expect(
        "subject target before order",
        &subject,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &format!("{}/0/value/members/0/value/target", prefix(&subject)),
        None,
    );
    // The body's own layout keeps priority over the declaration binding's shape.
    let layout = rekey_step_relation(declaration_order_package(Some(&["W", "V"])), |node| {
        node["body"]["members"][0]["value"] = text("subjects");
        node["body"]["members"][4]["value"] = text("order");
    });
    expect(
        "subjects shape before declaration shape",
        &layout,
        Code::InvalidSemanticGraph,
        None,
        &format!("{}/0/value", prefix(&layout)),
        None,
    );
    let declaration_only =
        rekey_step_relation(declaration_order_package(Some(&["W", "V"])), |node| {
            node["body"]["members"][4]["value"] = text("order");
        });
    expect(
        "declaration shape alone",
        &declaration_only,
        Code::InvalidSemanticGraph,
        None,
        &format!("{}/4/value", prefix(&declaration_only)),
        None,
    );
}

/// Trace: FR-351-AC-13
#[trace("FR-351-AC-13")]
#[test]
fn step_relation_declaration_order_storage_is_bounded_at_the_relation() {
    use crate::checked_package_v2_graph_read_storage::{
        assert_exact_and_one_short, stage_requests,
    };
    let with = declaration_order_package(Some(&["W", "V"]));
    let without = declaration_order_package(None);
    let relation = position(&with, "claim", "step_relation");
    assert_eq!(relation, position(&without, "claim", "step_relation"));
    let relation_storage = |package: &Value| {
        let evidence = step_relation_evidence(package);
        let bytes = canonical(package);
        let read = move |budget: &mut filament_contract_model::NativeJoinBudget| {
            crate::fspec_read_proof::read_budget_and_account(
                &bytes,
                CheckedPackageReadLimits::bounded(),
                &evidence,
                budget,
            )
        };
        let requests = stage_requests(&read, filament_contract_model::PackageReadStage::Graph);
        assert_exact_and_one_short(&read, &requests);
        requests
            .iter()
            .filter(|request| request.index == relation && request.form == "claim")
            .map(|request| request.amount)
            .sum::<u128>()
    };
    let (declared_storage, legacy_storage) =
        (relation_storage(&with), relation_storage(&without));
    assert!(
        declared_storage > legacy_storage,
        "the declared relation's effective order table adds live storage: {declared_storage} > {legacy_storage}"
    );
}

/// Trace: FR-351-AC-13
#[trace("FR-351-AC-13")]
#[test]
fn step_relation_declaration_order_work_is_charged_per_entry() {
    // Each supplied entry is one unit of work at the relation, charged before
    // it is read. Two packages with identical terms, each refused at its first
    // unknown alias, differ only in how many entries were charged before it.
    let work = |package: &Value| {
        let evidence = step_relation_evidence(package);
        let mut budget = filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX);
        let result = crate::fspec_read_proof::read_budget_and_account(
            &canonical(package),
            CheckedPackageReadLimits::bounded(),
            &evidence,
            &mut budget,
        );
        assert!(
            matches!(
                result,
                filament_contract_model::CheckedPackageV2BudgetedReadResult::Refused(_)
            ),
            "{result:?}"
        );
        budget.visits()
    };
    let after_one_entry = work(&declaration_order_package(Some(&["Z", "V"])));
    let after_two_entries = work(&declaration_order_package(Some(&["W", "Z"])));
    assert_eq!(after_two_entries - after_one_entry, 1);
}

const SECURE_DET: &[u8] = include_bytes!("../fixtures/hp1-secure-det/package.json");

/// The `test/vault` model the genuine FSL package selects: an object `Vault`
/// with `Bit` (`Int[0, 1]`) fields `l` and `h` and an operation `step(i: Bit)`.
fn vault_model_document() -> Value {
    let one = json!({"lower": 1, "upper": 1, "ordered": false, "unique": true});
    let field = |name: &str| {
        json!({
            "identity": format!("ix://test/vault/Vault/{name}"), "name": name,
            "typeRef": "ix://test/vault/Bit", "presence": "required", "nullable": false,
            "defaultKind": "none", "multiplicity": one,
        })
    };
    json!({
        "contractVersion": "2.0.0",
        "package": {"identity": "test/vault", "version": "1"},
        "constructs": [{
            "kind": {"module": "test/vault", "name": "entity"},
            "construct": {"meaning": "filament.meaning.model.object-type/v1"},
        }, {
            "kind": {"module": "test/vault", "name": "bit"},
            "construct": {"meaning": "filament.meaning.model.value-type/v1"},
        }],
        "types": [{
            "identity": "ix://test/vault/Bit", "displayName": "Bit",
            "kind": {"module": "test/vault", "name": "bit"},
            "roles": [], "extensions": [], "unknownPolicy": "reject", "scalar": "integer",
            "constraints": [
                {"keyword": "min", "operands": {"value": 0}},
                {"keyword": "max", "operands": {"value": 1}},
            ],
        }, {
            "identity": "ix://test/vault/Vault", "displayName": "Vault",
            "kind": {"module": "test/vault", "name": "entity"},
            "roles": [], "constraints": [], "extensions": [], "unknownPolicy": "reject",
            "supertypes": [],
            "fields": [field("l"), field("h")],
            "operations": [{
                "identity": "ix://test/vault/Vault/step", "name": "step",
                "frame": {"modifies_receiver": ["ix://test/vault/Vault/l"]},
                "params": [{"name": "i", "presence": "required", "typeRef": "ix://test/vault/Bit", "multiplicity": one}],
            }],
        }],
    })
}

fn read_secure_det(package: &Value) -> CheckedPackageV2ReadResult {
    let evidence = evidence_with_document(package, "test/vault", &vault_model_document());
    crate::read_and_account(
        &canonical(package),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    )
}

fn read_current_secure_det(package: &Value) -> CheckedPackageV2ReadResult {
    let document: Value =
        serde_json::from_str(include_str!("../fixtures/hp1-secure-det/model.json")).unwrap();
    let bit = document["types"]
        .as_array()
        .unwrap()
        .iter()
        .find(|ty| ty["identity"] == "ix://test/vault/Bit")
        .unwrap();
    assert_eq!(bit["scalar"], "integer");
    assert!(
        bit["constraints"]
            .as_array()
            .unwrap()
            .iter()
            .any(|constraint| constraint["keyword"] == "min"
                && constraint["operands"]["value"] == "0")
    );
    assert!(
        bit["constraints"]
            .as_array()
            .unwrap()
            .iter()
            .any(|constraint| constraint["keyword"] == "max"
                && constraint["operands"]["value"] == "1")
    );
    let evidence = evidence_with_document(package, "test/vault", &document);
    crate::read_and_account(
        &canonical(package),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    )
}

fn secure_det() -> Value {
    serde_json::from_slice(SECURE_DET).expect("genuine FSL package")
}

const PARAMETERS_AT: &str = "body/members/1/value/members";

fn refusal_of(case: &str, package: &Value) -> CheckedPackageRefusal {
    match read_secure_det(package) {
        CheckedPackageV2ReadResult::Refused(refusal) => refusal,
        other => panic!("{case}: expected a refusal, read {other:?}"),
    }
}

fn refusal_path(refusal: &CheckedPackageRefusal) -> String {
    refusal.loci[0]
        .path
        .as_ref()
        .map(|path| path.as_str().to_owned())
        .expect("refusal pointer")
}

/// Current genuine emission already lists each execution's actual operation
/// postcondition. The older malformed emission remains the negative control.
fn secure_det_with_postconditions() -> Value {
    let mut package: Value = serde_json::from_slice(include_bytes!(
        "../fixtures/hp1-secure-det/current-package.json"
    ))
    .unwrap();
    resolve_operands(&mut package);
    let clause = nodes(&package)
        .iter()
        .find(|node| node["semantic_form"] == "state_clause")
        .expect("postcondition clause")["node_id"]
        .clone();
    let at = position(&package, "claim", "step_relation");
    let relation = &package["semantic_graph"]["nodes"][at];
    for execution in relation["body"]["members"][1]["value"]["members"]
        .as_array()
        .expect("executions")
    {
        assert_eq!(
            execution["value"]["members"][4]["value"]["members"],
            json!([{"term": "reference", "target": clause}]),
            "the actual producer retains the operation's original postcondition link"
        );
    }
    let dependencies = relation["dependencies"].as_array().expect("dependencies");
    assert!(dependencies.contains(&clause));
    package
}

/// FR-351-AC-2 over FR-322's structural-key identity rule: the execution
/// parameter `i : Bit` of the package FSL emits for a source `hyper`
/// relation holds an index-bearing integer-range type ID that resolves to
/// the integer range 0..1 the model's `Bit` derives, so the parameter join
/// admits and the refusal moves past the parameters to the postconditions.
#[trace("FR-351-AC-2")]
#[test]
fn step_relation_parameter_type_joins_by_resolved_structural_key() {
    let package = secure_det();
    assert_eq!(canonical(&package), SECURE_DET, "the fixture is canonical");
    let at = position(&package, "claim", "step_relation");
    let refusal = refusal_of("genuine bytes", &package);
    assert_eq!(refusal.code, Code::InvalidModelBinding, "{refusal:?}");
    assert_eq!(
        refusal.cause,
        Some(Cause::MalformedDeclaration),
        "{refusal:?}"
    );
    assert_eq!(
        refusal_path(&refusal),
        format!("/semantic_graph/nodes/{at}/{PARAMETERS_AT}/0/value/members/4/value"),
        "{refusal:?}"
    );
    match read_current_secure_det(&secure_det_with_postconditions()) {
        CheckedPackageV2ReadResult::Admitted(_) => {}
        other => panic!("the relation with its postconditions admits, read {other:?}"),
    }
}

/// FR-351-AC-2: the second execution's well-formed parameter, retyped to the
/// existing Boolean or unbounded Integer node, still refuses at that
/// execution's parameters.
#[trace("FR-351-AC-2")]
#[test]
fn step_relation_parameter_of_another_resolved_type_refuses() {
    let base = secure_det_with_postconditions();
    let at = position(&base, "claim", "step_relation");
    for form in ["boolean", "integer"] {
        let wrong = nodes(&base)
            .iter()
            .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == form)
            .expect("scalar type")["node_id"]
            .clone();
        let mut package = base.clone();
        let retyped = package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .iter_mut()
            .filter(|node| {
                node["semantic_form"] == "parameter"
                    && node["body"]["members"][0]["value"]["value"] == "i"
                    && node["body"]["members"][1]["value"]["value"] == "3"
            })
            .map(|node| node["semantic_type"] = wrong.clone())
            .count();
        assert_eq!(retyped, 1, "{form}");
        let CheckedPackageV2ReadResult::Refused(refusal) = read_current_secure_det(&package) else {
            panic!("{form}: the malformed parameter must refuse")
        };
        assert_eq!(
            refusal.code,
            Code::InvalidModelBinding,
            "{form}: {refusal:?}"
        );
        assert_eq!(
            refusal.cause,
            Some(Cause::MalformedDeclaration),
            "{form}: {refusal:?}"
        );
        assert_eq!(
            refusal_path(&refusal),
            format!("/semantic_graph/nodes/{at}/{PARAMETERS_AT}/1/value/members/2/value"),
            "{form}: {refusal:?}"
        );
    }
}
