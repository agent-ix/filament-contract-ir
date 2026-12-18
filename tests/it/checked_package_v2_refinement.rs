// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Focused FR-061 refinement and selected state-machine owner vectors.

use crate::support::checked_package::{
    canonical, evidence_for, evidence_with_document, index_fixture_node_ids, node_id,
    protocol_named_node, rebuild_source_map, refresh_identity, select_model, settle, source_owner,
    structural_fixture_id, v2_all_families, v2_nominal,
};
use filament_contract_model::{
    encode_checked_package_v2, CheckedCapability, CheckedDiagnosticsV2, CheckedNodeId,
    CheckedOccurrenceRole, CheckedPackageEvidence, CheckedPackageLockV2, CheckedPackageReadLimits,
    CheckedPackageRefusalCause, CheckedPackageRefusalCode, CheckedPackageV2,
    CheckedPackageV2ReadResult, CheckedRefinementStepRowRegion, CheckedSemanticGraphV2,
    CheckedSourceMapEntry, CheckedTerm, RefinementClassCatalog, RefinementConcreteClass,
    RefinementDrain, RefinementMemoryClass, RefinementMemoryModel, RefinementTsoModel,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};

const MODEL_IDENTITY: &str = "test/refinement";
const MODEL_NODE: &str = "ix://test/refinement/Machine";
const FAMILY_MODEL_IDENTITY: &str = "test/families";

/// The public source producer's bytes, without reindexing or key repair.
#[trace("FR-038-AC-325", "FSpec-FR-375-AC-23", "FSpec-FR-432-AC-14")]
#[test]
fn refinement_catalog_reads_unit_record_channel_binders_from_original_producer() {
    let bytes = include_bytes!("../fixtures/unit-record-refinement/package.json");
    let wire: Value = serde_json::from_slice(bytes).expect("original producer JSON");
    let mut evidence = CheckedPackageEvidence::new();
    for feature in wire["lock"]["required_features"]
        .as_array()
        .expect("features")
    {
        evidence.support_feature(feature.as_str().expect("feature name"));
    }
    for (identity, document) in [
        (
            "example/lock",
            include_bytes!("../fixtures/unit-record-refinement/lock.semantic-ir.json").as_slice(),
        ),
        (
            "example/lock-abstract",
            include_bytes!("../fixtures/unit-record-refinement/lock-abstract.semantic-ir.json")
                .as_slice(),
        ),
    ] {
        evidence
            .insert_domain_package_document(identity, document)
            .expect("original selected document");
    }
    let result = CheckedPackageV2::read(bytes, CheckedPackageReadLimits::bounded(), &evidence);
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "unit records flatten to their declared fields: {result:?}"
    );

    // The original declaration identities and dependency set stay intact:
    // the other channel and finish signatures still name Boolean.
    let mut wrong = wire;
    let refinement = wrong["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .position(|node| node["semantic_form"] == "refinement")
        .unwrap();
    wrong["semantic_graph"]["nodes"][refinement]["body"]["class_catalog"]["concrete"][0]
        ["binder_types"] = json!([]);
    let result = CheckedPackageV2::read(
        &serde_json::to_vec(&wrong).expect("canonical original wire with one edited array"),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    );
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("wrong record signature admitted: {result:?}");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        format!("/semantic_graph/nodes/{refinement}/body/class_catalog/concrete/0")
    );
}

fn node_id_order(left: &Value, right: &Value) -> std::cmp::Ordering {
    // Fixture construction sorts authored structural operands before the
    // graph-local index conversion at the read boundary.
    structural_fixture_id(left).cmp(&structural_fixture_id(right))
}

pub(super) fn name_dependency_fixture(package: &mut Value, name: &str) {
    let source_ids = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter(|node| node["owner"]["kind"] != "model" && node["owner"]["kind"] != "model_root")
        .map(|node| node["node_id"].clone())
        .collect::<Vec<_>>();
    for old in source_ids {
        let mut fresh = old.clone();
        fresh["package"] = json!(name);
        crate::support::checked_package::reassign_node_id(package, &old, &fresh);
    }
    for node in package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
    {
        node["dependencies"]
            .as_array_mut()
            .expect("dependencies")
            .sort_by(node_id_order);
    }
    package["name"] = json!(name);
}

fn protocol_class_path(node: &Value) -> String {
    let path = node["declaration"]["qualified_name"]
        .as_array()
        .expect("protocol declaration");
    let kind = path
        .iter()
        .position(|part| {
            matches!(
                part.as_str(),
                Some("finish" | "run" | "channel" | "role" | "compensate")
            )
        })
        .expect("fixed protocol segment");
    path[..kind]
        .iter()
        .chain(path.last())
        .map(|part| part.as_str().expect("name segment"))
        .collect::<Vec<_>>()
        .join("::")
}

fn assert_unique_node_ids(package: &Value) {
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    for (index, node) in nodes.iter().enumerate() {
        if let Some(previous) = nodes[..index]
            .iter()
            .position(|other| other["node_id"] == node["node_id"])
        {
            panic!(
                "duplicate node IDs at {previous}/{index}: {}",
                node["node_id"]
            );
        }
    }
}

fn model_document() -> Value {
    json!({
        "contractVersion": "2.0.0",
        "package": {"identity": MODEL_IDENTITY, "version": "1"},
        "constructs": [{
            "kind": {"module": MODEL_IDENTITY, "name": "machine"},
            "construct": {"meaning": "filament.meaning.model.state-machine/v1"}
        }],
        "types": [{
            "identity": MODEL_NODE, "displayName": "Machine",
            "kind": {"module": MODEL_IDENTITY, "name": "machine"},
            "roles": [], "constraints": [], "extensions": [], "unknownPolicy": "reject",
            "supertypes": [], "fields": [],
            "operations": [{"identity":format!("{MODEL_NODE}/toggle"), "name":"toggle", "params":[]}],
            "states": [
                {"identity":format!("{MODEL_NODE}/closed"), "name":"closed"},
                {"identity":format!("{MODEL_NODE}/open"), "name":"open"}
            ],
            "transitions": [{"identity":format!("{MODEL_NODE}/open-transition"),
                "from":format!("{MODEL_NODE}/closed"), "to":format!("{MODEL_NODE}/open"),
                "trigger":format!("{MODEL_NODE}/toggle"), "emits":[]}]
        }]
    })
}

fn selected_form_node(form: &str, identity: &str) -> Value {
    selected_form_node_owned(form, MODEL_IDENTITY, identity)
}

fn selected_form_node_owned(form: &str, owner_identity: &str, identity: &str) -> Value {
    let owner = json!({"kind":"model", "identity":owner_identity, "node":identity});
    let body = json!({"term":"aggregate", "members":[]});
    let key = json!({
        "package": owner_identity,
        "path": ["model", form, identity],
        "ordinal": 0,
    });
    json!({
        "node_id":key, "schema_version":"filament.checked-semantic-graph/v2",
        "node_tag":"model", "semantic_form":form, "semantic_type":key,
        "dependencies":[], "occurrences":[{"role":"type", "ordinal":0}],
        "owner":owner, "body":body
    })
}

fn selected_form_document() -> Value {
    let mut document = model_document();
    let constructs = document["constructs"].as_array_mut().expect("constructs");
    for (name, meaning) in [
        ("process", "filament.meaning.model.process/v1"),
        ("record", "filament.meaning.model.record-value-type/v1"),
        (
            "persistence",
            "filament.meaning.model.persistence-interface/v1",
        ),
        ("object", "filament.meaning.model.object-type/v1"),
        ("value", "filament.meaning.model.value-type/v1"),
    ] {
        constructs.push(json!({"kind":{"module":MODEL_IDENTITY,"name":name},
            "construct":{"meaning":meaning}}));
    }
    let types = document["types"].as_array_mut().expect("types");
    let mut declared = types[0].clone();
    declared["identity"] = json!(format!("ix://{MODEL_IDENTITY}/Flow"));
    declared["displayName"] = json!("Flow");
    declared["kind"]["name"] = json!("process");
    declared.as_object_mut().expect("Flow").remove("states");
    declared
        .as_object_mut()
        .expect("Flow")
        .remove("transitions");
    declared["fields"] = json!([{
        "identity":format!("ix://{MODEL_IDENTITY}/Flow/n"),
        "name":"n", "typeRef":"ix://filament/native/Integer",
        "presence":"required", "nullable":false, "defaultKind":"none",
        "multiplicity":{"lower":1,"upper":1,"ordered":false,"unique":true}
    }]);
    declared["operations"] = json!([{
        "identity":format!("ix://{MODEL_IDENTITY}/Flow/go"), "name": "go",
        "params":[{"identity":format!("ix://{MODEL_IDENTITY}/Flow/go/step"),
            "name":"step", "presence":"required", "typeRef":"ix://filament/native/Integer",
            "multiplicity":{"lower":1,"upper":1,"ordered":false,"unique":true}}],
        "returns":{"typeRef":"ix://filament/native/Integer",
            "multiplicity":{"lower":1,"upper":1,"ordered":false,"unique":true}}
    }]);
    declared["identityFields"] = json!([format!("ix://{MODEL_IDENTITY}/Flow/n")]);
    declared["steps"] = json!([{
        "identity":format!("ix://{MODEL_IDENTITY}/Flow/advance"),
        "name":"advance", "stepKind":"command", "consumes":[], "emits":[]
    }]);
    types.push(declared.clone());
    declared["identity"] = json!(format!("ix://{MODEL_IDENTITY}/Store"));
    declared["displayName"] = json!("Store");
    declared["kind"]["name"] = json!("persistence");
    declared["fields"] = json!([]);
    declared
        .as_object_mut()
        .expect("Store")
        .remove("identityFields");
    declared.as_object_mut().expect("Store").remove("steps");
    declared["operations"] = json!([{
        "identity":format!("ix://{MODEL_IDENTITY}/Store/save"),
        "name":"save", "params":[]
    }]);
    declared["persists"] = json!([format!("ix://{MODEL_IDENTITY}/Account")]);
    types.push(declared.clone());
    declared["identity"] = json!(format!("ix://{MODEL_IDENTITY}/Address"));
    declared["displayName"] = json!("Address");
    declared["kind"]["name"] = json!("record");
    declared
        .as_object_mut()
        .expect("Address")
        .remove("persists");
    declared["operations"] = json!([]);
    declared["fields"] = json!([{
        "identity":format!("ix://{MODEL_IDENTITY}/Address/street"),
        "name":"street", "typeRef":format!("ix://{MODEL_IDENTITY}/Code"),
        "presence":"required", "nullable":false, "defaultKind":"none",
        "multiplicity":{"lower":1,"upper":1,"ordered":false,"unique":true}
    }]);
    types.push(declared.clone());
    declared["identity"] = json!(format!("ix://{MODEL_IDENTITY}/Account"));
    declared["displayName"] = json!("Account");
    declared["kind"]["name"] = json!("object");
    declared["fields"] = json!([{
        "identity":format!("ix://{MODEL_IDENTITY}/Account/address"),
        "name":"address", "typeRef":format!("ix://{MODEL_IDENTITY}/Address"),
        "presence":"required", "nullable":false, "defaultKind":"none",
        "multiplicity":{"lower":1,"upper":1,"ordered":false,"unique":true}
    }, {
        "identity":format!("ix://{MODEL_IDENTITY}/Account/id"),
        "name":"id", "typeRef":"ix://filament/native/UUID",
        "presence":"required", "nullable":false, "defaultKind":"none",
        "multiplicity":{"lower":1,"upper":1,"ordered":false,"unique":true}
    }]);
    declared["identityFields"] = json!([format!("ix://{MODEL_IDENTITY}/Account/id")]);
    types.push(declared);
    types.push(json!({
        "identity":format!("ix://{MODEL_IDENTITY}/Code"), "displayName":"Code",
        "kind":{"module":MODEL_IDENTITY,"name":"value"},
        "roles":[], "extensions":[], "unknownPolicy":"reject", "scalar":"string",
        "constraints":[
            {"keyword":"minLength","operands":{"value":0}},
            {"keyword":"maxLength","operands":{"value":64}},
            {"keyword":"format","operands":{"name":"text-profile:nfc"}}
        ]
    }));
    document
}

pub(crate) fn selected_forms_package() -> (Value, CheckedPackageEvidence) {
    selected_forms_package_with(selected_form_document())
}

fn selected_forms_package_with(document: Value) -> (Value, CheckedPackageEvidence) {
    let mut package = v2_nominal();
    select_model(&mut package, MODEL_IDENTITY);
    let source = package["lock"]["sources"][0].clone();
    for (form, name) in [
        ("state_machine", "Machine"),
        ("process", "Flow"),
        ("persistence_interface", "Store"),
        ("record_value_type", "Address"),
        ("object_type", "Account"),
    ] {
        let node = selected_form_node(form, &format!("ix://{MODEL_IDENTITY}/{name}"));
        let id = node["node_id"].clone();
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(node);
        package["source_map"]
            .as_array_mut()
            .expect("map")
            .push(json!({
                "node_id":id, "role":"type", "ordinal":0,
                "regions":[{"source":source,"start":10,"end":11}]
            }));
    }
    let cell_identity = format!("ix://{MODEL_IDENTITY}/Cell");
    if document["types"]
        .as_array()
        .is_some_and(|types| types.iter().any(|ty| ty["identity"] == cell_identity))
    {
        let cell = selected_form_node("object_type", &cell_identity);
        let id = cell["node_id"].clone();
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(cell);
        package["source_map"]
            .as_array_mut()
            .expect("map")
            .push(json!({
                "node_id":id, "role":"type", "ordinal":0,
                "regions":[{"source":source,"start":14,"end":15}]
            }));
    }
    for form in ["process", "state_machine"] {
        let target = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["semantic_form"] == form)
            .expect("target")["node_id"]
            .clone();
        let body = json!({"term":"aggregate", "members":[{"term":"reference", "target":target}]});
        let id = crate::support::checked_package::structural_id(
            FAMILY_MODEL_IDENTITY,
            vec![json!("composite_type"), json!("reference"), target.clone()],
            0,
        );
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(json!({
                "node_id":id, "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"composite_type", "semantic_form":"reference",
                "semantic_type":id, "dependencies":[target],
                "occurrences":[{"role":"type", "ordinal":0}], "body":body
            }));
        package["source_map"]
            .as_array_mut()
            .expect("map")
            .push(json!({
                "node_id":id, "role":"type", "ordinal":0,
                "regions":[{"source":source,"start":12,"end":13}]
            }));
    }
    refresh_identity(&mut package);
    let evidence = evidence_with_document(&package, MODEL_IDENTITY, &document);
    (package, evidence)
}

/// The pointer to the owner of the root node that selects `identity`.
fn root_owner_path(package: &Value, identity: &str) -> String {
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| {
            node["semantic_form"] == "model_root" && node["owner"]["identity"] == identity
        })
        .expect("selected model root");
    format!("/semantic_graph/nodes/{position}/owner")
}

/// Trace: FR-068-AC-1, FR-068-AC-3, FSpec FR-208-AC-5..7
#[trace("TC-463")]
#[test]
fn selected_process_machine_and_persistence_require_complete_meaning_declarations() {
    for (name, type_index, member) in [
        ("machine operations", 0, "operations"),
        ("machine states", 0, "states"),
        ("machine transitions", 0, "transitions"),
        ("process identity", 1, "identityFields"),
        ("process steps", 1, "steps"),
        ("persistence operations", 2, "operations"),
        ("persistence persists", 2, "persists"),
    ] {
        let mut document = selected_form_document();
        document["types"][type_index][member] = json!([]);
        let (package, evidence) = selected_forms_package_with(document);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
            panic!("{name}: incomplete selected meaning must refuse");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidModelBinding,
            "{name}"
        );
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            "{name}"
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(root_owner_path(&package, MODEL_IDENTITY).as_str()),
            "{name}"
        );
    }
    for name in [
        "process consumes object",
        "machine emits record",
        "persistence persists process",
    ] {
        let mut document = selected_form_document();
        match name {
            "process consumes object" => {
                document["types"][1]["steps"][0]["consumes"] =
                    json!([format!("ix://{MODEL_IDENTITY}/Account")])
            }
            "machine emits record" => {
                document["types"][0]["transitions"][0]["emits"] =
                    json!([format!("ix://{MODEL_IDENTITY}/Address")])
            }
            "persistence persists process" => {
                document["types"][2]["persists"] = json!([format!("ix://{MODEL_IDENTITY}/Flow")])
            }
            _ => unreachable!(),
        }
        let (package, evidence) = selected_forms_package_with(document);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
            panic!("{name}: wrong meaning must refuse");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidModelBinding,
            "{name}"
        );
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            "{name}"
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(root_owner_path(&package, MODEL_IDENTITY).as_str()),
            "{name}"
        );
    }
}

/// Trace: FR-068-AC-1, FR-068-AC-2, FSpec FR-322-AC-63, FR-322-AC-72
#[trace("TC-463")]
#[test]
fn selected_process_persistence_state_and_record_keep_owner_and_reference_identity() {
    let (package, evidence) = selected_forms_package();
    let result = read(&package, &evidence);
    let CheckedPackageV2ReadResult::Admitted(admitted) = result else {
        panic!("all selected forms must admit: {result:?}");
    };
    for form in [
        "process",
        "state_machine",
        "record_value_type",
        "persistence_interface",
    ] {
        let node = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["semantic_form"] == form)
            .expect("selected form");
        let id: filament_contract_model::CheckedNodeId =
            serde_json::from_value(node["node_id"].clone()).expect("id");
        assert!(
            admitted.graph().nodes().any(|node| *node.node_id() == id),
            "{form} must retain its selected key"
        );
    }
    for form in ["process", "state_machine"] {
        let target = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["semantic_form"] == form)
            .expect("target")["node_id"]
            .clone();
        assert!(package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .any(|node| node["semantic_form"] == "reference"
                && node["body"]["members"][0]["target"] == target));
    }
    let encoded = writer_bytes(&package);
    assert_eq!(encoded, canonical_indexed(&package));
    let CheckedPackageV2ReadResult::Admitted(again) =
        crate::read_and_account(&encoded, CheckedPackageReadLimits::bounded(), &evidence)
    else {
        panic!("first canonical reread must admit");
    };
    let second = writer_bytes(&serde_json::from_slice(&encoded).expect("canonical JSON"));
    assert_eq!(second, encoded);
    let CheckedPackageV2ReadResult::Admitted(third) =
        crate::read_and_account(&second, CheckedPackageReadLimits::bounded(), &evidence)
    else {
        panic!("second canonical reread must admit");
    };
    assert_eq!(admitted.graph(), again.graph());
    assert_eq!(again.graph(), third.graph());
    for form in [
        "process",
        "state_machine",
        "record_value_type",
        "persistence_interface",
    ] {
        let node = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["semantic_form"] == form)
            .expect("form");
        let id: filament_contract_model::CheckedNodeId =
            serde_json::from_value(node["node_id"].clone()).expect("id");
        assert!(
            again.graph().nodes().any(|node| *node.node_id() == id),
            "{form}: first reread identity"
        );
        assert!(
            third.graph().nodes().any(|node| *node.node_id() == id),
            "{form}: second reread identity"
        );
    }
}

/// Trace: FR-068-AC-3, FSpec FR-322-AC-65, FR-322-AC-72
#[trace("TC-463")]
#[test]
fn selected_form_owner_join_refuses_wrong_meaning_absence_and_missing_owner() {
    for (form, wrong) in [
        ("process", "Account"),
        ("state_machine", "Flow"),
        ("record_value_type", "Account"),
        ("persistence_interface", "Machine"),
    ] {
        for (label, owner_identity, node_identity) in [
            (
                "wrong meaning",
                MODEL_IDENTITY,
                format!("ix://{MODEL_IDENTITY}/{wrong}"),
            ),
            (
                "missing declaration",
                MODEL_IDENTITY,
                format!("ix://{MODEL_IDENTITY}/Absent"),
            ),
            (
                "unselected package",
                "other/model",
                format!("ix://{MODEL_IDENTITY}/{wrong}"),
            ),
        ] {
            let (mut package, evidence) = selected_forms_package();
            package["semantic_graph"]["nodes"]
                .as_array_mut()
                .expect("nodes")
                .retain(|node| node["semantic_form"] != "reference");
            let position = package["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes")
                .iter()
                .position(|node| node["semantic_form"] == form)
                .expect("form");
            let replacement = selected_form_node_owned(form, owner_identity, &node_identity);
            package["semantic_graph"]["nodes"][position] = replacement;
            rebuild_source_map(&mut package);
            refresh_identity(&mut package);
            let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
                panic!("{form} {label} must refuse");
            };
            assert_eq!(
                refusal.code,
                CheckedPackageRefusalCode::MissingDeclaration,
                "{form} {label}"
            );
            assert_eq!(
                refusal.cause,
                Some(CheckedPackageRefusalCause::MissingSelection),
                "{form} {label}"
            );
            assert_eq!(
                refusal.loci[0].path.as_ref().map(|path| path.as_str()),
                Some(format!("/semantic_graph/nodes/{position}/node_id").as_str()),
                "{form} {label}"
            );
        }
    }
    for form in [
        "process",
        "state_machine",
        "record_value_type",
        "persistence_interface",
    ] {
        let (mut package, evidence) = selected_forms_package();
        let position = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["semantic_form"] == form)
            .expect("form");
        package["semantic_graph"]["nodes"][position]
            .as_object_mut()
            .expect("object")
            .remove("owner");
        refresh_identity(&mut package);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
            panic!("{form} missing required owner must refuse");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::MalformedWire,
            "{form}: {refusal:?}"
        );
    }
}

/// Trace: FR-068-AC-5, FR-064-AC-4, FSpec FR-322-AC-72
#[trace("TC-463", "TC-048")]
#[test]
fn selected_non_object_clause_owners_reach_the_clause_edge_refusal() {
    let mut document = selected_form_document();
    let machine = document["types"][0].clone();
    document["types"][0]["kind"]["name"] = json!("object");
    document["types"][1]["operations"] = json!([]);
    let mut gate = machine;
    gate["identity"] = json!(format!("ix://{MODEL_IDENTITY}/Gate"));
    gate["displayName"] = json!("Gate");
    gate["kind"]["name"] = json!("gate");
    let gate_id = format!("ix://{MODEL_IDENTITY}/Gate");
    gate["operations"][0]["identity"] = json!(format!("{gate_id}/toggle"));
    gate["states"][0]["identity"] = json!(format!("{gate_id}/closed"));
    gate["states"][1]["identity"] = json!(format!("{gate_id}/open"));
    gate["transitions"][0]["identity"] = json!(format!("{gate_id}/open-transition"));
    gate["transitions"][0]["from"] = json!(format!("{gate_id}/closed"));
    gate["transitions"][0]["to"] = json!(format!("{gate_id}/open"));
    gate["transitions"][0]["trigger"] = json!(format!("{gate_id}/toggle"));
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind":{"module":MODEL_IDENTITY,"name":"gate"},
            "construct":{"meaning":"filament.meaning.model.state-machine/v1"}
        }));
    document["types"].as_array_mut().expect("types").push(gate);
    let extra = [
        ("process", "Flow"),
        ("state_machine", "Gate"),
        ("record_value_type", "Address"),
        ("persistence_interface", "Store"),
    ]
    .map(|(form, short)| selected_form_node(form, &format!("ix://{MODEL_IDENTITY}/{short}")));
    let gate = extra[1]["node_id"].clone();
    let gate_reference_body =
        json!({"term":"aggregate", "members":[{"term":"reference", "target":gate}]});
    let gate_reference = crate::support::checked_package::structural_id(
        FAMILY_MODEL_IDENTITY,
        vec![json!("composite_type"), json!("reference"), gate.clone()],
        0,
    );
    let mut selected_nodes = extra.to_vec();
    selected_nodes.push(json!({
        "node_id":gate_reference, "schema_version":"filament.checked-semantic-graph/v2",
        "node_tag":"composite_type", "semantic_form":"reference",
        "semantic_type":gate_reference, "dependencies":[gate],
        "occurrences":[{"role":"type", "ordinal":0}], "body":gate_reference_body
    }));
    let (mut base, evidence) = concrete_protocol_refinement_with_model(
        v2_all_families(),
        ProtocolStepRows::Empty,
        ProtocolClauseOwner::SelectedModel,
        document,
        selected_nodes,
    );
    let finish = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["body"]["operation"]["member"]["operator"] == "finish")
        .expect("finish")["node_id"]
        .clone();
    let boolean = node_id(&crate::support::checked_package::family_key("aaaa"));
    set_concrete_catalog(
        &mut base,
        vec![
            json!({"class":"Example::OrderFlow::Closed", "node":finish, "binder_types":[boolean]}),
            json!({"class":"Gate::toggle", "node":extra[1]["node_id"], "binder_types":[gate_reference]}),
        ],
    );
    let refinement = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["semantic_form"] == "refinement")
        .expect("refinement");
    base["semantic_graph"]["nodes"][refinement]["body"]["class_catalog"]["abstract"] = json!([{"class":"Gate::toggle", "node":extra[1]["node_id"],
            "binder_types":[gate_reference]}]);
    settle_refinement(&mut base, refinement);
    let control = read(&base, &evidence);
    assert!(
        matches!(control, CheckedPackageV2ReadResult::Admitted(_)),
        "selected control must admit: {control:?}"
    );
    let indexed: Value = serde_json::from_slice(&canonical_indexed(&base)).expect("indexed wire");
    let indexed_binder = &indexed["semantic_graph"]["nodes"][refinement]["body"]["class_catalog"]
        ["abstract"][0]["binder_types"][0];
    assert!(
        indexed_binder["path"][2]["operand"].as_u64().is_some(),
        "derived catalog binder uses a graph-local operand"
    );
    let mut wrong_binder = base.clone();
    wrong_binder["semantic_graph"]["nodes"][refinement]["body"]["class_catalog"]["abstract"][0]
        ["binder_types"] = json!([boolean]);
    settle_refinement(&mut wrong_binder, refinement);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_binder, &evidence) else {
        panic!("wrong reindexed catalog binder admitted");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{refinement}/body/class_catalog/abstract/0").as_str())
    );
    for selected in extra {
        let form = selected["semantic_form"].as_str().expect("form");
        let mut package = base.clone();
        let clause = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["semantic_form"] == "protocol_clause")
            .expect("clause");
        let clause_node = &mut package["semantic_graph"]["nodes"][clause];
        let prior_owner = clause_node["owner_model"].clone();
        let selected_owner = selected["node_id"].clone();
        clause_node["owner_model"] = selected_owner.clone();
        let dependencies = clause_node["dependencies"]
            .as_array_mut()
            .expect("dependencies");
        let owner_dependency = dependencies
            .iter_mut()
            .find(|dependency| **dependency == prior_owner)
            .expect("prior clause owner dependency");
        *owner_dependency = selected_owner;
        dependencies.sort_by(node_id_order);
        dependencies.dedup();
        refresh_identity(&mut package);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
            panic!("selected {form} clause edge must refuse");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidModelBinding,
            "{form}: {refusal:?}"
        );
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            "{form}"
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(format!("/semantic_graph/nodes/{clause}/owner_model").as_str()),
            "{form}"
        );
    }
}

pub(super) fn machine_package() -> (Value, CheckedPackageEvidence) {
    let mut package = v2_nominal();
    let document = model_document();
    select_model(&mut package, MODEL_IDENTITY);
    let machine = selected_form_node("state_machine", MODEL_NODE);
    let id = machine["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(machine);
    let source = package["lock"]["sources"][0].clone();
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(json!({
            "node_id": id, "role": "type", "ordinal": 0,
            "regions": [{"source": source, "start": 10, "end": 11}]
        }));
    refresh_identity(&mut package);
    let evidence = evidence_with_document(&package, MODEL_IDENTITY, &document);
    (package, evidence)
}

fn read(package: &Value, evidence: &CheckedPackageEvidence) -> CheckedPackageV2ReadResult {
    let indexed = indexed_package(package);
    crate::read_and_account(
        &canonical(&indexed),
        CheckedPackageReadLimits::bounded(),
        evidence,
    )
}

fn canonical_indexed(package: &Value) -> Vec<u8> {
    canonical(&indexed_package(package))
}

pub(super) fn indexed_package(package: &Value) -> Value {
    let mut indexed = package.clone();
    index_fixture_node_ids(&mut indexed);
    indexed
}

fn invalid_value_at(result: CheckedPackageV2ReadResult, pointer: &str) {
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("expected refusal at {pointer}");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidValue)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(pointer)
    );
}

pub(super) fn writer_bytes(package: &Value) -> Vec<u8> {
    let indexed = crate::support::checked_package::wire_form(&indexed_package(package));
    let package = &indexed;
    let name = package["name"].as_str().expect("package name");
    let lock: CheckedPackageLockV2 = serde_json::from_value(package["lock"].clone()).expect("lock");
    let graph: CheckedSemanticGraphV2<Value> =
        serde_json::from_value(package["semantic_graph"].clone()).expect("typed graph");
    let source_map: Vec<CheckedSourceMapEntry> =
        serde_json::from_value(package["source_map"].clone()).expect("source map");
    let rows: Option<Vec<CheckedRefinementStepRowRegion>> = package
        .get("refinement_step_rows")
        .map(|value| serde_json::from_value(value.clone()).expect("step rows"));
    let term_data: Option<filament_contract_model::CheckedTermDataV2> = package
        .get("checked_term_data")
        .map(|value| serde_json::from_value(value.clone()).expect("term data"));
    let capabilities: Vec<CheckedCapability> =
        serde_json::from_value(package["capability_report"].clone()).expect("capabilities");
    let diagnostics: CheckedDiagnosticsV2 =
        serde_json::from_value(package["diagnostics"].clone()).expect("diagnostics");
    let temporal_bindings: Option<Vec<filament_contract_model::TemporalBinding>> = package
        .get("temporal_bindings")
        .map(|value| serde_json::from_value(value.clone()).expect("temporal bindings"));
    let temporal_clause_names: Option<Vec<filament_contract_model::TemporalClauseName>> = package
        .get("temporal_clause_names")
        .map(|value| serde_json::from_value(value.clone()).expect("temporal names"));
    let claim_names: Option<Vec<filament_contract_model::ClaimNameRow>> = package
        .get("claim_names")
        .map(|value| serde_json::from_value(value.clone()).expect("claim names"));
    encode_checked_package_v2(
        name,
        &lock,
        &graph,
        filament_contract_model::CheckedPackageSourceCorrespondenceRef {
            source_map: &source_map,
            refinement_step_rows: rows.as_deref(),
        },
        filament_contract_model::CheckedPackageSidecarsRef {
            temporal_clause_names: temporal_clause_names.as_deref(),
            claim_names: claim_names.as_deref(),
            operation_effects: None,
            operation_bodies: None,
            checked_term_data: term_data.as_ref(),
            temporal_bindings: temporal_bindings.as_deref(),
            schedulability_claims: None,
        },
        &capabilities,
        &diagnostics,
        filament_canonical::Limits::new(u64::MAX),
    )
    .expect("public writer")
}

pub(super) fn row_empty_refinement(package: &mut Value) {
    let model_root = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| {
            node["semantic_form"] == "model_root" && node["owner"]["identity"] == MODEL_IDENTITY
        })
        .expect("selected root")["node_id"]
        .clone();
    let profile = json!({"authority": "test", "identity": "filament.temporal.infinite-trace/v1"});
    package["lock"]["profile_selections"] = json!([{
        "role": "temporal_profile", "definition": profile
    }, {"role": "execution_accounting", "definition": {"authority": "agent-ix", "identity": "filament.value.accounting/v2"}}]);
    let body = json!({
        "term": "refinement", "abstract": model_root, "profile": profile,
        "populations": [], "objects": [], "steps": [], "histories": [],
        "assume": [], "ensure": []
    });
    let id = node_id("relation/refinement");
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": id, "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "relation", "semantic_form": "refinement",
            "semantic_type": model_root, "dependencies": [model_root],
            "occurrences": [
                {"role": "declaration", "ordinal": 0},
                {"role": "generated", "ordinal": 0}
            ],
            "body": body,
        }));
    let source = package["lock"]["sources"][0].clone();
    for role in ["declaration", "generated"] {
        package["source_map"]
            .as_array_mut()
            .expect("source map")
            .push(json!({
                "node_id": id, "role": role, "ordinal": 0,
                "regions": [{"source": source, "start": 20, "end": 30}]
            }));
    }
    refresh_identity(package);
}

fn one_step_refinement_with_step(package: &mut Value, step: Value) {
    row_empty_refinement(package);
    attach_step_to_last_refinement(package, step);
}

fn attach_step_to_last_refinement(package: &mut Value, step: Value) {
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    let node = nodes.last_mut().expect("refinement");
    node["body"]["steps"] = json!([step]);
    if let Some(source) = node["body"]["steps"][0].get("source_node").cloned() {
        let mut dependencies = node["dependencies"]
            .as_array()
            .expect("dependencies")
            .clone();
        if !dependencies.contains(&source) {
            dependencies.push(source);
            dependencies.sort_by(node_id_order);
        }
        node["dependencies"] = json!(dependencies);
    }
    node["occurrences"]
        .as_array_mut()
        .expect("occurrences")
        .push(json!({"role":"generated","ordinal":1}));
    let id = node["node_id"].clone();
    let source = package["lock"]["sources"][0].clone();
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(json!({
            "node_id": id, "role": "generated", "ordinal": 1,
            "regions": [{"source": source, "start": 31, "end": 32}]
        }));
    package["refinement_step_rows"] = json!([{
        "node_id": id, "ordinal": 0,
        "region": {"source": source, "start": 31, "end": 32}
    }]);
    refresh_identity(package);
}

fn one_step_refinement(package: &mut Value) {
    one_step_refinement_with_step(
        package,
        json!({"source_class": "memory flush", "target": {"kind": "stutter"}}),
    );
}

fn catalog_free_operation_package(form: &str) -> (Value, CheckedPackageEvidence, usize) {
    catalog_free_operation_package_with_inheritance(form, false)
}

fn catalog_free_operation_package_with_inheritance(
    form: &str,
    inherited: bool,
) -> (Value, CheckedPackageEvidence, usize) {
    catalog_free_operation_package_config(form, inherited, false, false)
}

fn rewrite_identity_prefix(value: &mut Value, old: &str, new: &str) {
    match value {
        Value::String(text) if text.starts_with(old) => {
            *text = format!("{new}{}", &text[old.len()..]);
        }
        Value::Array(items) => {
            for item in items {
                rewrite_identity_prefix(item, old, new);
            }
        }
        Value::Object(members) => {
            for member in members.values_mut() {
                rewrite_identity_prefix(member, old, new);
            }
        }
        _ => {}
    }
}

fn catalog_free_operation_package_config(
    form: &str,
    inherited: bool,
    inherited_field: bool,
    drop_supertype: bool,
) -> (Value, CheckedPackageEvidence, usize) {
    catalog_free_operation_package_config_with_document(
        form,
        inherited,
        inherited_field,
        drop_supertype,
        |_| {},
    )
}

fn catalog_free_operation_package_config_with_document(
    form: &str,
    inherited: bool,
    inherited_field: bool,
    drop_supertype: bool,
    edit_document: impl FnOnce(&mut Value),
) -> (Value, CheckedPackageEvidence, usize) {
    let mut document = selected_form_document();
    edit_document(&mut document);
    document["types"][0]["fields"] = json!([{
        "identity":format!("{MODEL_NODE}/openFlag"), "name":"openFlag",
        "typeRef":"ix://filament/native/Integer", "presence":"required",
        "nullable":false, "defaultKind":"none",
        "multiplicity":{"lower":1,"upper":1,"ordered":false,"unique":true}
    }]);
    document["types"][0]["operations"][0]["params"] = json!([{
        "identity":format!("{MODEL_NODE}/toggle/target"), "name":"target", "presence":"required",
        "typeRef":format!("ix://{MODEL_IDENTITY}/Account"),
        "multiplicity":{"lower":1,"upper":1,"ordered":false,"unique":true}
    }]);
    document["types"][0]["operations"][0]["returns"] = json!({
        "typeRef":"ix://filament/native/Integer",
        "multiplicity":{"lower":1,"upper":1,"ordered":false,"unique":true}
    });
    document["types"][1]["operations"][0]["params"][0]["typeRef"] =
        json!(format!("ix://{MODEL_IDENTITY}/Account"));
    for (index, name) in [(0, "toggleAgain"), (1, "goAgain")] {
        let mut second = document["types"][index]["operations"][0].clone();
        let type_name = if index == 0 { "Machine" } else { "Flow" };
        second["identity"] = json!(format!("ix://{MODEL_IDENTITY}/{type_name}/{name}"));
        second["name"] = json!(name);
        second["params"][0]["identity"] = json!(format!(
            "ix://{MODEL_IDENTITY}/{type_name}/{name}/{}",
            if index == 0 { "target" } else { "step" }
        ));
        document["types"][index]["operations"]
            .as_array_mut()
            .expect("operations")
            .push(second);
    }
    if inherited_field {
        let (index, parent_name) = match form {
            "process" => (1, "BaseFlow"),
            "state_machine" => (0, "BaseMachine"),
            _ => panic!("inherited field fixture requires a process or state machine"),
        };
        let parent_identity = format!("ix://{MODEL_IDENTITY}/{parent_name}");
        let mut parent = document["types"][index].clone();
        let original_identity = parent["identity"]
            .as_str()
            .expect("parent identity")
            .to_owned();
        rewrite_identity_prefix(&mut parent, &original_identity, &parent_identity);
        parent["displayName"] = json!(parent_name);
        parent["fields"] = json!([{
            "identity":format!("{parent_identity}/inherited"), "name":"inherited",
            "typeRef":"ix://filament/native/Integer", "presence":"required",
            "nullable":false, "defaultKind":"none",
            "multiplicity":{"lower":1,"upper":1,"ordered":false,"unique":true}
        }]);
        if form == "process" {
            parent["identityFields"] = json!([format!("{parent_identity}/inherited")]);
            parent["operations"][0]["identity"] = json!(format!("{parent_identity}/baseGo"));
            parent["operations"][0]["name"] = json!("baseGo");
            parent["operations"][0]["params"][0]["identity"] =
                json!(format!("{parent_identity}/baseGo/step"));
        } else {
            parent
                .as_object_mut()
                .expect("parent")
                .remove("identityFields");
            parent["operations"][0]["identity"] = json!(format!("{parent_identity}/baseToggle"));
            parent["operations"][0]["name"] = json!("baseToggle");
            parent["operations"][0]["params"][0]["identity"] =
                json!(format!("{parent_identity}/baseToggle/target"));
            parent["transitions"][0]["trigger"] = json!(format!("{parent_identity}/baseToggle"));
        }
        document["types"][index]["supertypes"] = json!([parent_identity]);
        document["types"]
            .as_array_mut()
            .expect("types")
            .push(parent);
    }
    let include_save_again =
        document["types"][4]["operations"]
            .as_array()
            .is_some_and(|operations| {
                operations
                    .iter()
                    .any(|operation| operation["name"] == "saveAgain")
            });
    document["types"][4]["operations"] = json!([{
        "identity": format!("ix://{MODEL_IDENTITY}/Account/save"),
        "name": "save", "params": []
    }]);
    if include_save_again {
        let mut save_again = document["types"][4]["operations"][0].clone();
        save_again["identity"] = json!(format!("ix://{MODEL_IDENTITY}/Account/saveAgain"));
        save_again["name"] = json!("saveAgain");
        document["types"][4]["operations"]
            .as_array_mut()
            .expect("Account operations")
            .push(save_again);
    }
    let child = if inherited {
        let (index, parent_name, child_name) = match form {
            "object_type" => (4, "Account", "SubAccount"),
            "process" => (1, "Flow", "SubFlow"),
            "state_machine" => (0, "Machine", "SubMachine"),
            _ => panic!("unsupported inherited model form"),
        };
        let mut child = document["types"][index].clone();
        let parent_identity = format!("ix://{MODEL_IDENTITY}/{parent_name}");
        let child_identity = format!("ix://{MODEL_IDENTITY}/{child_name}");
        rewrite_identity_prefix(&mut child, &parent_identity, &child_identity);
        child["displayName"] = json!(child_name);
        child["supertypes"] = if drop_supertype {
            json!([])
        } else {
            json!([parent_identity])
        };
        if form == "process" {
            child["fields"] = json!([{
                "identity":format!("{child_identity}/subId"), "name":"subId",
                "typeRef":"ix://filament/native/Integer", "presence":"required",
                "nullable":false, "defaultKind":"none",
                "multiplicity":{"lower":1,"upper":1,"ordered":false,"unique":true}
            }]);
            child["identityFields"] = json!([format!("{child_identity}/subId")]);
            child["operations"][0]["identity"] = json!(format!("{child_identity}/localGo"));
            child["operations"][0]["name"] = json!("localGo");
            child["operations"][0]["params"][0]["identity"] =
                json!(format!("{child_identity}/localGo/step"));
        } else if form == "state_machine" {
            child["fields"] = json!([]);
            child["operations"][0]["identity"] = json!(format!("{child_identity}/localToggle"));
            child["operations"][0]["name"] = json!("localToggle");
            child["operations"][0]["params"][0]["identity"] =
                json!(format!("{child_identity}/localToggle/target"));
            child["transitions"][0]["trigger"] = json!(format!("{child_identity}/localToggle"));
        } else {
            child["fields"] = json!([]);
            child["operations"] = json!([]);
            child
                .as_object_mut()
                .expect("subtype")
                .remove("identityFields");
        }
        document["types"].as_array_mut().expect("types").push(child);
        Some(selected_form_node(
            form,
            &format!("ix://{MODEL_IDENTITY}/{child_name}"),
        ))
    } else {
        None
    };
    let (mut package, evidence) = selected_forms_package_with(document);
    let child_id = child.as_ref().map(|node| node["node_id"].clone());
    let first_added = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    if let Some(child) = &child {
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(child.clone());
    }
    let declaring = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == form)
        .expect("declaring type")["node_id"]
        .clone();
    let operation = match form {
        "object_type" => "save",
        "process" => "go",
        "state_machine" => "toggle",
        _ => panic!("unsupported model form"),
    };
    let frame_body = json!({
        "term":"frame", "modifies":[], "creates":[], "deletes":[], "deletes_scoped":[]
    });
    let frame = crate::support::checked_package::structural_id(
        package["name"].as_str().expect("package name"),
        vec![json!("state"), json!("frame"), declaring.clone()],
        0,
    );
    let text_type = node_id(&crate::support::checked_package::family_key("a1a1"));
    let text_body = json!({"term":"aggregate", "members":[]});
    let anchor_body = json!({"term":"aggregate", "members":[
        {"term":"binding", "name":"context", "value":{"term":"reference", "target":declaring}},
        {"term":"binding", "name":"operation", "value":{"term":"literal", "type":text_type,
            "value_kind":"text", "value":operation}},
        {"term":"binding", "name":"frame", "value":{"term":"reference", "target":frame}}
    ]});
    let anchor = crate::support::checked_package::structural_id(
        package["name"].as_str().expect("package name"),
        vec![json!("state"), json!("operation_anchor"), declaring.clone()],
        0,
    );
    let mut dependencies = vec![declaring.clone(), frame.clone()];
    dependencies.sort_by(node_id_order);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend([
            json!({"node_id":text_type, "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"scalar_type", "semantic_form":"text", "semantic_type":text_type,
                "dependencies":[], "occurrences":[{"role":"type","ordinal":0}], "body":text_body}),
            json!({"node_id":frame, "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"state", "semantic_form":"frame", "semantic_type":declaring,
                "dependencies":[], "occurrences":[{"role":"generated","ordinal":0}], "body":frame_body}),
            json!({"node_id":anchor, "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"state", "semantic_form":"operation_anchor", "semantic_type":declaring,
                "dependencies":dependencies, "occurrences":[{"role":"anchor","ordinal":0}],
                "body":anchor_body}),
        ]);
    let source = package["lock"]["sources"][0].clone();
    let additions = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")[first_added..]
        .to_vec();
    for node in additions {
        let occurrence = &node["occurrences"][0];
        package["source_map"].as_array_mut().expect("source map").push(json!({
            "node_id":node["node_id"], "role":occurrence["role"], "ordinal":occurrence["ordinal"],
            "regions":[{"source":source,"start":10,"end":11}]
        }));
    }
    refresh_identity(&mut package);
    let class = format!("{}::{operation}", declared_type_name(&package, &declaring));
    one_step_refinement_with_step(
        &mut package,
        json!({
            "source_class":class,
            "source_node":anchor, "target":{"kind":"stutter"}
        }),
    );
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    if let Some(child) = child.filter(|_| form == "object_type") {
        let child = child["node_id"].clone();
        let node = &mut package["semantic_graph"]["nodes"][position];
        node["body"]["objects"] = json!([{
            "abstract_type":child, "concrete_type":child, "fields":[]
        }]);
        let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
        if !dependencies.contains(&child) {
            dependencies.push(child);
            dependencies.sort_by(node_id_order);
        }
        settle_refinement(&mut package, position);
        let node = &mut package["semantic_graph"]["nodes"][position];
        node["occurrences"]
            .as_array_mut()
            .expect("occurrences")
            .retain(|entry| entry["role"] == "declaration");
        let refinement_id = node["node_id"].clone();
        package["source_map"]
            .as_array_mut()
            .expect("source map")
            .retain(|entry| entry["node_id"] != refinement_id || entry["role"] == "declaration");
        refresh_identity(&mut package);
    }
    if let Some(child_id) = child_id {
        let inherited_name = match form {
            "object_type" => "address",
            "process" => "n",
            "state_machine" => "openFlag",
            _ => panic!("unsupported inherited model form"),
        };
        edit_catalog_free_frame(&mut package, position, |frame| {
            frame["dependencies"] = json!([child_id]);
            frame["body"]["modifies"] = json!([{
                "kind":"field", "declaration":child_id,
                "name":inherited_name, "scope":"every-object"
            }]);
        });
    }
    (package, evidence, position)
}

fn edit_catalog_free_frame(
    package: &mut Value,
    refinement: usize,
    edit: impl FnOnce(&mut Value),
) -> usize {
    let frame = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_tag"] == "state" && node["semantic_form"] == "frame")
        .expect("frame");
    edit(&mut package["semantic_graph"]["nodes"][frame]);
    settle_refinement(package, refinement);
    frame
}

fn rebind_catalog_free_anchor(
    package: &mut Value,
    refinement: usize,
    context: &Value,
    operation: &str,
) -> usize {
    let anchor = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["semantic_form"] == "operation_anchor")
        .expect("anchor");
    let node = &mut package["semantic_graph"]["nodes"][anchor];
    node["semantic_type"] = context.clone();
    node["body"]["members"][0]["value"]["target"] = context.clone();
    node["body"]["members"][1]["value"]["value"] = json!(operation);
    let mut dependencies = vec![
        context.clone(),
        node["body"]["members"][2]["value"]["target"].clone(),
    ];
    dependencies.sort_by(node_id_order);
    node["dependencies"] = json!(dependencies);
    settle_refinement(package, refinement);
    anchor
}

#[trace("TC-056", "FR-040-AC-39")]
#[test]
fn process_and_machine_anchors_refuse_inherited_only_and_cross_type_frames() {
    for (form, own, inherited_name) in [
        ("process", "localGo", "go"),
        ("state_machine", "localToggle", "toggle"),
    ] {
        let (base, evidence, refinement) =
            catalog_free_operation_package_with_inheritance(form, true);
        let child = base["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| {
                node["semantic_form"] == form
                    && node["owner"]["node"]
                        .as_str()
                        .is_some_and(|name| name.contains("/Sub"))
            })
            .expect("subtype")["node_id"]
            .clone();
        let mut cross_type = base.clone();
        let anchor = rebind_catalog_free_anchor(&mut cross_type, refinement, &child, own);
        assert_step_refusal(
            read(&cross_type, &evidence),
            CheckedPackageRefusalCode::InvalidModelBinding,
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &format!("/semantic_graph/nodes/{anchor}"),
        );

        let mut inherited_only = base;
        edit_catalog_free_frame(&mut inherited_only, refinement, |frame| {
            frame["semantic_type"] = child.clone();
        });
        let anchor =
            rebind_catalog_free_anchor(&mut inherited_only, refinement, &child, inherited_name);
        assert_step_refusal(
            read(&inherited_only, &evidence),
            CheckedPackageRefusalCode::InvalidModelBinding,
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &format!("/semantic_graph/nodes/{anchor}/body/members/1"),
        );
    }
}

#[trace("TC-056", "FR-040-AC-39")]
#[test]
fn two_own_operations_on_process_or_machine_share_one_frame() {
    for (form, other_operation) in [("process", "goAgain"), ("state_machine", "toggleAgain")] {
        let (mut package, evidence, _) = catalog_free_operation_package(form);
        let original = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["semantic_form"] == "operation_anchor")
            .expect("anchor")
            .clone();
        let mut second = original.clone();
        second["body"]["members"][1]["value"]["value"] = json!(other_operation);
        second["node_id"]["ordinal"] = json!(1);
        assert_eq!(
            original["body"]["members"][2]["value"], second["body"]["members"][2]["value"],
            "the two anchors name the same frame"
        );
        let source = package["lock"]["sources"][0].clone();
        package["source_map"]
            .as_array_mut()
            .expect("source map")
            .push(json!({
                "node_id":second["node_id"], "role":"anchor", "ordinal":0,
                "regions":[{"source":source,"start":10,"end":11}]
            }));
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(second);
        refresh_identity(&mut package);
        let result = read(&package, &evidence);
        assert!(
            matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
            "{form}: {result:?}"
        );
    }
}

#[trace("TC-056", "FR-040-AC-39")]
#[test]
fn process_and_machine_anchors_refuse_non_object_context_forms() {
    for form in ["process", "state_machine"] {
        let (base, evidence, refinement) = catalog_free_operation_package(form);
        for rejected in [
            "record_value_type",
            "event_type",
            "persistence_interface",
            "systems_interface",
        ] {
            let mut package = base.clone();
            let mut evidence = evidence.clone();
            let context = match rejected {
                "event_type" => {
                    let body = json!({"term":"aggregate","members":[]});
                    let id = node_id("qualified:Example/UnselectedEvent");
                    let source = package["lock"]["sources"][0].clone();
                    package["semantic_graph"]["nodes"]
                        .as_array_mut()
                        .expect("nodes")
                        .push(json!({
                            "node_id":id,"schema_version":"filament.checked-semantic-graph/v2",
                            "node_tag":"model","semantic_form":"event_type","semantic_type":id,
                            "dependencies":[],
                            "occurrences":[{"role":"declaration","ordinal":0}],
                            "declaration":{"qualified_name":["Example","UnselectedEvent"]},
                            "owner":source_owner(&source),"body":body
                        }));
                    id
                }
                "systems_interface" => {
                    let document = crate::support::checked_package::family_model_document();
                    evidence
                        .insert_domain_package_document(FAMILY_MODEL_IDENTITY, canonical(&document))
                        .expect("family evidence");
                    select_model(&mut package, FAMILY_MODEL_IDENTITY);
                    let interface =
                        crate::support::checked_package::selected_interface_model_node();
                    let id = interface["node_id"].clone();
                    package["semantic_graph"]["nodes"]
                        .as_array_mut()
                        .expect("nodes")
                        .push(interface);
                    id
                }
                _ => package["semantic_graph"]["nodes"]
                    .as_array()
                    .expect("nodes")
                    .iter()
                    .find(|node| node["semantic_form"] == rejected)
                    .expect("rejected context")["node_id"]
                    .clone(),
            };
            if matches!(rejected, "event_type" | "systems_interface") {
                let source = package["lock"]["sources"][0].clone();
                package["source_map"]
                    .as_array_mut()
                    .expect("source map")
                    .push(json!({
                        "node_id":context,
                        "role":if rejected == "event_type" { "declaration" } else { "type" },
                        "ordinal":0,
                        "regions":[{"source":source,"start":10,"end":11}]
                    }));
                refresh_identity(&mut package);
            }
            let anchor = rebind_catalog_free_anchor(&mut package, refinement, &context, "missing");
            assert_step_refusal(
                read(&package, &evidence),
                CheckedPackageRefusalCode::InvalidModelBinding,
                Some(CheckedPackageRefusalCause::MalformedDeclaration),
                &format!("/semantic_graph/nodes/{anchor}/body/members/0/value/target"),
            );
        }
    }
}

#[trace("TC-056", "TC-062", "FR-061-AC-14", "FR-040-AC-38", "FR-040-AC-39")]
#[test]
fn catalog_free_process_and_machine_frames_admit_declared_fields_and_scoped_parameters() {
    for (form, field_name, parameter_name) in [
        ("process", "n", "step"),
        ("state_machine", "openFlag", "target"),
    ] {
        let (mut package, evidence, refinement) =
            catalog_free_operation_package_config(form, false, true, false);
        let declaring = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["node_tag"] == "model" && node["semantic_form"] == form)
            .expect("declaring node")["node_id"]
            .clone();
        let frame = edit_catalog_free_frame(&mut package, refinement, |node| {
            node["dependencies"] = json!([declaring]);
            let mut fields = [field_name, "inherited"];
            fields.sort();
            node["body"]["modifies"] = json!(fields
                .iter()
                .map(|name| json!({
                    "kind":"field", "declaration":declaring,
                    "name":name, "scope":"every-object"
                }))
                .collect::<Vec<_>>());
            node["body"]["deletes_scoped"] = json!([{
                "kind":"parameter", "name":parameter_name
            }]);
            if form == "process" {
                node["body"]["creates"] = json!([declaring]);
                node["body"]["deletes"] = json!([declaring]);
            }
        });
        let first = read(&package, &evidence);
        let CheckedPackageV2ReadResult::Admitted(first) = first else {
            panic!("{form} frame must admit: {first:?}");
        };
        let encoded = writer_bytes(&package);
        let CheckedPackageV2ReadResult::Admitted(second) =
            crate::read_and_account(&encoded, CheckedPackageReadLimits::bounded(), &evidence)
        else {
            panic!("{form} frame writer must read back");
        };
        assert_eq!(first.graph(), second.graph(), "{form}");
        assert_eq!(
            serde_json::to_value(&first.resolved_graph().nodes[frame].body).expect("frame body"),
            serde_json::to_value(&second.resolved_graph().nodes[frame].body)
                .expect("roundtrip frame"),
            "{form}"
        );
    }
}

#[trace("TC-056", "TC-062", "FR-040-AC-38", "FR-040-AC-39")]
#[test]
fn process_and_machine_frames_refuse_receiver_scopes_and_invalid_members() {
    for (form, field_name) in [("process", "n"), ("state_machine", "openFlag")] {
        let (base, evidence, refinement) = catalog_free_operation_package(form);
        let declaring = base["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["node_tag"] == "model" && node["semantic_form"] == form)
            .expect("declaring node")["node_id"]
            .clone();
        let mut receiver_field = base.clone();
        let frame = edit_catalog_free_frame(&mut receiver_field, refinement, |node| {
            node["dependencies"] = json!([declaring]);
            node["body"]["modifies"] = json!([{
                "kind":"field", "declaration":declaring,
                "name":field_name, "scope":"receiver"
            }]);
        });
        assert_step_refusal(
            read(&receiver_field, &evidence),
            CheckedPackageRefusalCode::InvalidModelBinding,
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &format!("/semantic_graph/nodes/{frame}/body/modifies/0"),
        );

        let mut receiver_delete = base.clone();
        let frame = edit_catalog_free_frame(&mut receiver_delete, refinement, |node| {
            node["body"]["deletes_scoped"] = json!([{"kind":"receiver"}]);
        });
        assert_step_refusal(
            read(&receiver_delete, &evidence),
            CheckedPackageRefusalCode::InvalidModelBinding,
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &format!("/semantic_graph/nodes/{frame}"),
        );

        let mut unordered_delete = base.clone();
        let frame = edit_catalog_free_frame(&mut unordered_delete, refinement, |node| {
            node["body"]["deletes_scoped"] = json!([
                {"kind":"parameter", "name":"unknown"},
                {"kind":"receiver"}
            ]);
        });
        assert_step_refusal(
            read(&unordered_delete, &evidence),
            CheckedPackageRefusalCode::InvalidModelBinding,
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &format!("/semantic_graph/nodes/{frame}"),
        );

        let mut ghost_field = base.clone();
        let frame = edit_catalog_free_frame(&mut ghost_field, refinement, |node| {
            node["dependencies"] = json!([declaring]);
            node["body"]["modifies"] = json!([{
                "kind":"field", "declaration":declaring,
                "name":"ghost", "scope":"every-object"
            }]);
        });
        assert_step_refusal(
            read(&ghost_field, &evidence),
            CheckedPackageRefusalCode::MissingDeclaration,
            Some(CheckedPackageRefusalCause::MissingName),
            &format!("/semantic_graph/nodes/{frame}/body/modifies/0"),
        );

        if form == "state_machine" {
            for member in ["creates", "deletes"] {
                let mut package = base.clone();
                let frame = edit_catalog_free_frame(&mut package, refinement, |node| {
                    node["dependencies"] = json!([declaring]);
                    node["body"][member] = json!([declaring]);
                });
                assert_step_refusal(
                    read(&package, &evidence),
                    CheckedPackageRefusalCode::InvalidModelBinding,
                    Some(CheckedPackageRefusalCause::MalformedDeclaration),
                    &format!("/semantic_graph/nodes/{frame}/body/{member}/0"),
                );
            }
        }
    }
}

#[trace("TC-056", "TC-062", "FR-040-AC-38", "FR-040-AC-39")]
#[test]
fn object_frame_retains_receiver_scoped_grants() {
    let (mut package, evidence, refinement) = catalog_free_operation_package("object_type");
    let model_nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let declaring = |form| {
        model_nodes
            .iter()
            .find(|node| node["node_tag"] == "model" && node["semantic_form"] == form)
            .expect("declaring node")["node_id"]
            .clone()
    };
    let object = declaring("object_type");
    let process = declaring("process");
    let machine = declaring("state_machine");
    edit_catalog_free_frame(&mut package, refinement, |node| {
        let mut declarations = vec![object.clone(), process.clone(), machine.clone()];
        declarations.sort_by(node_id_order);
        let mut fields = [
            (object, "address", "receiver"),
            (process, "n", "every-object"),
            (machine, "openFlag", "every-object"),
        ];
        fields.sort_by(|left, right| node_id_order(&left.0, &right.0).then(left.1.cmp(right.1)));
        node["dependencies"] = json!(declarations);
        node["body"]["modifies"] = json!(fields
            .iter()
            .map(|(declaration, name, scope)| json!({
                "kind":"field", "declaration":declaration,
                "name":name, "scope":scope
            }))
            .collect::<Vec<_>>());
        node["body"]["deletes_scoped"] = json!([{"kind":"receiver"}]);
    });
    let result = read(&package, &evidence);
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "{result:?}"
    );
}

#[trace("TC-062", "FR-061-AC-14")]
#[test]
fn catalog_free_operation_step_joins_selected_object_type() {
    for (form, inherited) in [
        ("object_type", false),
        ("object_type", true),
        ("process", false),
        ("process", true),
        ("state_machine", false),
        ("state_machine", true),
    ] {
        let (package, evidence, position) =
            catalog_free_operation_package_with_inheritance(form, inherited);
        let CheckedPackageV2ReadResult::Admitted(first) = read(&package, &evidence) else {
            panic!(
                "{form} declaring operation must admit: {:?}",
                read(&package, &evidence)
            );
        };
        if inherited {
            let child = package["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes")
                .iter()
                .find(|node| {
                    node["semantic_form"] == form
                        && node["owner"]["node"]
                            .as_str()
                            .is_some_and(|name| name.contains("/Sub"))
                })
                .expect("selected subtype");
            let anchor = package["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes")
                .iter()
                .find(|node| node["semantic_form"] == "operation_anchor")
                .expect("source anchor");
            assert_ne!(
                anchor["body"]["members"][0]["value"]["target"], child["node_id"],
                "inherited {form} operation stays anchored at its declaring type"
            );
        }
        let encoded = writer_bytes(&package);
        let CheckedPackageV2ReadResult::Admitted(second) =
            crate::read_and_account(&encoded, CheckedPackageReadLimits::bounded(), &evidence)
        else {
            panic!("{form} public writer must read back");
        };
        assert_eq!(
            first.graph(),
            second.graph(),
            "{form} inherited={inherited}"
        );
        assert_eq!(
            serde_json::to_value(&first.resolved_graph().nodes[position].body).expect("row body"),
            serde_json::to_value(&second.resolved_graph().nodes[position].body)
                .expect("roundtrip body"),
            "{form}"
        );
        if inherited {
            let (without_supertype, evidence, _) =
                catalog_free_operation_package_config(form, true, false, true);
            let frame = without_supertype["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes")
                .iter()
                .position(|node| node["node_tag"] == "state" && node["semantic_form"] == "frame")
                .expect("inherited frame");
            assert_step_refusal(
                read(&without_supertype, &evidence),
                CheckedPackageRefusalCode::MissingDeclaration,
                Some(CheckedPackageRefusalCause::MissingName),
                &format!("/semantic_graph/nodes/{frame}/body/modifies/0"),
            );
        }
    }
}

fn set_catalog_free_source(package: &mut Value, position: usize, source: Option<Value>) {
    let node = &mut package["semantic_graph"]["nodes"][position];
    let step = node["body"]["steps"][0].as_object_mut().expect("step");
    if let Some(source) = &source {
        step.insert("source_node".into(), source.clone());
    } else {
        step.remove("source_node");
    }
    let mut dependencies = vec![node["body"]["abstract"].clone()];
    if let Some(source) = source {
        dependencies.push(source);
    }
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    node["dependencies"] = json!(dependencies);
    settle_refinement(package, position);
}

fn assert_step_refusal(
    result: CheckedPackageV2ReadResult,
    code: CheckedPackageRefusalCode,
    cause: Option<CheckedPackageRefusalCause>,
    path: &str,
) {
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("step must refuse at {path}");
    };
    assert_eq!(refusal.code, code, "{refusal:?}");
    assert_eq!(refusal.cause, cause, "{refusal:?}");
    assert_eq!(
        refusal.loci[0]
            .path
            .as_ref()
            .map(|pointer| pointer.as_str()),
        Some(path),
        "expected {path}: {refusal:?}"
    );
}

fn assert_concrete_row_binding(
    package: &Value,
    evidence: &CheckedPackageEvidence,
    position: usize,
    path: &str,
) {
    let CheckedPackageV2ReadResult::Refused(refusal) = read(package, evidence) else {
        panic!("concrete row must refuse at {path}");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidModelBinding,
        "expected {path}: {refusal:?}"
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        "{refusal:?}"
    );
    assert_eq!(
        refusal.loci[0]
            .path
            .as_ref()
            .map(|pointer| pointer.as_str()),
        Some(path),
        "{refusal:?}"
    );
    let expected: filament_contract_model::CheckedNodeId =
        serde_json::from_value(package["semantic_graph"]["nodes"][position]["node_id"].clone())
            .expect("refinement node id");
    assert_eq!(refusal.locus, Some(expected), "{refusal:?}");
}

fn add_second_concrete_root(package: &mut Value, evidence: &mut CheckedPackageEvidence) -> Value {
    let document = crate::support::checked_package::family_model_document();
    evidence
        .insert_domain_package_document(FAMILY_MODEL_IDENTITY, canonical(&document))
        .expect("second model evidence");
    let selected = v2_all_families();
    let root = selected["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "model_root")
        .expect("second model root")
        .clone();
    let source = package["lock"]["sources"][0].clone();
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(json!({
            "node_id":root["node_id"], "role":"generated", "ordinal":0,
            "regions":[{"source":source,"start":10,"end":11}]
        }));
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(root.clone());
    root["node_id"].clone()
}

fn add_second_concrete_object(package: &mut Value) -> Value {
    let selected = v2_all_families();
    let all = selected["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let object = all
        .iter()
        .find(|node| node["semantic_form"] == "object_type")
        .expect("second model object")
        .clone();
    let source = package["lock"]["sources"][0].clone();
    // The object and every node its `dependencies` reach that the package
    // lacks: join stage 4 refuses an edge that names no node.
    let mut added = vec![object.clone()];
    let mut next = 0;
    while next < added.len() {
        for dependency in added[next]["dependencies"]
            .as_array()
            .expect("edges")
            .clone()
        {
            let present = package["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes")
                .iter()
                .chain(added.iter())
                .any(|node| node["node_id"] == dependency);
            if !present {
                let node = all
                    .iter()
                    .find(|node| node["node_id"] == dependency)
                    .expect("dependency of the second model object");
                added.push(node.clone());
            }
        }
        next += 1;
    }
    for node in added {
        package["source_map"]
            .as_array_mut()
            .expect("source map")
            .push(json!({
                "node_id":node["node_id"],
                "role":node["occurrences"][0]["role"],
                "ordinal":node["occurrences"][0]["ordinal"],
                "regions":[{"source":source,"start":10,"end":11}]
            }));
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(node);
    }
    object["node_id"].clone()
}

fn add_empty_selected_model_root(
    package: &mut Value,
    evidence: &mut CheckedPackageEvidence,
    identity: &str,
) -> Value {
    let document = json!({
        "contractVersion":"2.0.0", "package":{"identity":identity,"version":"1"},
        "constructs":[], "types":[]
    });
    evidence
        .insert_domain_package_document(identity, canonical(&document))
        .expect("empty selected model document");
    select_model(package, identity);
    refresh_identity(package);
    package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "model_root" && node["owner"]["identity"] == identity)
        .expect("empty model root")["node_id"]
        .clone()
}

fn selected_population_package() -> (Value, CheckedPackageEvidence, Value, Value) {
    let (mut package, _) = machine_package();
    let mut document = model_document();
    let population = format!("ix://{MODEL_IDENTITY}/counters");
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind":{"module":MODEL_IDENTITY,"name":"population"},
            "construct":{"meaning":"filament.meaning.model.population/v1"}
        }));
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind":{"module":MODEL_IDENTITY,"name":"entity"},
            "construct":{"meaning":"filament.meaning.model.object-type/v1"}
        }));
    let object_identity = format!("ix://{MODEL_IDENTITY}/Account");
    document["types"]
        .as_array_mut()
        .expect("types")
        .push(json!({
            "identity":object_identity,"displayName":"Account",
            "kind":{"module":MODEL_IDENTITY,"name":"entity"},
            "roles":[],"constraints":[],"extensions":[],"unknownPolicy":"reject",
            "supertypes":[],"fields":[],"operations":[]
        }));
    document["populations"] = json!([{
        "identity":population,"displayName":"counters",
        "kind":{"module":MODEL_IDENTITY,"name":"population"},
        "members":[MODEL_NODE],"extent":"closed",
        "origin":{"source":{"path":"spec/populations.md",
            "sourceIdentity":format!("ix://{MODEL_IDENTITY}/spec"),
            "startColumn":1,"startLine":1}}
    }]);
    let id = crate::support::checked_package::structural_id(
        MODEL_IDENTITY,
        vec![json!("relation"), json!("population"), json!(population)],
        0,
    );
    let owner = json!({"kind":"model","identity":MODEL_IDENTITY,"node":population});
    let body = json!({"term":"aggregate","members":[]});
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id":id,"schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"relation","semantic_form":"population","semantic_type":id,
            "dependencies":[],"occurrences":[{"role":"generated","ordinal":0}],
            "owner":owner,"body":body
        }));
    let source = package["lock"]["sources"][0].clone();
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(json!({
            "node_id":id,"role":"generated","ordinal":0,
            "regions":[{"source":source,"start":10,"end":11}]
        }));
    let object = selected_form_node_owned("object_type", MODEL_IDENTITY, &object_identity);
    let object_id = object["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(object);
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(json!({
            "node_id":object_id,"role":"type","ordinal":0,
            "regions":[{"source":source,"start":10,"end":11}]
        }));
    settle(&mut package);
    let evidence = evidence_with_document(&package, MODEL_IDENTITY, &document);
    (package, evidence, id, object_id)
}

fn inject_refinement_row_defect(package: &mut Value, position: usize) {
    let body = &mut package["semantic_graph"]["nodes"][position]["body"];
    if body["steps"].as_array().expect("steps").is_empty() {
        let side = if body["class_catalog"]["concrete"]
            .as_array()
            .expect("concrete catalog")
            .is_empty()
        {
            "abstract"
        } else {
            "concrete"
        };
        body["class_catalog"][side][0]["class"] = json!("unknown-operation");
    } else {
        body["steps"][0]["source_class"] = json!("unknown-operation");
    }
}

/// Each authored necessary edge is removed in isolation; unrelated local nodes
/// are added in isolation. Both defects must precede an independent row join.
fn assert_refinement_dependency_matrix(
    package: &Value,
    evidence: &CheckedPackageEvidence,
    position: usize,
) {
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(package, evidence) else {
        panic!("dependency baseline refused: {:?}", read(package, evidence));
    };
    let indexed = indexed_package(package);
    assert_eq!(
        serde_json::to_value(&admitted.resolved_graph().nodes[position].dependencies)
            .expect("typed dependencies"),
        indexed["semantic_graph"]["nodes"][position]["dependencies"]
    );
    let bytes = writer_bytes(package);
    assert_eq!(
        bytes,
        canonical_indexed(package),
        "writer changed authored dependencies"
    );
    let CheckedPackageV2ReadResult::Admitted(reread) =
        crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), evidence)
    else {
        panic!("dependency baseline writer output refused");
    };
    assert_eq!(admitted.graph(), reread.graph());
    let dependencies = package["semantic_graph"]["nodes"][position]["dependencies"]
        .as_array()
        .expect("dependencies");
    assert!(
        !dependencies.is_empty(),
        "fixture must exercise necessary edges"
    );
    let mut defects = Vec::new();
    for omitted in 0..dependencies.len() {
        let mut missing = dependencies.clone();
        missing.remove(omitted);
        defects.push((format!("omitted edge {omitted}"), missing));
    }
    for node in package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
    {
        let id = &node["node_id"];
        if id != &package["semantic_graph"]["nodes"][position]["node_id"]
            && !dependencies.contains(id)
        {
            let mut extra = dependencies.clone();
            extra.push(id.clone());
            extra.sort_by(node_id_order);
            defects.push((format!("extra edge {id}"), extra));
        }
    }
    for repeated in 0..dependencies.len() {
        let mut duplicate = dependencies.clone();
        duplicate.insert(repeated, dependencies[repeated].clone());
        defects.push((format!("duplicate edge {repeated}"), duplicate));
    }
    for pair in 1..dependencies.len() {
        let mut reversed = dependencies.clone();
        reversed.swap(pair - 1, pair);
        defects.push((format!("misordered pair {pair}"), reversed));
    }
    let path = format!("/semantic_graph/nodes/{position}/dependencies");
    for (label, edges) in defects {
        for bad_row in [false, true] {
            let mut candidate = package.clone();
            if bad_row {
                inject_refinement_row_defect(&mut candidate, position);
            }
            candidate["semantic_graph"]["nodes"][position]["dependencies"] = json!(edges);
            // Do not settle: the reader and writer must see the authored defect.
            ac5_refusal_preserved_by_writer(
                &candidate,
                evidence,
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                &path,
            );
            assert_eq!(
                writer_bytes(&candidate),
                canonical_indexed(&candidate),
                "{label}, bad_row={bad_row}: writer repaired input"
            );
        }
    }
    let mut bad_row = package.clone();
    inject_refinement_row_defect(&mut bad_row, position);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&bad_row, evidence) else {
        panic!("the independent wrong operation must refuse with correct dependencies");
    };
    assert_ne!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        path,
        "the row-only control must pass dependency validation"
    );
}

/// FSpec FR-375 excludes literal types and the concrete semantic type from
/// dependencies; reference targets remain necessary even inside history rows.
#[trace("TC-062", "FR-061-AC-6")]
#[test]
fn refinement_history_reference_dependencies_exclude_type_annotations() {
    let (mut package, evidence, position, _, type_id, _) = ac5_history_package();
    let initial =
        package["semantic_graph"]["nodes"][position]["body"]["histories"][0]["initial"].clone();
    let literal_id = node_id("refinement/dependency-history-literal");
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id":literal_id, "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"value", "semantic_form":"literal", "semantic_type":type_id,
            "dependencies":[], "occurrences":[{"role":"generated","ordinal":0}],
            "body":initial
        }));
    rebuild_source_map(&mut package);
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["body"]["histories"][0]["initial"] = json!({"term":"reference", "target":literal_id});
    node["body"]["histories"][0]["updates"][0]["expression"] =
        json!({"term":"reference", "target":literal_id});
    node["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .push(literal_id);
    node["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .sort_by(node_id_order);
    settle_refinement(&mut package, position);
    assert_refinement_dependency_matrix(&package, &evidence, position);

    let (mut empty, mut evidence) = machine_package();
    row_empty_refinement(&mut empty);
    let position = empty["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    let alternate = add_second_concrete_root(&mut empty, &mut evidence);
    empty["semantic_graph"]["nodes"][position]["semantic_type"] = alternate.clone();
    let bytes = writer_bytes(&empty);
    let CheckedPackageV2ReadResult::Admitted(admitted) =
        crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), &evidence)
    else {
        panic!("concrete root annotation must not create a local dependency");
    };
    assert_eq!(
        admitted.resolved_graph().nodes[position].dependencies.len(),
        1,
        "only the abstract header is a dependency of a row-empty body"
    );
    empty["semantic_graph"]["nodes"][position]["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .push(alternate);
    empty["semantic_graph"]["nodes"][position]["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .sort_by(node_id_order);
    ac5_refusal_preserved_by_writer(
        &empty,
        &evidence,
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        &format!("/semantic_graph/nodes/{position}/dependencies"),
    );
}

/// Dependency validation precedes expression and row meaning. These controls
/// keep an invalid row while distinguishing references/member operands from
/// literal/result annotations (FSpec FR-375's exact local-list rule).
#[trace("TC-062", "FR-061-AC-6")]
#[test]
fn refinement_expression_operands_enter_dependencies_before_row_meaning() {
    let (base, evidence, position, object, type_id, _) = ac5_history_package();
    let original_dependencies = base["semantic_graph"]["nodes"][position]["dependencies"]
        .as_array()
        .expect("dependencies")
        .clone();
    let operands = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter(|node| {
            node["node_id"] != base["semantic_graph"]["nodes"][position]["node_id"]
                && !original_dependencies.contains(&node["node_id"])
        })
        .take(4)
        .map(|node| node["node_id"].clone())
        .collect::<Vec<_>>();
    assert_eq!(
        operands.len(),
        4,
        "independent reference, member, population, annotation controls"
    );
    let term = json!({"term":"application", "operator":"reaches",
    "operation":{"identity":"filament.op.model.reaches", "laws":[], "mode":null,
        "member":{"kind":"relationship", "declaration":operands[1], "population":operands[2]},
        "leaves":[]},
    "result_type":operands[3], "arguments":[
        {"term":"reference", "target":operands[0]},
        {"term":"literal", "type":operands[3], "value_kind":"text", "value":"annotation"}
    ]});
    for location in ["field", "receiver", "argument", "update"] {
        let mut package = base.clone();
        let node = &mut package["semantic_graph"]["nodes"][position];
        match location {
            "field" => {
                node["body"]["objects"] = json!([{
                    "abstract_type":object, "concrete_type":object,
                    "fields":[{"name":"unknown-field", "expression":term}]
                }])
            }
            "receiver" | "argument" => {
                node["body"]["steps"][0]["target"] = json!({
                    "kind":"operation", "operation":node["body"]["steps"][0]["source_node"],
                    "target_type":object,
                    "receiver":if location == "receiver" {term.clone()} else {
                        json!({"term":"literal", "type":type_id, "value_kind":"text", "value":"wrong receiver"})
                    },
                    "arguments":if location == "argument" {json!([term])} else {json!([])}
                });
            }
            "update" => node["body"]["histories"][0]["updates"][0]["expression"] = term.clone(),
            _ => unreachable!("closed test location table"),
        }
        let mut expected = original_dependencies.clone();
        expected.extend_from_slice(&operands[..3]);
        expected.push(object.clone());
        expected.sort_by(node_id_order);
        expected.dedup();
        node["dependencies"] = json!(expected);
        inject_refinement_row_defect(&mut package, position);
        let CheckedPackageV2ReadResult::Refused(row_refusal) = read(&package, &evidence) else {
            panic!("{location}: the independent wrong expression must refuse");
        };
        let dependencies_at = format!("/semantic_graph/nodes/{position}/dependencies");
        assert_ne!(
            row_refusal.loci[0].path.as_ref().unwrap().as_str(),
            dependencies_at,
            "{location}: exact dependency set must reach row meaning: {row_refusal:?}"
        );
        assert_ne!(
            row_refusal.code,
            CheckedPackageRefusalCode::MalformedWire,
            "{location}: control must reach semantics rather than fail wire decoding"
        );
        let bytes = writer_bytes(&package);
        assert_eq!(
            bytes,
            canonical_indexed(&package),
            "{location}: writer changed expression"
        );
        let CheckedPackageV2ReadResult::Refused(written_refusal) =
            crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), &evidence)
        else {
            panic!("{location}: writer must not heal the row defect");
        };
        assert_eq!(row_refusal.code, written_refusal.code);
        assert_eq!(row_refusal.cause, written_refusal.cause);
        assert_eq!(row_refusal.loci, written_refusal.loci);
        for omitted in &operands[..3] {
            let mut candidate = package.clone();
            candidate["semantic_graph"]["nodes"][position]["dependencies"]
                .as_array_mut()
                .expect("dependencies")
                .retain(|id| id != omitted);
            ac5_refusal_preserved_by_writer(
                &candidate,
                &evidence,
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                &dependencies_at,
            );
        }
        let mut extra_annotation = package.clone();
        let dependencies = extra_annotation["semantic_graph"]["nodes"][position]["dependencies"]
            .as_array_mut()
            .expect("dependencies");
        dependencies.push(operands[3].clone());
        dependencies.sort_by(node_id_order);
        ac5_refusal_preserved_by_writer(
            &extra_annotation,
            &evidence,
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &dependencies_at,
        );
    }
}

fn append_distinct_refinement_anchor(package: &mut Value, source: &Value, ordinal: u64) -> Value {
    let mut anchor = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_id"] == *source)
        .expect("source anchor")
        .clone();
    let mut id = source.clone();
    id["ordinal"] = json!(ordinal);
    anchor["node_id"] = id.clone();
    anchor["body"]["members"][1]["value"]["value"] = json!("saveAgain");
    let mut region = package["source_map"]
        .as_array()
        .expect("source map")
        .iter()
        .find(|entry| entry["node_id"] == *source)
        .expect("source anchor region")
        .clone();
    region["node_id"] = id.clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(anchor);
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(region);
    id
}

/// Distinct anchors prevent the source step from supplying either target edge.
#[trace("TC-062", "FR-061-AC-6")]
#[test]
fn refinement_dependency_only_ensure_and_operation_target_keys_are_required() {
    for role in ["ensure", "operation"] {
        let (mut package, evidence, position) = catalog_free_operation_package_config_with_document(
            "object_type",
            false,
            false,
            false,
            |document| {
                let mut save_again = document["types"][4]["operations"][0].clone();
                save_again["identity"] = json!(format!("ix://{MODEL_IDENTITY}/Account/saveAgain"));
                save_again["name"] = json!("saveAgain");
                document["types"][4]["operations"]
                    .as_array_mut()
                    .expect("Account operations")
                    .push(save_again);
            },
        );
        let body = &package["semantic_graph"]["nodes"][position]["body"];
        let abstract_root = body["abstract"].clone();
        let source = body["steps"][0]["source_node"].clone();
        let target = append_distinct_refinement_anchor(&mut package, &source, 1);
        assert_ne!(source, target);
        let target_type = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|candidate| {
                candidate["semantic_form"] == "object_type"
                    && candidate["owner"]["identity"] == MODEL_IDENTITY
            })
            .expect("selected abstract object type")["node_id"]
            .clone();
        let mut expected = vec![abstract_root, source, target.clone()];
        let node = &mut package["semantic_graph"]["nodes"][position];
        if role == "ensure" {
            node["body"]["ensure"] = json!([{
                "operation":target, "kind":"strong", "granularity":"whole"
            }]);
        } else {
            // The receiver is a literal; the operation and target type are explicit edges.
            expected.push(target_type.clone());
            let text = node_id(&crate::support::checked_package::family_key("a1a1"));
            node["body"]["steps"][0]["target"] = json!({
                "kind":"operation", "operation":target,
                "target_type": target_type,
                "receiver":{"term":"literal", "type":text, "value_kind":"text", "value":"receiver"},
                "arguments":[]
            });
        }
        expected.sort_by(node_id_order);
        node["dependencies"] = json!(expected);
        assert_refinement_dependency_matrix(&package, &evidence, position);
    }
}

/// A fresh literal is referenced only by the protocol target's one argument;
/// the declared target node itself also belongs to the mandatory abstract catalog.
#[trace("TC-062", "FR-061-AC-6")]
#[test]
fn refinement_dependency_only_protocol_argument_reference_is_required() {
    let (mut package, evidence, position, _) = declared_protocol_target_package();
    let boolean = node_id(&crate::support::checked_package::family_key("aaaa"));
    let literal = node_id("refinement/protocol-argument-only");
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id":literal, "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"value", "semantic_form":"literal", "semantic_type":boolean,
            "dependencies":[], "occurrences":[{"role":"generated", "ordinal":0}],
            "body":{"term":"literal", "type":boolean, "value_kind":"boolean", "value":true}
        }));
    let source = package["lock"]["sources"][0].clone();
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(json!({
            "node_id":literal, "role":"generated", "ordinal":0,
            "regions":[{"source":source,"start":10,"end":11}]
        }));
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["body"]["steps"][0]["target"]["arguments"] =
        json!([{"term":"reference", "target":literal}]);
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    assert!(
        !dependencies.contains(&literal),
        "argument must contribute a new edge"
    );
    dependencies.push(literal);
    dependencies.sort_by(node_id_order);
    assert_refinement_dependency_matrix(&package, &evidence, position);
}

/// An admitted protocol target must equal its abstract catalog node. A wrong
/// local target isolates the target-key collection path before that later join.
#[trace("TC-062", "FR-061-AC-6")]
#[test]
fn refinement_dependency_only_protocol_target_precedes_catalog_node_mismatch() {
    let (mut package, evidence, position, _) = declared_protocol_target_package();
    assert!(
        matches!(
            read(&package, &evidence),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "the unchanged declared protocol target must admit"
    );
    let unrelated = node_id(&crate::support::checked_package::family_key("a1a1"));
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["body"]["steps"][0]["target"]["node"] = unrelated.clone();
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    assert!(
        !dependencies.contains(&unrelated),
        "wrong target must contribute a distinct edge"
    );
    dependencies.push(unrelated.clone());
    dependencies.sort_by(node_id_order);
    let target_at = format!("/semantic_graph/nodes/{position}/body/steps/0/target/node");
    let encoded = writer_bytes(&package);
    assert_eq!(
        encoded,
        canonical_indexed(&package),
        "writer changed the wrong target"
    );
    for result in [
        read(&package, &evidence),
        crate::read_and_account(&encoded, CheckedPackageReadLimits::bounded(), &evidence),
    ] {
        assert_step_refusal(
            result,
            CheckedPackageRefusalCode::InvalidModelBinding,
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &target_at,
        );
    }
    package["semantic_graph"]["nodes"][position]["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .retain(|id| *id != unrelated);
    ac5_refusal_preserved_by_writer(
        &package,
        &evidence,
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        &format!("/semantic_graph/nodes/{position}/dependencies"),
    );
}

#[trace("TC-062", "FR-061-AC-1", "FR-061-AC-6")]
#[test]
fn complete_model_refinement_retains_all_rows_through_public_roundtrip() {
    let (mut package, evidence, population, object) = selected_population_package();
    let machine = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "state_machine")
        .expect("selected machine")["node_id"]
        .clone();
    let frame_body = json!({
        "term":"frame", "modifies":[], "creates":[], "deletes":[], "deletes_scoped":[]
    });
    let frame = crate::support::checked_package::structural_id(
        package["name"].as_str().expect("package name"),
        vec![json!("state"), json!("frame"), machine.clone()],
        0,
    );
    let text_type = node_id(&crate::support::checked_package::family_key("a1a1"));
    let text_body = json!({"term":"aggregate", "members":[]});
    let anchor_body = json!({"term":"aggregate", "members":[
        {"term":"binding", "name":"context", "value":{"term":"reference", "target":machine}},
        {"term":"binding", "name":"operation", "value":{"term":"literal", "type":text_type,
            "value_kind":"text", "value":"toggle"}},
        {"term":"binding", "name":"frame", "value":{"term":"reference", "target":frame}}
    ]});
    let anchor = crate::support::checked_package::structural_id(
        package["name"].as_str().expect("package name"),
        vec![json!("state"), json!("operation_anchor"), machine.clone()],
        0,
    );
    let mut anchor_dependencies = vec![machine.clone(), frame.clone()];
    anchor_dependencies.sort_by(node_id_order);
    let source = package["lock"]["sources"][0].clone();
    for node in [
        json!({"node_id":text_type, "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"scalar_type", "semantic_form":"text", "semantic_type":text_type,
            "dependencies":[], "occurrences":[{"role":"type","ordinal":0}], "body":text_body}),
        json!({"node_id":frame, "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"state", "semantic_form":"frame", "semantic_type":machine,
            "dependencies":[], "occurrences":[{"role":"generated","ordinal":0}], "body":frame_body}),
        json!({"node_id":anchor, "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"state", "semantic_form":"operation_anchor", "semantic_type":machine,
            "dependencies":anchor_dependencies, "occurrences":[{"role":"anchor","ordinal":0}],
            "body":anchor_body}),
    ] {
        let occurrence = &node["occurrences"][0];
        package["source_map"].as_array_mut().expect("source map").push(json!({
            "node_id":node["node_id"], "role":occurrence["role"], "ordinal":occurrence["ordinal"],
            "regions":[{"source":source,"start":10,"end":11}]
        }));
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(node);
    }
    refresh_identity(&mut package);
    let class = format!("{}::toggle", declared_type_name(&package, &machine));
    one_step_refinement_with_step(
        &mut package,
        json!({
            "source_class":class,
            "source_node":anchor, "target":{"kind":"stutter"}
        }),
    );
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["body"]["populations"] = json!([{"abstract":population,"concrete":population}]);
    node["body"]["objects"] = json!([{
        "abstract_type":object,"concrete_type":object,"fields":[]
    }]);
    node["body"]["histories"] = json!([{
        "concrete_type":object, "name":"past", "type":text_type,
        "initial":{"term":"literal","type":text_type,"value_kind":"text","value":"old"},
        "updates":[{"operation":anchor,
            "expression":{"term":"literal","type":text_type,"value_kind":"text","value":"new"}}]
    }]);
    node["body"]["assume"] = json!([{
        "operation":anchor, "kind":"weak", "granularity":"whole"
    }]);
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    dependencies.extend([population, object, text_type]);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut package, position);
    keep_refinement_declaration_occurrence(&mut package, position);

    assert_refinement_dependency_matrix(&package, &evidence, position);

    let expected = package["semantic_graph"]["nodes"][position].clone();
    let selected_root = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| {
            node["semantic_form"] == "model_root" && node["owner"]["identity"] == MODEL_IDENTITY
        })
        .expect("selected model root")["node_id"]
        .clone();
    assert_eq!(expected["node_tag"], "relation");
    assert_eq!(expected["semantic_form"], "refinement");
    assert_eq!(expected["semantic_type"], selected_root);
    assert_eq!(expected["body"]["abstract"], selected_root);
    assert_ne!(
        selected_root, machine,
        "model root must differ from declaration"
    );
    let body = expected["body"].as_object().expect("body");
    // The nine rows plus the `name` the fixture gives every refinement body.
    assert_eq!(body.len(), 10);
    for member in ["populations", "objects", "steps", "histories", "assume"] {
        assert_eq!(
            body[member].as_array().expect("row array").len(),
            1,
            "{member}"
        );
    }
    assert!(body["ensure"].as_array().expect("ensure array").is_empty());
    for absent in ["protocol", "abstract_internal", "class_catalog"] {
        assert!(!body.contains_key(absent), "{absent}");
    }
    let refinement_id: filament_contract_model::CheckedNodeId =
        serde_json::from_value(expected["node_id"].clone()).expect("refinement id");
    let CheckedPackageV2ReadResult::Admitted(first) = read(&package, &evidence) else {
        panic!(
            "complete refinement refused: {:?}",
            read(&package, &evidence)
        );
    };
    let Some(CheckedTerm::Refinement { .. }) = first.term(&refinement_id) else {
        panic!("complete rows were not retained as a typed refinement");
    };
    let indexed = indexed_package(&package);
    let indexed_expected = &indexed["semantic_graph"]["nodes"][position];
    assert_eq!(
        serde_json::to_value(first.term(&refinement_id)).expect("typed refinement"),
        indexed_expected["body"]
    );
    let bytes = writer_bytes(&package);
    assert_eq!(bytes, canonical_indexed(&package));
    let written: Value = serde_json::from_slice(&bytes).expect("writer JSON");
    assert_eq!(
        written["semantic_graph"]["nodes"][position],
        crate::support::checked_package::wire_form(&indexed)["semantic_graph"]["nodes"][position]
    );
    let CheckedPackageV2ReadResult::Admitted(second) =
        crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), &evidence)
    else {
        panic!("writer output refused");
    };
    let second_bytes = writer_bytes(&written);
    let CheckedPackageV2ReadResult::Admitted(third) = crate::read_and_account(
        &second_bytes,
        CheckedPackageReadLimits::bounded(),
        &evidence,
    ) else {
        panic!("second writer output refused");
    };
    assert_eq!(first.graph(), second.graph());
    assert_eq!(second.graph(), third.graph());
    assert_eq!(
        serde_json::to_value(third.term(&refinement_id)).expect("reread refinement"),
        indexed_expected["body"]
    );
}

#[trace(
    "TC-062",
    "FR-061-AC-4",
    "FSpec-FR-375-AC-41",
    "FSpec-FR-375-AC-42",
    "FSpec-FR-375-AC-43"
)]
#[test]
fn model_step_targets_keep_operation_stutter_and_any_through_public_writer() {
    let (mut base, evidence, position) = catalog_free_operation_package_config_with_document(
        "object_type",
        false,
        false,
        false,
        |document| {
            let mut cell = document["types"][4].clone();
            rewrite_identity_prefix(
                &mut cell,
                &format!("ix://{MODEL_IDENTITY}/Account"),
                &format!("ix://{MODEL_IDENTITY}/Cell"),
            );
            cell["displayName"] = json!("Cell");
            cell["fields"] = json!([]);
            cell["operations"] = json!([]);
            cell.as_object_mut()
                .expect("Cell object type")
                .remove("identityFields");
            document["types"]
                .as_array_mut()
                .expect("model types")
                .push(cell);
        },
    );
    let step = &base["semantic_graph"]["nodes"][position]["body"]["steps"][0];
    let anchor = step["source_node"].clone();
    let receiver = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| {
            node["semantic_form"] == "object_type" && node["owner"]["identity"] == MODEL_IDENTITY
        })
        .expect("selected object type")["node_id"]
        .clone();
    let target_type = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_id"] == anchor)
        .expect("abstract operation anchor")["body"]["members"]
        .as_array()
        .expect("anchor members")
        .iter()
        .find(|member| member["name"] == "context")
        .expect("anchor context")["value"]["target"]
        .clone();
    let local_root = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| {
            node["semantic_form"] == "model_root" && node["owner"]["identity"] == MODEL_IDENTITY
        })
        .expect("selected local model root")["node_id"]
        .clone();
    base["semantic_graph"]["nodes"][position]["body"]["abstract"] = local_root;
    settle_refinement(&mut base, position);
    for (name, target) in [
        ("stutter", json!({"kind":"stutter"})),
        ("any", json!({"kind":"any"})),
        (
            "operation",
            json!({
                "kind":"operation", "operation":anchor,
            "target_type":target_type,
                "receiver":{"term":"reference","target":receiver}, "arguments":[]
            }),
        ),
    ] {
        let mut package = base.clone();
        let node = &mut package["semantic_graph"]["nodes"][position];
        node["body"]["steps"][0]["target"] = target.clone();
        if name == "operation" {
            let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
            dependencies.push(receiver.clone());
            dependencies.push(target_type.clone());
            dependencies.sort_by(node_id_order);
            dependencies.dedup();
        }
        settle_refinement(&mut package, position);
        if name == "any" {
            keep_refinement_declaration_occurrence(&mut package, position);
        }
        let key: filament_contract_model::CheckedNodeId =
            serde_json::from_value(package["semantic_graph"]["nodes"][position]["node_id"].clone())
                .expect("refinement id");
        let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package, &evidence) else {
            panic!("{name} target refused: {:?}", read(&package, &evidence));
        };
        let Some(CheckedTerm::Refinement { steps, .. }) = admitted.term(&key) else {
            panic!("{name} target absent from admitted refinement");
        };
        assert_eq!(
            serde_json::to_value(&steps[0].target).expect("typed target"),
            indexed_package(&package)["semantic_graph"]["nodes"][position]["body"]["steps"][0]
                ["target"]
        );
        let encoded = writer_bytes(&package);
        let written: Value = serde_json::from_slice(&encoded).expect("writer JSON");
        assert_eq!(
            written["semantic_graph"]["nodes"][position]["body"]["steps"][0]["target"],
            crate::support::checked_package::wire_form(&indexed_package(&package))
                ["semantic_graph"]["nodes"][position]["body"]["steps"][0]["target"]
        );
        let CheckedPackageV2ReadResult::Admitted(reread) =
            crate::read_and_account(&encoded, CheckedPackageReadLimits::bounded(), &evidence)
        else {
            panic!("{name} target refused after writer");
        };
        let Some(CheckedTerm::Refinement { steps, .. }) = reread.term(&key) else {
            panic!("{name} target absent after writer");
        };
        assert_eq!(
            serde_json::to_value(&steps[0].target).expect("reread target"),
            indexed_package(&package)["semantic_graph"]["nodes"][position]["body"]["steps"][0]
                ["target"]
        );
        assert_eq!(admitted.graph(), reread.graph());
    }

    let mut non_type = base.clone();
    non_type["semantic_graph"]["nodes"][position]["body"]["steps"][0]["target"] = json!({
        "kind":"operation", "operation":anchor, "target_type":anchor,
        "receiver":{"term":"reference","target":receiver}, "arguments":[]
    });
    let node = &mut non_type["semantic_graph"]["nodes"][position];
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    dependencies.push(receiver.clone());
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut non_type, position);
    assert_step_refusal(
        read(&non_type, &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{position}/body/steps/0/target/target_type"),
    );

    let unrelated_type = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| {
            node["semantic_form"] == "object_type"
                && node["owner"]["node"] == format!("ix://{MODEL_IDENTITY}/Cell")
        })
        .expect("the unrelated Cell object type")["node_id"]
        .clone();
    let mut unrelated = base.clone();
    unrelated["semantic_graph"]["nodes"][position]["body"]["steps"][0]["target"] = json!({
        "kind":"operation", "operation":anchor, "target_type":unrelated_type,
        "receiver":{"term":"reference","target":receiver}, "arguments":[]
    });
    let node = &mut unrelated["semantic_graph"]["nodes"][position];
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    dependencies.extend([receiver.clone(), unrelated_type]);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut unrelated, position);
    assert_step_refusal(
        read(&unrelated, &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{position}/body/steps/0/target/target_type"),
    );

    let mut missing_target = base.clone();
    let unresolved = node_id("refinement/absent-abstract-operation");
    let node = &mut missing_target["semantic_graph"]["nodes"][position];
    node["body"]["steps"][0]["target"] = json!({
        "kind":"operation", "operation":unresolved,
        "target_type":target_type,
        "receiver":{"term":"reference","target":receiver}, "arguments":[]
    });
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    dependencies.extend([unresolved, receiver.clone(), target_type.clone()]);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut missing_target, position);
    assert_step_refusal(
        read(&missing_target, &evidence),
        CheckedPackageRefusalCode::MissingDeclaration,
        Some(CheckedPackageRefusalCause::MissingName),
        &format!("/semantic_graph/nodes/{position}/body/steps/0/target/operation"),
    );

    let mut missing_type = base.clone();
    missing_type["semantic_graph"]["nodes"][position]["body"]["steps"][0]["target"] = json!({
        "kind":"operation", "operation":anchor,
        "receiver":{"term":"reference","target":receiver}, "arguments":[]
    });
    let node = &mut missing_type["semantic_graph"]["nodes"][position];
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    dependencies.push(receiver.clone());
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut missing_type, position);
    assert_step_refusal(
        read(&missing_type, &evidence),
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{position}/body/steps/0/target"),
    );

    let mut null_type = base;
    null_type["semantic_graph"]["nodes"][position]["body"]["steps"][0]["target"] = json!({
        "kind":"operation", "operation":anchor, "target_type":null,
        "receiver":{"term":"reference","target":receiver}, "arguments":[]
    });
    let node = &mut null_type["semantic_graph"]["nodes"][position];
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    dependencies.push(receiver);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut null_type, position);
    assert_step_refusal(
        read(&null_type, &evidence),
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{position}/body/steps/0/target/target_type"),
    );
}

#[trace("TC-062", "FR-061-AC-4", "FR-061-AC-6")]
#[test]
fn directly_selected_abstract_operation_target_uses_declaring_owner() {
    let (mut dependency_wire, dependency_evidence, _) =
        catalog_free_operation_package("object_type");
    name_dependency_fixture(&mut dependency_wire, "test/abstract-operations");
    let dependency_nodes = dependency_wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let abstract_root = dependency_nodes
        .iter()
        .find(|node| {
            node["semantic_form"] == "model_root" && node["owner"]["identity"] == MODEL_IDENTITY
        })
        .expect("abstract root")["node_id"]
        .clone();
    let abstract_type = dependency_nodes
        .iter()
        .find(|node| {
            node["semantic_form"] == "object_type" && node["owner"]["identity"] == MODEL_IDENTITY
        })
        .expect("abstract type")["node_id"]
        .clone();
    let abstract_anchor = dependency_nodes
        .iter()
        .find(|node| node["semantic_form"] == "operation_anchor")
        .expect("abstract operation anchor")["node_id"]
        .clone();
    let CheckedPackageV2ReadResult::Admitted(dependency) =
        read(&dependency_wire, &dependency_evidence)
    else {
        panic!("abstract dependency fixture refused");
    };
    let external = |node: Value| json!({"package":"test/abstract-operations","node":node});
    let (mut package, mut evidence, position) = catalog_free_operation_package("object_type");
    package["lock"]["dependency_selections"] = json!([{
        "identity":"test/abstract-operations"
    }]);
    evidence
        .insert_dependency_package("test/abstract-operations", *dependency)
        .expect("selected dependency");
    let node = &mut package["semantic_graph"]["nodes"][position];
    let source_anchor = node["body"]["steps"][0]["source_node"].clone();
    node["body"]["abstract"] = external(abstract_root);
    node["body"]["steps"][0]["target"] = json!({
        "kind":"operation", "operation":external(abstract_anchor.clone()),
        "target_type":external(abstract_type.clone()),
        "receiver":{"term":"dependency_reference", "package":"test/abstract-operations",
            "node":abstract_type}, "arguments":[]
    });
    node["body"]["ensure"] = json!([{
        "operation":external(abstract_anchor), "kind":"strong", "granularity":"whole"
    }]);
    node["dependencies"] = json!([source_anchor]);
    settle_refinement(&mut package, position);
    assert_refinement_dependency_matrix(&package, &evidence, position);
    let key: filament_contract_model::CheckedNodeId =
        serde_json::from_value(package["semantic_graph"]["nodes"][position]["node_id"].clone())
            .expect("refinement id");
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package, &evidence) else {
        panic!(
            "external abstract operation refused: {:?}",
            read(&package, &evidence)
        );
    };
    let Some(CheckedTerm::Refinement { steps, ensure, .. }) = admitted.term(&key) else {
        panic!("external operation not retained");
    };
    assert_eq!(
        serde_json::to_value(&steps[0].target).expect("typed target"),
        indexed_package(&package)["semantic_graph"]["nodes"][position]["body"]["steps"][0]
            ["target"]
    );
    assert_eq!(
        serde_json::to_value(ensure).expect("typed ensure"),
        indexed_package(&package)["semantic_graph"]["nodes"][position]["body"]["ensure"]
    );
    let encoded = writer_bytes(&package);
    let CheckedPackageV2ReadResult::Admitted(reread) =
        crate::read_and_account(&encoded, CheckedPackageReadLimits::bounded(), &evidence)
    else {
        panic!("written external abstract operation refused");
    };
    assert_eq!(admitted.graph(), reread.graph());
    assert_eq!(
        serde_json::to_value(reread.term(&key)).expect("reread refinement"),
        indexed_package(&package)["semantic_graph"]["nodes"][position]["body"]
    );
}

fn declared_protocol_target_package() -> (Value, CheckedPackageEvidence, usize, Value) {
    let (mut package, evidence) = concrete_protocol_refinement(
        ProtocolStepRows::Declared,
        ProtocolClauseOwner::SelectedModel,
    );
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let clause = nodes
        .iter()
        .find(|node| node["semantic_form"] == "protocol_clause")
        .expect("selected clause")["node_id"]
        .clone();
    let finish = nodes
        .iter()
        .find(|node| node["node_tag"] == "protocol" && node["semantic_form"] == "obligation")
        .expect("finish class node")["node_id"]
        .clone();
    let binder = node_id(&crate::support::checked_package::family_key("aaaa"));
    let class = "Example::OrderFlow::Closed";
    let entry = json!({"class":class, "node":finish, "binder_types":[binder]});
    let position = set_concrete_catalog(&mut package, vec![entry.clone()]);
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["body"]["protocol"] = clause.clone();
    node["body"]["class_catalog"]["abstract"] = json!([entry]);
    node["body"]["steps"][0]["source_class"] = json!(class);
    node["body"]["steps"][0]["target"] = json!({
        "kind":"protocol_step", "class":class, "node":finish, "arguments":[]
    });
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    dependencies.push(clause);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut package, position);
    (package, evidence, position, finish)
}

#[trace("TC-062", "FR-061-AC-4")]
#[test]
fn declared_protocol_step_target_roundtrips_and_refuses_wrong_row_keys() {
    let (package, evidence, position, finish) = declared_protocol_target_package();
    let node = &package["semantic_graph"]["nodes"][position];
    let key: filament_contract_model::CheckedNodeId =
        serde_json::from_value(node["node_id"].clone()).expect("refinement id");
    let target = node["body"]["steps"][0]["target"].clone();
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package, &evidence) else {
        panic!(
            "declared protocol target refused: {:?}",
            read(&package, &evidence)
        );
    };
    let Some(CheckedTerm::Refinement { steps, .. }) = admitted.term(&key) else {
        panic!("typed declared target missing");
    };
    assert_eq!(
        serde_json::to_value(&steps[0].target).expect("typed target"),
        target
    );
    let encoded = writer_bytes(&package);
    let written: Value = serde_json::from_slice(&encoded).expect("writer JSON");
    assert_eq!(
        written["semantic_graph"]["nodes"][position]["body"]["steps"][0]["target"],
        target
    );
    let CheckedPackageV2ReadResult::Admitted(reread) =
        crate::read_and_account(&encoded, CheckedPackageReadLimits::bounded(), &evidence)
    else {
        panic!("written declared protocol target refused");
    };
    assert_eq!(admitted.graph(), reread.graph());
    let Some(CheckedTerm::Refinement { steps, .. }) = reread.term(&key) else {
        panic!("reread declared target missing");
    };
    assert_eq!(
        serde_json::to_value(&steps[0].target).expect("reread target"),
        target
    );

    let at = format!("/semantic_graph/nodes/{position}/body/steps/0");
    let mut absent_source = package.clone();
    absent_source["semantic_graph"]["nodes"][position]["body"]["steps"][0]
        .as_object_mut()
        .expect("step")
        .remove("source_node");
    settle_refinement(&mut absent_source, position);
    assert_step_refusal(
        read(&absent_source, &evidence),
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        None,
        &at,
    );
    let mut absent_target = package.clone();
    absent_target["semantic_graph"]["nodes"][position]["body"]["steps"][0]["target"]
        .as_object_mut()
        .expect("target")
        .remove("node");
    settle_refinement(&mut absent_target, position);
    assert_step_refusal(
        read(&absent_target, &evidence),
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        None,
        &format!("{at}/target"),
    );
    let mut wrong_target = package.clone();
    let wrong = wrong_target["semantic_graph"]["nodes"][position]["semantic_type"].clone();
    wrong_target["semantic_graph"]["nodes"][position]["body"]["steps"][0]["target"]["node"] = wrong;
    settle_refinement(&mut wrong_target, position);
    assert_step_refusal(
        read(&wrong_target, &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("{at}/target/node"),
    );
    let mut wrong_source = package.clone();
    wrong_source["semantic_graph"]["nodes"][position]["body"]["steps"][0]["source_node"] =
        wrong_source["semantic_graph"]["nodes"][position]["semantic_type"].clone();
    settle_refinement(&mut wrong_source, position);
    assert_step_refusal(
        read(&wrong_source, &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("{at}/source_node"),
    );
    let mut wrong_class = package.clone();
    wrong_class["semantic_graph"]["nodes"][position]["body"]["steps"][0]["source_class"] =
        json!("other");
    settle_refinement(&mut wrong_class, position);
    assert_step_refusal(
        read(&wrong_class, &evidence),
        CheckedPackageRefusalCode::MissingDeclaration,
        Some(CheckedPackageRefusalCause::MissingName),
        &format!("{at}/source_class"),
    );
    let target_type = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|candidate| {
            candidate["semantic_form"] == "object_type"
                && candidate["owner"]["identity"] == MODEL_IDENTITY
        })
        .expect("selected abstract object type")["node_id"]
        .clone();
    let mut wrong_operation = package.clone();
    wrong_operation["semantic_graph"]["nodes"][position]["body"]["steps"][0]["target"] = json!({"kind":"operation", "operation":finish,
            "target_type":target_type,
            "receiver":{"term":"reference","target":finish}, "arguments":[]});
    // The target type is one of the step's dependency edges.
    let dependencies = wrong_operation["semantic_graph"]["nodes"][position]["dependencies"]
        .as_array_mut()
        .expect("dependencies");
    dependencies.push(target_type);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut wrong_operation, position);
    assert_step_refusal(
        read(&wrong_operation, &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("{at}/target/operation"),
    );
}

#[trace("TC-062", "FR-061-AC-3")]
#[test]
fn swapped_concrete_root_refuses_foreign_population_first() {
    let (mut package, mut evidence, population, object) = selected_population_package();
    row_empty_refinement(&mut package);
    let position = package["semantic_graph"]["nodes"].as_array().unwrap().len() - 1;
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["body"]["populations"] = json!([{"abstract":population,"concrete":population}]);
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    dependencies.push(population);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut package, position);
    assert!(
        matches!(
            read(&package, &evidence),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "selected population control: {:?}",
        read(&package, &evidence)
    );
    let other_root = add_second_concrete_root(&mut package, &mut evidence);
    package["semantic_graph"]["nodes"][position]["semantic_type"] = other_root;
    let machine = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "state_machine")
        .expect("foreign state machine")["node_id"]
        .clone();
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["body"]["objects"] = json!([{
        "abstract_type":object,"concrete_type":object,"fields":[]
    }]);
    node["body"]["steps"] = json!([{
        "source_class":"Machine::toggle","source_node":machine,
        "target":{"kind":"any"}
    }]);
    node["body"]["class_catalog"] = json!({
        "concrete":[{"class":"Machine::toggle","node":machine,"binder_types":[]}],
        "abstract":[]
    });
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    dependencies.extend([object, machine]);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut package, position);
    keep_refinement_declaration_occurrence(&mut package, position);
    let id = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    let source = package["lock"]["sources"][0].clone();
    package["refinement_step_rows"] = json!([{
        "node_id":id, "ordinal":0,
        "region":{"source":source,"start":31,"end":32}
    }]);
    assert_concrete_row_binding(
        &package,
        &evidence,
        position,
        &format!("/semantic_graph/nodes/{position}/body/populations/0/concrete"),
    );
}

#[trace("TC-062", "FR-061-AC-3", "FR-061-AC-7")]
#[test]
fn row_empty_refinement_swapped_concrete_root_retains_structural_identity() {
    let (mut package, mut evidence) = machine_package();
    row_empty_refinement(&mut package);
    let position = package["semantic_graph"]["nodes"].as_array().unwrap().len() - 1;
    let original = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    let alternate = add_second_concrete_root(&mut package, &mut evidence);
    assert_ne!(
        package["semantic_graph"]["nodes"][position]["semantic_type"],
        alternate
    );
    let mut swapped = package.clone();
    swapped["semantic_graph"]["nodes"][position]["semantic_type"] = alternate;
    settle_refinement(&mut swapped, position);
    assert_eq!(
        original,
        swapped["semantic_graph"]["nodes"][position]["node_id"]
    );
    let CheckedPackageV2ReadResult::Admitted(_) = read(&swapped, &evidence) else {
        panic!(
            "row-empty root swap refused: {:?}",
            read(&swapped, &evidence)
        );
    };
    let bytes = writer_bytes(&swapped);
    assert_eq!(bytes, canonical_indexed(&swapped));
    assert!(matches!(
        crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), &evidence),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

#[trace("TC-062", "FR-061-AC-3")]
#[test]
fn swapped_concrete_root_refuses_first_foreign_object_before_step() {
    let (mut package, mut evidence, position) = catalog_free_operation_package("object_type");
    let object = package["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["semantic_form"] == "object_type")
        .expect("concrete object")["node_id"]
        .clone();
    let alternate = add_second_concrete_root(&mut package, &mut evidence);
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["semantic_type"] = alternate;
    node["body"]["objects"] = json!([{
        "abstract_type":object, "concrete_type":object, "fields":[]
    }]);
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    dependencies.push(object);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut package, position);
    keep_refinement_declaration_occurrence(&mut package, position);
    assert_concrete_row_binding(
        &package,
        &evidence,
        position,
        &format!("/semantic_graph/nodes/{position}/body/objects/0/concrete_type"),
    );
}

#[trace("TC-062", "FR-061-AC-3")]
#[test]
fn swapped_concrete_root_refuses_foreign_catalog_step_before_catalog_difference() {
    let (mut package, mut evidence, position) = catalog_free_operation_package("object_type");
    let anchor =
        package["semantic_graph"]["nodes"][position]["body"]["steps"][0]["source_node"].clone();
    let alternate = add_second_concrete_root(&mut package, &mut evidence);
    package["semantic_graph"]["nodes"][position]["semantic_type"] = alternate;
    set_concrete_catalog(
        &mut package,
        vec![json!({"class":"Account::save", "node":anchor, "binder_types":[]})],
    );
    assert_concrete_row_binding(
        &package,
        &evidence,
        position,
        &format!("/semantic_graph/nodes/{position}/body/steps/0/source_node"),
    );
}

#[trace("TC-062", "FR-061-AC-3")]
#[test]
fn swapped_concrete_root_refuses_foreign_protocol_class_step_before_catalog_difference() {
    let (mut package, evidence) = concrete_protocol_refinement(
        ProtocolStepRows::Declared,
        ProtocolClauseOwner::SelectedModel,
    );
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["semantic_form"] == "refinement")
        .expect("refinement");
    let source =
        package["semantic_graph"]["nodes"][position]["body"]["steps"][0]["source_node"].clone();
    let class =
        package["semantic_graph"]["nodes"][position]["body"]["steps"][0]["source_class"].clone();
    let other_root = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| {
            node["semantic_form"] == "model_root" && node["owner"]["identity"] != MODEL_IDENTITY
        })
        .expect("other selected root")["node_id"]
        .clone();
    package["semantic_graph"]["nodes"][position]["semantic_type"] = other_root;
    set_concrete_catalog(
        &mut package,
        vec![json!({"class":class,"node":source,"binder_types":[]})],
    );
    assert_concrete_row_binding(
        &package,
        &evidence,
        position,
        &format!("/semantic_graph/nodes/{position}/body/steps/0/source_node"),
    );
}

fn history_and_assume_operation_package() -> (Value, CheckedPackageEvidence, usize) {
    let (mut package, evidence, position) = catalog_free_operation_package("object_type");
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let object = nodes
        .iter()
        .find(|node| node["semantic_form"] == "object_type")
        .expect("concrete object")["node_id"]
        .clone();
    let text_type = nodes
        .iter()
        .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == "text")
        .expect("text type")["node_id"]
        .clone();
    let anchor =
        package["semantic_graph"]["nodes"][position]["body"]["steps"][0]["source_node"].clone();
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["body"]["histories"] = json!([{
        "concrete_type":object, "name":"past", "type":text_type,
        "initial":{"term":"literal","type":text_type,"value_kind":"text","value":"old"},
        "updates":[{"operation":anchor,
            "expression":{"term":"literal","type":text_type,"value_kind":"text","value":"new"}}]
    }]);
    node["body"]["assume"] = json!([{
        "operation":anchor, "kind":"weak", "granularity":"whole"
    }]);
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    dependencies.extend([object, text_type]);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut package, position);
    keep_refinement_declaration_occurrence(&mut package, position);
    (package, evidence, position)
}

fn ac5_history_package() -> (Value, CheckedPackageEvidence, usize, Value, Value, Value) {
    let (package, evidence, position) = history_and_assume_operation_package();
    let row = &package["semantic_graph"]["nodes"][position]["body"]["histories"][0];
    let concrete_type = row["concrete_type"].clone();
    let type_id = row["type"].clone();
    let operation = row["updates"][0]["operation"].clone();
    (
        package,
        evidence,
        position,
        concrete_type,
        type_id,
        operation,
    )
}

#[trace("TC-048", "FR-038-AC-251", "FR-061-AC-5")]
#[test]
fn refinement_history_round_trips_and_refuses_a_non_reference_operand() {
    let (mut package, evidence, refinement_position) = joined_history_package();
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package, &evidence) else {
        panic!(
            "joined history fixture refused: {:?}",
            read(&package, &evidence)
        );
    };
    let bytes = writer_bytes(&package);
    let CheckedPackageV2ReadResult::Admitted(reread) =
        crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), &evidence)
    else {
        panic!("refinement.history writer output refused");
    };
    assert_eq!(admitted.graph(), reread.graph());

    let application = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["body"]["operation"]["identity"] == "filament.op.refinement.history")
        .expect("refinement.history application");
    let integer_type = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == "integer")
        .expect("integer type")["node_id"]
        .clone();
    package["semantic_graph"]["nodes"][application]["body"]["arguments"][0] = json!({
        "term":"literal", "type":integer_type, "value_kind":"integer", "value":"1"
    });
    settle_refinement(&mut package, refinement_position);

    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
        panic!("refinement.history accepted a non-reference operand");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::OperatorIneligible)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{application}"))
    );
    assert_eq!(
        serde_json::to_value(refusal.locus).expect("locus"),
        package["semantic_graph"]["nodes"][application]["node_id"]
    );
}

#[trace("TC-062", "FR-061-AC-5")]
#[test]
fn history_read_requires_a_joined_refinement_row_and_reachable_application() {
    let (package, evidence, _) = joined_history_package();
    let result = read(&package, &evidence);
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "a joined, reachable history read admits: {result:?}"
    );

    let (orphan, evidence) = orphan_history_control();
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&orphan, &evidence) else {
        panic!("a history application unreachable from its row must refuse");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::IllTyped,
        "orphan history refusal: {refusal:?}"
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::OperatorIneligible)
    );
    let application_position = orphan["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"] == node_id("history-read/application"))
        .expect("history application");
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{application_position}"))
    );
}

#[trace("TC-062", "FR-061-AC-5", "FR-322")]
#[test]
fn history_read_without_a_reaching_declaration_refuses_at_the_member_name() {
    let (mut package, evidence, position) = joined_history_package();
    let application_id = node_id("history-read/application");
    package["semantic_graph"]["nodes"][position]["body"]["histories"][0]["name"] = json!("other");
    settle_refinement(&mut package, position);
    let preserved_map = package["source_map"].clone();
    merge_history_source_map(&mut package, preserved_map);

    let application_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"] == application_id)
        .expect("history application");
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
        panic!("a history read with no reaching refinement declaration must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!(
            "/semantic_graph/nodes/{application_position}/body/operation/member/name"
        ))
    );
}

#[trace("TC-062", "FR-061-AC-5")]
#[test]
fn history_read_requires_each_reaching_refinement_to_declare_it() {
    let (mut package, evidence, position) = joined_history_package();
    let original = package["semantic_graph"]["nodes"][position].clone();
    let original_id = original["node_id"].clone();
    let mut second_id = original_id.clone();
    second_id["ordinal"] = json!(1);
    let mut second = original.clone();
    second["node_id"] = second_id.clone();
    second["body"]["histories"][0]["name"] = json!("other");
    // Two refinement nodes of one package cannot share a body `name`.
    second["body"]["name"] = json!("SecondRefinement");
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(second);
    let source_map = package["source_map"].as_array_mut().expect("source map");
    let second_rows = source_map
        .iter()
        .filter(|entry| entry["node_id"] == original_id)
        .cloned()
        .map(|mut entry| {
            entry["node_id"] = second_id.clone();
            entry
        })
        .collect::<Vec<_>>();
    source_map.extend(second_rows);
    source_map.sort_by(|left, right| {
        structural_fixture_id(&left["node_id"])
            .cmp(&structural_fixture_id(&right["node_id"]))
            .then_with(|| left["role"].as_str().cmp(&right["role"].as_str()))
            .then_with(|| left["ordinal"].as_u64().cmp(&right["ordinal"].as_u64()))
    });
    let step_rows = package["refinement_step_rows"]
        .as_array()
        .expect("step rows");
    let second_step_row = step_rows
        .iter()
        .find(|row| row["node_id"] == original_id)
        .cloned()
        .expect("original refinement step row");
    let mut second_step_row = second_step_row;
    second_step_row["node_id"] = second_id.clone();
    package["refinement_step_rows"]
        .as_array_mut()
        .expect("step rows")
        .push(second_step_row);
    package["refinement_step_rows"]
        .as_array_mut()
        .expect("step rows")
        .sort_by(|left, right| {
            structural_fixture_id(&left["node_id"])
                .cmp(&structural_fixture_id(&right["node_id"]))
                .then_with(|| left["ordinal"].as_u64().cmp(&right["ordinal"].as_u64()))
        });
    refresh_identity(&mut package);
    crate::support::checked_package::refresh_claim_names(&mut package);

    let application_id = node_id("history-read/application");
    let application_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"] == application_id)
        .expect("history application");
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
        panic!("a read shared by declaring and non-declaring refinements must refuse");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::MissingDeclaration,
        "non-declaring reaching refinement refusal: {refusal:?}"
    );
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!(
            "/semantic_graph/nodes/{application_position}/body/operation/member/name"
        ))
    );
}

#[trace("TC-062", "FR-061-AC-5")]
#[test]
fn seq_used_only_by_a_refinement_field_row_resolves_its_binder_scope() {
    let (mut package, evidence, position) = catalog_free_operation_package_config_with_document(
        "object_type",
        false,
        false,
        false,
        |document| {
            document["types"][4]["fields"] = json!([{
                "identity":format!("ix://{MODEL_IDENTITY}/Account/versionNumber"),
                "name":"versionNumber", "typeRef":"ix://filament/native/Integer",
                "presence":"required", "nullable":false, "defaultKind":"none",
                "multiplicity":{"lower":1,"upper":1,"ordered":false,"unique":true}
            }]);
        },
    );
    let integer_type = node_id("scalar_type/integer/sequence-row");
    let text_type = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "text" && node["node_tag"] == "scalar_type")
        .expect("text type")["node_id"]
        .clone();
    let range_type = node_id("bounded/integer_range/sequence-row");
    let sequence_type = node_id("composite_type/sequence/sequence-row");
    let bounds_type = node_id("bounded/collection_bounds/sequence-row");
    let lower = node_id("value/literal/sequence-row-lower");
    let upper = node_id("value/literal/sequence-row-upper");
    let index = node_id("value/parameter/sequence-row-index");
    let sequence_application = node_id("expression/application/filament.op.collection.seq");
    let size_application = node_id("expression/application/filament.op.collection.size");
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend([
            json!({"node_id":integer_type, "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"scalar_type", "semantic_form":"integer", "semantic_type":integer_type,
                "dependencies":[], "occurrences":[{"role":"type", "ordinal":0}],
                "body":{"term":"aggregate", "members":[]}}),
            json!({"node_id":range_type, "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"bounded_domain", "semantic_form":"integer_range", "semantic_type":integer_type,
                "dependencies":[integer_type], "occurrences":[{"role":"type", "ordinal":0}],
                "body":{"term":"aggregate", "members":[
                    {"term":"binding", "name":"min", "value":{"term":"literal", "type":integer_type,
                        "value_kind":"integer", "value":"0"}},
                    {"term":"binding", "name":"max", "value":{"term":"literal", "type":integer_type,
                        "value_kind":"integer", "value":"1"}}]}}),
            json!({"node_id":sequence_type, "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"composite_type", "semantic_form":"sequence", "semantic_type":sequence_type,
                "dependencies":[range_type], "occurrences":[{"role":"type", "ordinal":0}],
                "body":{"term":"aggregate", "members":[{"term":"reference", "target":range_type}]}}),
            json!({"node_id":bounds_type, "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"bounded_domain", "semantic_form":"collection_bounds", "semantic_type":sequence_type,
                "dependencies":[sequence_type, integer_type], "occurrences":[{"role":"type", "ordinal":0}],
                "body":{"term":"aggregate", "members":[
                    {"term":"binding", "name":"min", "value":{"term":"literal", "type":integer_type,
                        "value_kind":"integer", "value":"0"}},
                    {"term":"binding", "name":"max", "value":{"term":"literal", "type":integer_type,
                        "value_kind":"integer", "value":"2"}}]}}),
            json!({"node_id":lower, "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"value", "semantic_form":"literal", "semantic_type":range_type,
                "dependencies":[], "occurrences":[{"role":"expression", "ordinal":0}],
                "body":{"term":"literal", "type":range_type, "value_kind":"integer", "value":"0"}}),
            json!({"node_id":upper, "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"value", "semantic_form":"literal", "semantic_type":range_type,
                "dependencies":[], "occurrences":[{"role":"expression", "ordinal":0}],
                "body":{"term":"literal", "type":range_type, "value_kind":"integer", "value":"1"}}),
            json!({"node_id":index, "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"value", "semantic_form":"parameter", "semantic_type":range_type,
                "dependencies":[], "occurrences":[{"role":"expression", "ordinal":0}],
                "body":{"term":"aggregate", "members":[
                    {"term":"binding", "name":"name", "value":{"term":"literal", "type":text_type,
                        "value_kind":"text", "value":"sequence_index"}},
                    {"term":"binding", "name":"level", "value":{"term":"literal", "type":integer_type,
                        "value_kind":"integer", "value":"1"}}]}}),
            json!({"node_id":sequence_application, "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"expression", "semantic_form":"collection", "semantic_type":bounds_type,
                "dependencies":[bounds_type, range_type, lower, upper, index],
                "occurrences":[{"role":"expression", "ordinal":0}],
                "body":{"term":"application", "operator":"collection", "operation":{
                    "identity":"filament.op.collection.seq", "laws":[], "mode":null,
                    "member":{"kind":"type_argument", "declaration":range_type}, "leaves":[]},
                    "result_type":bounds_type, "arguments":[{"term":"reference", "target":lower},
                        {"term":"reference", "target":upper}, {"term":"binding", "name":"sequence_index",
                            "value":{"term":"reference", "target":index}}]}}),
            json!({"node_id":size_application, "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"expression", "semantic_form":"collection", "semantic_type":integer_type,
                "dependencies":[sequence_application, integer_type],
                "occurrences":[{"role":"expression", "ordinal":0}],
                "body":{"term":"application", "operator":"collection", "operation":{
                    "identity":"filament.op.collection.size", "laws":[], "mode":null,
                    "member":{"kind":"type_argument", "declaration":integer_type}, "leaves":[]},
                    "result_type":integer_type, "arguments":[{"term":"reference", "target":sequence_application}]}})
        ]);
    let object = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "object_type")
        .expect("Account object")["node_id"]
        .clone();
    package["semantic_graph"]["nodes"][position]["body"]["objects"] = json!([{
        "abstract_type":object, "concrete_type":object,
        "fields":[{"name":"versionNumber", "expression":{"term":"reference", "target":size_application}}]
    }]);
    let dependencies = package["semantic_graph"]["nodes"][position]["dependencies"]
        .as_array_mut()
        .expect("refinement dependencies");
    dependencies.extend([size_application, object]);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    let preserved_map = package["source_map"].clone();
    merge_history_source_map(&mut package, preserved_map);

    let result = read(&package, &evidence);
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "a seq reachable only through the refinement field expression admits: {result:?}"
    );
}

fn joined_history_package() -> (Value, CheckedPackageEvidence, usize) {
    let (mut package, evidence, position, declaration, type_id, _) = ac5_history_package();
    let text_type = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "text" && node["node_tag"] == "scalar_type")
        .expect("text type")["node_id"]
        .clone();
    let integer_type = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "integer" && node["node_tag"] == "scalar_type")
        .map(|node| node["node_id"].clone())
        .unwrap_or_else(|| node_id("scalar_type/integer"));
    let reference_type = crate::support::checked_package::structural_id(
        FAMILY_MODEL_IDENTITY,
        vec![
            json!("composite_type"),
            json!("reference"),
            declaration.clone(),
        ],
        0,
    );
    let receiver = node_id("history-read/receiver");
    let application = node_id("history-read/application");
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend([
            json!({
                "node_id":integer_type, "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"scalar_type", "semantic_form":"integer",
                "semantic_type":integer_type, "dependencies":[],
                "occurrences":[{"role":"type", "ordinal":0}],
                "body":{"term":"aggregate", "members":[]}
            }),
            json!({
                "node_id":reference_type, "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"composite_type", "semantic_form":"reference",
                "semantic_type":reference_type, "dependencies":[declaration.clone()],
                "occurrences":[{"role":"type", "ordinal":0}],
                "body":{"term":"aggregate", "members":[{"term":"reference", "target":declaration}]}
            }),
            json!({
                "node_id":receiver, "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"value", "semantic_form":"parameter",
                "semantic_type":reference_type,
                "dependencies":[],
                "occurrences":[{"role":"expression", "ordinal":0}],
                "body":{"term":"aggregate", "members":[
                    {"term":"binding", "name":"name", "value":{
                        "term":"literal", "type":text_type, "value_kind":"text", "value":"history_receiver"}},
                    {"term":"binding", "name":"level", "value":{
                        "term":"literal", "type":integer_type, "value_kind":"integer", "value":"0"}}
                ]}
            }),
            json!({
                "node_id":application, "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"expression", "semantic_form":"query",
                "semantic_type":type_id, "dependencies":[receiver.clone(), type_id.clone(), declaration.clone()],
                "occurrences":[{"role":"expression", "ordinal":0}],
                "body":{"term":"application", "operator":"query", "operation":{
                    "identity":"filament.op.refinement.history", "laws":[], "mode":null,
                    "member":{"kind":"history", "declaration":declaration, "name":"past"}, "leaves":[]},
                    "result_type":type_id, "arguments":[{"term":"reference", "target":receiver}]}
            })
        ]);
    package["semantic_graph"]["nodes"][position]["body"]["histories"][0]["updates"][0]
        ["expression"] = json!({"term":"reference", "target":application});
    let dependencies = package["semantic_graph"]["nodes"][position]["dependencies"]
        .as_array_mut()
        .expect("refinement dependencies");
    dependencies.push(application.clone());
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut package, position);
    let preserved_map = package["source_map"].clone();
    merge_history_source_map(&mut package, preserved_map);
    (package, evidence, position)
}

fn merge_history_source_map(package: &mut Value, preserved_map: Value) {
    settle(package);
    let settled_map = package["source_map"]
        .as_array()
        .expect("source map")
        .clone();
    package["source_map"] = preserved_map;
    let source_map = package["source_map"].as_array_mut().expect("source map");
    for entry in settled_map {
        let already_present = source_map.iter().any(|existing| {
            existing["node_id"] == entry["node_id"]
                && existing["role"] == entry["role"]
                && existing["ordinal"] == entry["ordinal"]
        });
        if !already_present {
            source_map.push(entry);
        }
    }
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .sort_by(|left, right| {
            structural_fixture_id(&left["node_id"])
                .cmp(&structural_fixture_id(&right["node_id"]))
                .then_with(|| left["role"].as_str().cmp(&right["role"].as_str()))
                .then_with(|| left["ordinal"].as_u64().cmp(&right["ordinal"].as_u64()))
        });
    refresh_identity(package);
}

pub(super) fn orphan_history_control() -> (Value, CheckedPackageEvidence) {
    let (mut orphan, evidence, position) = joined_history_package();
    let boolean_type = orphan["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == "boolean")
        .map(|node| node["node_id"].clone())
        .unwrap_or_else(|| node_id("scalar_type/boolean"));
    if !orphan["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .any(|node| node["node_id"] == boolean_type)
    {
        orphan["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(json!({
                "node_id":boolean_type, "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"scalar_type", "semantic_form":"boolean",
                "semantic_type":boolean_type, "dependencies":[],
                "occurrences":[{"role":"type", "ordinal":0}],
                "body":{"term":"aggregate", "members":[]}
            }));
    }
    let old_type =
        orphan["semantic_graph"]["nodes"][position]["body"]["histories"][0]["type"].clone();
    let application_id = node_id("history-read/application");
    orphan["semantic_graph"]["nodes"][position]["body"]["histories"][0]["type"] =
        boolean_type.clone();
    orphan["semantic_graph"]["nodes"][position]["body"]["histories"][0]["initial"] =
        json!({"term":"literal", "type":boolean_type, "value_kind":"boolean", "value":true});
    orphan["semantic_graph"]["nodes"][position]["body"]["histories"][0]["updates"][0]
        ["expression"] =
        json!({"term":"literal", "type":boolean_type, "value_kind":"boolean", "value":true});
    let new_type =
        orphan["semantic_graph"]["nodes"][position]["body"]["histories"][0]["type"].clone();
    let dependencies = orphan["semantic_graph"]["nodes"][position]["dependencies"]
        .as_array_mut()
        .expect("refinement dependencies");
    dependencies.retain(|dependency| dependency != &old_type && dependency != &application_id);
    dependencies.push(new_type);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut orphan, position);
    let preserved_map = orphan["source_map"].clone();
    merge_history_source_map(&mut orphan, preserved_map);
    crate::support::checked_package::align_model_declarations(&mut orphan);
    (orphan, evidence)
}

fn ac5_refusal(
    package: &Value,
    evidence: &CheckedPackageEvidence,
    code: CheckedPackageRefusalCode,
    path: &str,
) {
    assert_step_refusal(read(package, evidence), code, None, path);
}

fn ac5_refusal_preserved_by_writer(
    package: &Value,
    evidence: &CheckedPackageEvidence,
    code: CheckedPackageRefusalCode,
    path: &str,
) {
    ac5_refusal(package, evidence, code, path);
    let encoded = writer_bytes(package);
    assert_eq!(
        encoded,
        canonical_indexed(package),
        "public writer changed adverse input"
    );
    assert_step_refusal(
        crate::read_and_account(&encoded, CheckedPackageReadLimits::bounded(), evidence),
        code,
        None,
        path,
    );
}

#[trace("TC-062", "FR-061-AC-5")]
#[test]
fn history_initial_literal_and_local_literal_reference_roundtrip() {
    let (mut package, evidence, position, _, type_id, _) = ac5_history_package();
    let initial =
        package["semantic_graph"]["nodes"][position]["body"]["histories"][0]["initial"].clone();
    let CheckedPackageV2ReadResult::Admitted(first) = read(&package, &evidence) else {
        panic!("literal initial refused: {:?}", read(&package, &evidence));
    };
    assert_eq!(
        serde_json::to_value(&first.resolved_graph().nodes[position].body).expect("typed body")
            ["histories"][0]["initial"],
        initial
    );
    let literal_bytes = writer_bytes(&package);
    let CheckedPackageV2ReadResult::Admitted(literal_reread) = crate::read_and_account(
        &literal_bytes,
        CheckedPackageReadLimits::bounded(),
        &evidence,
    ) else {
        panic!("literal writer output refused");
    };
    assert_eq!(first.graph(), literal_reread.graph());
    assert_eq!(
        serde_json::to_value(&literal_reread.resolved_graph().nodes[position].body)
            .expect("reread literal body")["histories"][0]["initial"],
        initial
    );
    let literal = json!({
        "node_id":node_id("refinement/history-initial-literal"),
        "schema_version":"filament.checked-semantic-graph/v2", "node_tag":"value",
        "semantic_form":"literal", "semantic_type":type_id,
        "dependencies":[], "occurrences":[{"role":"generated","ordinal":0}],
        "body":initial
    });
    let literal_id = literal["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(literal);
    rebuild_source_map(&mut package);
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["body"]["histories"][0]["initial"] = json!({"term":"reference","target":literal_id});
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    dependencies.push(literal_id.clone());
    dependencies.sort_by(node_id_order);
    settle_refinement(&mut package, position);
    let CheckedPackageV2ReadResult::Admitted(first) = read(&package, &evidence) else {
        panic!(
            "local literal reference refused: {:?}",
            read(&package, &evidence)
        );
    };
    let encoded = writer_bytes(&package);
    let CheckedPackageV2ReadResult::Admitted(second) =
        crate::read_and_account(&encoded, CheckedPackageReadLimits::bounded(), &evidence)
    else {
        panic!("writer output refused");
    };
    assert_eq!(first.graph(), second.graph());
    assert_eq!(
        serde_json::to_value(&second.resolved_graph().nodes[position].body).expect("reread body")
            ["histories"][0]["initial"],
        json!({"term":"reference","target":literal_id})
    );
}

/// A history row whose `initial` is a local reference to a fresh value node of
/// `semantic_form`, with `body`.
fn history_initial_reference_package(
    semantic_form: &str,
    body: Value,
) -> (Value, CheckedPackageEvidence, usize) {
    let (mut package, evidence, position, _, type_id, _) = ac5_history_package();
    let node = json!({
        "node_id":node_id("refinement/history-initial-reference"),
        "schema_version":"filament.checked-semantic-graph/v2", "node_tag":"value",
        "semantic_form":semantic_form, "semantic_type":type_id,
        "dependencies":[], "occurrences":[{"role":"generated","ordinal":0}],
        "body":body
    });
    let target = node["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(node);
    rebuild_source_map(&mut package);
    let row = &mut package["semantic_graph"]["nodes"][position];
    row["body"]["histories"][0]["initial"] = json!({"term":"reference","target":target});
    let dependencies = row["dependencies"].as_array_mut().expect("dependencies");
    dependencies.push(target);
    dependencies.sort_by(node_id_order);
    settle_refinement(&mut package, position);
    (package, evidence, position)
}

#[trace("TC-310", "FR-375-AC-36")]
#[test]
fn history_initial_admits_matching_option_value_and_refuses_non_option_history() {
    let (package, evidence, position) = option_history_initial_reference_package();
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package, &evidence) else {
        panic!(
            "an Option<T> history admits its matching option value: {:?}",
            read(&package, &evidence)
        );
    };
    let target = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_id"] == node_id("value/option/history-initial"))
        .expect("option value node")["node_id"]
        .clone();
    let option_value: CheckedNodeId = serde_json::from_value(target).expect("option value ID");
    let refinement_id: CheckedNodeId = serde_json::from_value(
        package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")[position]["node_id"]
            .clone(),
    )
    .expect("refinement ID");
    let Some(CheckedTerm::Refinement { histories, .. }) = admitted.term(&refinement_id) else {
        panic!("the admitted refinement term is retained");
    };
    let Some(CheckedTerm::Reference { target }) = histories.first().map(|history| &history.initial)
    else {
        panic!("the decoded history initial refers to its OptionValue node");
    };
    assert_eq!(target, &option_value);
    let Some(CheckedTerm::Aggregate { members, .. }) = admitted.term(&option_value) else {
        panic!("the admitted option value has a present payload");
    };
    assert!(matches!(
        members.first(),
        Some(CheckedTerm::Literal { value, .. }) if value.as_str() == Some("present")
    ));

    let (mut shared, shared_evidence, position) = option_history_initial_reference_package();
    let mut second_history =
        shared["semantic_graph"]["nodes"][position]["body"]["histories"][0].clone();
    second_history["name"] = json!("past2");
    second_history["updates"] = json!([]);
    shared["semantic_graph"]["nodes"][position]["body"]["histories"]
        .as_array_mut()
        .expect("histories")
        .push(second_history);
    settle_refinement(&mut shared, position);
    crate::support::checked_package::resolve_operands(&mut shared);
    rebuild_source_map(&mut shared);
    refresh_identity(&mut shared);
    let CheckedPackageV2ReadResult::Admitted(shared_admitted) = read(&shared, &shared_evidence)
    else {
        panic!(
            "two histories can share one option initial: {:?}",
            read(&shared, &shared_evidence)
        );
    };
    let decoded_body = serde_json::to_value(&shared_admitted.resolved_graph().nodes[position].body)
        .expect("decoded refinement body");
    let histories = decoded_body["histories"]
        .as_array()
        .expect("decoded histories");
    assert_eq!(histories.len(), 2);
    assert_eq!(histories[0]["initial"], histories[1]["initial"]);

    let (mut none, none_evidence, position) = option_history_initial_reference_package();
    let option_type =
        none["semantic_graph"]["nodes"][position]["body"]["histories"][0]["type"].clone();
    none["semantic_graph"]["nodes"][position]["body"]["histories"][0]["initial"] =
        json!({"term":"literal","type":option_type,"value_kind":"none","value":null});
    let option_value = node_id("value/option/history-initial");
    none["semantic_graph"]["nodes"][position]["dependencies"]
        .as_array_mut()
        .expect("refinement dependencies")
        .retain(|dependency| dependency != &option_value);
    settle_refinement(&mut none, position);
    crate::support::checked_package::resolve_operands(&mut none);
    rebuild_source_map(&mut none);
    refresh_identity(&mut none);
    assert!(
        matches!(
            read(&none, &none_evidence),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "a literal none remains admitted for an Option<T> history"
    );

    let (mut mismatched, mismatched_evidence, position) =
        option_history_initial_reference_package();
    let text_type = mismatched["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == "text")
        .expect("text type")
        .clone();
    let integer_type = node_id("scalar_type/integer/history-initial");
    let mut integer_node = text_type;
    integer_node["node_id"] = integer_type.clone();
    integer_node["semantic_form"] = json!("integer");
    integer_node["semantic_type"] = integer_type.clone();
    mismatched["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(integer_node);
    let wrong_option = node_id("composite_type/option/history-initial-wrong-inner");
    let wrong_option_node = json!({
        "node_id":wrong_option,
        "schema_version":"filament.checked-semantic-graph/v2", "node_tag":"composite_type",
        "semantic_form":"option", "semantic_type":wrong_option,
        "dependencies":[integer_type], "occurrences":[{"role":"type","ordinal":0}],
        "body":{"term":"aggregate","members":[{"term":"reference","target":integer_type}]}
    });
    mismatched["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(wrong_option_node);
    let value = mismatched["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .iter_mut()
        .find(|node| node["node_id"] == node_id("value/option/history-initial"))
        .expect("option value node");
    value["semantic_type"] = wrong_option;
    value["dependencies"] = json!([integer_type]);
    value["body"]["members"][0] =
        json!({"term":"literal","type":integer_type,"value_kind":"integer","value":"1"});
    settle_refinement(&mut mismatched, position);
    crate::support::checked_package::resolve_operands(&mut mismatched);
    rebuild_source_map(&mut mismatched);
    refresh_identity(&mut mismatched);
    assert_step_refusal(
        read(&mismatched, &mismatched_evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{position}/body/histories/0/initial"),
    );

    let (package, evidence, position) =
        history_initial_reference_package("option_value", json!({"term":"aggregate","members":[]}));
    assert_step_refusal(
        read(&package, &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{position}/body/histories/0/initial"),
    );

    let (package, evidence, position) =
        history_initial_reference_package("record_value", json!({"term":"aggregate","members":[]}));
    assert_step_refusal(
        read(&package, &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{position}/body/histories/0/initial"),
    );
}

fn option_history_initial_reference_package() -> (Value, CheckedPackageEvidence, usize) {
    let (mut package, evidence, position, _, inner_type, _) = ac5_history_package();
    let option_type = node_id("composite_type/option/history-initial");
    let option_type_node = json!({
        "node_id":option_type,
        "schema_version":"filament.checked-semantic-graph/v2", "node_tag":"composite_type",
        "semantic_form":"option", "semantic_type":option_type,
        "dependencies":[inner_type], "occurrences":[{"role":"type","ordinal":0}],
        "body":{"term":"aggregate","members":[{"term":"reference","target":inner_type}]}
    });
    let option_value_id = node_id("value/option/history-initial");
    let option_value = json!({
        "node_id":option_value_id,
        "schema_version":"filament.checked-semantic-graph/v2", "node_tag":"value",
        "semantic_form":"option_value", "semantic_type":option_type,
        "dependencies":[inner_type], "occurrences":[{"role":"generated","ordinal":0}],
        "body":{"term":"aggregate","members":[{"term":"literal","type":inner_type,
            "value_kind":"text","value":"present"}]}
    });
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend([option_type_node, option_value]);
    let history = &mut package["semantic_graph"]["nodes"][position];
    history["body"]["histories"][0]["type"] = option_type.clone();
    history["body"]["histories"][0]["initial"] =
        json!({"term":"reference","target":option_value_id});
    let dependencies = history["dependencies"]
        .as_array_mut()
        .expect("dependencies");
    dependencies.extend([option_type, option_value_id]);
    dependencies.retain(|dependency| dependency != &inner_type);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    rebuild_source_map(&mut package);
    settle_refinement(&mut package, position);
    crate::support::checked_package::resolve_operands(&mut package);
    rebuild_source_map(&mut package);
    refresh_identity(&mut package);
    (package, evidence, position)
}

#[trace("TC-062", "FR-061-AC-5")]
#[test]
fn history_and_fairness_reject_closed_shape_and_canonical_order_defects() {
    let (base, evidence, position, object, type_id, anchor) = ac5_history_package();
    let root = format!("/semantic_graph/nodes/{position}/body");
    let history = base["semantic_graph"]["nodes"][position]["body"]["histories"][0].clone();
    let literal = history["initial"].clone();
    let mut package = base.clone();
    package["semantic_graph"]["nodes"][position]["body"]["histories"][0]["initial"] = json!({"term":"application","operator":"state_clause",
            "operation":{"identity":"filament.op.state.clause","laws":[],"mode":null,
                "member":{"kind":"state_clause","clause":anchor},"leaves":[]},
            "result_type":type_id,"arguments":[]});
    settle_refinement(&mut package, position);
    ac5_refusal_preserved_by_writer(
        &package,
        &evidence,
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        &format!("{root}/histories/0/initial"),
    );
    assert_eq!(writer_bytes(&base), canonical_indexed(&base));
    for side in ["assume", "ensure"] {
        for (member, value) in [("kind", "eventual"), ("granularity", "global")] {
            let mut package = base.clone();
            if side == "ensure" {
                package["semantic_graph"]["nodes"][position]["body"]["ensure"] =
                    json!([{"operation":anchor,"kind":"strong","granularity":"each"}]);
            }
            package["semantic_graph"]["nodes"][position]["body"][side][0][member] = json!(value);
            settle_refinement(&mut package, position);
            ac5_refusal(
                &package,
                &evidence,
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                &format!("{root}/{side}/0/{member}"),
            );
            assert_eq!(writer_bytes(&package), canonical_indexed(&package));
        }
    }
    let mut package = base.clone();
    let update = history["updates"][0].clone();
    package["semantic_graph"]["nodes"][position]["body"]["histories"][0]["updates"] =
        json!([update.clone(), update]);
    settle_refinement(&mut package, position);
    ac5_refusal_preserved_by_writer(
        &package,
        &evidence,
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        &format!("{root}/histories/0/updates/1"),
    );
    let mut package = base.clone();
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["body"]["objects"] = json!([{"abstract_type":object,"concrete_type":object,"fields":[
        {"name":"past","expression":literal}, {"name":"past","expression":literal}
    ]}]);
    settle_refinement(&mut package, position);
    ac5_refusal_preserved_by_writer(
        &package,
        &evidence,
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        &format!("{root}/objects/0/fields/1"),
    );

    let mut package = base.clone();
    package["semantic_graph"]["nodes"][position]["body"]["objects"] = json!([{"abstract_type":object,"concrete_type":object,"fields":[
        {"name":"zeta","expression":literal},
        {"name":"alpha","expression":literal}
    ]}]);
    settle_refinement(&mut package, position);
    assert_eq!(
        writer_bytes(&package),
        canonical_indexed(&package),
        "writer must preserve field order"
    );
    ac5_refusal(
        &package,
        &evidence,
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        &format!("{root}/objects/0/fields/1"),
    );

    let mut package = base.clone();
    let first = history.clone();
    let mut second = history;
    second["name"] = json!("aardvark");
    package["semantic_graph"]["nodes"][position]["body"]["histories"] = json!([first, second]);
    settle_refinement(&mut package, position);
    assert_eq!(
        writer_bytes(&package),
        canonical_indexed(&package),
        "writer must preserve row order"
    );
    ac5_refusal(
        &package,
        &evidence,
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        &format!("{root}/histories/1"),
    );

    let mut package = base.clone();
    let row = &mut package["semantic_graph"]["nodes"][position]["body"]["histories"][0];
    let mut later = row["updates"][0].clone();
    later["operation"] = type_id.clone();
    let mut updates = vec![row["updates"][0].clone(), later];
    updates.sort_by(|left, right| node_id_order(&right["operation"], &left["operation"]));
    row["updates"] = json!(updates);
    settle_refinement(&mut package, position);
    assert_eq!(
        writer_bytes(&package),
        canonical_indexed(&package),
        "writer must preserve update order"
    );
    ac5_refusal(
        &package,
        &evidence,
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        &format!("{root}/histories/0/updates/1"),
    );
}

#[trace("TC-062", "FR-061-AC-5")]
#[test]
fn refinement_rejects_each_unsorted_row_array_without_reordering() {
    let (base, evidence, position, object, type_id, anchor) = ac5_history_package();
    let mut cases: Vec<(&str, Vec<Value>)> = vec![
        (
            "populations",
            vec![
                json!({"abstract":object,"concrete":object}),
                json!({"abstract":type_id,"concrete":object}),
            ],
        ),
        (
            "objects",
            vec![
                json!({"abstract_type":object,"concrete_type":object,"fields":[]}),
                json!({"abstract_type":type_id,"concrete_type":object,"fields":[]}),
            ],
        ),
        (
            "assume",
            vec![
                json!({"operation":anchor,"kind":"weak","granularity":"whole"}),
                json!({"operation":type_id,"kind":"weak","granularity":"whole"}),
            ],
        ),
        (
            "ensure",
            vec![
                json!({"operation":anchor,"kind":"weak","granularity":"whole"}),
                json!({"operation":type_id,"kind":"weak","granularity":"whole"}),
            ],
        ),
    ];
    for (array, rows) in &mut cases {
        let mut package = base.clone();
        rows.sort_by(|left, right| {
            let member = match *array {
                "populations" => "abstract",
                "objects" => "abstract_type",
                "assume" | "ensure" => "operation",
                _ => unreachable!(),
            };
            node_id_order(&right[member], &left[member])
        });
        package["semantic_graph"]["nodes"][position]["body"][*array] = json!(rows);
        settle_refinement(&mut package, position);
        assert_eq!(
            writer_bytes(&package),
            canonical_indexed(&package),
            "{array} writer order"
        );
        ac5_refusal(
            &package,
            &evidence,
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{position}/body/{array}/1"),
        );
    }
}

#[trace("TC-310", "FR-375-AC-36")]
#[test]
fn history_initial_rejects_selected_dependency_literal_reference() {
    let mut dependency_wire = v2_all_families();
    name_dependency_fixture(&mut dependency_wire, "test/history-literal");
    let CheckedPackageV2ReadResult::Admitted(dependency) =
        read(&dependency_wire, &evidence_for(&dependency_wire))
    else {
        panic!(
            "dependency fixture refused: {:?}",
            read(&dependency_wire, &evidence_for(&dependency_wire))
        );
    };
    let literal = dependency_wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "literal")
        .expect("dependency literal")["node_id"]
        .clone();
    let (mut package, mut evidence, position, _, _, _) = ac5_history_package();
    package["lock"]["dependency_selections"] = json!([{
        "identity":"test/history-literal"
    }]);
    evidence
        .insert_dependency_package("test/history-literal", *dependency)
        .expect("selected dependency");
    package["semantic_graph"]["nodes"][position]["body"]["histories"][0]["initial"] = json!({"term":"dependency_reference","package":"test/history-literal",
            "node":literal});
    settle_refinement(&mut package, position);
    assert_step_refusal(
        read(&package, &evidence),
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{position}/body/histories/0/initial"),
    );
}

#[trace("TC-062", "FR-061-AC-3")]
#[test]
fn history_update_and_assume_accept_declaring_type_anchor_and_refuse_foreign_root() {
    let (mut package, mut evidence, position) = history_and_assume_operation_package();
    assert!(
        matches!(
            read(&package, &evidence),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "valid history and assume: {:?}",
        read(&package, &evidence)
    );
    let bytes = writer_bytes(&package);
    assert!(matches!(
        crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), &evidence),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    let alternate = add_second_concrete_root(&mut package, &mut evidence);
    package["semantic_graph"]["nodes"][position]["semantic_type"] = alternate.clone();
    package["semantic_graph"]["nodes"][position]["body"]["steps"] = json!([]);
    package
        .as_object_mut()
        .expect("package")
        .remove("refinement_step_rows");
    settle_refinement(&mut package, position);
    assert_concrete_row_binding(
        &package,
        &evidence,
        position,
        &format!("/semantic_graph/nodes/{position}/body/histories/0/concrete_type"),
    );

    let other_object = add_second_concrete_object(&mut package);
    let old_object = package["semantic_graph"]["nodes"][position]["body"]["histories"][0]
        ["concrete_type"]
        .clone();
    package["semantic_graph"]["nodes"][position]["body"]["histories"][0]["concrete_type"] =
        other_object.clone();
    let dependencies = package["semantic_graph"]["nodes"][position]["dependencies"]
        .as_array_mut()
        .expect("dependencies");
    dependencies.retain(|dependency| *dependency != old_object);
    dependencies.push(other_object);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut package, position);
    assert_concrete_row_binding(
        &package,
        &evidence,
        position,
        &format!("/semantic_graph/nodes/{position}/body/histories/0/updates/0/operation"),
    );

    package["semantic_graph"]["nodes"][position]["body"]["histories"] = json!([]);
    let abstract_root = package["semantic_graph"]["nodes"][position]["body"]["abstract"].clone();
    let anchor =
        package["semantic_graph"]["nodes"][position]["body"]["assume"][0]["operation"].clone();
    let mut dependencies = vec![abstract_root, anchor];
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    package["semantic_graph"]["nodes"][position]["dependencies"] = json!(dependencies);
    settle_refinement(&mut package, position);
    package["semantic_graph"]["nodes"][position]["occurrences"] = json!([
        {"role":"declaration","ordinal":0},
        {"role":"generated","ordinal":0}
    ]);
    let id = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    let declaration_position = package["source_map"]
        .as_array()
        .expect("source map")
        .iter()
        .position(|entry| entry["node_id"] == id && entry["role"] == "declaration")
        .expect("refinement declaration region");
    let regions = package["source_map"][declaration_position]["regions"].clone();
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .insert(
            declaration_position + 1,
            json!({
                "node_id":id,"role":"generated","ordinal":0,"regions":regions
            }),
        );
    refresh_identity(&mut package);
    assert_concrete_row_binding(
        &package,
        &evidence,
        position,
        &format!("/semantic_graph/nodes/{position}/body/assume/0/operation"),
    );
}

#[trace("TC-062", "FR-061-AC-3")]
#[test]
fn protocol_catalog_presence_precedes_foreign_concrete_step() {
    let (mut package, evidence) = concrete_protocol_refinement(
        ProtocolStepRows::Declared,
        ProtocolClauseOwner::SelectedModel,
    );
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .position(|node| node["semantic_form"] == "refinement")
        .expect("refinement");
    let clause = package["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["semantic_form"] == "protocol_clause")
        .expect("protocol clause")["node_id"]
        .clone();
    let other_root = package["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| {
            node["semantic_form"] == "model_root" && node["owner"]["identity"] != MODEL_IDENTITY
        })
        .expect("other selected root")["node_id"]
        .clone();
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["semantic_type"] = other_root;
    node["body"]["protocol"] = clause.clone();
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    dependencies.push(clause);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut package, position);
    assert_step_refusal(
        read(&package, &evidence),
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{position}/body/class_catalog"),
    );
}

#[trace("TC-062", "FR-061-AC-3", "FR-061-AC-7")]
#[test]
fn protocol_catalog_compares_new_concrete_identity_in_key_order() {
    let (mut package, evidence) =
        concrete_protocol_refinement(ProtocolStepRows::Empty, ProtocolClauseOwner::SelectedModel);
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let finish = nodes
        .iter()
        .find(|node| node["body"]["operation"]["member"]["operator"] == "finish")
        .expect("finish")["node_id"]
        .clone();
    let clause = nodes
        .iter()
        .find(|node| node["semantic_form"] == "protocol_clause")
        .expect("clause")["node_id"]
        .clone();
    let other_root = nodes
        .iter()
        .find(|node| {
            node["semantic_form"] == "model_root" && node["owner"]["identity"] != MODEL_IDENTITY
        })
        .expect("second root")["node_id"]
        .clone();
    let boolean = node_id(&crate::support::checked_package::family_key("aaaa"));
    let entries = vec![
        json!({"class":"Example::OrderFlow::Closed", "node":finish, "binder_types":[boolean]}),
    ];
    let position = set_concrete_catalog(&mut package, entries.clone());
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["body"]["protocol"] = clause.clone();
    node["body"]["class_catalog"]["abstract"] = json!(entries);
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    dependencies.push(clause);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut package, position);
    assert!(
        matches!(
            read(&package, &evidence),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "original protocol catalog: {:?}",
        read(&package, &evidence)
    );

    package["semantic_graph"]["nodes"][position]["semantic_type"] = other_root;
    settle_refinement(&mut package, position);
    assert_step_refusal(
        read(&package, &evidence),
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete"),
    );

    let mut earlier_extra = package;
    earlier_extra["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["concrete"]
        .as_array_mut()
        .expect("concrete catalog")
        .insert(
            0,
            json!({"class":"Aaa::Run", "node":finish, "binder_types":[boolean]}),
        );
    settle_refinement(&mut earlier_extra, position);
    assert_step_refusal(
        read(&earlier_extra, &evidence),
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete/0"),
    );
}

#[trace("TC-062", "FR-061-AC-3", "FR-061-AC-7", "FR-061-AC-6")]
#[test]
fn row_empty_protocol_subject_admits_two_equal_empty_concrete_class_sets() {
    let (mut package, mut evidence) =
        concrete_protocol_refinement(ProtocolStepRows::Empty, ProtocolClauseOwner::SelectedModel);
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let finish = nodes
        .iter()
        .find(|node| node["body"]["operation"]["member"]["operator"] == "finish")
        .expect("finish")["node_id"]
        .clone();
    let clause = nodes
        .iter()
        .find(|node| node["semantic_form"] == "protocol_clause")
        .expect("clause")["node_id"]
        .clone();
    let boolean = node_id(&crate::support::checked_package::family_key("aaaa"));
    let abstract_entries = vec![
        json!({"class":"Example::OrderFlow::Closed", "node":finish, "binder_types":[boolean]}),
    ];
    let position = set_concrete_catalog(&mut package, vec![]);
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["body"]["protocol"] = clause.clone();
    node["body"]["class_catalog"]["abstract"] = json!(abstract_entries);
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    dependencies.extend([finish, clause, boolean]);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    let first_root = add_empty_selected_model_root(&mut package, &mut evidence, "test/empty/a");
    let second_root = add_empty_selected_model_root(&mut package, &mut evidence, "test/empty/b");
    assert_ne!(first_root, second_root);
    package["semantic_graph"]["nodes"][position]["semantic_type"] = first_root;
    settle_refinement(&mut package, position);
    assert_refinement_dependency_matrix(&package, &evidence, position);
    let first_id = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    assert!(
        matches!(
            read(&package, &evidence),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "first empty class set: {:?}",
        read(&package, &evidence)
    );
    package["semantic_graph"]["nodes"][position]["semantic_type"] = second_root;
    settle_refinement(&mut package, position);
    assert_eq!(
        first_id,
        package["semantic_graph"]["nodes"][position]["node_id"]
    );
    assert!(
        matches!(
            read(&package, &evidence),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "second empty class set: {:?}",
        read(&package, &evidence)
    );
    let bytes = writer_bytes(&package);
    assert!(matches!(
        crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), &evidence),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

#[trace("TC-062", "FR-061-AC-15")]
#[test]
fn catalog_free_operation_step_refuses_missing_wrong_kind_and_wrong_name() {
    let (baseline, evidence, position) = catalog_free_operation_package("object_type");
    let at = format!("/semantic_graph/nodes/{position}/body/steps/0");
    let mut missing = baseline.clone();
    set_catalog_free_source(&mut missing, position, None);
    assert_step_refusal(
        read(&missing, &evidence),
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        None,
        &at,
    );

    let mut unresolved = baseline.clone();
    set_catalog_free_source(&mut unresolved, position, Some(node_id(&"ef".repeat(32))));
    assert_step_refusal(
        read(&unresolved, &evidence),
        CheckedPackageRefusalCode::MissingDeclaration,
        Some(CheckedPackageRefusalCause::MissingName),
        &format!("{at}/source_node"),
    );

    let mut wrong_kind = baseline.clone();
    let model_root = wrong_kind["semantic_graph"]["nodes"][position]["semantic_type"].clone();
    set_catalog_free_source(&mut wrong_kind, position, Some(model_root));
    assert_step_refusal(
        read(&wrong_kind, &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("{at}/source_node"),
    );

    let mut wrong_name = baseline;
    wrong_name["semantic_graph"]["nodes"][position]["body"]["steps"][0]["source_class"] =
        json!("other");
    settle_refinement(&mut wrong_name, position);
    assert_step_refusal(
        read(&wrong_name, &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("{at}/source_class"),
    );
}

#[trace("TC-062", "FR-061-AC-14", "FR-061-AC-15")]
#[test]
fn catalog_free_operation_step_qualified_source_class_is_admitted() {
    let (baseline, evidence, position) = catalog_free_operation_package("object_type");
    let class = baseline["semantic_graph"]["nodes"][position]["body"]["steps"][0]["source_class"]
        .as_str()
        .expect("class");
    assert_eq!(class, "Account::save");
    let admitted = read(&baseline, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "{admitted:?}"
    );
}

#[trace("TC-062", "FR-061-AC-15")]
#[test]
fn catalog_free_operation_step_class_resolves_before_source_node() {
    let (baseline, evidence, position) = catalog_free_operation_package("object_type");
    let at = format!("/semantic_graph/nodes/{position}/body/steps/0");
    let with_class = |class: &str| {
        let mut package = baseline.clone();
        package["semantic_graph"]["nodes"][position]["body"]["steps"][0]["source_class"] =
            json!(class);
        settle_refinement(&mut package, position);
        read(&package, &evidence)
    };
    // (1) a bare operation is not `T::op`.
    assert_step_refusal(
        with_class("save"),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("{at}/source_class"),
    );
    // (2) a type that is not declared, or an operation T does not declare.
    for class in [
        "Other::save",
        "Account::other",
        "Account::Account::save",
        "ccount::save",
        "Accoun::save",
        "Account::sav",
        "Account::ave",
        "::save",
        "Account::",
    ] {
        assert_step_refusal(
            with_class(class),
            CheckedPackageRefusalCode::MissingDeclaration,
            Some(CheckedPackageRefusalCause::MissingName),
            &format!("{at}/source_class"),
        );
    }
    // The class is resolved before `source_node`: an unresolvable class
    // refuses at `source_class` whatever `source_node` holds.
    let mut both = baseline.clone();
    let model_root = both["semantic_graph"]["nodes"][position]["semantic_type"].clone();
    both["semantic_graph"]["nodes"][position]["body"]["steps"][0]["source_class"] =
        json!("Other::save");
    set_catalog_free_source(&mut both, position, Some(model_root));
    assert_step_refusal(
        read(&both, &evidence),
        CheckedPackageRefusalCode::MissingDeclaration,
        Some(CheckedPackageRefusalCause::MissingName),
        &format!("{at}/source_class"),
    );
}

#[trace("TC-062", "FR-061-AC-15")]
#[test]
fn catalog_free_operation_step_refuses_inherited_class_and_wrong_operation_anchor() {
    // An inherited operation spelled under the inheriting type.
    let (inherited, evidence, position) =
        catalog_free_operation_package_with_inheritance("object_type", true);
    let at = format!("/semantic_graph/nodes/{position}/body/steps/0");
    let mut under_child = inherited.clone();
    under_child["semantic_graph"]["nodes"][position]["body"]["steps"][0]["source_class"] =
        json!("SubAccount::save");
    settle_refinement(&mut under_child, position);
    assert_step_refusal(
        read(&under_child, &evidence),
        CheckedPackageRefusalCode::MissingDeclaration,
        Some(CheckedPackageRefusalCause::MissingName),
        &format!("{at}/source_class"),
    );
    // A resolved class whose `source_node` anchors another operation.
    let (mut package, evidence, position) = catalog_free_operation_package("state_machine");
    let anchor = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "operation_anchor")
        .expect("anchor")
        .clone();
    let first_id = anchor["node_id"].clone();
    let mut reassigned = first_id.clone();
    reassigned["ordinal"] = json!(1);
    crate::support::checked_package::reassign_node_id(&mut package, &first_id, &reassigned);
    let mut other = anchor;
    other["body"]["members"][1]["value"]["value"] = json!("toggleAgain");
    let other_id = other["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(other);
    let source = package["lock"]["sources"][0].clone();
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(json!({
            "node_id":other_id,"role":"anchor","ordinal":0,
            "regions":[{"source":source,"start":10,"end":11}]
        }));
    set_catalog_free_source(&mut package, position, Some(other_id));
    assert_step_refusal(
        read(&package, &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{position}/body/steps/0/source_node"),
    );
}

/// Clones the package's operation anchor into a second node (the clone keeps
/// the original id; the original is renumbered), adds its source-map entry, and
/// lets `edit` change the clone. Returns the clone's id.
fn add_anchor_variant(package: &mut Value, edit: impl FnOnce(&mut Value)) -> Value {
    let anchor = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "operation_anchor")
        .expect("anchor")
        .clone();
    let first_id = anchor["node_id"].clone();
    let mut reassigned = first_id.clone();
    reassigned["ordinal"] = json!(1);
    crate::support::checked_package::reassign_node_id(package, &first_id, &reassigned);
    let mut variant = anchor;
    edit(&mut variant);
    let id = variant["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(variant);
    let source = package["lock"]["sources"][0].clone();
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(json!({
            "node_id":id,"role":"anchor","ordinal":0,
            "regions":[{"source":source,"start":10,"end":11}]
        }));
    id
}

fn with_execution_point(anchor: &mut Value) {
    anchor["body"]["members"]
        .as_array_mut()
        .expect("members")
        .push(json!({"term":"binding", "name":"execution_point",
            "value":{"kind":"pre", "operation":"save"}}));
}

#[trace("TC-062", "FR-061-AC-15")]
#[test]
fn catalog_free_operation_step_refuses_point_qualified_anchor() {
    // A no-point anchor of (T, op) exists beside a point-qualified one: the
    // class resolves, and a point-qualified `source_node` refuses at it.
    let (mut package, evidence, position) = catalog_free_operation_package("object_type");
    let pointed = add_anchor_variant(&mut package, with_execution_point);
    set_catalog_free_source(&mut package, position, Some(pointed));
    assert_step_refusal(
        read(&package, &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{position}/body/steps/0/source_node"),
    );
    // A point-qualified anchor alone does not resolve the class.
    let (mut only_pointed, evidence, position) = catalog_free_operation_package("object_type");
    let anchor = only_pointed["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .iter_mut()
        .find(|node| node["semantic_form"] == "operation_anchor")
        .expect("anchor");
    with_execution_point(anchor);
    settle_refinement(&mut only_pointed, position);
    assert_step_refusal(
        read(&only_pointed, &evidence),
        CheckedPackageRefusalCode::MissingDeclaration,
        Some(CheckedPackageRefusalCause::MissingName),
        &format!("/semantic_graph/nodes/{position}/body/steps/0/source_class"),
    );
}

#[trace("TC-062", "FR-061-AC-15")]
#[test]
fn catalog_free_operation_step_refuses_another_types_anchor_for_the_same_operation() {
    let (mut package, evidence, position) = catalog_free_operation_package_config_with_document(
        "object_type",
        false,
        false,
        false,
        |document| {
            let mut twin = document["types"][4].clone();
            rewrite_identity_prefix(
                &mut twin,
                &format!("ix://{MODEL_IDENTITY}/Account"),
                &format!("ix://{MODEL_IDENTITY}/Twin"),
            );
            twin["displayName"] = json!("Twin");
            twin["operations"] = json!([{
                "identity": format!("ix://{MODEL_IDENTITY}/Twin/save"),
                "name": "save", "params": []
            }]);
            document["types"].as_array_mut().expect("types").push(twin);
        },
    );
    let twin_node = selected_form_node("object_type", &format!("ix://{MODEL_IDENTITY}/Twin"));
    let twin = twin_node["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(twin_node);
    let source = package["lock"]["sources"][0].clone();
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(json!({
            "node_id":twin, "role":"type", "ordinal":0,
            "regions":[{"source":source,"start":10,"end":11}]
        }));
    refresh_identity(&mut package);
    // Class `Account::save` resolves; `source_node` is the anchor of
    // `Twin::save`, another type's anchor for the same operation.
    let anchor = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "operation_anchor")
        .expect("anchor")
        .clone();
    let frame_id = anchor["body"]["members"][2]["value"]["target"].clone();
    let frame = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_id"] == frame_id)
        .expect("frame")
        .clone();
    let twin_frame_id = node_id("qsl2506/twin-frame");
    let other = node_id("qsl2506/twin-anchor");
    let mut twin_frame = frame;
    twin_frame["node_id"] = twin_frame_id.clone();
    twin_frame["semantic_type"] = twin.clone();
    let mut twin_anchor = anchor;
    twin_anchor["node_id"] = other.clone();
    twin_anchor["semantic_type"] = twin.clone();
    twin_anchor["body"]["members"][0]["value"]["target"] = twin.clone();
    twin_anchor["body"]["members"][2]["value"]["target"] = twin_frame_id.clone();
    let mut dependencies = vec![twin.clone(), twin_frame_id];
    dependencies.sort_by(node_id_order);
    twin_anchor["dependencies"] = json!(dependencies);
    let source = package["lock"]["sources"][0].clone();
    for node in [twin_frame, twin_anchor] {
        let occurrence = node["occurrences"][0].clone();
        package["source_map"]
            .as_array_mut()
            .expect("source map")
            .push(json!({
                "node_id":node["node_id"], "role":occurrence["role"],
                "ordinal":occurrence["ordinal"],
                "regions":[{"source":source,"start":10,"end":11}]
            }));
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(node);
    }
    set_catalog_free_source(&mut package, position, Some(other));
    assert_step_refusal(
        read(&package, &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{position}/body/steps/0/source_node"),
    );
}

#[trace("TC-062", "FR-061-AC-15")]
#[test]
fn catalog_free_operation_step_refuses_foreign_selected_model_anchor() {
    let (mut package, mut evidence, position) = catalog_free_operation_package("object_type");
    let foreign_model = crate::support::checked_package::family_model_document();
    evidence
        .insert_domain_package_document(FAMILY_MODEL_IDENTITY, canonical(&foreign_model))
        .expect("selected foreign model evidence");
    let first_added = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    let account = crate::support::checked_package::add_family_reference_target(&mut package);
    assert_eq!(
        crate::support::checked_package::selected_model_identities(&package).len(),
        2
    );
    assert_eq!(
        package["semantic_graph"]["nodes"][position]["semantic_type"],
        package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["semantic_form"] == "model_root"
                && node["owner"]["identity"] == MODEL_IDENTITY)
            .expect("concrete selected root")["node_id"]
    );
    let context = node_id(&account);
    let frame_body = json!({
        "term":"frame", "modifies":[], "creates":[], "deletes":[], "deletes_scoped":[]
    });
    let frame = node_id("refinement/extra-frame");
    let text_type = node_id(&crate::support::checked_package::family_key("a1a1"));
    let anchor_body = json!({"term":"aggregate", "members":[
        {"term":"binding", "name":"context", "value":{"term":"reference", "target":context}},
        {"term":"binding", "name":"operation", "value":{"term":"literal", "type":text_type,
            "value_kind":"text", "value":"deposit"}},
        {"term":"binding", "name":"frame", "value":{"term":"reference", "target":frame}}
    ]});
    let anchor = node_id("refinement/extra-operation-anchor");
    let mut dependencies = vec![context.clone(), frame.clone()];
    dependencies.sort_by(node_id_order);
    package["semantic_graph"]["nodes"].as_array_mut().expect("nodes").extend([
        json!({"node_id":frame, "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"state", "semantic_form":"frame", "semantic_type":context,
            "dependencies":[], "occurrences":[{"role":"generated","ordinal":0}], "body":frame_body}),
        json!({"node_id":anchor, "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"state", "semantic_form":"operation_anchor", "semantic_type":context,
            "dependencies":dependencies, "occurrences":[{"role":"anchor","ordinal":0}],
            "body":anchor_body}),
    ]);
    let source = package["lock"]["sources"][0].clone();
    let additions = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")[first_added..]
        .to_vec();
    for node in additions {
        if package["source_map"]
            .as_array()
            .expect("source map")
            .iter()
            .any(|entry| entry["node_id"] == node["node_id"])
        {
            continue;
        }
        let occurrence = &node["occurrences"][0];
        package["source_map"].as_array_mut().expect("source map").push(json!({
            "node_id":node["node_id"], "role":occurrence["role"], "ordinal":occurrence["ordinal"],
            "regions":[{"source":source,"start":10,"end":11}]
        }));
    }
    set_catalog_free_source(&mut package, position, Some(anchor));
    assert_step_refusal(
        read(&package, &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{position}/body/steps/0/source_node"),
    );
    // A class naming the foreign model's type resolves nowhere in the
    // selected concrete model: it refuses at `source_class`, not `source_node`.
    let foreign_type = declared_type_name(&package, &context);
    package["semantic_graph"]["nodes"][position]["body"]["steps"][0]["source_class"] =
        json!(format!("{foreign_type}::deposit"));
    settle_refinement(&mut package, position);
    assert_step_refusal(
        read(&package, &evidence),
        CheckedPackageRefusalCode::MissingDeclaration,
        Some(CheckedPackageRefusalCause::MissingName),
        &format!("/semantic_graph/nodes/{position}/body/steps/0/source_class"),
    );
}

#[trace("TC-062", "FR-061-AC-16")]
#[test]
fn catalog_free_operation_step_respects_earlier_reader_stages() {
    let (mut mismatch, evidence, position) = catalog_free_operation_package("object_type");
    let at = format!("/semantic_graph/nodes/{position}");
    mismatch["semantic_graph"]["nodes"][position]["body"]["steps"][0]["source_class"] =
        json!("other");
    settle_refinement(&mut mismatch, position);
    let row_path = format!("{at}/body/steps/0/source_class");
    let assert_row = |package: &Value| {
        assert_step_refusal(
            read(package, &evidence),
            CheckedPackageRefusalCode::InvalidModelBinding,
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &row_path,
        );
    };
    assert_row(&mismatch);

    let mut wire = mismatch.clone();
    wire["semantic_graph"]["nodes"][position]["body"]["extra"] = json!(true);
    settle_refinement(&mut wire, position);
    assert_step_refusal(
        read(&wire, &evidence),
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        None,
        &format!("{at}/body"),
    );
    wire["semantic_graph"]["nodes"][position]["body"]
        .as_object_mut()
        .expect("body")
        .remove("extra");
    settle_refinement(&mut wire, position);
    assert_row(&wire);

    let mut header = mismatch.clone();
    header["semantic_graph"]["nodes"][position]["body"]["profile"]["identity"] =
        json!("filament.temporal.unselected/v1");
    settle_refinement(&mut header, position);
    assert_step_refusal(
        read(&header, &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("{at}/body/profile"),
    );
    header["semantic_graph"]["nodes"][position]["body"]["profile"]["identity"] =
        json!("filament.temporal.infinite-trace/v1");
    settle_refinement(&mut header, position);
    assert_row(&header);

    let mut catalog = mismatch;
    catalog["semantic_graph"]["nodes"][position]["body"]["class_catalog"] =
        json!({"concrete":[], "abstract":[]});
    settle_refinement(&mut catalog, position);
    assert_step_refusal(
        read(&catalog, &evidence),
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        None,
        &format!("{at}/body/class_catalog"),
    );
    catalog["semantic_graph"]["nodes"][position]["body"]
        .as_object_mut()
        .expect("body")
        .remove("class_catalog");
    settle_refinement(&mut catalog, position);
    assert_row(&catalog);
}

/// Source name `T` of the model declaration `id`, as spelled in a `T::op` class.
fn declared_type_name(package: &Value, id: &Value) -> String {
    let node = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_id"] == *id)
        .expect("declaring node");
    let identity = node["owner"]["identity"].as_str().expect("identity");
    node["owner"]["node"]
        .as_str()
        .and_then(|path| path.strip_prefix("ix://"))
        .and_then(|path| path.strip_prefix(identity))
        .and_then(|path| path.strip_prefix('/'))
        .expect("type name")
        .to_owned()
}

fn append_catalog_free_step(package: &mut Value, position: usize, class: &str) {
    let first = package["semantic_graph"]["nodes"][position]["body"]["steps"][0].clone();
    let mut second = first;
    second["source_class"] = json!(class);
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["body"]["steps"]
        .as_array_mut()
        .expect("steps")
        .push(second);
    node["occurrences"]
        .as_array_mut()
        .expect("occurrences")
        .push(json!({
            "role":"generated", "ordinal":2
        }));
    settle_refinement(package, position);
    let id = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    let source = package["lock"]["sources"][0].clone();
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(json!({
            "node_id":id, "role":"generated", "ordinal":2,
            "regions":[{"source":source,"start":31,"end":32}]
        }));
    package["refinement_step_rows"]
        .as_array_mut()
        .expect("step rows")
        .push(json!({
            "node_id":id, "ordinal":1,
            "region":{"source":source,"start":31,"end":32}
        }));
    refresh_identity(package);
}

#[trace("TC-062", "FR-061-AC-5", "FR-061-AC-16")]
#[test]
fn catalog_free_operation_steps_join_in_received_order() {
    let (mut package, evidence, position) = catalog_free_operation_package("object_type");
    append_catalog_free_step(&mut package, position, "zzz");
    let rows = package["semantic_graph"]["nodes"][position]["body"]["steps"]
        .as_array()
        .expect("steps");
    assert_eq!(rows[0]["source_class"], "Account::save");
    assert_eq!(rows[1]["source_class"], "zzz");
    assert_eq!(rows[0]["source_node"], rows[1]["source_node"]);
    let at = format!("/semantic_graph/nodes/{position}/body/steps");
    let encoded = writer_bytes(&package);
    assert_eq!(
        encoded,
        canonical_indexed(&package),
        "writer must preserve step order"
    );
    assert_step_refusal(
        read(&package, &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("{at}/1/source_class"),
    );
    assert_step_refusal(
        crate::read_and_account(&encoded, CheckedPackageReadLimits::bounded(), &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("{at}/1/source_class"),
    );
    package["semantic_graph"]["nodes"][position]["body"]["steps"]
        .as_array_mut()
        .expect("steps")
        .reverse();
    settle_refinement(&mut package, position);
    assert_step_refusal(
        read(&package, &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("{at}/0/source_class"),
    );
    package["semantic_graph"]["nodes"][position]["body"]["steps"][0]["source_class"] = json!("aaa");
    settle_refinement(&mut package, position);
    assert_step_refusal(
        read(&package, &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("{at}/0/source_class"),
    );
}

/// Reconcile source-map and package value after a body edit; the authored
/// structural node ID remains stable.
fn settle_refinement(package: &mut Value, _position: usize) {
    // The shared fixture settle repairs application dependencies but rebuilds
    // one source-map row per node. A refinement has both declaration and
    // generated occurrences, so retain its authored complete source map.
    let source_map = package["source_map"].clone();
    settle(package);
    package["source_map"] = source_map;
    refresh_identity(package);
}

fn keep_refinement_declaration_occurrence(package: &mut Value, position: usize) {
    let node = &mut package["semantic_graph"]["nodes"][position];
    let id = node["node_id"].clone();
    node["occurrences"]
        .as_array_mut()
        .expect("occurrences")
        .retain(|entry| entry["role"] == "declaration");
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .retain(|entry| entry["node_id"] != id || entry["role"] == "declaration");
    refresh_identity(package);
}

fn set_concrete_catalog(package: &mut Value, entries: Vec<Value>) -> usize {
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["semantic_form"] == "refinement")
        .expect("refinement");
    let node = &mut package["semantic_graph"]["nodes"][position];
    let mut dependencies = vec![node["body"]["abstract"].clone()];
    for entry in &entries {
        if let Some(declared) = entry.get("node") {
            dependencies.push(declared.clone());
        }
        if let Some(binders) = entry.get("binder_types").and_then(Value::as_array) {
            dependencies.extend(binders.iter().cloned());
        }
    }
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    node["body"]["class_catalog"] = json!({"concrete": entries, "abstract": []});
    node["dependencies"] = json!(dependencies);
    settle_refinement(package, position);
    position
}

fn activate_each(package: &mut Value, trigger_type: &Value) {
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let over = nodes
        .iter()
        .find(|node| {
            node["semantic_form"] == "parameter"
                && node["body"]["members"][0]["value"]["value"] == "over"
        })
        .expect("over parameter")
        .clone();
    let mut trigger = over;
    trigger["semantic_type"] = trigger_type.clone();
    trigger["body"]["members"][0]["value"]["value"] = json!("opened");
    trigger["body"]["members"][1]["value"]["value"] = json!("1");
    trigger["node_id"] = node_id("refinement/activate-trigger");
    let trigger_key = trigger["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(trigger);

    let finish = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["body"]["operation"]["member"]["operator"] == "finish")
        .expect("finish");
    let old_binder = package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    let mut binder = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_id"] == old_binder)
        .expect("finish binder")
        .clone();
    binder["body"]["members"][1]["value"]["value"] = json!("2");
    binder["node_id"] = node_id("refinement/activate-finish-binder");
    let binder_key = binder["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(binder);
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]["value"]["target"] =
        binder_key;

    let clause = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["semantic_form"] == "protocol_clause")
        .expect("protocol clause");
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][1]["value"]["members"] = json!([
        {"term": "binding", "name": "kind", "value": {"term": "literal", "type": node_id(&crate::support::checked_package::family_key("a1a1")), "value_kind": "text", "value": "each"}},
        {"term": "binding", "name": "trigger", "value": {"term": "reference", "target": trigger_key}}
    ]);
    settle(package);
}

fn record_field(owner: &str, name: &str, type_ref: &str, redefines: Option<&str>) -> Value {
    let mut field = json!({
        "identity": format!("{owner}/{name}"), "name": name, "typeRef": type_ref,
        "presence": "required", "nullable": false, "defaultKind": "none",
        "multiplicity": {"lower": 1, "upper": 1, "ordered": false, "unique": true}
    });
    if let Some(target) = redefines {
        field["redefines"] = json!(target);
    }
    field
}

fn record_type(name: &str, supertypes: &[&str], fields: Vec<Value>) -> Value {
    let identity = format!("ix://{MODEL_IDENTITY}/{name}");
    json!({
        "identity": identity, "displayName": name,
        "kind": {"module": MODEL_IDENTITY, "name": "record"},
        "roles": [], "constraints": [], "extensions": [], "unknownPolicy": "reject",
        "supertypes": supertypes, "fields": fields, "operations": []
    })
}

fn record_declaration_node(record: &Value) -> Value {
    let identity = record["identity"].as_str().expect("record identity");
    let owner = json!({"kind":"model", "identity":MODEL_IDENTITY, "node":identity});
    let body = json!({"term":"aggregate", "members":[]});
    let key = crate::support::checked_package::structural_id(
        MODEL_IDENTITY,
        vec![json!("model"), json!("record_value_type"), json!(identity)],
        0,
    );
    json!({
        "node_id":key, "schema_version":"filament.checked-semantic-graph/v2",
        "node_tag":"model", "semantic_form":"record_value_type",
        "semantic_type":key, "dependencies":[],
        "occurrences":[{"role":"type", "ordinal":0}],
        "owner":owner, "body":body
    })
}

fn record_activation_case(
    records: Vec<Value>,
    trigger: &str,
    binders: &[Value],
) -> (Value, CheckedPackageEvidence, usize) {
    let record_nodes: Vec<Value> = records.iter().map(record_declaration_node).collect();
    let trigger_key = record_nodes
        .iter()
        .find(|node| node["owner"]["node"] == format!("ix://{MODEL_IDENTITY}/{trigger}"))
        .expect("trigger record")["node_id"]
        .clone();
    let mut document = model_document();
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind":{"module":MODEL_IDENTITY,"name":"record"},
            "construct":{"meaning":"filament.meaning.model.record-value-type/v1"}
        }));
    document["types"]
        .as_array_mut()
        .expect("types")
        .extend(records);
    let mut base = v2_all_families();
    activate_each(&mut base, &trigger_key);
    let (mut package, evidence) = concrete_protocol_refinement_with_model(
        base,
        ProtocolStepRows::Empty,
        ProtocolClauseOwner::SelectedModel,
        document,
        record_nodes,
    );
    add_model_scalar_type_nodes(&mut package);
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let clause = nodes
        .iter()
        .find(|node| node["semantic_form"] == "protocol_clause")
        .expect("clause")["node_id"]
        .clone();
    let finish = nodes
        .iter()
        .find(|node| node["body"]["operation"]["member"]["operator"] == "finish")
        .expect("finish")["node_id"]
        .clone();
    let boolean = node_id(&crate::support::checked_package::family_key("aaaa"));
    let position = set_concrete_catalog(
        &mut package,
        vec![
            json!({"class":"Example::OrderFlow::Closed", "node":finish, "binder_types":[boolean]}),
            json!({"class":"activate Example::OrderFlow", "node":clause, "binder_types":binders}),
        ],
    );
    (package, evidence, position)
}

fn model_scalar_type_id(form: &str) -> Value {
    crate::support::checked_package::structural_id(
        FAMILY_MODEL_IDENTITY,
        vec![json!("scalar_type"), json!(form)],
        0,
    )
}

fn add_model_scalar_type_nodes(package: &mut Value) {
    let source = package["lock"]["sources"][0].clone();
    for (form, fixture) in [("boolean", "aaaa"), ("integer", "a3a3")] {
        let old_id = node_id(&crate::support::checked_package::family_key(fixture));
        let mut node = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["node_id"] == old_id)
            .expect("native scalar fixture")
            .clone();
        let id = model_scalar_type_id(form);
        node["node_id"] = id.clone();
        node["semantic_type"] = id.clone();
        let occurrence = &node["occurrences"][0];
        package["source_map"]
            .as_array_mut()
            .expect("source map")
            .push(json!({"node_id":id,"role":occurrence["role"],
                "ordinal":occurrence["ordinal"],
                "regions":[{"source":source,"start":10,"end":11}]}));
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(node);
    }
    refresh_identity(package);
}

/// Trace: FR-038-AC-325
#[trace("TC-048")]
#[test]
fn refinement_catalog_activate_each_uses_clause_and_trigger_signature() {
    let boolean = node_id(&crate::support::checked_package::family_key("aaaa"));
    let mut base = v2_all_families();
    activate_each(&mut base, &boolean);
    let (mut package, evidence) = concrete_protocol_refinement_on(
        base,
        ProtocolStepRows::Empty,
        ProtocolClauseOwner::SelectedModel,
    );
    let clause = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "protocol_clause")
        .expect("clause")["node_id"]
        .clone();
    let finish = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["body"]["operation"]["member"]["operator"] == "finish")
        .expect("finish")["node_id"]
        .clone();
    let finish_entry =
        json!({"class":"Example::OrderFlow::Closed", "node":finish, "binder_types":[boolean]});
    let activate = json!({
        "class":"activate Example::OrderFlow", "node":clause, "binder_types":[boolean]
    });
    let position = set_concrete_catalog(&mut package, vec![finish_entry.clone(), activate.clone()]);
    let bytes = writer_bytes(&package);
    assert_eq!(bytes, canonical_indexed(&package));
    let admitted = crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "{admitted:?}"
    );

    let mut abstract_protocol = package.clone();
    let refinement = &mut abstract_protocol["semantic_graph"]["nodes"][position];
    refinement["body"]["protocol"] = clause.clone();
    refinement["body"]["class_catalog"]["abstract"] =
        json!([finish_entry.clone(), activate.clone()]);
    settle_refinement(&mut abstract_protocol, position);
    let admitted = read(&abstract_protocol, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "selected abstract clause activate must join: {admitted:?}"
    );
    let mut absent_abstract = abstract_protocol;
    absent_abstract["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["abstract"] =
        json!([finish_entry.clone()]);
    settle_refinement(&mut absent_abstract, position);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&absent_abstract, &evidence) else {
        panic!("abstract activate omission admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/abstract").as_str())
    );

    let mut wrong_node = package.clone();
    let mut wrong_entry = activate.clone();
    wrong_entry["node"] = finish.clone();
    set_concrete_catalog(&mut wrong_node, vec![finish_entry.clone(), wrong_entry]);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_node, &evidence) else {
        panic!("activate associated with the finish node admitted");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete/1").as_str())
    );

    let mut wrong_binder = package.clone();
    let mut wrong_entry = activate.clone();
    wrong_entry["binder_types"] = json!([node_id(&crate::support::checked_package::family_key(
        "a1a1"
    ))]);
    set_concrete_catalog(&mut wrong_binder, vec![finish_entry.clone(), wrong_entry]);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_binder, &evidence) else {
        panic!("activate with the wrong binder type admitted");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete/1").as_str())
    );

    let mut missing = package.clone();
    set_concrete_catalog(&mut missing, vec![finish_entry.clone()]);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&missing, &evidence) else {
        panic!("missing activate class admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete").as_str())
    );

    let (mut origin, origin_evidence) =
        concrete_protocol_refinement(ProtocolStepRows::Empty, ProtocolClauseOwner::SelectedModel);
    let origin_clause = origin["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "protocol_clause")
        .expect("clause")["node_id"]
        .clone();
    let origin_finish = origin["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["body"]["operation"]["member"]["operator"] == "finish")
        .expect("finish")["node_id"]
        .clone();
    let origin_position = set_concrete_catalog(
        &mut origin,
        vec![
            json!({"class":"Example::OrderFlow::Closed", "node":origin_finish, "binder_types":[boolean]}),
            json!({"class":"activate Example::OrderFlow", "node":origin_clause, "binder_types":[boolean]}),
        ],
    );
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&origin, &origin_evidence) else {
        panic!("origin clause gained an activate class");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(
            format!("/semantic_graph/nodes/{origin_position}/body/class_catalog/concrete/1")
                .as_str()
        )
    );
}

/// Trace: FR-038-AC-325
#[trace("TC-048")]
#[test]
fn refinement_catalog_activate_record_follows_authored_inherited_field_order() {
    let base = format!("ix://{MODEL_IDENTITY}/Base");
    let mid = format!("ix://{MODEL_IDENTITY}/Mid");
    let leaf = format!("ix://{MODEL_IDENTITY}/Leaf");
    let boolean = model_scalar_type_id("boolean");
    let integer = model_scalar_type_id("integer");
    for (base_fields, expected) in [
        (
            vec![("b", "Boolean"), ("a", "Integer")],
            vec![
                boolean.clone(),
                integer.clone(),
                boolean.clone(),
                integer.clone(),
            ],
        ),
        (
            vec![("a", "Integer"), ("b", "Boolean")],
            vec![
                integer.clone(),
                boolean.clone(),
                boolean.clone(),
                integer.clone(),
            ],
        ),
    ] {
        let records = vec![
            record_type(
                "Base",
                &[],
                base_fields
                    .iter()
                    .map(|(name, ty)| {
                        record_field(&base, name, &format!("ix://filament/native/{ty}"), None)
                    })
                    .collect(),
            ),
            record_type(
                "Mid",
                &[&base],
                vec![record_field(
                    &mid,
                    "c",
                    "ix://filament/native/Boolean",
                    None,
                )],
            ),
            record_type(
                "Leaf",
                &[&mid],
                vec![record_field(
                    &leaf,
                    "d",
                    "ix://filament/native/Integer",
                    None,
                )],
            ),
        ];
        let (package, evidence, position) = record_activation_case(records, "Leaf", &expected);
        let bytes = writer_bytes(&package);
        assert_eq!(bytes, canonical_indexed(&package));
        let admitted =
            crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), &evidence);
        assert!(
            matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
            "{admitted:?}"
        );
        let mut reordered = package.clone();
        reordered["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["concrete"][1]
            ["binder_types"] = json!([expected[1], expected[0], expected[2], expected[3]]);
        settle_refinement(&mut reordered, position);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&reordered, &evidence) else {
            panic!("reordered inherited binder admitted");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::MalformedDeclaration)
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(
                format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete/1").as_str()
            )
        );
    }
}

/// Trace: FR-038-AC-325
#[trace("TC-048")]
#[test]
fn refinement_catalog_activate_record_respects_supertype_order_and_diamond_hiding() {
    let p = format!("ix://{MODEL_IDENTITY}/P");
    let q = format!("ix://{MODEL_IDENTITY}/Q");
    let both = format!("ix://{MODEL_IDENTITY}/Both");
    let boolean = model_scalar_type_id("boolean");
    let integer = model_scalar_type_id("integer");
    for (supertypes, expected) in [
        (
            vec![p.as_str(), q.as_str()],
            vec![boolean.clone(), integer.clone(), boolean.clone()],
        ),
        (
            vec![q.as_str(), p.as_str()],
            vec![integer.clone(), boolean.clone(), boolean.clone()],
        ),
    ] {
        let records = vec![
            record_type(
                "P",
                &[],
                vec![record_field(&p, "p", "ix://filament/native/Boolean", None)],
            ),
            record_type(
                "Q",
                &[],
                vec![record_field(&q, "q", "ix://filament/native/Integer", None)],
            ),
            record_type(
                "Both",
                &supertypes,
                vec![record_field(
                    &both,
                    "r",
                    "ix://filament/native/Boolean",
                    None,
                )],
            ),
        ];
        let (package, evidence, _) = record_activation_case(records, "Both", &expected);
        let admitted = read(&package, &evidence);
        assert!(
            matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
            "{admitted:?}"
        );
    }

    let top = format!("ix://{MODEL_IDENTITY}/Top");
    let left = format!("ix://{MODEL_IDENTITY}/Left");
    let right = format!("ix://{MODEL_IDENTITY}/Right");
    let bottom = format!("ix://{MODEL_IDENTITY}/Bottom");
    for redefine in [false, true] {
        let mut left_fields = Vec::new();
        if redefine {
            left_fields.push(record_field(
                &left,
                "t_prime",
                "ix://filament/native/Integer",
                Some(&format!("{top}/t")),
            ));
        }
        left_fields.push(record_field(
            &left,
            "l",
            "ix://filament/native/Integer",
            None,
        ));
        let records = vec![
            record_type(
                "Top",
                &[],
                vec![record_field(
                    &top,
                    "t",
                    "ix://filament/native/Boolean",
                    None,
                )],
            ),
            record_type("Left", &[&top], left_fields),
            record_type(
                "Right",
                &[&top],
                vec![record_field(
                    &right,
                    "r",
                    "ix://filament/native/Boolean",
                    None,
                )],
            ),
            record_type(
                "Bottom",
                &[&left, &right],
                vec![record_field(
                    &bottom,
                    "z",
                    "ix://filament/native/Integer",
                    None,
                )],
            ),
        ];
        let first = if redefine {
            integer.clone()
        } else {
            boolean.clone()
        };
        let expected = [
            first.clone(),
            integer.clone(),
            boolean.clone(),
            integer.clone(),
        ];
        let (package, evidence, _) = record_activation_case(records.clone(), "Bottom", &expected);
        let admitted = read(&package, &evidence);
        assert!(
            matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
            "{admitted:?}"
        );

        let mut reverse = records;
        reverse[3]["supertypes"] = json!([right, left]);
        let reverse_expected = [first, boolean.clone(), integer.clone(), integer.clone()];
        let (package, evidence, _) = record_activation_case(reverse, "Bottom", &reverse_expected);
        let admitted = read(&package, &evidence);
        assert!(
            matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
            "reverse diamond: {admitted:?}"
        );
    }
}

/// Trace: FR-038-AC-325
#[trace("TC-048")]
#[test]
fn refinement_catalog_activate_ambiguous_record_refuses_at_binder_types() {
    let p = format!("ix://{MODEL_IDENTITY}/P");
    let q = format!("ix://{MODEL_IDENTITY}/Q");
    let both = format!("ix://{MODEL_IDENTITY}/Both");
    let records = vec![
        record_type(
            "P",
            &[],
            vec![record_field(&p, "x", "ix://filament/native/Boolean", None)],
        ),
        record_type(
            "Q",
            &[],
            vec![record_field(&q, "x", "ix://filament/native/Integer", None)],
        ),
        record_type(
            "Both",
            &[&p, &q],
            vec![record_field(
                &both,
                "z",
                "ix://filament/native/Boolean",
                None,
            )],
        ),
    ];
    let (package, evidence, position) = record_activation_case(records, "Both", &[]);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
        panic!("ambiguous inherited binder admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::AmbiguousDeclaration
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::AmbiguousName)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(
            format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete/1/binder_types")
                .as_str()
        )
    );
}

fn memory_catalog_package() -> (Value, CheckedPackageEvidence, usize) {
    let (mut base, _) = crate::checked_package_v2_protocol_body::protocol_holder_case_on(
        v2_all_families(),
        "parallel",
    );
    let holder = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["body"]["operation"]["member"]["operator"] == "parallel")
        .expect("parallel");
    let original = base["semantic_graph"]["nodes"][holder].clone();
    for (suffix, model) in [("Tso", "tso"), ("Ra", "ra"), ("ScAgain", "sc")] {
        let mut body = original["body"].clone();
        body["arguments"][0]["value"]["members"] = json!([{
            "term":"literal", "type": node_id(&crate::support::checked_package::family_key("a1a1")),
            "value_kind":"text", "value":model
        }]);
        for (branch, name) in ["Left", "Right"].iter().enumerate() {
            let child = base["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes")
                .iter()
                .find(|node| {
                    node["declaration"]["qualified_name"]
                        == json!(["Example", "OrderFlow", "run", "Main", "Holder", name])
                })
                .expect("parallel child");
            let copied = crate::support::checked_package::protocol_named_node(
                "control",
                &[
                    "Example",
                    "OrderFlow",
                    "run",
                    "Main",
                    &format!("Holder{suffix}"),
                    name,
                ],
                child["body"].clone(),
                &[],
            );
            body["arguments"][1]["value"]["members"][branch]["members"][1]["value"]["target"] =
                copied["node_id"].clone();
            base["semantic_graph"]["nodes"]
                .as_array_mut()
                .expect("nodes")
                .push(copied);
        }
        let copy = crate::support::checked_package::protocol_named_node(
            "control",
            &[
                "Example",
                "OrderFlow",
                "run",
                "Main",
                &format!("Holder{suffix}"),
            ],
            body,
            &[],
        );
        let root = base["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| {
                node["declaration"]["qualified_name"]
                    == json!(["Example", "OrderFlow", "run", "Main"])
            })
            .expect("sequence root");
        base["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]["members"]
            .as_array_mut()
            .expect("children")
            .push(json!({"term":"reference", "target":copy["node_id"]}));
        base["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(copy);
    }
    settle(&mut base);
    let (mut package, evidence) = concrete_protocol_refinement_on(
        base,
        ProtocolStepRows::Empty,
        ProtocolClauseOwner::SelectedModel,
    );
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let finish = nodes
        .iter()
        .find(|node| node["body"]["operation"]["member"]["operator"] == "finish")
        .expect("finish")["node_id"]
        .clone();
    let binder = node_id(&crate::support::checked_package::family_key("aaaa"));
    let mut entries =
        vec![json!({"class":"Example::OrderFlow::Closed", "node":finish, "binder_types":[binder]})];
    for suffix in ["", "Ra", "ScAgain", "Tso"] {
        let name = format!("Holder{suffix}");
        let parallel = nodes
            .iter()
            .find(|node| {
                node["declaration"]["qualified_name"]
                    == json!(["Example", "OrderFlow", "run", "Main", name])
            })
            .expect("parallel")["node_id"]
            .clone();
        entries.push(
            json!({"class":format!("fork Example::OrderFlow::{name}"), "node":parallel, "binder_types":[]}),
        );
    }
    for suffix in ["", "Ra", "ScAgain", "Tso"] {
        let name = format!("Holder{suffix}");
        let parallel = nodes
            .iter()
            .find(|node| {
                node["declaration"]["qualified_name"]
                    == json!(["Example", "OrderFlow", "run", "Main", name])
            })
            .expect("parallel")["node_id"]
            .clone();
        entries.push(
            json!({"class":format!("join Example::OrderFlow::{name}"), "node":parallel, "binder_types":[]}),
        );
    }
    let mut concrete: Vec<RefinementConcreteClass> = entries
        .into_iter()
        .map(|entry| RefinementConcreteClass::Declared {
            class: entry["class"].as_str().expect("class name").into(),
            node: serde_json::from_value(entry["node"].clone()).expect("declaring node"),
            binder_types: entry["binder_types"]
                .as_array()
                .expect("binder types")
                .iter()
                .cloned()
                .map(|id| serde_json::from_value(id).expect("binder type"))
                .collect(),
        })
        .collect();
    for memory_model in [
        RefinementMemoryModel::Ra,
        RefinementMemoryModel::Sc,
        RefinementMemoryModel::Tso,
    ] {
        concrete.push(RefinementConcreteClass::Memory(
            RefinementMemoryClass::Drain {
                memory_model,
                drain: RefinementDrain::StoreBufferFlush,
            },
        ));
    }
    concrete.push(RefinementConcreteClass::Memory(
        RefinementMemoryClass::Flush {
            memory_model: RefinementTsoModel::Tso,
        },
    ));
    let catalog = RefinementClassCatalog {
        concrete,
        r#abstract: vec![],
    };
    let encoded = serde_json::to_value(catalog).expect("typed catalog");
    let entries = encoded["concrete"].as_array().expect("catalog").clone();
    let position = set_concrete_catalog(&mut package, entries);
    (package, evidence, position)
}

#[trace("TC-062", "FR-061-AC-4")]
#[test]
fn tied_protocol_and_memory_step_rows_keep_declaration_order_and_node_presence() {
    let (mut package, evidence, position) = memory_catalog_package();
    let catalog = &package["semantic_graph"]["nodes"][position]["body"]["class_catalog"];
    let fork = catalog["concrete"]
        .as_array()
        .expect("classes")
        .iter()
        .find(|entry| entry["class"] == "fork Example::OrderFlow::Holder")
        .expect("fork class")["node"]
        .clone();
    let rows = json!([
        {"source_class":"fork Example::OrderFlow::Holder", "source_node":fork,
            "target":{"kind":"stutter"}},
        {"source_class":"join Example::OrderFlow::Holder", "source_node":fork,
            "target":{"kind":"stutter"}},
        {"source_class":"memory drain", "target":{"kind":"stutter"}},
        {"source_class":"memory flush", "target":{"kind":"any"}}
    ]);
    package["semantic_graph"]["nodes"][position]["body"]["steps"] = rows.clone();
    settle_refinement(&mut package, position);
    keep_refinement_declaration_occurrence(&mut package, position);
    let key = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    let source = package["lock"]["sources"][0].clone();
    package["refinement_step_rows"] = json!((0..4)
        .map(|ordinal| json!({
            "node_id":key, "ordinal":ordinal,
            "region":{"source":source,"start":31+ordinal,"end":32+ordinal}
        }))
        .collect::<Vec<_>>());
    refresh_identity(&mut package);
    let key: filament_contract_model::CheckedNodeId =
        serde_json::from_value(key).expect("refinement id");
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package, &evidence) else {
        panic!(
            "canonical tied and memory rows refused: {:?}",
            read(&package, &evidence)
        );
    };
    let Some(CheckedTerm::Refinement { steps, .. }) = admitted.term(&key) else {
        panic!("admitted step rows missing");
    };
    assert_eq!(serde_json::to_value(steps).expect("typed rows"), rows);
    let encoded = writer_bytes(&package);
    let written: Value = serde_json::from_slice(&encoded).expect("writer JSON");
    assert_eq!(
        written["semantic_graph"]["nodes"][position]["body"]["steps"],
        rows
    );
    let CheckedPackageV2ReadResult::Admitted(reread) =
        crate::read_and_account(&encoded, CheckedPackageReadLimits::bounded(), &evidence)
    else {
        panic!("written tied and memory rows refused");
    };
    assert_eq!(admitted.graph(), reread.graph());
    let Some(CheckedTerm::Refinement { steps, .. }) = reread.term(&key) else {
        panic!("reread step rows missing");
    };
    assert_eq!(serde_json::to_value(steps).expect("reread rows"), rows);

    for permutation in [[3, 2, 1, 0], [1, 0, 3, 2]] {
        let mut permuted = package.clone();
        let received = Value::Array(
            permutation
                .iter()
                .map(|index| rows[*index].clone())
                .collect(),
        );
        permuted["semantic_graph"]["nodes"][position]["body"]["steps"] = received.clone();
        settle_refinement(&mut permuted, position);
        let key: filament_contract_model::CheckedNodeId = serde_json::from_value(
            permuted["semantic_graph"]["nodes"][position]["node_id"].clone(),
        )
        .expect("permuted refinement id");
        let CheckedPackageV2ReadResult::Admitted(first) = read(&permuted, &evidence) else {
            panic!(
                "valid step permutation refused: {:?}",
                read(&permuted, &evidence)
            );
        };
        let Some(CheckedTerm::Refinement { steps, .. }) = first.term(&key) else {
            panic!("permuted step rows missing");
        };
        assert_eq!(serde_json::to_value(steps).expect("typed rows"), received);
        let encoded = writer_bytes(&permuted);
        let written: Value = serde_json::from_slice(&encoded).expect("writer JSON");
        assert_eq!(
            written["semantic_graph"]["nodes"][position]["body"]["steps"],
            received
        );
        let CheckedPackageV2ReadResult::Admitted(second) =
            crate::read_and_account(&encoded, CheckedPackageReadLimits::bounded(), &evidence)
        else {
            panic!("written step permutation refused");
        };
        assert_eq!(
            serde_json::to_value(second.term(&key)).expect("reread rows"),
            permuted["semantic_graph"]["nodes"][position]["body"]
        );
    }

    let mut invalid = package.clone();
    invalid["semantic_graph"]["nodes"][position]["body"]["steps"][2]["source_node"] = fork;
    settle_refinement(&mut invalid, position);
    assert_step_refusal(
        read(&invalid, &evidence),
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{position}/body/steps/2"),
    );

    let clause = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "protocol_clause")
        .expect("selected clause")["node_id"]
        .clone();
    let mut memory_target = package.clone();
    let node = &mut memory_target["semantic_graph"]["nodes"][position];
    node["body"]["protocol"] = clause.clone();
    node["body"]["class_catalog"]["abstract"] = node["body"]["class_catalog"]["concrete"].clone();
    node["body"]["steps"][2]["target"] = json!({
        "kind":"protocol_step", "class":"memory drain", "arguments":[]
    });
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    dependencies.push(clause);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut memory_target, position);
    let memory_key: filament_contract_model::CheckedNodeId = serde_json::from_value(
        memory_target["semantic_graph"]["nodes"][position]["node_id"].clone(),
    )
    .expect("memory refinement id");
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&memory_target, &evidence) else {
        panic!(
            "node-free memory protocol target refused: {:?}",
            read(&memory_target, &evidence)
        );
    };
    let Some(CheckedTerm::Refinement { steps, .. }) = admitted.term(&memory_key) else {
        panic!("memory target absent from typed refinement");
    };
    assert_eq!(
        serde_json::to_value(&steps[2].target).expect("memory target"),
        json!({"kind":"protocol_step","class":"memory drain","arguments":[]})
    );
    let encoded = writer_bytes(&memory_target);
    let CheckedPackageV2ReadResult::Admitted(reread) =
        crate::read_and_account(&encoded, CheckedPackageReadLimits::bounded(), &evidence)
    else {
        panic!("written memory protocol target refused");
    };
    assert_eq!(admitted.graph(), reread.graph());
    let Some(CheckedTerm::Refinement { steps, .. }) = reread.term(&memory_key) else {
        panic!("reread memory target absent");
    };
    assert_eq!(
        serde_json::to_value(&steps[2].target).expect("reread memory target"),
        json!({"kind":"protocol_step","class":"memory drain","arguments":[]})
    );

    let mut wrong_memory_target = memory_target.clone();
    wrong_memory_target["semantic_graph"]["nodes"][position]["body"]["steps"][2]["target"]
        ["node"] = wrong_memory_target["semantic_graph"]["nodes"][position]["body"]["steps"][0]
        ["source_node"]
        .clone();
    settle_refinement(&mut wrong_memory_target, position);
    assert_step_refusal(
        read(&wrong_memory_target, &evidence),
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{position}/body/steps/2/target"),
    );
}

/// Trace: FR-038-AC-325
#[trace(
    "TC-048",
    "FR-038-AC-325",
    "FR-061-AC-10",
    "FR-061-AC-12",
    "FR-061-AC-13"
)]
#[test]
fn memory_drain_catalog_roundtrips_and_joins_source_defaults() {
    let (package, evidence, position) = memory_catalog_package();
    let refinement_id: filament_contract_model::CheckedNodeId =
        serde_json::from_value(package["semantic_graph"]["nodes"][position]["node_id"].clone())
            .expect("refinement id");
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package, &evidence) else {
        panic!(
            "source-default catalog refused: {:?}",
            read(&package, &evidence)
        );
    };
    let CheckedTerm::Refinement {
        class_catalog: Some(catalog),
        ..
    } = admitted.term(&refinement_id).expect("admitted refinement")
    else {
        panic!("typed refinement catalog missing");
    };
    assert!(matches!(
        &catalog.concrete[catalog.concrete.len() - 4],
        RefinementConcreteClass::Memory(RefinementMemoryClass::Drain {
            memory_model: RefinementMemoryModel::Ra,
            drain: RefinementDrain::StoreBufferFlush,
        })
    ));
    assert!(matches!(
        &catalog.concrete[catalog.concrete.len() - 1],
        RefinementConcreteClass::Memory(RefinementMemoryClass::Flush {
            memory_model: RefinementTsoModel::Tso,
        })
    ));
    let assert_typed_drain = |admitted: &CheckedPackageV2| {
        let Some(CheckedTerm::Refinement {
            class_catalog: Some(class_catalog),
            ..
        }) = admitted.term(&refinement_id)
        else {
            panic!("admitted typed catalog missing");
        };
        assert_eq!(catalog, class_catalog);
    };
    assert_typed_drain(&admitted);
    let encoded = writer_bytes(&package);
    let written: Value = serde_json::from_slice(&encoded).expect("encoded package");
    let entries = written["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["concrete"]
        .as_array()
        .expect("catalog");
    let memory: Vec<_> = entries
        .iter()
        .filter(|entry| {
            entry["class"]
                .as_str()
                .is_some_and(|class| class.starts_with("memory "))
        })
        .cloned()
        .collect();
    assert_eq!(
        memory,
        vec![
            json!({"class":"memory drain", "memory_model":"ra", "drain":"store-buffer-flush"}),
            json!({"class":"memory drain", "memory_model":"sc", "drain":"store-buffer-flush"}),
            json!({"class":"memory drain", "memory_model":"tso", "drain":"store-buffer-flush"}),
            json!({"class":"memory flush", "memory_model":"tso"}),
        ]
    );
    assert_eq!(
        written["semantic_graph"]["nodes"][position]["node_id"],
        package["semantic_graph"]["nodes"][position]["node_id"]
    );
    let CheckedPackageV2ReadResult::Admitted(reread) =
        crate::read_and_account(&encoded, CheckedPackageReadLimits::bounded(), &evidence)
    else {
        panic!("written catalog refused on reread");
    };
    assert_typed_drain(&reread);
}

#[trace("FR-061-AC-12")]
#[test]
fn abstract_protocol_memory_default_is_catalogued_from_its_own_clause() {
    let (base, _) = crate::checked_package_v2_protocol_body::protocol_holder_case_on(
        v2_all_families(),
        "parallel",
    );
    let (mut package, evidence) = concrete_protocol_refinement_on(
        base,
        ProtocolStepRows::Empty,
        ProtocolClauseOwner::SelectedModel,
    );
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let clause = nodes
        .iter()
        .find(|node| node["semantic_form"] == "protocol_clause")
        .expect("clause")["node_id"]
        .clone();
    let finish = nodes
        .iter()
        .find(|node| node["body"]["operation"]["member"]["operator"] == "finish")
        .expect("finish")["node_id"]
        .clone();
    let parallel = nodes
        .iter()
        .find(|node| node["body"]["operation"]["member"]["operator"] == "parallel")
        .expect("parallel")["node_id"]
        .clone();
    let binder = node_id(&crate::support::checked_package::family_key("aaaa"));
    let position = nodes.len() - 1;
    let abstract_key = nodes[position]["body"]["abstract"].clone();
    let entries = json!([
        {"class":"Example::OrderFlow::Closed", "node":finish.clone(), "binder_types":[binder.clone()]},
        {"class":"fork Example::OrderFlow::Holder", "node":parallel.clone(), "binder_types":[]},
        {"class":"join Example::OrderFlow::Holder", "node":parallel.clone(), "binder_types":[]},
        {"class":"memory drain", "memory_model":"sc", "drain":"store-buffer-flush"},
    ]);
    let mut dependencies = vec![abstract_key, clause.clone(), finish, parallel, binder];
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    let refinement = &mut package["semantic_graph"]["nodes"][position];
    refinement["body"]["protocol"] = clause;
    refinement["body"]["class_catalog"] = json!({"concrete":entries, "abstract":entries});
    refinement["dependencies"] = json!(dependencies);
    settle_refinement(&mut package, position);
    let admitted = read(&package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "{admitted:?}"
    );

    let mut extra = package.clone();
    extra["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["concrete"]
        .as_array_mut()
        .expect("concrete classes")
        .insert(
            3,
            json!({"class":"memory drain", "memory_model":"ra", "drain":"store-buffer-flush"}),
        );
    settle_refinement(&mut extra, position);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&extra, &evidence) else {
        panic!("memory class from absent source default admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete/3").as_str())
    );

    package["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["abstract"]
        .as_array_mut()
        .expect("classes")
        .pop();
    settle_refinement(&mut package, position);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
        panic!("abstract source-default drain omitted but admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/abstract").as_str())
    );
}

/// Trace: FR-038-AC-325
#[trace("TC-048", "FR-038-AC-325", "FR-061-AC-11")]
#[test]
fn memory_drain_wire_and_catalog_order_refuse_at_their_stage() {
    let (base, evidence, position) = memory_catalog_package();
    let path = format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete");
    let first_drain = base["semantic_graph"]["nodes"][position]["body"]["class_catalog"]
        ["concrete"]
        .as_array()
        .expect("catalog")
        .iter()
        .position(|entry| entry["class"] == "memory drain")
        .expect("drain");
    for (label, edit, suffix) in [
        ("missing drain", 0, "/drain"),
        ("wrong drain", 1, "/drain"),
        ("numeric drain", 2, "/drain"),
        ("flush drain", 3, "/drain"),
        ("flush sc", 4, "/memory_model"),
        ("flush ra", 5, "/memory_model"),
        ("node", 6, "/node"),
        ("binder", 7, "/binder_types"),
        ("unknown", 8, "/unknown"),
    ] {
        let mut package = base.clone();
        let entries = package["semantic_graph"]["nodes"][position]["body"]["class_catalog"]
            ["concrete"]
            .as_array_mut()
            .expect("catalog");
        let drain = entries
            .iter()
            .position(|entry| entry["class"] == "memory drain")
            .expect("drain");
        let flush = entries
            .iter()
            .position(|entry| entry["class"] == "memory flush")
            .expect("flush");
        let index = match edit {
            0 => {
                entries[drain]
                    .as_object_mut()
                    .expect("object")
                    .remove("drain");
                drain
            }
            1 => {
                entries[drain]["drain"] = json!("other");
                drain
            }
            2 => {
                entries[drain]["drain"] = json!(1);
                drain
            }
            3 => {
                entries[flush]["drain"] = json!("store-buffer-flush");
                flush
            }
            4 => {
                entries[flush]["memory_model"] = json!("sc");
                flush
            }
            5 => {
                entries[flush]["memory_model"] = json!("ra");
                flush
            }
            6 => {
                entries[drain]["node"] =
                    base["semantic_graph"]["nodes"][position]["semantic_type"].clone();
                drain
            }
            7 => {
                entries[drain]["binder_types"] = json!([]);
                drain
            }
            8 => {
                entries[drain]["unknown"] = json!(true);
                drain
            }
            _ => unreachable!(),
        };
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
            panic!("{label} admitted");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::MalformedWire,
            "{label}"
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(format!("{path}/{index}{suffix}").as_str()),
            "{label}"
        );
    }
    for (label, mutate, expected_index) in [
        ("out of order", 0, first_drain + 1),
        ("duplicate drain", 1, first_drain + 2),
        ("duplicate declared", 2, 1),
    ] {
        let mut package = base.clone();
        let entries = package["semantic_graph"]["nodes"][position]["body"]["class_catalog"]
            ["concrete"]
            .as_array_mut()
            .expect("catalog");
        match mutate {
            0 => entries.swap(first_drain, first_drain + 1),
            1 => entries[first_drain + 2] = entries[first_drain + 1].clone(),
            2 => entries[1] = entries[0].clone(),
            _ => unreachable!(),
        }
        settle_refinement(&mut package, position);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
            panic!("{label} admitted");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            "{label}"
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(format!("{path}/{expected_index}").as_str()),
            "{label}"
        );
    }
}

/// Trace: FR-038-AC-325
#[trace("TC-048", "FR-038-AC-325", "FR-061-AC-12", "FR-061-AC-13")]
#[test]
fn memory_catalog_completeness_identity_and_dependency_precedence() {
    let (base, evidence, position) = memory_catalog_package();
    let path = format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete");
    let mut absent = base.clone();
    absent["semantic_graph"]["nodes"][position]["body"]
        .as_object_mut()
        .expect("body")
        .remove("class_catalog");
    let abstract_key = absent["semantic_graph"]["nodes"][position]["body"]["abstract"].clone();
    absent["semantic_graph"]["nodes"][position]["dependencies"] = json!([abstract_key]);
    settle_refinement(&mut absent, position);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&absent, &evidence) else {
        panic!("required catalog omission admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog").as_str())
    );
    let entries = base["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["concrete"]
        .as_array()
        .expect("catalog");
    let first_drain = entries
        .iter()
        .position(|entry| entry["class"] == "memory drain")
        .expect("drain");
    let flush = entries
        .iter()
        .position(|entry| entry["class"] == "memory flush")
        .expect("flush");
    for (label, remove) in [("drain", first_drain), ("flush", flush)] {
        let mut package = base.clone();
        package["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["concrete"]
            .as_array_mut()
            .expect("catalog")
            .remove(remove);
        settle_refinement(&mut package, position);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
            panic!("missing {label} admitted");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidSemanticGraph
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(path.as_str())
        );
    }
    let mut foreign = base.clone();
    foreign["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["abstract"] =
        json!([{"class":"memory drain", "memory_model":"sc", "drain":"store-buffer-flush"}]);
    settle_refinement(&mut foreign, position);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&foreign, &evidence) else {
        panic!("memory class from unselected abstract subject admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/abstract/0").as_str())
    );
    let mut changed = base.clone();
    let original_node = changed["semantic_graph"]["nodes"][position]["node_id"].clone();
    changed["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["concrete"]
        [first_drain]["memory_model"] = json!("tso");
    settle_refinement(&mut changed, position);
    assert_eq!(
        changed["semantic_graph"]["nodes"][position]["node_id"], original_node,
        "a body edit retains its authored structural ID",
    );
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&changed, &evidence) else {
        panic!("memory-model mismatch admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(
            format!(
                "/semantic_graph/nodes/{position}/body/class_catalog/concrete/{}",
                first_drain + 1
            )
            .as_str()
        ),
    );

    let declared =
        &base["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["concrete"][0];
    for (label, dependency) in [
        ("node", declared["node"].clone()),
        ("binder type", declared["binder_types"][0].clone()),
    ] {
        let mut missing_dependency = base.clone();
        let dependencies = missing_dependency["semantic_graph"]["nodes"][position]["dependencies"]
            .as_array_mut()
            .expect("dependencies");
        let declared_position = dependencies
            .iter()
            .position(|key| key == &dependency)
            .expect("declared catalog dependency");
        dependencies.remove(declared_position);
        refresh_identity(&mut missing_dependency);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&missing_dependency, &evidence)
        else {
            panic!("missing declared catalog {label} dependency admitted");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            "{label}"
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(format!("/semantic_graph/nodes/{position}/dependencies").as_str()),
            "{label}"
        );
    }
}

fn operation_model_nodes() -> (Value, Value, Value, Value) {
    let mut document = model_document();
    let worker_identity = "ix://test/refinement/Worker";
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind": {"module": MODEL_IDENTITY, "name": "worker"},
            "construct": {"meaning": "filament.meaning.model.object-type/v1"}
        }));
    document["types"]
        .as_array_mut()
        .expect("types")
        .push(json!({
            "identity": worker_identity, "displayName": "Worker",
            "kind": {"module": MODEL_IDENTITY, "name": "worker"},
            "roles": [], "constraints": [], "extensions": [], "unknownPolicy": "reject",
            "supertypes": [], "fields": [],
            "operations": [{
                "identity": "ix://test/refinement/Worker/run", "name": "run",
                "params": [
                    {"identity":"ix://test/refinement/Worker/run/count", "name":"count", "presence":"required", "typeRef":"ix://filament/native/Integer", "multiplicity":{"lower":1,"upper":1,"ordered":false,"unique":true}},
                    {"identity":"ix://test/refinement/Worker/run/confirmed", "name":"confirmed", "presence":"required", "typeRef":"ix://filament/native/Boolean", "multiplicity":{"lower":1,"upper":1,"ordered":false,"unique":true}}
                ]
            }]
        }));
    let worker = selected_form_node_owned("object_type", MODEL_IDENTITY, worker_identity);
    let worker_key = worker["node_id"].clone();
    let reference_body = json!({"term":"aggregate", "members":[
        {"term":"reference", "target":worker_key}
    ]});
    let reference_key = crate::support::checked_package::structural_id(
        FAMILY_MODEL_IDENTITY,
        vec![
            json!("composite_type"),
            json!("reference"),
            worker_key.clone(),
        ],
        0,
    );
    let reference = json!({
        "node_id": reference_key, "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": "composite_type", "semantic_form": "reference",
        "semantic_type": reference_key, "dependencies": [worker_key],
        "occurrences": [{"role": "type", "ordinal": 0}], "body": reference_body
    });
    (document, worker, reference, reference_key)
}

enum ProtocolStepRows {
    Empty,
    Declared,
}

enum ProtocolClauseOwner {
    SelectedModel,
    OtherModel,
}

fn concrete_protocol_refinement(
    step_rows: ProtocolStepRows,
    clause_owner: ProtocolClauseOwner,
) -> (Value, CheckedPackageEvidence) {
    concrete_protocol_refinement_on(v2_all_families(), step_rows, clause_owner)
}

fn concrete_protocol_refinement_on(
    base: Value,
    step_rows: ProtocolStepRows,
    clause_owner: ProtocolClauseOwner,
) -> (Value, CheckedPackageEvidence) {
    concrete_protocol_refinement_with_model(
        base,
        step_rows,
        clause_owner,
        model_document(),
        Vec::new(),
    )
}

fn concrete_protocol_refinement_with_model(
    base: Value,
    step_rows: ProtocolStepRows,
    clause_owner: ProtocolClauseOwner,
    document: Value,
    extra_model_nodes: Vec<Value>,
) -> (Value, CheckedPackageEvidence) {
    concrete_protocol_refinement_with_family(
        base,
        step_rows,
        clause_owner,
        document,
        extra_model_nodes,
        None,
    )
}

/// As [`concrete_protocol_refinement_with_model`], with `family` the document
/// supplied for the selected `test/families` model instead of the default.
fn concrete_protocol_refinement_with_family(
    base: Value,
    step_rows: ProtocolStepRows,
    clause_owner: ProtocolClauseOwner,
    mut document: Value,
    extra_model_nodes: Vec<Value>,
    family: Option<Value>,
) -> (Value, CheckedPackageEvidence) {
    let (machine, _) = machine_package();
    let mut model = machine["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "state_machine")
        .expect("state machine")
        .clone();
    document["constructs"][0]["construct"]["meaning"] =
        json!("filament.meaning.model.object-type/v1");
    // The concrete refinement's selected root is an object with no operation
    // classes. The complete state-machine members belong to machine_package.
    document["types"][0]["operations"] = json!([]);
    document["types"][0]
        .as_object_mut()
        .expect("model type")
        .remove("states");
    document["types"][0]
        .as_object_mut()
        .expect("model type")
        .remove("transitions");
    model["semantic_form"] = json!("object_type");
    let model_key = crate::support::checked_package::structural_id(
        MODEL_IDENTITY,
        vec![json!("model"), json!("object_type"), json!(MODEL_NODE)],
        0,
    );
    model["node_id"] = model_key.clone();
    model["semantic_type"] = model_key;
    let mut package = base;
    select_model(&mut package, MODEL_IDENTITY);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(model.clone());
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend(extra_model_nodes);
    if matches!(clause_owner, ProtocolClauseOwner::SelectedModel) {
        let over = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["semantic_form"] == "protocol_clause")
            .expect("protocol clause")["body"]["arguments"][0]["value"]["target"]
            .clone();
        let reference_body = json!({"term": "aggregate", "members": [
            {"term": "reference", "target": model["node_id"]}
        ]});
        let reference = node_id(&crate::support::checked_package::structural_key(
            "composite_type",
            "reference",
            None,
            &reference_body,
        ));
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(json!({
                "node_id": reference, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "composite_type", "semantic_form": "reference",
                "semantic_type": reference, "dependencies": [model["node_id"]],
                "occurrences": [{"role": "type", "ordinal": 0}],
                "body": reference_body,
            }));
        let over_position = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["node_id"] == over)
            .expect("over parameter");
        package["semantic_graph"]["nodes"][over_position]["semantic_type"] = reference.clone();
        crate::support::checked_package::reassign_node_id(
            &mut package,
            &over,
            &node_id("fixture/refinement/object-over-parameter"),
        );
        let finish = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| {
                node["node_tag"] == "protocol" && node["semantic_form"] == "obligation"
            })
            .expect("finish");
        package["semantic_graph"]["nodes"][finish]["body"]["arguments"][1]["value"] = json!({
            "term": "literal", "type": node_id(&crate::support::checked_package::family_key("aaaa")),
            "value_kind": "boolean", "value": true
        });
        let clauses: Vec<usize> = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .enumerate()
            .filter(|(_, node)| node["semantic_form"] == "protocol_clause")
            .map(|(position, _)| position)
            .collect();
        for position in clauses {
            let unowned = package["semantic_graph"]["nodes"][position]["node_id"].clone();
            let mut owned = unowned.clone();
            owned["path"]
                .as_array_mut()
                .expect("protocol clause path")
                .push(model["node_id"].clone());
            crate::support::checked_package::reassign_node_id(&mut package, &unowned, &owned);
            let clause = &mut package["semantic_graph"]["nodes"][position];
            clause["owner_model"] = model["node_id"].clone();
            clause["dependencies"]
                .as_array_mut()
                .expect("dependencies")
                .push(model["node_id"].clone());
            clause["dependencies"]
                .as_array_mut()
                .expect("dependencies")
                .sort_by_key(structural_fixture_id);
        }
    }
    settle(&mut package);

    let finish = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "protocol" && node["semantic_form"] == "obligation")
        .expect("declared finish")["node_id"]
        .clone();
    let profiles = package["lock"]["profile_selections"].clone();
    if matches!(step_rows, ProtocolStepRows::Declared) {
        one_step_refinement_with_step(
            &mut package,
            json!({
                "source_class": "finish OrderFlow::Closed", "source_node": finish,
                "target": {"kind": "stutter"}
            }),
        );
    } else {
        row_empty_refinement(&mut package);
    }
    let infinite = package["lock"]["profile_selections"][0].clone();
    package["lock"]["profile_selections"] = profiles;
    package["lock"]["profile_selections"]
        .as_array_mut()
        .expect("profile selections")
        .push(infinite);
    refresh_identity(&mut package);
    let evidence = match family {
        None => evidence_with_document(&package, MODEL_IDENTITY, &document),
        Some(family) => {
            let mut evidence = CheckedPackageEvidence::new();
            for selected in crate::support::checked_package::selected_model_identities(&package) {
                let supplied = if selected == MODEL_IDENTITY {
                    document.clone()
                } else if selected == FAMILY_MODEL_IDENTITY {
                    family.clone()
                } else {
                    crate::support::checked_package::domain_package_document(
                        &selected,
                        "1",
                        Vec::new(),
                    )
                };
                evidence
                    .insert_domain_package_document(selected, canonical(&supplied))
                    .expect("domain evidence declarations agree on exact bytes");
            }
            evidence.support_feature(crate::support::checked_package::COMPLETE_VALUE_FEATURE);
            evidence
        }
    };
    (package, evidence)
}

fn make_step_owner_proof_ineligible(package: &mut Value) {
    let node = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .last_mut()
        .expect("refinement");
    let old_id = node["node_id"].clone();
    node["body"]["steps"][0]["target"] = json!({"kind":"any"});
    node["occurrences"]
        .as_array_mut()
        .expect("occurrences")
        .retain(|entry| entry["role"] == "declaration");
    let source_map = package["source_map"].as_array_mut().expect("source map");
    source_map.retain(|entry| entry["node_id"] != old_id || entry["role"] == "declaration");
    refresh_identity(package);
}

#[trace("FR-061-AC-2")]
#[test]
fn refinement_class_catalog_entries_are_closed() {
    let (mut package, evidence) = machine_package();
    row_empty_refinement(&mut package);
    let refinement = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    let base = package.clone();
    for (entry, code, member) in [
        (
            json!({"class":"memory flush","memory_model":"tso","node":base["semantic_graph"]["nodes"][refinement]["semantic_type"]}),
            CheckedPackageRefusalCode::MalformedWire,
            "/node",
        ),
        (
            json!({"class":"memory flush","memory_model":"unknown"}),
            CheckedPackageRefusalCode::MalformedWire,
            "/memory_model",
        ),
        (
            json!({"class":"finish P::end","node":base["semantic_graph"]["nodes"][refinement]["semantic_type"]}),
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            "",
        ),
    ] {
        package = base.clone();
        package["semantic_graph"]["nodes"][refinement]["body"]["class_catalog"] =
            json!({"concrete":[entry],"abstract":[]});
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
            panic!("malformed catalog entry admitted");
        };
        assert_eq!(refusal.code, code);
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(
                format!("/semantic_graph/nodes/{refinement}/body/class_catalog/concrete/0{member}")
                    .as_str()
            )
        );
    }
}

#[trace("FR-061-AC-2")]
#[test]
fn refinement_open_argument_has_one_closed_spelling() {
    let (mut package, evidence) = machine_package();
    one_step_refinement(&mut package);
    let refinement = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    package["semantic_graph"]["nodes"][refinement]["body"]["steps"][0]["target"] =
        json!({"kind":"protocol_step","class":"memory flush","arguments":[{"term":"open"}]});
    package["semantic_graph"]["nodes"][refinement]["body"]["steps"][0]["target"]["arguments"][0]
        ["term"] = json!("other");
    refresh_identity(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
        panic!("non-open argument spelling admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(
            format!("/semantic_graph/nodes/{refinement}/body/steps/0/target/arguments/0").as_str()
        )
    );
}

#[trace("FR-061-AC-9")]
#[test]
fn refinement_class_catalog_body_edit_keeps_structural_id_and_refuses_invalid_catalog() {
    let (mut package, evidence) = machine_package();
    row_empty_refinement(&mut package);
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    let original_id = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    assert_eq!(original_id["path"], json!(["relation/refinement"]));
    package["semantic_graph"]["nodes"][position]["body"]["class_catalog"] =
        json!({"concrete":[],"abstract":[]});
    settle_refinement(&mut package, position);
    assert_eq!(
        package["semantic_graph"]["nodes"][position]["node_id"],
        original_id
    );
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
        panic!("catalog with no selected memory rows admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog").as_str()),
    );
}

#[trace("FR-061-AC-9")]
#[test]
fn refinement_step_regions_bind_generated_occurrences_before_row_join() {
    let (mut package, evidence) = machine_package();
    one_step_refinement(&mut package);
    let result = read(&package, &evidence);
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("unbacked memory class must not admit");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    let refinement = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{refinement}/body/class_catalog").as_str())
    );
    let bytes = writer_bytes(&package);
    assert_eq!(bytes, canonical_indexed(&package));
    let mut wrong = package.clone();
    wrong["refinement_step_rows"][0]["region"]["start"] = json!(30);
    let at = wrong["source_map"]
        .as_array()
        .expect("source map")
        .iter()
        .position(|entry| {
            entry["node_id"] == wrong["refinement_step_rows"][0]["node_id"]
                && entry["role"] == "generated"
                && entry["ordinal"] == 1
        })
        .expect("generated step");
    invalid_value_at(read(&wrong, &evidence), &format!("/source_map/{at}"));
}

#[trace("TC-062", "FR-061-AC-8")]
#[test]
fn refinement_occurrences_follow_proof_eligibility_and_step_count() {
    let (mut empty, empty_evidence) = machine_package();
    row_empty_refinement(&mut empty);
    let (one, one_evidence, one_position) = catalog_free_operation_package("object_type");
    let (mut two, two_evidence, two_position) = catalog_free_operation_package("state_machine");
    let source_anchor = two["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "operation_anchor")
        .expect("first anchor")
        .clone();
    let first_id = source_anchor["node_id"].clone();
    let mut first_reassigned = first_id.clone();
    first_reassigned["ordinal"] = json!(1);
    crate::support::checked_package::reassign_node_id(&mut two, &first_id, &first_reassigned);
    let mut second_anchor = source_anchor.clone();
    second_anchor["body"]["members"][1]["value"]["value"] = json!("toggleAgain");
    let again = format!(
        "{}::toggleAgain",
        declared_type_name(
            &two,
            &source_anchor["body"]["members"][0]["value"]["target"]
        )
    );
    let second_id = second_anchor["node_id"].clone();
    two["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(second_anchor);
    let source = two["lock"]["sources"][0].clone();
    two["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(json!({
            "node_id":second_id,"role":"anchor","ordinal":0,
            "regions":[{"source":source,"start":10,"end":11}]
        }));
    append_catalog_free_step(&mut two, two_position, &again);
    let node = &mut two["semantic_graph"]["nodes"][two_position];
    node["body"]["steps"][1]["source_node"] = second_id.clone();
    let dependencies = node["dependencies"].as_array_mut().expect("dependencies");
    dependencies.push(second_id);
    dependencies.sort_by(node_id_order);
    node["body"]["steps"]
        .as_array_mut()
        .expect("steps")
        .reverse();
    assert_eq!(node["body"]["steps"][0]["source_class"], again.as_str());
    assert!(node["body"]["steps"][1]["source_class"]
        .as_str()
        .is_some_and(|class| class.ends_with("::toggle")));
    settle_refinement(&mut two, two_position);
    two["refinement_step_rows"][0]["region"]["start"] = json!(33);
    two["refinement_step_rows"][0]["region"]["end"] = json!(34);
    let id = two["semantic_graph"]["nodes"][two_position]["node_id"].clone();
    for entry in two["source_map"].as_array_mut().expect("source map") {
        if entry["node_id"] == id && entry["role"] == "generated" && entry["ordinal"] == 1 {
            entry["regions"][0]["start"] = json!(33);
            entry["regions"][0]["end"] = json!(34);
        }
    }
    refresh_identity(&mut two);
    for (package, evidence, position, generated) in [
        (
            &empty,
            &empty_evidence,
            empty["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes")
                .len()
                - 1,
            1,
        ),
        (&one, &one_evidence, one_position, 2),
        (&two, &two_evidence, two_position, 3),
    ] {
        let CheckedPackageV2ReadResult::Admitted(admitted) = read(package, evidence) else {
            panic!(
                "proof-eligible refinement refused: {:?}; steps={}",
                read(package, evidence),
                package["semantic_graph"]["nodes"][position]["body"]["steps"]
            );
        };
        let owner = &admitted.resolved_graph().nodes[position];
        assert_eq!(
            admitted.graph().node_count(),
            package["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes")
                .len(),
            "reader must retain generated occurrences on the owner"
        );
        let occurrences: Vec<_> = admitted
            .source_map()
            .iter()
            .filter(|entry| entry.node_id == owner.node_id)
            .map(|entry| (entry.role.clone(), entry.ordinal))
            .collect();
        let mut expected = vec![(CheckedOccurrenceRole::Declaration, 0)];
        expected.extend((0..generated).map(|ordinal| (CheckedOccurrenceRole::Generated, ordinal)));
        assert_eq!(occurrences, expected);
        assert_eq!(owner.occurrences.len(), expected.len());
    }
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&two, &two_evidence) else {
        panic!("permuted proof-eligible steps refused");
    };
    let key: filament_contract_model::CheckedNodeId =
        serde_json::from_value(id).expect("refinement id");
    let Some(CheckedTerm::Refinement { steps, .. }) = admitted.term(&key) else {
        panic!("permuted refinement missing");
    };
    assert_eq!(
        serde_json::to_value(steps).expect("typed steps"),
        indexed_package(&two)["semantic_graph"]["nodes"][two_position]["body"]["steps"]
    );
    let regions = admitted.refinement_step_rows().expect("step regions");
    assert_eq!(regions.len(), 2);
    assert_eq!(regions[0].ordinal, 0);
    assert_eq!(regions[0].region.start, 33);
    assert_eq!(regions[1].ordinal, 1);
    assert_eq!(regions[1].region.start, 31);
    for (ordinal, start) in [(1, 33), (2, 31)] {
        let generated = admitted
            .source_map()
            .iter()
            .find(|entry| {
                entry.node_id == key
                    && entry.role == CheckedOccurrenceRole::Generated
                    && entry.ordinal == ordinal
            })
            .expect("step occurrence");
        assert_eq!(generated.regions[0].start, start);
    }
    let encoded = writer_bytes(&two);
    let CheckedPackageV2ReadResult::Admitted(reread) =
        crate::read_and_account(&encoded, CheckedPackageReadLimits::bounded(), &two_evidence)
    else {
        panic!("written proof-eligible steps refused");
    };
    assert_eq!(
        serde_json::to_value(reread.term(&key)).expect("reread steps"),
        indexed_package(&two)["semantic_graph"]["nodes"][two_position]["body"]
    );

    let (mut any, any_evidence, position) = catalog_free_operation_package("object_type");
    let owner = &mut any["semantic_graph"]["nodes"][position];
    owner["body"]["steps"][0]["target"] = json!({"kind":"any"});
    settle_refinement(&mut any, position);
    let id = any["semantic_graph"]["nodes"][position]["node_id"].clone();
    any["semantic_graph"]["nodes"][position]["occurrences"] =
        json!([{"role":"declaration","ordinal":0}]);
    any["source_map"]
        .as_array_mut()
        .expect("source map")
        .retain(|entry| entry["node_id"] != id || entry["role"] == "declaration");
    refresh_identity(&mut any);
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&any, &any_evidence) else {
        panic!(
            "any-target refinement refused: {:?}",
            read(&any, &any_evidence)
        );
    };
    assert_eq!(
        admitted.resolved_graph().nodes[position].occurrences.len(),
        1
    );
    let mut extra_generated = any.clone();
    let source = extra_generated["lock"]["sources"][0].clone();
    extra_generated["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(json!({
            "node_id":id,"role":"generated","ordinal":0,
            "regions":[{"source":source,"start":20,"end":30}]
        }));
    let at = extra_generated["source_map"]
        .as_array()
        .expect("source map")
        .len()
        - 1;
    invalid_value_at(
        read(&extra_generated, &any_evidence),
        &format!("/source_map/{at}"),
    );
    assert_eq!(
        admitted
            .source_map()
            .iter()
            .filter(|entry| entry.node_id
                == admitted
                    .document_held_id(position)
                    .expect("graph node")
                    .clone())
            .count(),
        1
    );

    let (hidden, hidden_evidence, position) =
        catalog_free_operation_package_with_inheritance("object_type", true);
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&hidden, &hidden_evidence) else {
        panic!(
            "hidden-field refinement refused: {:?}",
            read(&hidden, &hidden_evidence)
        );
    };
    assert_eq!(
        admitted.resolved_graph().nodes[position].occurrences.len(),
        1
    );

    let (mut history, history_evidence, position) = catalog_free_operation_package("object_type");
    let nodes = history["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let object = nodes
        .iter()
        .find(|node| node["semantic_form"] == "object_type")
        .expect("concrete object")["node_id"]
        .clone();
    let text_type = nodes
        .iter()
        .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == "text")
        .expect("text type")["node_id"]
        .clone();
    let owner = &mut history["semantic_graph"]["nodes"][position];
    owner["body"]["histories"] = json!([{
        "concrete_type":object,"name":"past","type":text_type,
        "initial":{"term":"literal","type":text_type,"value_kind":"text","value":"old"},
        "updates":[]
    }]);
    let dependencies = owner["dependencies"].as_array_mut().expect("dependencies");
    dependencies.extend([object, text_type]);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut history, position);
    let id = history["semantic_graph"]["nodes"][position]["node_id"].clone();
    history["semantic_graph"]["nodes"][position]["occurrences"] =
        json!([{"role":"declaration","ordinal":0}]);
    history["source_map"]
        .as_array_mut()
        .expect("source map")
        .retain(|entry| entry["node_id"] != id || entry["role"] == "declaration");
    refresh_identity(&mut history);
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&history, &history_evidence) else {
        panic!(
            "history refinement refused: {:?}",
            read(&history, &history_evidence)
        );
    };
    assert_eq!(
        admitted.resolved_graph().nodes[position].occurrences.len(),
        1
    );
}

#[trace("TC-062", "FR-061-AC-8")]
#[test]
fn refinement_occurrence_entry_defects_and_missing_entry_have_exact_loci() {
    let (baseline, evidence, position) = catalog_free_operation_package("object_type");
    let id = baseline["semantic_graph"]["nodes"][position]["node_id"].clone();
    let generated = baseline["source_map"]
        .as_array()
        .expect("source map")
        .iter()
        .position(|entry| {
            entry["node_id"] == id && entry["role"] == "generated" && entry["ordinal"] == 0
        })
        .expect("initial obligation");
    let mut duplicate = baseline.clone();
    let repeated = duplicate["source_map"][generated].clone();
    duplicate["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(repeated);
    let duplicate_at = duplicate["source_map"]
        .as_array()
        .expect("source map")
        .len()
        - 1;
    invalid_value_at(
        read(&duplicate, &evidence),
        &format!("/source_map/{duplicate_at}"),
    );

    for (role, ordinal) in [("type", 0), ("generated", 2)] {
        let mut extra = baseline.clone();
        let mut entry = extra["source_map"][generated].clone();
        entry["role"] = json!(role);
        entry["ordinal"] = json!(ordinal);
        extra["source_map"]
            .as_array_mut()
            .expect("source map")
            .push(entry);
        let at = extra["source_map"].as_array().expect("source map").len() - 1;
        invalid_value_at(read(&extra, &evidence), &format!("/source_map/{at}"));
    }

    let mut wrong_region = baseline.clone();
    wrong_region["source_map"][generated]["regions"][0]["start"] = json!(21);
    invalid_value_at(
        read(&wrong_region, &evidence),
        &format!("/source_map/{generated}"),
    );

    let mut missing = baseline;
    missing["source_map"]
        .as_array_mut()
        .expect("source map")
        .retain(|entry| {
            !(entry["node_id"] == id && entry["role"] == "generated" && entry["ordinal"] == 1)
        });
    invalid_value_at(read(&missing, &evidence), "/source_map");
}

#[trace("TC-062", "FR-061-AC-8")]
#[test]
fn refinement_occurrence_defects_choose_lower_structural_id_over_graph_order() {
    let (mut package, evidence) = machine_package();
    row_empty_refinement(&mut package);
    let empty_id = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .last()
        .expect("empty refinement")["node_id"]
        .clone();
    let mut higher_id = empty_id.clone();
    higher_id["ordinal"] = json!(1);
    crate::support::checked_package::reassign_node_id(&mut package, &empty_id, &higher_id);
    let (mut stepped, _) = machine_package();
    one_step_refinement(&mut stepped);
    let mut stepped_node = stepped["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .last()
        .expect("step owner")
        .clone();
    // Two refinement nodes of one package may not share a name.
    stepped_node["body"]["name"] = json!("SteppedRefinement");
    let stepped_id = stepped_node["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(stepped_node);
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .extend(
            stepped["source_map"]
                .as_array()
                .expect("stepped source map")
                .iter()
                .filter(|entry| entry["node_id"] == stepped_id)
                .cloned(),
        );
    package["refinement_step_rows"] = stepped["refinement_step_rows"].clone();
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let mut owners: Vec<_> = nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node["semantic_form"] == "refinement")
        .map(|(position, node)| (position, node["node_id"].clone()))
        .collect();
    assert_eq!(owners.len(), 2);
    owners.sort_by(|left, right| node_id_order(&left.1, &right.1));
    let (lower, higher) = (&owners[0].1, &owners[1].1);
    let first = owners[0].0;
    let second = owners[1].0;
    if first < second {
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .swap(first, second);
    }
    let ordered = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    assert_eq!(ordered[first.min(second)]["node_id"], *higher);
    assert_eq!(ordered[first.max(second)]["node_id"], *lower);
    let mut lower_at = None;
    for (entry_index, entry) in package["source_map"]
        .as_array_mut()
        .expect("source map")
        .iter_mut()
        .enumerate()
    {
        if (entry["node_id"] == *lower || entry["node_id"] == *higher)
            && entry["role"] == "generated"
            && entry["ordinal"] == 0
        {
            entry["regions"][0]["start"] = json!(21);
            if entry["node_id"] == *lower {
                lower_at = Some(entry_index);
            }
        }
    }
    refresh_identity(&mut package);
    let at = lower_at.expect("lower owner source map entry");
    invalid_value_at(read(&package, &evidence), &format!("/source_map/{at}"));
}

#[test]
fn refinement_step_row_sidecar_shape_and_order_are_exact() {
    let (mut package, evidence) = machine_package();
    one_step_refinement(&mut package);
    let mut missing = package.clone();
    missing
        .as_object_mut()
        .expect("package")
        .remove("refinement_step_rows");
    invalid_value_at(read(&missing, &evidence), "/refinement_step_rows");

    let mut wrong_owner = package.clone();
    wrong_owner["refinement_step_rows"][0]["node_id"] =
        wrong_owner["semantic_graph"]["nodes"][0]["node_id"].clone();
    invalid_value_at(read(&wrong_owner, &evidence), "/refinement_step_rows/0");

    let mut out_of_range = package.clone();
    out_of_range["refinement_step_rows"][0]["ordinal"] = json!(1);
    invalid_value_at(read(&out_of_range, &evidence), "/refinement_step_rows/0");

    let mut duplicate = package.clone();
    let row = duplicate["refinement_step_rows"][0].clone();
    duplicate["refinement_step_rows"]
        .as_array_mut()
        .expect("rows")
        .push(row);
    invalid_value_at(read(&duplicate, &evidence), "/refinement_step_rows/1");

    let (mut empty, evidence) = machine_package();
    row_empty_refinement(&mut empty);
    empty["refinement_step_rows"] = json!([]);
    invalid_value_at(read(&empty, &evidence), "/refinement_step_rows");
}

#[test]
fn refinement_ineligible_step_owner_still_checks_sidecar_region() {
    let (mut package, evidence) = machine_package();
    one_step_refinement(&mut package);
    make_step_owner_proof_ineligible(&mut package);
    assert!(package["source_map"]
        .as_array()
        .expect("source map")
        .iter()
        .all(|entry| {
            entry["node_id"] != package["refinement_step_rows"][0]["node_id"]
                || entry["role"] == "declaration"
        }));

    let mut empty_interval = package.clone();
    empty_interval["refinement_step_rows"][0]["region"]["end"] =
        empty_interval["refinement_step_rows"][0]["region"]["start"].clone();
    invalid_value_at(
        read(&empty_interval, &evidence),
        "/refinement_step_rows/0/region",
    );

    let mut unlocked = package;
    unlocked["refinement_step_rows"][0]["region"]["source"]["identity"] = json!("test/unlocked");
    invalid_value_at(
        read(&unlocked, &evidence),
        "/refinement_step_rows/0/region/source",
    );
}

#[trace("FR-061-AC-9")]
#[test]
fn refinement_source_map_precedes_invalid_refinement_profile() {
    let (mut package, evidence) = machine_package();
    row_empty_refinement(&mut package);
    let refinement = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .last()
        .expect("refinement")["node_id"]
        .clone();
    let node = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .last_mut()
        .expect("refinement");
    node["body"]["profile"]["identity"] = json!("filament.temporal.other/v1");
    settle_refinement(&mut package, 0);
    let CheckedPackageV2ReadResult::Refused(profile) = read(&package, &evidence) else {
        panic!("unselected refinement profile admitted");
    };
    assert_eq!(
        profile.code,
        CheckedPackageRefusalCode::InvalidModelBinding,
        "{profile:?}"
    );
    assert_eq!(
        profile.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(
            format!(
                "/semantic_graph/nodes/{}/body/profile",
                package["semantic_graph"]["nodes"]
                    .as_array()
                    .expect("nodes")
                    .len()
                    - 1
            )
            .as_str()
        ),
        "{profile:?}",
    );

    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .retain(|entry| !(entry["node_id"] == refinement && entry["role"] == "generated"));
    invalid_value_at(read(&package, &evidence), "/source_map");
}

#[test]
fn refinement_selected_state_machine_owner_is_admitted() {
    let (package, evidence) = machine_package();
    let result = read(&package, &evidence);
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "{result:?}"
    );
}

#[test]
fn refinement_row_empty_model_refinement_is_admitted() {
    let (mut package, evidence) = machine_package();
    row_empty_refinement(&mut package);
    let result = read(&package, &evidence);
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "{result:?}"
    );
    let bytes = writer_bytes(&package);
    assert_eq!(bytes, canonical_indexed(&package));
    assert!(matches!(
        crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), &evidence),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

#[trace("TC-233", "FR-065-AC-6")]
#[test]
fn refinement_headers_require_selected_roots_not_state_machine_declarations() {
    let (mut package, evidence) = machine_package();
    row_empty_refinement(&mut package);
    let position = package["semantic_graph"]["nodes"].as_array().unwrap().len() - 1;
    let state_machine = package["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["semantic_form"] == "state_machine")
        .expect("selected declaration")["node_id"]
        .clone();

    let mut concrete_declaration = package.clone();
    concrete_declaration["semantic_graph"]["nodes"][position]["semantic_type"] =
        state_machine.clone();
    settle_refinement(&mut concrete_declaration, position);
    refresh_identity(&mut concrete_declaration);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&concrete_declaration, &evidence)
    else {
        panic!("state-machine concrete header admitted");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/semantic_type").as_str())
    );

    let mut abstract_declaration = package;
    abstract_declaration["semantic_graph"]["nodes"][position]["body"]["abstract"] =
        state_machine.clone();
    abstract_declaration["semantic_graph"]["nodes"][position]["dependencies"] =
        json!([state_machine]);
    settle_refinement(&mut abstract_declaration, position);
    refresh_identity(&mut abstract_declaration);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&abstract_declaration, &evidence)
    else {
        panic!("state-machine abstract header admitted");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/abstract").as_str())
    );
}

#[trace("TC-233", "FR-065-AC-6", "FR-038-AC-379")]
#[test]
fn refinement_external_abstract_resolves_only_the_directly_selected_package_root() {
    let (mut dependency_wire, dependency_evidence) = machine_package();
    name_dependency_fixture(&mut dependency_wire, "test/abstract");
    let dependency = match read(&dependency_wire, &dependency_evidence) {
        CheckedPackageV2ReadResult::Admitted(package) => *package,
        other => panic!("dependency package refused: {other:?}"),
    };
    let dependency_root = dependency_wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "model_root")
        .expect("dependency root")["node_id"]
        .clone();
    let dependency_declaration = dependency_wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "state_machine")
        .expect("dependency declaration")["node_id"]
        .clone();
    let (mut package, mut evidence) = machine_package();
    package["lock"]["dependency_selections"] = json!([{
        "identity": "test/abstract",
    }]);
    evidence
        .insert_dependency_package("test/abstract", dependency)
        .expect("direct dependency evidence");
    row_empty_refinement(&mut package);
    let position = package["semantic_graph"]["nodes"].as_array().unwrap().len() - 1;
    let external = json!({
        "package": "test/abstract", "node": dependency_root,
    });
    package["semantic_graph"]["nodes"][position]["body"]["abstract"] = external.clone();
    package["semantic_graph"]["nodes"][position]["dependencies"] = json!([]);
    settle_refinement(&mut package, position);
    refresh_identity(&mut package);
    assert!(matches!(
        read(&package, &evidence),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    // This index exists in the importing graph (which also has a refinement
    // node) but not in the selected dependency graph. The external key's
    // outer package, rather than the containing document, sets its bounds.
    let dependency_count = dependency_wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("dependency nodes")
        .len();
    assert!(
        package["semantic_graph"]["nodes"]
            .as_array()
            .expect("importer nodes")
            .len()
            > dependency_count
    );
    let mut wrong_graph = package.clone();
    let path = wrong_graph["semantic_graph"]["nodes"][position]["body"]["abstract"]["node"]["path"]
        .as_array_mut()
        .expect("external root path");
    let segment = path.len();
    path.push(json!({"node": dependency_count}));
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_graph, &evidence) else {
        panic!("external key resolved against the importing graph");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(
            format!("/semantic_graph/nodes/{position}/body/abstract/node/path/{segment}/node")
                .as_str()
        )
    );

    let mut declaration = package.clone();
    declaration["semantic_graph"]["nodes"][position]["body"]["abstract"]["node"] =
        dependency_declaration;
    settle_refinement(&mut declaration, position);
    refresh_identity(&mut declaration);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&declaration, &evidence) else {
        panic!("external state-machine declaration admitted");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/abstract").as_str())
    );

    let mut unselected = package;
    unselected["lock"]["dependency_selections"] = json!([]);
    refresh_identity(&mut unselected);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&unselected, &evidence) else {
        panic!("unselected dependency root admitted");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MissingSelection)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/abstract/package").as_str())
    );
}

#[trace("TC-048")]
#[test]
fn refinement_catalog_presence_precedes_declaration_backed_step_joins() {
    let (mut package, evidence) = concrete_protocol_refinement(
        ProtocolStepRows::Declared,
        ProtocolClauseOwner::SelectedModel,
    );
    let refinement = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    let catalog_at = format!("/semantic_graph/nodes/{refinement}/body/class_catalog");
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
        panic!("concrete protocol with no catalog must refuse");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(catalog_at.as_str())
    );

    let declared =
        package["semantic_graph"]["nodes"][refinement]["body"]["steps"][0]["source_node"].clone();
    package["semantic_graph"]["nodes"][refinement]["body"]["class_catalog"] = json!({
        "concrete": [{"class": "finish Other::Closed", "node": declared, "binder_types": []}],
        "abstract": []
    });
    settle_refinement(&mut package, refinement);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
        panic!("declaration-backed row without its catalog class must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{refinement}/body/steps/0/source_class").as_str())
    );

    // The class resolves (`Machine::toggle`), so a wrong-kind `source_node`
    // (the model-owner node) is reached and refuses at `source_node`.
    let (mut nonprotocol, evidence, position) = catalog_free_operation_package("state_machine");
    let model = nonprotocol["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "state_machine")
        .expect("state machine")["node_id"]
        .clone();
    set_catalog_free_source(&mut nonprotocol, position, Some(model));
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&nonprotocol, &evidence) else {
        panic!("non-protocol row with a wrong-kind source must refuse at the row");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/steps/0/source_node").as_str())
    );

    let (mut model_only, evidence) = machine_package();
    row_empty_refinement(&mut model_only);
    assert!(matches!(
        read(&model_only, &evidence),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    let position = model_only["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    model_only["semantic_graph"]["nodes"][position]["body"]["class_catalog"] =
        json!({"concrete": [], "abstract": []});
    settle_refinement(&mut model_only, position);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&model_only, &evidence) else {
        panic!("model-only refinement with a catalog must refuse");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        "{refusal:?}"
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog").as_str())
    );
}

#[trace("TC-062", "FR-061-AC-16")]
#[test]
fn refinement_catalog_present_step_refuses_wrong_row_source_node() {
    let (mut package, evidence) = concrete_protocol_refinement(
        ProtocolStepRows::Declared,
        ProtocolClauseOwner::SelectedModel,
    );
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let finish = nodes
        .iter()
        .find(|node| node["node_tag"] == "protocol" && node["semantic_form"] == "obligation")
        .expect("finish obligation")["node_id"]
        .clone();
    let binder = node_id(&crate::support::checked_package::family_key("aaaa"));
    let position = set_concrete_catalog(
        &mut package,
        vec![json!({
            "class":"Example::OrderFlow::Closed", "node":finish, "binder_types":[binder]
        })],
    );
    package["semantic_graph"]["nodes"][position]["body"]["steps"][0]["source_class"] =
        json!("Example::OrderFlow::Closed");
    settle_refinement(&mut package, position);
    let baseline = read(&package, &evidence);
    assert!(
        matches!(baseline, CheckedPackageV2ReadResult::Admitted(_)),
        "{baseline:?}"
    );

    let wrong = package["semantic_graph"]["nodes"][position]["semantic_type"].clone();
    package["semantic_graph"]["nodes"][position]["body"]["steps"][0]["source_node"] = wrong;
    settle_refinement(&mut package, position);
    assert_step_refusal(
        read(&package, &evidence),
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        &format!("/semantic_graph/nodes/{position}/body/steps/0/source_node"),
    );
}

#[trace("TC-062", "FR-061-AC-16")]
#[test]
fn refinement_catalog_present_step_requires_a_concrete_class() {
    let (mut package, evidence) = concrete_protocol_refinement(
        ProtocolStepRows::Declared,
        ProtocolClauseOwner::SelectedModel,
    );
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let finish = nodes
        .iter()
        .find(|node| node["node_tag"] == "protocol" && node["semantic_form"] == "obligation")
        .expect("finish obligation")["node_id"]
        .clone();
    let binder = node_id(&crate::support::checked_package::family_key("aaaa"));
    let position = set_concrete_catalog(
        &mut package,
        vec![json!({
            "class":"Example::OrderFlow::Closed", "node":finish, "binder_types":[binder]
        })],
    );
    package["semantic_graph"]["nodes"][position]["body"]["steps"][0]["source_class"] =
        json!("Other::Missing");
    settle_refinement(&mut package, position);
    assert_step_refusal(
        read(&package, &evidence),
        CheckedPackageRefusalCode::MissingDeclaration,
        Some(CheckedPackageRefusalCause::MissingName),
        &format!("/semantic_graph/nodes/{position}/body/steps/0/source_class"),
    );
}

/// Trace: FR-064-AC-4
#[trace("TC-048")]
#[test]
fn refinement_step_defect_precedes_wrong_protocol_clause_owner() {
    let (mut package, evidence) = concrete_protocol_refinement(
        ProtocolStepRows::Declared,
        ProtocolClauseOwner::SelectedModel,
    );
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let finish = nodes
        .iter()
        .find(|node| node["node_tag"] == "protocol" && node["semantic_form"] == "obligation")
        .expect("finish")["node_id"]
        .clone();
    let binder_type = node_id(&crate::support::checked_package::family_key("aaaa"));
    let refinement = set_concrete_catalog(
        &mut package,
        vec![json!({
            "class": "Example::OrderFlow::Closed", "node": finish,
            "binder_types": [binder_type]
        })],
    );
    package["semantic_graph"]["nodes"][refinement]["body"]["steps"][0]["source_class"] =
        json!("Example::OrderFlow::Closed");
    settle_refinement(&mut package, refinement);
    let baseline = read(&package, &evidence);
    assert!(
        matches!(baseline, CheckedPackageV2ReadResult::Admitted(_)),
        "{baseline:?}"
    );

    let clause = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["semantic_form"] == "protocol_clause")
        .expect("clause");
    let previous_owner = package["semantic_graph"]["nodes"][clause]["owner_model"].clone();
    let wrong_owner = node_id(&crate::support::checked_package::family_key("2020"));
    let clause_node = &mut package["semantic_graph"]["nodes"][clause];
    clause_node["owner_model"] = wrong_owner.clone();
    let dependencies = clause_node["dependencies"]
        .as_array_mut()
        .expect("dependencies");
    dependencies.retain(|id| id != &previous_owner);
    dependencies.push(wrong_owner);
    dependencies.sort_by(node_id_order);
    refresh_identity(&mut package);
    let CheckedPackageV2ReadResult::Refused(wrong_owner_refusal) = read(&package, &evidence) else {
        panic!("wrong-kind clause owner must refuse on its own");
    };
    assert_eq!(
        wrong_owner_refusal.code,
        CheckedPackageRefusalCode::InvalidModelBinding
    );
    assert_eq!(
        wrong_owner_refusal.loci[0]
            .path
            .as_ref()
            .map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{clause}/owner_model").as_str())
    );

    package["semantic_graph"]["nodes"][refinement]["body"]["steps"][0]["source_class"] =
        json!("Other::Closed");
    settle_refinement(&mut package, refinement);

    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
        panic!("refinement step defect must precede wrong clause owner");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::MissingDeclaration,
        "{refusal:?}"
    );
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{refinement}/body/steps/0/source_class").as_str())
    );
}

#[trace("TC-048", "FR-064-AC-5")]
#[test]
fn refinement_catalog_presence_uses_clause_owner_without_step_rows() {
    let (owned, evidence) =
        concrete_protocol_refinement(ProtocolStepRows::Empty, ProtocolClauseOwner::SelectedModel);
    let position = owned["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    let catalog_at = format!("/semantic_graph/nodes/{position}/body/class_catalog");
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&owned, &evidence) else {
        panic!("same-model clause without a named step still needs a catalog");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(catalog_at.as_str())
    );

    let (mut foreign, evidence) =
        concrete_protocol_refinement(ProtocolStepRows::Empty, ProtocolClauseOwner::OtherModel);
    assert!(
        foreign["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .filter(|node| node["semantic_form"] == "protocol_clause")
            .all(|node| node.get("owner_model").is_none()),
        "ownerless clauses do not contribute to refinement catalogs"
    );
    let result = read(&foreign, &evidence);
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "{result:?}"
    );
    let position = foreign["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    foreign["semantic_graph"]["nodes"][position]["body"]["class_catalog"] =
        json!({"concrete": [], "abstract": []});
    settle_refinement(&mut foreign, position);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&foreign, &evidence) else {
        panic!("catalog without same-model classes must refuse");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog").as_str())
    );

    let (foreign_row, evidence) =
        concrete_protocol_refinement(ProtocolStepRows::Declared, ProtocolClauseOwner::OtherModel);
    let position = foreign_row["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&foreign_row, &evidence) else {
        panic!("foreign protocol row must refuse at its class");
    };
    // FR-375: a catalog-free class resolves among declared operations first.
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/steps/0/source_class").as_str())
    );
}

/// Trace: FR-038-AC-325, FR-064-AC-2, FR-064-AC-5
/// Provenance: IR-1053 catalog graph join.
#[test]
fn refinement_catalog_joins_owned_finish_without_a_step_row() {
    let original = v2_all_families();
    let original_clause = original["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "protocol_clause")
        .expect("original clause");
    let (mut package, evidence) =
        concrete_protocol_refinement(ProtocolStepRows::Empty, ProtocolClauseOwner::SelectedModel);
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let object_b = nodes
        .iter()
        .find(|node| {
            node["semantic_form"] == "object_type" && node["owner"]["identity"] == MODEL_IDENTITY
        })
        .expect("second selected object type")["node_id"]
        .clone();
    let clause = nodes
        .iter()
        .find(|node| node["semantic_form"] == "protocol_clause")
        .expect("retargeted clause");
    assert_eq!(clause["owner_model"], object_b);
    assert_ne!(clause["owner_model"], original_clause["owner_model"]);
    let over_parameter_id = &clause["body"]["arguments"][0]["value"]["target"];
    let over_parameter = nodes
        .iter()
        .find(|node| node["node_id"] == *over_parameter_id)
        .expect("object over parameter");
    let over_type = nodes
        .iter()
        .find(|node| node["node_id"] == over_parameter["semantic_type"])
        .expect("object reference type");
    assert_eq!(over_type["semantic_form"], "reference");
    assert_eq!(over_type["body"]["members"][0]["target"], object_b);
    let clause_key = clause["node_id"].clone();
    // The clause key is the declaration path and the owner operand.
    assert_eq!(
        clause["node_id"],
        json!({
            "package": "test/families",
            "path": ["Example", "OrderFlow", object_b],
            "ordinal": 0
        })
    );
    let concrete_root = nodes
        .iter()
        .find(|node| {
            node["semantic_form"] == "model_root" && node["owner"]["identity"] == MODEL_IDENTITY
        })
        .expect("selected concrete model root")["node_id"]
        .clone();
    assert_eq!(
        nodes.last().expect("refinement")["semantic_type"],
        concrete_root
    );
    let finish = nodes
        .iter()
        .find(|node| node["node_tag"] == "protocol" && node["semantic_form"] == "obligation")
        .expect("finish")["node_id"]
        .clone();
    let binder_type = nodes
        .iter()
        .find(|node| {
            node["node_id"] == node_id(&crate::support::checked_package::family_key("aaaa"))
        })
        .expect("binder type")["node_id"]
        .clone();
    let position = set_concrete_catalog(
        &mut package,
        vec![
            json!({"class": "Example::OrderFlow::Closed", "node": finish, "binder_types": [binder_type]}),
        ],
    );
    assert_eq!(
        package["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["concrete"]
            .as_array()
            .expect("B-owned classes")
            .len(),
        1
    );
    let admitted = read(&package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "{admitted:?}"
    );
    let written = writer_bytes(&package);
    assert_eq!(written, canonical_indexed(&package));
    let written_read =
        crate::read_and_account(&written, CheckedPackageReadLimits::bounded(), &evidence);
    let CheckedPackageV2ReadResult::Admitted(round_trip) = written_read else {
        panic!("typed writer output must read back: {written_read:?}");
    };
    let wire = crate::support::checked_package::wire_form(&indexed_package(&package));
    assert_eq!(
        serde_json::to_value(round_trip.graph()).expect("round-trip graph"),
        wire["semantic_graph"]
    );
    let (clause_position, round_trip_clause) = round_trip
        .graph()
        .nodes()
        .enumerate()
        .find(|(_, node)| node.semantic_form().as_ref() == "protocol_clause")
        .expect("admitted clause");
    let admitted_key = round_trip
        .resolve_node_held(clause_position, &round_trip_clause.node_id)
        .expect("the clause path resolves");
    assert_eq!(admitted_key, structural_fixture_id(&clause_key));
    assert_eq!(
        serde_json::to_value(round_trip_clause.wire_owner_model()).expect("owner edge"),
        object_b
    );
    let round_trip_refinement = round_trip
        .graph()
        .nodes()
        .find(|node| node.semantic_form().as_ref() == "refinement")
        .expect("admitted refinement");
    assert_eq!(
        serde_json::to_value(&round_trip_refinement.node_id).expect("node id"),
        package["semantic_graph"]["nodes"][position]["node_id"]
    );

    let mut omitted = package.clone();
    set_concrete_catalog(&mut omitted, Vec::new());
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&omitted, &evidence) else {
        panic!("omitted owned class admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog").as_str())
    );

    let mut wrong_node = package.clone();
    let control = wrong_node["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "protocol" && node["semantic_form"] == "control")
        .expect("control")["node_id"]
        .clone();
    wrong_node["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["concrete"][0]
        ["node"] = control.clone();
    wrong_node["semantic_graph"]["nodes"][position]["dependencies"] = json!([
        control,
        binder_type,
        wrong_node["semantic_graph"]["nodes"][position]["semantic_type"].clone()
    ]);
    wrong_node["semantic_graph"]["nodes"][position]["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .sort_by(node_id_order);
    settle_refinement(&mut wrong_node, position);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_node, &evidence) else {
        panic!("wrong declaration association admitted");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete/0").as_str())
    );

    let (mut foreign, evidence) =
        concrete_protocol_refinement(ProtocolStepRows::Empty, ProtocolClauseOwner::OtherModel);
    let position = foreign["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    foreign["semantic_graph"]["nodes"][position]["body"]["class_catalog"] = package
        ["semantic_graph"]["nodes"][package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1]["body"]["class_catalog"]
        .clone();
    foreign["semantic_graph"]["nodes"][position]["dependencies"] = package["semantic_graph"]
        ["nodes"][package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1]["dependencies"]
        .clone();
    settle_refinement(&mut foreign, position);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&foreign, &evidence) else {
        panic!("foreign owned class admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete/0").as_str())
    );
}

/// Provenance: IR-874 selected model operation class join.
#[trace("FR-064-AC-5")]
#[test]
fn refinement_catalog_joins_concrete_operation_and_abstract_protocol_without_step_rows() {
    let (document, worker, reference, receiver_type) = operation_model_nodes();
    let worker_key = worker["node_id"].clone();
    let (mut package, evidence) = concrete_protocol_refinement_with_model(
        v2_all_families(),
        ProtocolStepRows::Empty,
        ProtocolClauseOwner::SelectedModel,
        document,
        vec![worker, reference],
    );
    add_model_scalar_type_nodes(&mut package);
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let finish = nodes
        .iter()
        .find(|node| node["body"]["operation"]["member"]["operator"] == "finish")
        .expect("finish")["node_id"]
        .clone();
    let finish_binder = node_id(&crate::support::checked_package::family_key("aaaa"));
    let integer_binder = model_scalar_type_id("integer");
    let boolean_binder = model_scalar_type_id("boolean");
    let entries = vec![
        json!({"class": "Example::OrderFlow::Closed", "node": finish, "binder_types": [finish_binder]}),
        json!({"class": "Worker::run", "node": worker_key, "binder_types": [receiver_type, integer_binder, boolean_binder]}),
    ];
    let position = set_concrete_catalog(&mut package, entries.clone());
    package["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["abstract"] =
        json!([entries[1].clone()]);
    settle_refinement(&mut package, position);
    let admitted = read(&package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "concrete operation class must join through the selected root: {admitted:?}"
    );

    let clause = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "protocol_clause")
        .expect("selected abstract clause")["node_id"]
        .clone();
    let mut abstract_protocol = package.clone();
    let refinement = &mut abstract_protocol["semantic_graph"]["nodes"][position];
    refinement["body"]["protocol"] = clause.clone();
    refinement["body"]["class_catalog"]["abstract"] = json!([entries[0].clone()]);
    let dependencies = refinement["dependencies"]
        .as_array_mut()
        .expect("dependencies");
    dependencies.push(clause);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    settle_refinement(&mut abstract_protocol, position);
    let admitted = read(&abstract_protocol, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "selected abstract protocol and concrete operation must both join: {admitted:?}"
    );

    let mut absent_abstract = abstract_protocol;
    absent_abstract["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["abstract"] =
        json!([]);
    settle_refinement(&mut absent_abstract, position);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&absent_abstract, &evidence) else {
        panic!("selected abstract protocol class omitted from catalog admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/abstract").as_str())
    );

    let mut omitted = package.clone();
    set_concrete_catalog(&mut omitted, vec![entries[0].clone()]);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&omitted, &evidence) else {
        panic!("omitted concrete operation class admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete").as_str())
    );

    let mut wrong_node = package.clone();
    let machine = wrong_node["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["owner"]["node"] == MODEL_NODE)
        .expect("machine")["node_id"]
        .clone();
    let mut wrong_entries = entries.clone();
    wrong_entries[1]["node"] = machine;
    set_concrete_catalog(&mut wrong_node, wrong_entries);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_node, &evidence) else {
        panic!("operation class bound to another model declaration admitted");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete/1").as_str())
    );

    let mut reordered = package.clone();
    let mut wrong_entries = entries.clone();
    wrong_entries[1]["binder_types"] = json!([receiver_type, finish_binder, integer_binder]);
    set_concrete_catalog(&mut reordered, wrong_entries);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&reordered, &evidence) else {
        panic!("reordered operation parameters admitted");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete/1").as_str())
    );

    let mut wrong_binder = package.clone();
    let mut wrong_entries = entries;
    wrong_entries[1]["binder_types"] = wrong_entries[0]["binder_types"].clone();
    set_concrete_catalog(&mut wrong_binder, wrong_entries);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_binder, &evidence) else {
        panic!("operation class bound to another receiver type admitted");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete/1").as_str())
    );
}

/// Trace: FR-038-AC-328
#[trace("TC-048", "FR-038-AC-328")]
#[test]
fn refinement_catalog_reconstructs_abstract_model_operations_without_protocol() {
    let (document, worker, reference, receiver_type) = operation_model_nodes();
    let worker_key = worker["node_id"].clone();
    let (mut package, evidence) = concrete_protocol_refinement_with_model(
        v2_all_families(),
        ProtocolStepRows::Empty,
        ProtocolClauseOwner::SelectedModel,
        document,
        vec![worker, reference],
    );
    add_model_scalar_type_nodes(&mut package);
    let finish = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["body"]["operation"]["member"]["operator"] == "finish")
        .expect("finish")["node_id"]
        .clone();
    let finish_binder = node_id(&crate::support::checked_package::family_key("aaaa"));
    let integer_binder = model_scalar_type_id("integer");
    let boolean_binder = model_scalar_type_id("boolean");
    let operation = json!({
        "class":"Worker::run", "node":worker_key,
        "binder_types":[receiver_type, integer_binder, boolean_binder]
    });
    let refinement = set_concrete_catalog(
        &mut package,
        vec![
            json!({"class":"Example::OrderFlow::Closed", "node":finish, "binder_types":[finish_binder]}),
            operation.clone(),
        ],
    );
    let abstract_model = package["semantic_graph"]["nodes"][refinement]["semantic_type"].clone();
    package["semantic_graph"]["nodes"][refinement]["body"]["abstract"] = abstract_model;
    package["semantic_graph"]["nodes"][refinement]["body"]["class_catalog"]["abstract"] =
        json!([operation]);
    settle_refinement(&mut package, refinement);
    let admitted = read(&package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "{admitted:?}"
    );

    let mut missing = package.clone();
    missing["semantic_graph"]["nodes"][refinement]["body"]["class_catalog"]["abstract"] = json!([]);
    settle_refinement(&mut missing, refinement);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&missing, &evidence) else {
        panic!("omitted abstract operation admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{refinement}/body/class_catalog/abstract").as_str())
    );

    let mut extra = package;
    let foreign = json!({"class":"Worker::other", "node":worker_key,
        "binder_types":[receiver_type, integer_binder, finish_binder]});
    extra["semantic_graph"]["nodes"][refinement]["body"]["class_catalog"]["abstract"] = json!([
        foreign,
        extra["semantic_graph"]["nodes"][refinement]["body"]["class_catalog"]["abstract"][0]
            .clone()
    ]);
    settle_refinement(&mut extra, refinement);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&extra, &evidence) else {
        panic!("extra abstract operation admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{refinement}/body/class_catalog/abstract/0").as_str())
    );
}

/// Trace: FR-038-AC-325, FR-038-AC-330
#[trace("TC-048", "FR-038-AC-325", "FR-038-AC-330")]
#[test]
fn refinement_catalog_includes_compensation_template_end_without_a_step_row() {
    let (mut base, _, _) = crate::checked_package_v2_protocol_body::package_with_present_commit();
    derive_compensation_receiver_id(&mut base);
    let (mut package, evidence) = concrete_protocol_refinement_on(
        base,
        ProtocolStepRows::Empty,
        ProtocolClauseOwner::SelectedModel,
    );
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let by_operator = |operator: &str| {
        nodes
            .iter()
            .find(|node| node["body"]["operation"]["member"]["operator"] == operator)
            .expect("protocol operator")["node_id"]
            .clone()
    };
    let template = by_operator("compensate");
    let finish = by_operator("finish");
    let commit = by_operator("commit");
    let event = by_operator("event");
    let attempt = by_operator("attempt");
    let effect = by_operator("effect");
    let boolean = node_id(&crate::support::checked_package::family_key("aaaa"));
    let anchor = nodes
        .iter()
        .find(|node| node["semantic_form"] == "operation_anchor")
        .expect("operation anchor");
    let context = &anchor["body"]["members"][0]["value"]["target"];
    let receiver = nodes
        .iter()
        .find(|node| {
            node["semantic_form"] == "reference" && node["body"]["members"][0]["target"] == *context
        })
        .expect("receiver type")["node_id"]
        .clone();
    let mut entries = vec![
        json!({"class":"Example::OrderFlow::Undo", "node":template, "binder_types":[receiver]}),
        json!({"class":"Example::OrderFlow::Closed", "node":finish, "binder_types":[boolean]}),
        json!({"class":"Example::OrderFlow::Commit", "node":commit, "binder_types":[boolean]}),
        json!({"class":"Example::OrderFlow::Event", "node":event, "binder_types":[boolean]}),
        json!({"class":"Example::OrderFlow::ForwardAttempt", "node":attempt, "binder_types":[receiver]}),
        json!({"class":"Example::OrderFlow::ForwardEffect", "node":effect, "binder_types":[boolean]}),
        json!({"class":"cend Example::OrderFlow::Undo", "node":template, "binder_types":[]}),
    ];
    entries.sort_by(|left, right| left["class"].as_str().cmp(&right["class"].as_str()));
    let refinement = set_concrete_catalog(&mut package, entries.clone());
    let admitted = read(&package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "{admitted:?}"
    );

    for (class_name, class_index, other_node) in [
        ("Commit", 1, effect.clone()),
        ("ForwardEffect", 4, commit.clone()),
    ] {
        let mut missing = package.clone();
        let mut changed = entries.clone();
        changed.remove(class_index);
        set_concrete_catalog(&mut missing, changed);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&missing, &evidence) else {
            panic!("omitted {class_name} admitted");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidSemanticGraph
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(
                format!("/semantic_graph/nodes/{refinement}/body/class_catalog/concrete").as_str()
            )
        );

        let mut duplicate = package.clone();
        let mut changed = entries.clone();
        changed.insert(class_index + 1, changed[class_index].clone());
        set_concrete_catalog(&mut duplicate, changed);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&duplicate, &evidence) else {
            panic!("duplicate {class_name} admitted");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidSemanticGraph
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(
                format!(
                    "/semantic_graph/nodes/{refinement}/body/class_catalog/concrete/{}",
                    class_index + 1
                )
                .as_str()
            )
        );

        let mut wrong_node = package.clone();
        let mut changed = entries.clone();
        changed[class_index]["node"] = other_node;
        set_concrete_catalog(&mut wrong_node, changed);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_node, &evidence) else {
            panic!("{class_name} associated with another node admitted");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::MalformedDeclaration)
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(
                format!(
                    "/semantic_graph/nodes/{refinement}/body/class_catalog/concrete/{class_index}"
                )
                .as_str()
            )
        );

        let mut wrong_binder = package.clone();
        let mut changed = entries.clone();
        changed[class_index]["binder_types"] = json!([receiver.clone()]);
        set_concrete_catalog(&mut wrong_binder, changed);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_binder, &evidence) else {
            panic!("{class_name} with wrong binder admitted");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::MalformedDeclaration)
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(
                format!(
                    "/semantic_graph/nodes/{refinement}/body/class_catalog/concrete/{class_index}"
                )
                .as_str()
            )
        );
    }

    let mut abstract_package = package.clone();
    let clause = abstract_package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "protocol_clause")
        .expect("clause")["node_id"]
        .clone();
    let owner = &mut abstract_package["semantic_graph"]["nodes"][refinement];
    owner["body"]["protocol"] = clause.clone();
    owner["body"]["class_catalog"]["abstract"] = json!(entries.clone());
    owner["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .push(clause);
    owner["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .sort_by(node_id_order);
    settle_refinement(&mut abstract_package, refinement);
    let admitted = read(&abstract_package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "abstract template catalog must also admit: {admitted:?}"
    );

    let mut missing = package.clone();
    set_concrete_catalog(&mut missing, entries[..6].to_vec());
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&missing, &evidence) else {
        panic!("omitted cend admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{refinement}/body/class_catalog/concrete").as_str())
    );

    let mut wrong_node = package.clone();
    let wrong = wrong_node["semantic_graph"]["nodes"][refinement]["body"]["class_catalog"]
        ["concrete"]
        .as_array()
        .expect("catalog")
        .clone();
    let mut wrong = wrong;
    wrong[6]["node"] = finish;
    set_concrete_catalog(&mut wrong_node, wrong);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_node, &evidence) else {
        panic!("cend on another node admitted");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{refinement}/body/class_catalog/concrete/6").as_str())
    );

    let (mut no_template, no_template_evidence) =
        concrete_protocol_refinement(ProtocolStepRows::Empty, ProtocolClauseOwner::SelectedModel);
    let no_template_finish = no_template["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["body"]["operation"]["member"]["operator"] == "finish")
        .expect("finish")["node_id"]
        .clone();
    let no_template_position = set_concrete_catalog(
        &mut no_template,
        vec![
            json!({"class":"Example::OrderFlow::Closed", "node":no_template_finish,
                "binder_types":[boolean]}),
            json!({"class":"cend Example::OrderFlow::Undo", "node":no_template_finish,
                "binder_types":[]}),
        ],
    );
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&no_template, &no_template_evidence)
    else {
        panic!("cend without a selected template admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(
            format!("/semantic_graph/nodes/{no_template_position}/body/class_catalog/concrete/1")
                .as_str()
        )
    );
}

fn derive_compensation_receiver_id(package: &mut Value) {
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let context = nodes
        .iter()
        .find(|node| node["semantic_form"] == "operation_anchor")
        .expect("operation anchor")["body"]["members"][0]["value"]["target"]
        .clone();
    let old = nodes
        .iter()
        .find(|node| {
            node["semantic_form"] == "reference" && node["body"]["members"][0]["target"] == context
        })
        .expect("receiver reference type")["node_id"]
        .clone();
    let derived = crate::support::checked_package::structural_id(
        FAMILY_MODEL_IDENTITY,
        vec![json!("composite_type"), json!("reference"), context],
        0,
    );
    crate::support::checked_package::reassign_node_id(package, &old, &derived);
}

/// A concrete protocol refinement whose `Event` step is a `recommend` of
/// `withdraw` (parameter `k: Integer`, Integer result) beside an `attempt` of
/// the parameterless `deposit`.
fn recommend_fixture() -> (Value, CheckedPackageEvidence) {
    let (mut base, _, _) = crate::checked_package_v2_protocol_body::package_with_present_commit();
    derive_compensation_receiver_id(&mut base);
    // The reader derives the Integer type's identity structurally.
    let old_integer = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "integer")
        .expect("integer type node")["node_id"]
        .clone();
    crate::support::checked_package::reassign_node_id(
        &mut base,
        &old_integer,
        &crate::support::checked_package::structural_id(
            FAMILY_MODEL_IDENTITY,
            vec![json!("scalar_type"), json!("integer")],
            0,
        ),
    );
    // The `Event` step becomes a `recommend` of the attempt's operation: an
    // attempt cannot change, the compensation template and the effect read it.
    let (anchor, event) = {
        let nodes = base["semantic_graph"]["nodes"].as_array().expect("nodes");
        let attempt = nodes
            .iter()
            .find(|node| node["body"]["operation"]["member"]["operator"] == "attempt")
            .expect("attempt");
        let event = nodes
            .iter()
            .position(|node| node["body"]["operation"]["member"]["operator"] == "event")
            .expect("event");
        (attempt["body"]["arguments"][1].clone(), event)
    };
    // The recommend names `withdraw`, which takes `k: Integer` and returns an
    // Integer; the attempt keeps `deposit`, which takes and returns nothing.
    let mut anchor = anchor;
    let deposit_anchor = anchor["value"]["target"].clone();
    let mut withdraw_anchor = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_id"] == deposit_anchor)
        .expect("deposit anchor")
        .clone();
    let withdraw_id = node_id("fixture/frame/withdraw-anchor");
    withdraw_anchor["node_id"] = withdraw_id.clone();
    withdraw_anchor["body"]["members"][1]["value"]["value"] = json!("withdraw");
    anchor["value"]["target"] = withdraw_id;
    base["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(withdraw_anchor);
    let body = &mut base["semantic_graph"]["nodes"][event]["body"];
    body["operation"]["member"]["operator"] = json!("recommend");
    let arguments = body["arguments"].as_array_mut().expect("arguments");
    arguments[1] = anchor;
    arguments.insert(
        2,
        json!({"term": "binding", "name": "contracts", "value": {"term": "aggregate", "members": []}}),
    );
    settle(&mut base);
    let one = json!({"lower": 1, "upper": 1, "ordered": false, "unique": true});
    let mut family = crate::support::checked_package::family_model_document();
    family["types"][0]["operations"][1]["params"] = json!([{
        "name": "k", "typeRef": "ix://filament/native/Integer", "multiplicity": one, "presence":"required",
    }]);
    family["types"][0]["operations"][1]["returns"] =
        json!({"typeRef": "ix://filament/native/Integer", "multiplicity": one});
    concrete_protocol_refinement_with_family(
        base,
        ProtocolStepRows::Empty,
        ProtocolClauseOwner::SelectedModel,
        model_document(),
        Vec::new(),
        Some(family),
    )
}

/// The identities of the nodes a [`recommend_fixture`] catalog names.
struct RecommendIds {
    template: Value,
    finish: Value,
    commit: Value,
    attempt: Value,
    recommend: Value,
    effect: Value,
    boolean: Value,
    integer: Value,
    receiver: Value,
}

impl RecommendIds {
    fn of(package: &Value) -> Self {
        let nodes = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes");
        let by_operator = |operator: &str| {
            nodes
                .iter()
                .find(|node| node["body"]["operation"]["member"]["operator"] == operator)
                .expect("protocol operator")["node_id"]
                .clone()
        };
        let by_name = |name: &str| {
            nodes
                .iter()
                .find(|node| {
                    node["declaration"]["qualified_name"]
                        .as_array()
                        .is_some_and(|path| path.last().is_some_and(|last| last == name))
                })
                .expect("named protocol node")["node_id"]
                .clone()
        };
        let by_form = |form: &str| {
            nodes
                .iter()
                .find(|node| node["semantic_form"] == form)
                .expect("form")["node_id"]
                .clone()
        };
        let anchor = nodes
            .iter()
            .find(|node| node["semantic_form"] == "operation_anchor")
            .expect("operation anchor");
        let context = &anchor["body"]["members"][0]["value"]["target"];
        let receiver = nodes
            .iter()
            .find(|node| {
                node["semantic_form"] == "reference"
                    && node["body"]["members"][0]["target"] == *context
            })
            .expect("receiver type")["node_id"]
            .clone();
        let boolean_path =
            node_id(&crate::support::checked_package::family_key("aaaa"))["path"].clone();
        let boolean = nodes
            .iter()
            .find(|node| node["node_id"]["path"] == boolean_path)
            .expect("boolean type")["node_id"]
            .clone();
        Self {
            template: by_operator("compensate"),
            finish: by_operator("finish"),
            commit: by_operator("commit"),
            attempt: by_name("ForwardAttempt"),
            recommend: by_name("Event"),
            effect: by_name("ForwardEffect"),
            boolean,
            integer: by_form("integer"),
            receiver,
        }
    }

    /// The catalog of the fixture's protocol with `recommend_class` carrying
    /// `recommend_binders`.
    fn entries(&self, recommend_class: &str, recommend_binders: Vec<Value>) -> Vec<Value> {
        let entry = |class: &str, node: &Value, binders: Vec<Value>| json!({"class": class, "node": node, "binder_types": binders});
        let mut entries = vec![
            entry(
                "Example::OrderFlow::Undo",
                &self.template,
                vec![self.receiver.clone()],
            ),
            entry(
                "Example::OrderFlow::Closed",
                &self.finish,
                vec![self.boolean.clone()],
            ),
            entry(
                "Example::OrderFlow::Commit",
                &self.commit,
                vec![self.boolean.clone()],
            ),
            entry(
                "Example::OrderFlow::ForwardAttempt",
                &self.attempt,
                vec![self.receiver.clone()],
            ),
            entry(recommend_class, &self.recommend, recommend_binders),
            entry(
                "Example::OrderFlow::ForwardEffect",
                &self.effect,
                vec![self.boolean.clone()],
            ),
            entry("cend Example::OrderFlow::Undo", &self.template, vec![]),
        ];
        entries.sort_by(|left, right| left["class"].as_str().cmp(&right["class"].as_str()));
        entries
    }
}

/// FR-426/FR-432 (W75 to add rows): a `recommend` is a node-row class like an
/// `event`, spelled `<A>::<protocol>::<node>`. FR-432-AC-23/24 (W76): its
/// binder types are the receiver and one type per operation parameter, with no
/// `result`; the declared binder type `B` of `as (r: B)` constrains nothing.
#[trace("TC-048", "FR-038-AC-570", "FR-038-AC-573")]
#[test]
fn refinement_catalog_maps_a_recommend_as_a_node_row_class() {
    let (mut package, evidence) = recommend_fixture();
    let ids = RecommendIds::of(&package);
    let (boolean, integer, receiver) = (&ids.boolean, &ids.integer, &ids.receiver);
    let build = |class: &str, binders: Vec<Value>| ids.entries(class, binders);
    let refinement = set_concrete_catalog(
        &mut package,
        build(
            "Example::OrderFlow::Event",
            vec![receiver.clone(), integer.clone()],
        ),
    );
    let admitted = read(&package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "{admitted:?}"
    );
    // The declared binder type `B` (here Boolean), an empty binder and the
    // receiver repeated are not the binder record of the node.
    for wrong in [
        vec![boolean.clone()],
        vec![],
        vec![receiver.clone()],
        vec![receiver.clone(), integer.clone(), integer.clone()],
    ] {
        let mut wrong_package = package.clone();
        set_concrete_catalog(
            &mut wrong_package,
            build("Example::OrderFlow::Event", wrong),
        );
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_package, &evidence) else {
            panic!("a recommend binder other than the receiver admitted");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::MalformedDeclaration)
        );
        assert!(
            refusal.loci[0]
                .path
                .as_ref()
                .is_some_and(|path| path.as_str().starts_with(&format!(
                    "/semantic_graph/nodes/{refinement}/body/class_catalog/concrete"
                ))),
            "{refusal:?}"
        );
    }
    // A wrong spelling, including the step-row spelling `recommend ...`, is a
    // class the catalog does not contain.
    for wrong in [
        "Example::OrderFlow::EventRecommend",
        "recommend Example::OrderFlow::Event",
    ] {
        let mut wrong_package = package.clone();
        set_concrete_catalog(
            &mut wrong_package,
            build(wrong, vec![receiver.clone(), integer.clone()]),
        );
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_package, &evidence) else {
            panic!("{wrong} admitted");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            "{wrong}"
        );
        assert!(
            refusal.loci[0]
                .path
                .as_ref()
                .is_some_and(|path| path.as_str().starts_with(&format!(
                    "/semantic_graph/nodes/{refinement}/body/class_catalog/concrete"
                ))),
            "{wrong}: {refusal:?}"
        );
    }
}

/// Trace: FR-038-AC-330
#[trace("TC-048", "FR-038-AC-330")]
#[test]
fn refinement_catalog_rejects_cend_associated_with_another_template() {
    let (mut base, _, _) =
        crate::checked_package_v2_protocol_body::package_with_admitted_compensation();
    derive_compensation_receiver_id(&mut base);
    let template_position = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["semantic_form"] == "compensation")
        .expect("template");
    let first_template = base["semantic_graph"]["nodes"][template_position]["node_id"].clone();
    let second_template = protocol_named_node(
        "compensation",
        &["Example", "OrderFlow", "compensate", "OtherUndo"],
        base["semantic_graph"]["nodes"][template_position]["body"].clone(),
        &[],
    );
    let second_key = second_template["node_id"].clone();
    base["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(second_template);
    let clause = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["semantic_form"] == "protocol_clause")
        .expect("clause");
    let compensations = base["semantic_graph"]["nodes"][clause]["body"]["arguments"][8]["value"]
        ["members"]
        .as_array_mut()
        .expect("compensations");
    compensations.push(json!({"term":"reference", "target":second_key}));
    compensations.sort_by(|left, right| node_id_order(&left["target"], &right["target"]));
    settle(&mut base);
    let (mut package, evidence) = concrete_protocol_refinement_on(
        base,
        ProtocolStepRows::Empty,
        ProtocolClauseOwner::SelectedModel,
    );
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let by_operator = |operator: &str| {
        nodes
            .iter()
            .find(|node| node["body"]["operation"]["member"]["operator"] == operator)
            .expect("operator")["node_id"]
            .clone()
    };
    let finish = by_operator("finish");
    let event = by_operator("event");
    let attempt = by_operator("attempt");
    let effect = by_operator("effect");
    let anchor = nodes
        .iter()
        .find(|node| node["semantic_form"] == "operation_anchor")
        .expect("anchor");
    let context = &anchor["body"]["members"][0]["value"]["target"];
    let receiver = nodes
        .iter()
        .find(|node| {
            node["semantic_form"] == "reference" && node["body"]["members"][0]["target"] == *context
        })
        .expect("receiver")["node_id"]
        .clone();
    let boolean = node_id(&crate::support::checked_package::family_key("aaaa"));
    let mut entries = vec![
        json!({"class":"Example::OrderFlow::OtherUndo", "node":second_key, "binder_types":[receiver]}),
        json!({"class":"Example::OrderFlow::Undo", "node":first_template, "binder_types":[receiver]}),
        json!({"class":"Example::OrderFlow::Closed", "node":finish, "binder_types":[boolean]}),
        json!({"class":"Example::OrderFlow::Event", "node":event, "binder_types":[boolean]}),
        json!({"class":"Example::OrderFlow::ForwardAttempt", "node":attempt, "binder_types":[receiver]}),
        json!({"class":"Example::OrderFlow::ForwardEffect", "node":effect, "binder_types":[boolean]}),
        json!({"class":"cend Example::OrderFlow::OtherUndo", "node":second_key, "binder_types":[]}),
        json!({"class":"cend Example::OrderFlow::Undo", "node":first_template, "binder_types":[]}),
    ];
    entries.sort_by(|left, right| left["class"].as_str().cmp(&right["class"].as_str()));
    let refinement = set_concrete_catalog(&mut package, entries.clone());
    assert_unique_node_ids(&package);
    let admitted = read(&package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "{admitted:?}"
    );
    entries[7]["node"] = second_key;
    set_concrete_catalog(&mut package, entries);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package, &evidence) else {
        panic!("cend associated with another template admitted");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{refinement}/body/class_catalog/concrete/7").as_str())
    );
}

/// Provenance: IR-874 catalog graph join.
/// Trace: FR-038-AC-329
#[trace("TC-048", "FR-038-AC-329")]
#[test]
fn refinement_catalog_distinguishes_fork_and_join_on_one_parallel_node() {
    let (base, _) = crate::checked_package_v2_protocol_body::protocol_holder_case_on(
        v2_all_families(),
        "parallel",
    );
    let (mut package, evidence) = concrete_protocol_refinement_on(
        base,
        ProtocolStepRows::Empty,
        ProtocolClauseOwner::SelectedModel,
    );
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let parallel = nodes
        .iter()
        .find(|node| node["body"]["operation"]["member"]["operator"] == "parallel")
        .expect("parallel")["node_id"]
        .clone();
    let finish = nodes
        .iter()
        .find(|node| node["body"]["operation"]["member"]["operator"] == "finish")
        .expect("finish")["node_id"]
        .clone();
    let binder_type = node_id(&crate::support::checked_package::family_key("aaaa"));
    let finish_entry =
        json!({"class":"Example::OrderFlow::Closed", "node":finish, "binder_types":[binder_type]});
    let fork_entry =
        json!({"class":"fork Example::OrderFlow::Holder", "node":parallel, "binder_types":[]});
    let join_entry =
        json!({"class":"join Example::OrderFlow::Holder", "node":parallel, "binder_types":[]});
    let position = set_concrete_catalog(
        &mut package,
        vec![
            finish_entry.clone(),
            fork_entry.clone(),
            join_entry,
            json!({"class":"memory drain", "memory_model":"sc", "drain":"store-buffer-flush"}),
        ],
    );
    let admitted = read(&package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "{admitted:?}"
    );

    for (class_index, wrong_class, path) in [
        (
            1,
            "fork OrderFlow::Holder",
            format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete"),
        ),
        (
            1,
            "fork OtherFlow::Holder",
            format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete"),
        ),
        (
            1,
            "fork Example::OrderFlow::run::Holder",
            format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete"),
        ),
        (
            1,
            "fork Example::OrderFlow::Main::Holder",
            format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete"),
        ),
        (
            2,
            "join Example::OrderFlow::Main::Holder",
            format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete"),
        ),
    ] {
        let mut wrong = package.clone();
        wrong["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["concrete"]
            [class_index]["class"] = json!(wrong_class);
        settle_refinement(&mut wrong, position);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong, &evidence) else {
            panic!("truncated or substituted declaration path admitted: {wrong_class}");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidSemanticGraph
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(path.as_str()),
            "{wrong_class}"
        );
    }

    let mut omitted = package.clone();
    set_concrete_catalog(&mut omitted, vec![finish_entry, fork_entry]);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&omitted, &evidence) else {
        panic!("missing join class admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete").as_str())
    );

    let mut abstract_package = package.clone();
    let clause = abstract_package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "protocol_clause")
        .expect("clause")["node_id"]
        .clone();
    let node = &mut abstract_package["semantic_graph"]["nodes"][position];
    node["body"]["protocol"] = clause.clone();
    let concrete_entries = node["body"]["class_catalog"]["concrete"].clone();
    node["body"]["class_catalog"]["abstract"] = concrete_entries;
    node["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .push(clause);
    node["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .sort_by(node_id_order);
    settle_refinement(&mut abstract_package, position);
    let admitted = read(&abstract_package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "{admitted:?}"
    );

    let abstract_entries = abstract_package["semantic_graph"]["nodes"][position]["body"]
        ["class_catalog"]["abstract"]
        .as_array_mut()
        .expect("abstract classes");
    abstract_entries.remove(1); // omit fork before the still present join
    settle_refinement(&mut abstract_package, position);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&abstract_package, &evidence) else {
        panic!("missing earlier abstract fork admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/abstract").as_str())
    );
}

/// Trace: FR-038-AC-329
#[trace("TC-048", "FR-038-AC-329")]
#[test]
fn refinement_catalog_preserves_two_clause_paths_of_different_depths() {
    let (mut base, _) = crate::checked_package_v2_protocol_body::protocol_holder_case_on(
        v2_all_families(),
        "parallel",
    );
    let mut nested = base.clone();
    for node in nested["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
    {
        if node["node_tag"] != "protocol" {
            continue;
        }
        let Some(path) = node["declaration"]["qualified_name"].as_array_mut() else {
            continue;
        };
        if path.len() >= 2 && path[0] == "Example" && path[1] == "OrderFlow" {
            path.insert(1, json!("Nested"));
            path[2] = json!("OtherFlow");
        }
    }
    settle(&mut nested);
    let second = nested["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter(|node| {
            node["node_tag"] == "protocol"
                && node["declaration"]["qualified_name"][0] == "Example"
                && node["declaration"]["qualified_name"][1] == "Nested"
        })
        .cloned()
        .collect::<Vec<_>>();
    base["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend(second);
    rebuild_source_map(&mut base);
    settle(&mut base);
    let (mut package, evidence) = concrete_protocol_refinement_on(
        base,
        ProtocolStepRows::Empty,
        ProtocolClauseOwner::SelectedModel,
    );
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let mut entries = Vec::new();
    let boolean = node_id(&crate::support::checked_package::family_key("aaaa"));
    for node in nodes {
        if node["node_tag"] != "protocol" {
            continue;
        }
        let Some(operator) = node["body"]["operation"]["member"]["operator"].as_str() else {
            continue;
        };
        match operator {
            "finish" => entries.push(
                json!({"class":protocol_class_path(node), "node":node["node_id"],
                "binder_types":[boolean]}),
            ),
            "parallel" => {
                let path = protocol_class_path(node);
                entries.push(
                    json!({"class":format!("fork {path}"), "node":node["node_id"],
                    "binder_types":[]}),
                );
                entries.push(
                    json!({"class":format!("join {path}"), "node":node["node_id"],
                    "binder_types":[]}),
                );
            }
            _ => {}
        }
    }
    entries.push(json!({"class":"memory drain", "memory_model":"sc",
        "drain":"store-buffer-flush"}));
    entries.sort_by(|left, right| left["class"].as_str().cmp(&right["class"].as_str()));
    assert!(entries
        .iter()
        .any(|entry| entry["class"] == "Example::OrderFlow::Closed"));
    assert!(entries
        .iter()
        .any(|entry| entry["class"] == "Example::Nested::OtherFlow::Closed"));
    assert!(entries
        .iter()
        .any(|entry| entry["class"] == "fork Example::Nested::OtherFlow::Holder"));
    set_concrete_catalog(&mut package, entries.clone());
    assert_unique_node_ids(&package);
    let admitted = read(&package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "{admitted:?}"
    );

    for (original, substituted) in [
        (
            "Example::Nested::OtherFlow::Closed",
            "Example::Nested::OrderFlow::Closed",
        ),
        (
            "fork Example::Nested::OtherFlow::Holder",
            "fork Nested::OtherFlow::Holder",
        ),
    ] {
        let mut wrong = package.clone();
        let mut changed = entries.clone();
        let entry = changed
            .iter_mut()
            .find(|entry| entry["class"] == original)
            .expect("class in positive catalog");
        entry["class"] = json!(substituted);
        changed.sort_by(|left, right| left["class"].as_str().cmp(&right["class"].as_str()));
        let changed_index = changed
            .iter()
            .position(|entry| entry["class"] == substituted)
            .expect("substituted class in catalog");
        let position = set_concrete_catalog(&mut wrong, changed);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong, &evidence) else {
            panic!("substituted class {substituted} admitted");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidSemanticGraph
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(
                if substituted.starts_with("fork ") {
                    format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete")
                } else {
                    format!(
                        "/semantic_graph/nodes/{position}/body/class_catalog/concrete/{changed_index}"
                    )
                }
                .as_str()
            ),
            "wrong refusal locus for {substituted}"
        );
    }
}

/// Trace: FR-038-AC-329
#[trace("TC-048", "FR-038-AC-329")]
#[test]
fn refinement_catalog_assigns_nested_members_only_to_inner_clause() {
    let (mut base, _) = crate::checked_package_v2_protocol_body::protocol_holder_case_on(
        v2_all_families(),
        "parallel",
    );
    let mut nested = base.clone();
    for node in nested["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
    {
        if node["node_tag"] != "protocol" {
            continue;
        }
        let Some(path) = node["declaration"]["qualified_name"].as_array_mut() else {
            continue;
        };
        if path.len() >= 2 && path[0] == "Example" && path[1] == "OrderFlow" {
            path.insert(2, json!("Inner"));
            for segment in path.iter_mut() {
                if *segment == "Closed" {
                    *segment = json!("InnerClosed");
                } else if *segment == "Holder" {
                    *segment = json!("InnerHolder");
                }
            }
        }
    }
    settle(&mut nested);
    let nested_nodes = nested["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter(|node| {
            node["node_tag"] == "protocol"
                && node["declaration"]["qualified_name"][0] == "Example"
                && node["declaration"]["qualified_name"][1] == "OrderFlow"
                && node["declaration"]["qualified_name"][2] == "Inner"
        })
        .cloned()
        .collect::<Vec<_>>();
    base["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend(nested_nodes);
    rebuild_source_map(&mut base);
    settle(&mut base);
    let (mut package, evidence) = concrete_protocol_refinement_on(
        base,
        ProtocolStepRows::Empty,
        ProtocolClauseOwner::SelectedModel,
    );
    let mut entries = Vec::new();
    let boolean = node_id(&crate::support::checked_package::family_key("aaaa"));
    for node in package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
    {
        let Some(operator) = node["body"]["operation"]["member"]["operator"].as_str() else {
            continue;
        };
        match operator {
            "finish" => entries.push(json!({"class":protocol_class_path(node),
                "node":node["node_id"], "binder_types":[boolean]})),
            "parallel" => {
                let path = protocol_class_path(node);
                for kind in ["fork", "join"] {
                    entries.push(json!({"class":format!("{kind} {path}"),
                        "node":node["node_id"], "binder_types":[]}));
                }
            }
            _ => {}
        }
    }
    entries.push(json!({"class":"memory drain", "memory_model":"sc",
        "drain":"store-buffer-flush"}));
    entries.sort_by(|left, right| left["class"].as_str().cmp(&right["class"].as_str()));
    assert!(entries
        .iter()
        .any(|entry| entry["class"] == "Example::OrderFlow::Inner::InnerClosed"));
    assert!(entries
        .iter()
        .any(|entry| entry["class"] == "fork Example::OrderFlow::Inner::InnerHolder"));
    set_concrete_catalog(&mut package, entries.clone());
    assert_unique_node_ids(&package);
    let admitted = read(&package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "nested clause catalog must admit: {admitted:?}"
    );

    let mut wrong = package.clone();
    let inner_finish = entries
        .iter_mut()
        .find(|entry| entry["class"] == "Example::OrderFlow::Inner::InnerClosed")
        .expect("inner finish");
    inner_finish["class"] = json!("Example::OrderFlow::InnerClosed");
    entries.sort_by(|left, right| left["class"].as_str().cmp(&right["class"].as_str()));
    let position = set_concrete_catalog(&mut wrong, entries);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong, &evidence) else {
        panic!("outer-derived class for inner finish admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete").as_str())
    );
}

/// Trace: FR-038-AC-329
#[trace("TC-048", "FR-038-AC-329")]
#[test]
fn refinement_catalog_reads_single_segment_protocol_clause() {
    let (mut base, _) = crate::checked_package_v2_protocol_body::protocol_holder_case_on(
        v2_all_families(),
        "parallel",
    );
    for node in base["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
    {
        if node["node_tag"] != "protocol" {
            continue;
        }
        let Some(path) = node["declaration"]["qualified_name"].as_array_mut() else {
            continue;
        };
        if path.len() >= 2 && path[0] == "Example" && path[1] == "OrderFlow" {
            path.drain(..2);
            path.insert(0, json!("Impl"));
        }
    }
    settle(&mut base);
    let (mut package, evidence) = concrete_protocol_refinement_on(
        base,
        ProtocolStepRows::Empty,
        ProtocolClauseOwner::SelectedModel,
    );
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let by_operator = |operator: &str| {
        nodes
            .iter()
            .find(|node| node["body"]["operation"]["member"]["operator"] == operator)
            .expect("protocol operator")["node_id"]
            .clone()
    };
    let finish = by_operator("finish");
    let parallel = by_operator("parallel");
    let binder = node_id(&crate::support::checked_package::family_key("aaaa"));
    set_concrete_catalog(
        &mut package,
        vec![
            json!({"class":"Impl::Closed", "node":finish, "binder_types":[binder]}),
            json!({"class":"fork Impl::Holder", "node":parallel, "binder_types":[]}),
            json!({"class":"join Impl::Holder", "node":parallel, "binder_types":[]}),
            json!({"class":"memory drain", "memory_model":"sc",
                "drain":"store-buffer-flush"}),
        ],
    );
    let admitted = read(&package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "{admitted:?}"
    );
}

/// Provenance: IR-874 timeout class on an admitted await node.
/// Trace: FR-038-AC-325
#[trace("TC-048", "FR-038-AC-325")]
#[test]
fn refinement_catalog_joins_timeout_on_await_node() {
    let (base, _) = crate::checked_package_v2_protocol_body::protocol_holder_case_on(
        v2_all_families(),
        "await",
    );
    let (mut package, evidence) = concrete_protocol_refinement_on(
        base,
        ProtocolStepRows::Empty,
        ProtocolClauseOwner::SelectedModel,
    );
    let binder = node_id(&crate::support::checked_package::family_key("aaaa"));
    let mut entries = Vec::new();
    for node in package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
    {
        let Some(operator) = node["body"]["operation"]["member"]["operator"].as_str() else {
            continue;
        };
        if node["declaration"].is_null() {
            continue;
        }
        let binder_types = match operator {
            "await" => json!([]),
            "event" | "finish" => json!([binder]),
            _ => continue,
        };
        entries.push(json!({
            "class": protocol_class_path(node),
            "node": node["node_id"],
            "binder_types": binder_types
        }));
    }
    entries.sort_by(|left, right| left["class"].as_str().cmp(&right["class"].as_str()));
    assert_eq!(entries.len(), 4, "finish, event, two await timeouts");
    set_concrete_catalog(&mut package, entries);
    let admitted = read(&package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "{admitted:?}"
    );
}

/// Provenance: IR-874 catalog graph join.
#[test]
fn refinement_catalog_uses_channel_carries_for_send_binder() {
    let (base, _, _) = crate::checked_package_v2_protocol_body::package_with_send();
    let (mut package, evidence) = concrete_protocol_refinement_on(
        base,
        ProtocolStepRows::Empty,
        ProtocolClauseOwner::SelectedModel,
    );
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let send_node = nodes
        .iter()
        .find(|node| node["body"]["operation"]["member"]["operator"] == "send")
        .expect("send");
    let send = send_node["node_id"].clone();
    let send_name = protocol_class_path(send_node);
    let channel_node = nodes
        .iter()
        .find(|node| node["semantic_form"] == "channel")
        .expect("channel");
    let channel = channel_node["node_id"].clone();
    let channel_name = protocol_class_path(channel_node);
    let finish = nodes
        .iter()
        .find(|node| node["node_tag"] == "protocol" && node["semantic_form"] == "obligation")
        .expect("finish")["node_id"]
        .clone();
    let binder = node_id(&crate::support::checked_package::family_key("aaaa"));
    let mut entries = vec![
        json!({"class":"Example::OrderFlow::Closed", "node":finish, "binder_types":[binder]}),
        json!({"class":send_name, "node":send,
            "binder_types":[binder]}),
        json!({"class":format!("duplicate {channel_name}"),
            "node":channel, "binder_types":[]}),
        json!({"class":format!("lose {channel_name}"),
            "node":channel, "binder_types":[]}),
    ];
    entries.sort_by(|left, right| left["class"].as_str().cmp(&right["class"].as_str()));
    let position = set_concrete_catalog(&mut package, entries);
    let admitted = read(&package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "{admitted:?}"
    );

    let mut wrong = package.clone();
    let send_index = wrong["semantic_graph"]["nodes"][position]["body"]["class_catalog"]
        ["concrete"]
        .as_array()
        .expect("catalog")
        .iter()
        .position(|entry| entry["class"] == send_name)
        .expect("send entry");
    wrong["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["concrete"][send_index]
        ["binder_types"] = json!([]);
    let wrong_entries = wrong["semantic_graph"]["nodes"][position]["body"]["class_catalog"]
        ["concrete"]
        .as_array()
        .expect("catalog")
        .clone();
    set_concrete_catalog(&mut wrong, wrong_entries);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong, &evidence) else {
        panic!("send with wrong binder admitted");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(
            format!("/semantic_graph/nodes/{position}/body/class_catalog/concrete/{send_index}")
                .as_str()
        )
    );
}

/// Provenance: IR-874 catalog graph join.
#[test]
fn refinement_catalog_joins_selected_abstract_clause_and_binder() {
    let (mut package, evidence) =
        concrete_protocol_refinement(ProtocolStepRows::Empty, ProtocolClauseOwner::SelectedModel);
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let clause = nodes
        .iter()
        .find(|node| node["semantic_form"] == "protocol_clause")
        .expect("clause")["node_id"]
        .clone();
    let finish = nodes
        .iter()
        .find(|node| node["node_tag"] == "protocol" && node["semantic_form"] == "obligation")
        .expect("finish")["node_id"]
        .clone();
    let binder = node_id(&crate::support::checked_package::family_key("aaaa"));
    let position = set_concrete_catalog(
        &mut package,
        vec![json!({"class":"Example::OrderFlow::Closed", "node":finish,
            "binder_types":[binder]})],
    );
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["body"]["protocol"] = clause.clone();
    node["body"]["class_catalog"]["abstract"] = json!([{
        "class":"Example::OrderFlow::Closed", "node":finish, "binder_types":[binder]
    }]);
    let mut dependencies = node["dependencies"]
        .as_array()
        .expect("dependencies")
        .clone();
    dependencies.push(clause);
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    node["dependencies"] = json!(dependencies);
    settle_refinement(&mut package, position);
    let admitted = read(&package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "{admitted:?}"
    );

    let mut wrong_binder = package.clone();
    wrong_binder["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["abstract"][0]
        ["binder_types"] = json!([]);
    settle_refinement(&mut wrong_binder, position);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_binder, &evidence) else {
        panic!("abstract class with wrong binder admitted");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/abstract/0").as_str())
    );
}

/// Provenance: IR-874 catalog graph join.
#[trace("FR-061-AC-6")]
#[test]
fn refinement_catalog_joins_abstract_class_from_direct_dependency() {
    let (mut dependency_wire, dependency_evidence) =
        concrete_protocol_refinement(ProtocolStepRows::Empty, ProtocolClauseOwner::SelectedModel);
    name_dependency_fixture(&mut dependency_wire, "test/abstract-protocol");
    let dependency_nodes = dependency_wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let abstract_model = dependency_nodes
        .iter()
        .find(|node| {
            node["semantic_form"] == "model_root" && node["owner"]["identity"] == MODEL_IDENTITY
        })
        .expect("model")["node_id"]
        .clone();
    let abstract_clause = dependency_nodes
        .iter()
        .find(|node| node["semantic_form"] == "protocol_clause")
        .expect("clause")["node_id"]
        .clone();
    let abstract_finish = dependency_nodes
        .iter()
        .find(|node| node["node_tag"] == "protocol" && node["semantic_form"] == "obligation")
        .expect("finish")["node_id"]
        .clone();
    let binder = node_id(&crate::support::checked_package::family_key("aaaa"));
    let mut abstract_binder = binder.clone();
    abstract_binder["package"] = json!("test/abstract-protocol");
    set_concrete_catalog(
        &mut dependency_wire,
        vec![
            json!({"class":"Example::OrderFlow::Closed", "node":abstract_finish,
            "binder_types":[abstract_binder]}),
        ],
    );
    let CheckedPackageV2ReadResult::Admitted(dependency) =
        read(&dependency_wire, &dependency_evidence)
    else {
        panic!(
            "direct dependency fixture must admit: {:?}",
            read(&dependency_wire, &dependency_evidence)
        );
    };
    let external = |node: Value| json!({"package":"test/abstract-protocol", "node":node});

    let (mut package, mut evidence) =
        concrete_protocol_refinement(ProtocolStepRows::Empty, ProtocolClauseOwner::SelectedModel);
    let concrete_finish = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "protocol" && node["semantic_form"] == "obligation")
        .expect("finish")["node_id"]
        .clone();
    let position = set_concrete_catalog(
        &mut package,
        vec![
            json!({"class":"Example::OrderFlow::Closed", "node":concrete_finish,
            "binder_types":[binder]}),
        ],
    );
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["body"]["abstract"] = external(abstract_model);
    node["body"]["protocol"] = external(abstract_clause);
    node["body"]["class_catalog"]["abstract"] = json!([{
        "class":"Example::OrderFlow::Closed", "node":external(abstract_finish),
        "binder_types":[external(abstract_binder)]
    }]);
    node["dependencies"] = json!([concrete_finish, binder]);
    node["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .sort_by(node_id_order);
    settle_refinement(&mut package, position);
    package["lock"]["dependency_selections"] = json!([{
        "identity":"test/abstract-protocol"
    }]);
    refresh_identity(&mut package);
    evidence
        .insert_dependency_package("test/abstract-protocol", *dependency)
        .expect("selected dependency");
    assert_refinement_dependency_matrix(&package, &evidence, position);
    let admitted = read(&package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "{admitted:?}"
    );

    let mut wrong_binder = package.clone();
    wrong_binder["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["abstract"][0]
        ["binder_types"] = json!([]);
    settle_refinement(&mut wrong_binder, position);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_binder, &evidence) else {
        panic!("external abstract class with wrong binder admitted");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/abstract/0").as_str())
    );
}

/// FSpec FR-432-AC-24 (W76), abstract side: the `class_catalog` entry of a
/// `recommend` of a selected dependency protocol lists the receiver and the
/// parameters and no `result`, though the operation declares one.
#[trace("TC-048", "FR-038-AC-573")]
#[test]
fn refinement_catalog_gives_an_external_abstract_recommend_no_result_binder() {
    let (mut dependency_wire, dependency_evidence) = recommend_fixture();
    name_dependency_fixture(&mut dependency_wire, "test/abstract-protocol");
    let dep = RecommendIds::of(&dependency_wire);
    let recommend_class = "Example::OrderFlow::Event";
    let right = vec![dep.receiver.clone(), dep.integer.clone()];
    set_concrete_catalog(
        &mut dependency_wire,
        dep.entries(recommend_class, right.clone()),
    );
    let CheckedPackageV2ReadResult::Admitted(dependency) =
        read(&dependency_wire, &dependency_evidence)
    else {
        panic!(
            "dependency fixture must admit: {:?}",
            read(&dependency_wire, &dependency_evidence)
        );
    };
    let nodes = dependency_wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let abstract_model = nodes
        .iter()
        .find(|node| {
            node["semantic_form"] == "model_root" && node["owner"]["identity"] == MODEL_IDENTITY
        })
        .expect("model")["node_id"]
        .clone();
    let abstract_clause = nodes
        .iter()
        .find(|node| node["semantic_form"] == "protocol_clause")
        .expect("clause")["node_id"]
        .clone();
    let external = |node: &Value| json!({"package":"test/abstract-protocol", "node":node});
    let abstract_entries = |binders: Vec<Value>| {
        dep.entries(recommend_class, binders)
            .into_iter()
            .map(|entry| {
                json!({
                    "class": entry["class"],
                    "node": external(&entry["node"]),
                    "binder_types": entry["binder_types"]
                        .as_array()
                        .expect("binders")
                        .iter()
                        .map(external)
                        .collect::<Vec<_>>(),
                })
            })
            .collect::<Vec<_>>()
    };

    let (mut package, mut evidence) = recommend_fixture();
    let own = RecommendIds::of(&package);
    let concrete = own.entries(
        recommend_class,
        vec![own.receiver.clone(), own.integer.clone()],
    );
    let mut dependencies: Vec<Value> = concrete
        .iter()
        .flat_map(|entry| {
            std::iter::once(entry["node"].clone())
                .chain(entry["binder_types"].as_array().expect("binders").clone())
        })
        .collect();
    dependencies.sort_by(node_id_order);
    dependencies.dedup();
    let position = set_concrete_catalog(&mut package, concrete);
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["dependencies"] = json!(dependencies);
    node["body"]["abstract"] = external(&abstract_model);
    node["body"]["protocol"] = external(&abstract_clause);
    node["body"]["class_catalog"]["abstract"] = json!(abstract_entries(right));
    settle_refinement(&mut package, position);
    package["lock"]["dependency_selections"] = json!([{
        "identity":"test/abstract-protocol"
    }]);
    refresh_identity(&mut package);
    evidence
        .insert_dependency_package("test/abstract-protocol", *dependency)
        .expect("selected dependency");
    let admitted = read(&package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "{admitted:?}"
    );
    // The result type, the declared binder type and the receiver alone are
    // not the abstract binder record.
    for wrong in [
        vec![
            dep.receiver.clone(),
            dep.integer.clone(),
            dep.integer.clone(),
        ],
        vec![dep.boolean.clone()],
        vec![dep.receiver.clone()],
    ] {
        let mut wrong_package = package.clone();
        wrong_package["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["abstract"] =
            json!(abstract_entries(wrong));
        settle_refinement(&mut wrong_package, position);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_package, &evidence) else {
            panic!("an external abstract recommend binder with a result admitted");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::MalformedDeclaration)
        );
        assert!(
            refusal.loci[0]
                .path
                .as_ref()
                .is_some_and(|path| path.as_str().starts_with(&format!(
                    "/semantic_graph/nodes/{position}/body/class_catalog/abstract/"
                ))),
            "{refusal:?}"
        );
    }
}

/// Trace: FR-038-AC-328
#[trace("TC-048", "FR-038-AC-328")]
#[test]
fn refinement_catalog_joins_external_abstract_model_operations_without_protocol() {
    let (document, worker, reference, receiver) = operation_model_nodes();
    let worker_key = worker["node_id"].clone();
    let (mut dependency_wire, dependency_evidence) = concrete_protocol_refinement_with_model(
        v2_all_families(),
        ProtocolStepRows::Empty,
        ProtocolClauseOwner::SelectedModel,
        document,
        vec![worker, reference],
    );
    add_model_scalar_type_nodes(&mut dependency_wire);
    let dependency_nodes = dependency_wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let abstract_model = dependency_nodes
        .iter()
        .find(|node| {
            node["semantic_form"] == "model_root" && node["owner"]["identity"] == MODEL_IDENTITY
        })
        .expect("abstract model")["node_id"]
        .clone();
    let finish = dependency_nodes
        .iter()
        .find(|node| node["body"]["operation"]["member"]["operator"] == "finish")
        .expect("finish")["node_id"]
        .clone();
    let boolean = node_id(&crate::support::checked_package::family_key("aaaa"));
    let model_boolean = model_scalar_type_id("boolean");
    let integer = model_scalar_type_id("integer");
    let operation = json!({"class":"Worker::run", "node":worker_key,
        "binder_types":[receiver, integer, model_boolean]});
    let dep_refinement = set_concrete_catalog(
        &mut dependency_wire,
        vec![
            json!({"class":"Example::OrderFlow::Closed", "node":finish,
            "binder_types":[boolean]}),
            operation.clone(),
        ],
    );
    dependency_wire["semantic_graph"]["nodes"][dep_refinement]["body"]["class_catalog"]
        ["abstract"] = json!([operation]);
    settle_refinement(&mut dependency_wire, dep_refinement);
    name_dependency_fixture(&mut dependency_wire, "test/abstract-model");
    let dependency_id = |mut id: Value| {
        id["package"] = json!("test/abstract-model");
        id
    };
    let receiver_id = dependency_id(receiver.clone());
    let receiver_position = dependency_wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("dependency nodes")
        .iter()
        .position(|node| node["node_id"] == receiver_id)
        .expect("dependency receiver node");
    let external_receiver = indexed_package(&dependency_wire)["semantic_graph"]["nodes"]
        [receiver_position]["node_id"]
        .clone();
    let external_integer = dependency_id(integer.clone());
    let external_boolean = dependency_id(model_boolean.clone());
    let CheckedPackageV2ReadResult::Admitted(dependency) =
        read(&dependency_wire, &dependency_evidence)
    else {
        panic!(
            "selected dependency must admit: {:?}",
            read(&dependency_wire, &dependency_evidence)
        );
    };
    let external = |node: Value| json!({"package":"test/abstract-model", "node":node});

    let (mut package, mut evidence) =
        concrete_protocol_refinement(ProtocolStepRows::Empty, ProtocolClauseOwner::SelectedModel);
    let concrete_finish = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["body"]["operation"]["member"]["operator"] == "finish")
        .expect("concrete finish")["node_id"]
        .clone();
    let position = set_concrete_catalog(
        &mut package,
        vec![
            json!({"class":"Example::OrderFlow::Closed", "node":concrete_finish,
            "binder_types":[boolean]}),
        ],
    );
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["body"]["abstract"] = external(abstract_model);
    node["body"]["class_catalog"]["abstract"] = json!([{
        "class":"Worker::run", "node":external(worker_key),
        "binder_types":[external(external_receiver), external(external_integer), external(external_boolean)]
    }]);
    node["dependencies"] = json!([concrete_finish, boolean]);
    node["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .sort_by(node_id_order);
    settle_refinement(&mut package, position);
    package["lock"]["dependency_selections"] = json!([{
        "identity":"test/abstract-model"
    }]);
    refresh_identity(&mut package);
    evidence
        .insert_dependency_package("test/abstract-model", *dependency)
        .expect("selected dependency");
    let admitted = read(&package, &evidence);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "{admitted:?}"
    );

    let mut missing = package;
    missing["semantic_graph"]["nodes"][position]["body"]["class_catalog"]["abstract"] = json!([]);
    settle_refinement(&mut missing, position);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&missing, &evidence) else {
        panic!("external abstract operation omitted from catalog admitted");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/class_catalog/abstract").as_str())
    );
}

#[test]
fn refinement_state_machine_owner_and_kind_are_exact() {
    let (package, evidence) = machine_package();
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["semantic_form"] == "state_machine")
        .expect("state machine");
    let mut wrong_owner = package.clone();
    wrong_owner["semantic_graph"]["nodes"][position]["owner"]["node"] =
        json!("ix://test/refinement/Absent");
    refresh_identity(&mut wrong_owner);
    assert!(matches!(
        read(&wrong_owner, &evidence),
        CheckedPackageV2ReadResult::Refused(_)
    ));

    let mut wrong_kind = package;
    wrong_kind["semantic_graph"]["nodes"][position]["semantic_form"] = json!("object_type");
    refresh_identity(&mut wrong_kind);
    assert!(matches!(
        read(&wrong_kind, &evidence),
        CheckedPackageV2ReadResult::Refused(_)
    ));
}

#[trace("TC-056", "FR-040-AC-39")]
#[test]
fn process_and_machine_clause_signatures_use_declared_context() {
    use crate::support::checked_package::{BOOLEAN_KEY, INTEGER_KEY};
    for form in ["process", "state_machine"] {
        let (mut package, evidence, refinement) = catalog_free_operation_package(form);
        let original_nodes = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .len();
        let original_source_map = package["source_map"].clone();
        let nodes = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes");
        let context = nodes
            .iter()
            .find(|node| node["semantic_form"] == form)
            .expect("context")["node_id"]
            .clone();
        let anchor = nodes
            .iter()
            .find(|node| node["semantic_form"] == "operation_anchor")
            .expect("anchor")["node_id"]
            .clone();
        let account = nodes
            .iter()
            .find(|node| node["semantic_form"] == "object_type")
            .expect("account")["node_id"]
            .clone();
        let text_type = node_id(&crate::support::checked_package::family_key("a1a1"));
        let mk_ref_type = |target: &Value, label: String| {
            let body = json!({"term":"aggregate","members":[{"term":"reference","target":target}]});
            (label, body)
        };
        let (self_type, self_body) =
            mk_ref_type(&context, format!("refinement/{form}/self-reference"));
        let (argument_type, argument_body) =
            mk_ref_type(&account, format!("refinement/{form}/argument-reference"));
        let self_id = json!({"package":FAMILY_MODEL_IDENTITY,
            "path":["composite_type","reference",context],"ordinal":0});
        let argument_id = json!({"package":FAMILY_MODEL_IDENTITY,
            "path":["composite_type","reference",account],"ordinal":0});
        let result_type_key = format!("refinement/{form}/result-type");
        let result_type_id = json!({"package":FAMILY_MODEL_IDENTITY,
            "path":["scalar_type","integer"],"ordinal":0});
        let id_for = |key: &str| {
            if key == self_type {
                self_id.clone()
            } else if key == argument_type {
                argument_id.clone()
            } else if key == result_type_key {
                result_type_id.clone()
            } else {
                node_id(key)
            }
        };
        let mk_parameter = |name: &str, _ty: &str, level: &str| {
            let body = json!({"term":"aggregate","members":[
                {"term":"binding","name":"name","value":{"term":"literal","type":text_type,"value_kind":"text","value":name}},
                {"term":"binding","name":"level","value":{"term":"literal","type":node_id(INTEGER_KEY),"value_kind":"integer","value":level}}
            ]});
            let key = format!("refinement/{form}/parameter/{name}");
            (key, body)
        };
        let (self_key, self_parameter) = mk_parameter("self", &self_type, "0");
        let (argument_key, argument_parameter) = mk_parameter(
            if form == "process" { "step" } else { "target" },
            &argument_type,
            "1",
        );
        let (result_key, result_parameter) = mk_parameter("result", INTEGER_KEY, "1");
        let family = v2_all_families();
        for key in [
            BOOLEAN_KEY,
            INTEGER_KEY,
            &crate::support::checked_package::family_key("dddd"),
        ] {
            let node = family["semantic_graph"]["nodes"]
                .as_array()
                .expect("family nodes")
                .iter()
                .find(|node| node["node_id"] == node_id(key))
                .expect("family type or condition")
                .clone();
            let nodes = package["semantic_graph"]["nodes"]
                .as_array_mut()
                .expect("nodes");
            if !nodes
                .iter()
                .any(|existing| existing["node_id"] == node["node_id"])
            {
                nodes.push(node);
            }
        }
        let mut result_type_node = family["semantic_graph"]["nodes"]
            .as_array()
            .expect("family nodes")
            .iter()
            .find(|node| node["node_id"] == node_id(INTEGER_KEY))
            .expect("integer type")
            .clone();
        result_type_node["node_id"] = result_type_id.clone();
        result_type_node["semantic_type"] = result_type_id.clone();
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(result_type_node);
        let node = |key: &str,
                    tag: &str,
                    semantic_form: &str,
                    ty: &str,
                    deps: Vec<Value>,
                    role: &str,
                    body: Value| {
            {
                let mut node = json!({"node_id":id_for(key),"schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":tag,"semantic_form":semantic_form,"semantic_type":id_for(ty),
                "dependencies":deps,"occurrences":[{"role":role,"ordinal":0}],"body":body});
                crate::support::checked_package::carry_check_mode(&mut node);
                node
            }
        };
        let added = vec![
            node(
                &self_type,
                "composite_type",
                "reference",
                &self_type,
                vec![context.clone()],
                "type",
                self_body,
            ),
            node(
                &argument_type,
                "composite_type",
                "reference",
                &argument_type,
                vec![account],
                "type",
                argument_body,
            ),
            node(
                &self_key,
                "value",
                "parameter",
                &self_type,
                vec![],
                "expression",
                self_parameter,
            ),
            node(
                &argument_key,
                "value",
                "parameter",
                &argument_type,
                vec![],
                "expression",
                argument_parameter,
            ),
            node(
                &result_key,
                "value",
                "parameter",
                &result_type_key,
                vec![],
                "expression",
                result_parameter,
            ),
        ];
        for node in added {
            let nodes = package["semantic_graph"]["nodes"]
                .as_array_mut()
                .expect("nodes");
            if !nodes
                .iter()
                .any(|existing| existing["node_id"] == node["node_id"])
            {
                nodes.push(node);
            }
        }
        let condition = node_id(&crate::support::checked_package::family_key("dddd"));
        let mut positions = Vec::new();
        for (index, (clause, anchor_id, params)) in [
            ("invariant", context.clone(), vec![self_key.as_str()]),
            ("constraint", context.clone(), vec![self_key.as_str()]),
            (
                "precondition",
                anchor.clone(),
                vec![self_key.as_str(), argument_key.as_str()],
            ),
            (
                "postcondition",
                anchor.clone(),
                vec![
                    self_key.as_str(),
                    result_key.as_str(),
                    argument_key.as_str(),
                ],
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let members: Vec<Value> = params
                .iter()
                .map(|key| json!({"term":"reference","target":id_for(key)}))
                .collect();
            let body = json!({"term":"application","operator":"state_clause",
            "operation":{"identity":"filament.op.state.clause","laws":[],"mode":null,
                "member":{"kind":"state_clause","clause":clause},"leaves":[]},
            "result_type":node_id(BOOLEAN_KEY),"arguments":[
                {"term":"aggregate","members":members},
                {"term":"reference","target":anchor_id},
                {"term":"reference","target":condition}
            ]});
            let mut deps: Vec<Value> = params
                .iter()
                .map(|key| id_for(key))
                .chain([anchor_id, condition.clone()])
                .collect();
            deps.sort_by(node_id_order);
            deps.dedup();
            let position = package["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes")
                .len();
            positions.push(position);
            let key = format!("refinement/{form}/state-clause/{clause}/{index}");
            package["semantic_graph"]["nodes"]
                .as_array_mut()
                .expect("nodes")
                .push(node(
                    &key,
                    "state",
                    "state_clause",
                    BOOLEAN_KEY,
                    deps,
                    "claim",
                    body,
                ));
        }
        settle_refinement(&mut package, refinement);
        settle(&mut package);
        let source = package["lock"]["sources"][0].clone();
        let mut source_map = original_source_map.as_array().expect("source map").clone();
        for node in &package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")[original_nodes..]
        {
            let occurrence = &node["occurrences"][0];
            source_map.push(json!({"node_id":node["node_id"],"role":occurrence["role"],
                "ordinal":occurrence["ordinal"],"regions":[{"source":source,"start":10,"end":11}]}));
        }
        package["source_map"] = json!(source_map);
        refresh_identity(&mut package);
        assert_unique_node_ids(&package);
        let admitted = read(&package, &evidence);
        assert!(
            matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
            "{form}: {admitted:?}"
        );
        for position in positions {
            let mut wrong = package.clone();
            let old_clause = wrong["semantic_graph"]["nodes"][position]["node_id"].clone();
            wrong["semantic_graph"]["nodes"][position]["body"]["arguments"][0]["members"][0]
                ["target"] = node_id(&result_key);
            settle(&mut wrong);
            let new_clause = wrong["semantic_graph"]["nodes"][position]["node_id"].clone();
            let mut source_map = package["source_map"].clone();
            for entry in source_map.as_array_mut().expect("source map") {
                if entry["node_id"] == old_clause {
                    entry["node_id"] = new_clause.clone();
                }
            }
            wrong["source_map"] = source_map;
            refresh_identity(&mut wrong);
            assert_step_refusal(
                read(&wrong, &evidence),
                CheckedPackageRefusalCode::IllTyped,
                Some(CheckedPackageRefusalCause::OperatorIneligible),
                &format!("/semantic_graph/nodes/{position}/body/arguments/0"),
            );
        }
    }
}

/// The refinement step's row table, occurrence tables, lock-source list,
/// memory-model set and protocol node lists are charged at refinement loci
/// before they are made (FR-038-AC-504).
#[trace("TC-472", "FR-038-AC-504")]
#[test]
fn refinement_tables_are_charged_to_the_read_budget() {
    use crate::checked_package_v2_graph_read_storage::{
        assert_exact_and_one_short, stage_requests,
    };
    use filament_contract_model::{NativeJoinBudget, PackageReadStage};
    let (mut package, evidence, position) = memory_catalog_package();
    let rows = json!([
        {"source_class":"memory drain", "target":{"kind":"stutter"}},
        {"source_class":"memory flush", "target":{"kind":"any"}}
    ]);
    package["semantic_graph"]["nodes"][position]["body"]["steps"] = rows;
    settle_refinement(&mut package, position);
    keep_refinement_declaration_occurrence(&mut package, position);
    let key = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    let source = package["lock"]["sources"][0].clone();
    package["refinement_step_rows"] = json!((0..2)
        .map(|ordinal| json!({
            "node_id":key, "ordinal":ordinal,
            "region":{"source":source,"start":31+ordinal,"end":32+ordinal}
        }))
        .collect::<Vec<_>>());
    refresh_identity(&mut package);
    assert!(
        matches!(
            read(&package, &evidence),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "the stepped refinement admits: {:?}",
        read(&package, &evidence)
    );
    let bytes = canonical_indexed(&package);
    let reader = |budget: &mut NativeJoinBudget| {
        crate::fspec_read_proof::read_budget_and_account(
            &bytes,
            CheckedPackageReadLimits::bounded(),
            &evidence,
            budget,
        )
    };
    let requests = stage_requests(&reader, PackageReadStage::Graph);
    let refinement = requests
        .iter()
        .filter(|request| request.form == "refinement")
        .count();
    // Before the step charged its own tables it made no request at a
    // refinement locus: its row table, occurrence tables, lock-source list,
    // memory-model set and node lists were uncharged heap blocks.
    assert!(
        refinement > 0,
        "the refinement step charges its tables at its nodes"
    );
    assert_exact_and_one_short(&reader, &requests);
}

/// A read of a refinement with population, object and history rows reaches
/// its local-dependency vector (reference targets and application joins):
/// every graph-stage request, that vector's among them, is denied one byte
/// short and admitted at its exact allowance, and the refinement node makes
/// requests. The row-empty refinement is the control the history package's
/// extra requests are measured against. That vector's allocated == requested
/// equality is the lib test `local_dependencies_allocate_exactly_what_they_charge`.
/// The IDs an application reads out of Value members are charged only after
/// they are parsed until the body migration lands.
#[trace("TC-472", "FR-038-AC-504")]
#[test]
fn refinement_local_dependencies_are_charged_exactly() {
    use crate::checked_package_v2_graph_read_storage::{
        assert_exact_and_one_short, stage_requests,
    };
    use filament_contract_model::{NativeJoinBudget, PackageReadStage};
    let graph_requests = |package: &Value, evidence: &CheckedPackageEvidence| {
        let bytes = canonical_indexed(package);
        let read = move |budget: &mut NativeJoinBudget| {
            crate::fspec_read_proof::read_budget_and_account(
                &bytes,
                CheckedPackageReadLimits::bounded(),
                evidence,
                budget,
            )
        };
        let requests = stage_requests(&read, PackageReadStage::Graph);
        assert_exact_and_one_short(&read, &requests);
        requests
    };
    let (mut empty, evidence) = machine_package();
    row_empty_refinement(&mut empty);
    let control = graph_requests(&empty, &evidence);
    let (history, evidence, position, _, _, _) = ac5_history_package();
    let rows = graph_requests(&history, &evidence);
    assert!(
        rows.iter().any(|request| request.index == position),
        "the refinement node makes graph-stage requests"
    );
    assert!(
        rows.len() > control.len(),
        "history, population and object rows add requests to the dependency vector"
    );
}

/// Reading a refinement with population, object and history rows under a
/// read-storage allowance that denies part-way leaves no more unpaid memory
/// than reading the row-empty refinement does, and both stay within the fixed
/// bound.
#[trace("TC-472", "FR-038-AC-511")]
#[test]
fn refinement_rows_leave_no_more_unpaid_memory_than_the_empty_refinement() {
    use crate::fspec_read_proof::observation::{measure_at, unpaid, Counter, UNPAID_BOUND};
    struct Allocations;
    impl Counter for Allocations {
        fn measure(read: impl FnOnce()) -> u64 {
            allocation_counter::measure(read).bytes_total
        }
    }
    let worst_unpaid = |package: &Value, evidence: &CheckedPackageEvidence| {
        let bytes = canonical_indexed(package);
        let limits = CheckedPackageReadLimits::bounded();
        let whole = measure_at::<Allocations>(&bytes, evidence, limits, u64::MAX, u64::MAX);
        let total = whole.budget.read_storage_consumed();
        let mut worst = unpaid(&whole);
        for numerator in 1..8 {
            let read = measure_at::<Allocations>(
                &bytes,
                evidence,
                limits,
                u64::MAX,
                total / 8 * numerator,
            );
            worst = worst.max(unpaid(&read));
        }
        worst
    };
    let (mut empty, empty_evidence) = machine_package();
    row_empty_refinement(&mut empty);
    let (history, history_evidence, position, _, _, _) = ac5_history_package();
    let control = worst_unpaid(&empty, &empty_evidence);
    let rows = worst_unpaid(&history, &history_evidence);
    for (package, evidence) in [(&empty, &empty_evidence), (&history, &history_evidence)] {
        let result = read(package, evidence);
        assert!(
            matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
            "the ample read admits: {result:?}"
        );
    }
    let mut refused = history.clone();
    inject_refinement_row_defect(&mut refused, position);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&refused, &history_evidence) else {
        panic!("the wrong operation refuses");
    };
    assert!(
        refusal.loci[0]
            .path
            .as_ref()
            .is_some_and(|path| path.as_str().starts_with("/semantic_graph/nodes/")),
        "the refusal is a graph refusal: {:?}",
        refusal.loci
    );
    let refusal_unpaid = worst_unpaid(&refused, &history_evidence);
    assert!(
        refusal_unpaid <= UNPAID_BOUND,
        "a refused refinement leaves {refusal_unpaid} unpaid bytes, over the fixed bound"
    );
    assert!(
        control <= UNPAID_BOUND && rows <= UNPAID_BOUND,
        "unpaid memory stays within the fixed bound: control {control}, rows {rows}"
    );
    assert!(
        rows <= control,
        "rows add unpaid memory: control {control}, rows {rows}"
    );
}
