// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! TC-225: the V2 reader admits FSpec FR-451's `correspondence`/
//! `abstraction_relation` body and refuses every other shape with the code,
//! cause and locus FR-346 names, in reader order.
//!
//! Every case builds its package in-repo over a domain package document built
//! here (`ConfigVersion` with the fields `version` and `generation`, the
//! operations `attemptUpdate(next)` and `rebase(from, to)`, a subtype
//! `ConfigVersionDraft` that only inherits them, and `Both`, which inherits one
//! field name and one operation name from two supertypes). Node identities
//! use fixture-authored structural paths independent of body content.

use crate::support::checked_package::{
    INTEGER_KEY, canonical, evidence_with_document, node_id as fixture_node_id, nominal_package,
    rebuild_source_map, refresh_identity, select_model, settle, structural_id,
};
use filament_canonical::Limits;
use filament_contract_model::{
    CheckedNodeId, CheckedNodeKind, CheckedPackageReadLimits, CheckedPackageRefusal,
    CheckedPackageRefusalCause, CheckedPackageRefusalCode, CheckedPackageSidecarsRef,
    CheckedPackageSourceCorrespondenceRef, CheckedPackageV2, CheckedPackageV2ReadResult,
    CheckedTerm, CorrespondenceForm, encode_checked_package_v2,
};
use ix_trace_rs::trace;
use serde_json::{Value, json};
use std::collections::BTreeSet;

use CheckedPackageRefusalCause as Cause;
use CheckedPackageRefusalCode as Code;

pub(crate) const IDENTITY: &str = "acme/config";
const OTHER_IDENTITY: &str = "acme/other";
const CONFIG_VERSION: &str = "ix://acme/config/ConfigVersion";
const ADDRESS: &str = "ix://acme/config/Address";
const PAIR: &str = "ix://acme/config/Pair";
const STATUS: &str = "ix://acme/config/Status";
const RESULT: &str = "ix://acme/config/Result";
const DRAFT: &str = "ix://acme/config/ConfigVersionDraft";
const LEFT: &str = "ix://acme/config/Left";
const RIGHT: &str = "ix://acme/config/Right";
const BOTH: &str = "ix://acme/config/Both";
const NATIVE_INTEGER: &str = "ix://filament/native/Integer";
const POPULATION_A: &str = "ix://acme/config/PopulationA";
const POPULATION_B: &str = "ix://acme/config/PopulationB";
const RELATIONSHIP: &str = "ix://acme/config/relationship/ConfigVersion-links-ConfigVersion";

/// Model-owned fixtures use the current declaration key, including the
/// selected package and the declared model form. Other fixture keys remain
/// local to the synthetic checked package.
fn node_id(label: &str) -> Value {
    for identity in [IDENTITY, OTHER_IDENTITY] {
        if let Some(declared) = label.strip_prefix(&format!("model/{identity}/record_value_type/"))
        {
            return structural_id(
                identity,
                vec![json!("model"), json!("record_value_type"), json!(declared)],
                0,
            );
        }
        for form in ["tuple_value_type", "variant_type"] {
            if let Some(declared) = label.strip_prefix(&format!("model/{identity}/{form}/")) {
                return structural_id(
                    identity,
                    vec![json!("model"), json!(form), json!(declared)],
                    0,
                );
            }
        }
        if let Some(declared) = label.strip_prefix(&format!("model/{identity}/")) {
            return structural_id(
                identity,
                vec![json!("model"), json!("object_type"), json!(declared)],
                0,
            );
        }
    }
    if let Some(declared) = label.strip_prefix("population/") {
        return structural_id(
            IDENTITY,
            vec![json!("relation"), json!("population"), json!(declared)],
            0,
        );
    }
    if let Some(declared) = label.strip_prefix("relationship/") {
        return structural_id(
            IDENTITY,
            vec![json!("relation"), json!("relationship"), json!(declared)],
            0,
        );
    }
    fixture_node_id(label)
}

fn record_key() -> String {
    format!("model/{IDENTITY}/record_value_type/{ADDRESS}")
}

fn tuple_key() -> String {
    format!("model/{IDENTITY}/tuple_value_type/{PAIR}")
}

fn variant_key(identity: &str) -> String {
    format!("model/{IDENTITY}/variant_type/{identity}")
}

fn typed_node_id(label: &str) -> CheckedNodeId {
    serde_json::from_value(node_id(label)).expect("structural fixture node id")
}

/// The derived key of the anonymous `Integer` node (FR-038-AC-134).
const INTEGER: &str = INTEGER_KEY;
fn text_key() -> String {
    "scalar/text".to_owned()
}
fn population_body() -> Value {
    empty()
}

fn population_key(node: &str) -> String {
    format!("population/{node}")
}

fn population_a() -> &'static str {
    static KEY: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| population_key(POPULATION_A));
    &KEY
}

fn population_b() -> &'static str {
    static KEY: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| population_key(POPULATION_B));
    &KEY
}

// The domain package document.

fn slot(type_ref: &str) -> Value {
    json!({"typeRef": type_ref,
        "multiplicity": {"lower": 1, "upper": 1, "ordered": false, "unique": true}})
}

fn domain_field(owner: &str, name: &str) -> Value {
    json!({
        "identity": format!("{owner}/{name}"), "name": name, "typeRef": NATIVE_INTEGER,
        "presence": "required", "nullable": false, "defaultKind": "none",
        "multiplicity": {"lower": 1, "upper": 1, "ordered": false, "unique": true},
    })
}

/// An operation `owner/name` returning an Integer over the named parameters.
fn domain_operation(owner: &str, name: &str, parameters: &[&str]) -> Value {
    let identity = format!("{owner}/{name}");
    let params = parameters
        .iter()
        .map(|parameter| {
            let mut declared = slot(NATIVE_INTEGER);
            declared["identity"] = json!(format!("{identity}/{parameter}"));
            declared["name"] = json!(parameter);
            declared["presence"] = json!("required");
            declared
        })
        .collect::<Vec<_>>();
    json!({"identity": identity, "name": name, "params": params, "returns": slot(NATIVE_INTEGER)})
}

fn domain_type(
    node: &str,
    supertypes: &[&str],
    fields: Vec<Value>,
    operations: Vec<Value>,
) -> Value {
    json!({
        "identity": node, "displayName": node,
        "kind": {"module": IDENTITY, "name": "entity"},
        "roles": [], "constraints": [], "extensions": [], "unknownPolicy": "reject",
        "supertypes": supertypes, "fields": fields, "operations": operations,
    })
}

fn domain_population(identity: &str) -> Value {
    json!({
        "identity": identity,
        "displayName": identity.rsplit('/').next().expect("population name"),
        "kind": {"module": IDENTITY, "name": "population"},
        "members": [CONFIG_VERSION],
        "extent": "closed",
        "origin": {"source": {
            "sourceIdentity": "ix://acme/config/spec",
            "path": "config/populations.md",
            "startLine": 1,
            "startColumn": 1,
        }},
    })
}

pub(crate) fn domain_document() -> Value {
    let mut document = json!({
        "contractVersion": "2.0.0",
        "package": {"identity": IDENTITY, "version": "1.0.0"},
        "constructs": [{
            "kind": {"module": IDENTITY, "name": "entity"},
            "construct": {"meaning": "filament.meaning.model.object-type/v1"},
        }, {
            "kind": {"module": IDENTITY, "name": "population"},
            "construct": {"meaning": "filament.meaning.model.population/v1"},
        }],
        "types": [
            domain_type(
                CONFIG_VERSION,
                &[],
                vec![
                    domain_field(CONFIG_VERSION, "version"),
                    domain_field(CONFIG_VERSION, "generation"),
                ],
                vec![
                    domain_operation(CONFIG_VERSION, "attemptUpdate", &["next"]),
                    domain_operation(CONFIG_VERSION, "rebase", &["from", "to"]),
                ],
            ),
            domain_type(DRAFT, &[CONFIG_VERSION], vec![], vec![]),
            domain_type(
                LEFT,
                &[],
                vec![domain_field(LEFT, "shared")],
                vec![domain_operation(LEFT, "sharedCall", &[])],
            ),
            domain_type(
                RIGHT,
                &[],
                vec![domain_field(RIGHT, "shared")],
                vec![domain_operation(RIGHT, "sharedCall", &[])],
            ),
            domain_type(BOTH, &[LEFT, RIGHT], vec![], vec![]),
        ],
        "populations": [domain_population(POPULATION_A), domain_population(POPULATION_B)],
    });
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind": {"module": IDENTITY, "name": "record"},
            "construct": {"meaning": "filament.meaning.model.record-value-type/v1"}
        }));
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .extend([
            json!({
                "kind": {"module": IDENTITY, "name": "tuple"},
                "construct": {"meaning": "filament.meaning.model.tuple-value-type/v1"}
            }),
            json!({
                "kind": {"module": IDENTITY, "name": "variant"},
                "construct": {"meaning": "filament.meaning.model.variant-type/v1"}
            }),
        ]);
    document["types"].as_array_mut().expect("types").push({
        let mut record = domain_type(
            ADDRESS,
            &[],
            vec![
                domain_field(ADDRESS, "generation"),
                domain_field(ADDRESS, "version"),
            ],
            vec![],
        );
        record["kind"]["name"] = json!("record");
        record
    });
    document["types"].as_array_mut().expect("types").extend([
        json!({
            "identity": PAIR,
            "kind": {"module": IDENTITY, "name": "tuple"},
            "positions": [
                {"identity": format!("{PAIR}/p0"), "typeRef": NATIVE_INTEGER},
                {"identity": format!("{PAIR}/p1"), "typeRef": NATIVE_INTEGER},
            ]
        }),
        json!({
            "identity": STATUS,
            "kind": {"module": IDENTITY, "name": "variant"},
            "variants": [
                {"identity": format!("{STATUS}/Ready"), "name": "Ready"},
                {"identity": format!("{STATUS}/Idle"), "name": "Idle"},
            ]
        }),
        json!({
            "identity": RESULT,
            "kind": {"module": IDENTITY, "name": "variant"},
            "variants": [
                {"identity": format!("{RESULT}/Pair"), "name": "Pair", "payloadType": PAIR},
                {"identity": format!("{RESULT}/Other"), "name": "Other", "payloadType": PAIR},
            ]
        }),
    ]);
    document["types"][0]["relationships"] = json!([{
        "identity": RELATIONSHIP,
        "category": "structural", "composite": false, "direction": "bidirectional",
        "sourceEnd": {
            "type": CONFIG_VERSION, "role": "links",
            "multiplicity": {"lower": 0, "upper": 3, "ordered": true, "unique": false}
        },
        "targetEnd": {
            "type": CONFIG_VERSION, "role": "linkedBy",
            "multiplicity": {"lower": 0, "upper": 3, "ordered": false, "unique": true}
        },
        "origin": {"source": {"sourceIdentity": CONFIG_VERSION, "path": "config/relationships.md",
            "startLine": 1, "startColumn": 1}}
    }]);
    document
}

// The package.

fn empty() -> Value {
    json!({"term": "aggregate", "members": []})
}

fn plain(
    path: &str,
    tag: &str,
    form: &str,
    ty: &str,
    deps: &[&str],
    role: &str,
    body: Value,
) -> Value {
    {
        let mut node = json!({
            "node_id": node_id(path),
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

/// The authored path of a model declaration in this fixture.
fn model_key_in(identity: &str, node: &str) -> String {
    format!("model/{identity}/{node}")
}

fn key(node: &str) -> String {
    model_key_in(IDENTITY, node)
}

fn config_version() -> String {
    key(CONFIG_VERSION)
}

/// The object type nodes of the package, in this order.
fn object_types() -> Vec<String> {
    [CONFIG_VERSION, DRAFT, LEFT, RIGHT, BOTH]
        .iter()
        .map(|node| key(node))
        .collect()
}

/// The package every case builds on: a model root selects the domain
/// package, and the graph holds the object type, population and scalar nodes the
/// relation nodes name.
fn base() -> Value {
    let mut package = nominal_package(&[]);
    let mut nodes = vec![
        plain(
            INTEGER,
            "scalar_type",
            "integer",
            INTEGER,
            &[],
            "type",
            empty(),
        ),
        plain(
            &text_key(),
            "scalar_type",
            "text",
            &text_key(),
            &[],
            "type",
            empty(),
        ),
        plain(
            population_a(),
            "relation",
            "population",
            population_a(),
            &[],
            "type",
            population_body(),
        ),
        plain(
            population_b(),
            "relation",
            "population",
            population_b(),
            &[],
            "type",
            population_body(),
        ),
    ];
    nodes[2]["owner"] = json!({"kind": "model", "identity": IDENTITY, "node": POPULATION_A});
    nodes[3]["owner"] = json!({"kind": "model", "identity": IDENTITY, "node": POPULATION_B});
    for (declared, model) in [CONFIG_VERSION, DRAFT, LEFT, RIGHT, BOTH]
        .into_iter()
        .zip(object_types())
    {
        let mut node = plain(&model, "model", "object_type", &model, &[], "type", empty());
        node["owner"] = json!({"kind": "model", "identity": IDENTITY, "node": declared});
        nodes.push(node);
    }
    let mut record = plain(
        &record_key(),
        "model",
        "record_value_type",
        &record_key(),
        &[],
        "type",
        empty(),
    );
    record["owner"] = json!({"kind": "model", "identity": IDENTITY, "node": ADDRESS});
    nodes.push(record);
    for (form, declared) in [
        ("tuple_value_type", PAIR),
        ("variant_type", STATUS),
        ("variant_type", RESULT),
    ] {
        let key = format!("model/{IDENTITY}/{form}/{declared}");
        let mut node = plain(&key, "model", form, &key, &[], "type", empty());
        node["owner"] = json!({"kind": "model", "identity": IDENTITY, "node": declared});
        nodes.push(node);
    }
    package["semantic_graph"]["nodes"] = Value::Array(nodes);
    select_model(&mut package, IDENTITY);
    settled(package)
}

fn settled(mut package: Value) -> Value {
    rebuild_source_map(&mut package);
    refresh_identity(&mut package);
    package
}

fn nodes(package: &Value) -> &[Value] {
    package
        .pointer("/semantic_graph/nodes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn id_label(id: &Value) -> String {
    let path = id["path"].as_array().expect("structural path");
    if path.len() == 3 && path[0] == "model" && path[1] == "object_type" {
        return format!(
            "model/{}/{}",
            id["package"].as_str().expect("model package"),
            path[2].as_str().expect("model declaration")
        );
    }
    if path.len() == 3 && path[0] == "relation" && path[1] == "population" {
        return format!(
            "population/{}",
            path[2].as_str().expect("population declaration")
        );
    }
    if path.len() == 3 && path[0] == "relation" && path[1] == "relationship" {
        return format!(
            "relationship/{}",
            path[2].as_str().expect("relationship declaration")
        );
    }
    let parts = path
        .iter()
        .map(|part| part.as_str().expect("path segment"))
        .collect::<Vec<_>>();
    if parts.len() == 1 {
        parts[0].to_owned()
    } else {
        format!("qualified:{}", parts.join("/"))
    }
}

fn typed_id(id: &Value) -> CheckedNodeId {
    serde_json::from_value(id.clone()).expect("structural node id")
}

fn position(value: &Value, label: &str) -> usize {
    nodes(value)
        .iter()
        .position(|node| id_label(&node["node_id"]) == label)
        .unwrap_or_else(|| panic!("node {label}"))
}

fn with_nodes(mut package: Value, added: Vec<Value>) -> Value {
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend(added);
    settled(package)
}

/// Edits the node at `position` and re-derives the source map and identity;
/// the node's own `node_id` stays as the edit leaves it.
fn mutated(mut package: Value, position: usize, edit: impl FnOnce(&mut Value)) -> Value {
    edit(&mut package["semantic_graph"]["nodes"][position]);
    settled(package)
}

// The relation bodies.

fn object(ty: &str, rust_type: &[&str], fields: &[(&str, &str)]) -> Value {
    json!({
        "type": node_id(ty), "rust_type": rust_type,
        "fields": fields.iter().map(|(name, rust)| json!({"name": name, "rust_field": rust, "view": value_view(INTEGER, vec![])})).collect::<Vec<_>>(),
    })
}

fn population(population: &str, collection: &[&str]) -> Value {
    json!({"population": node_id(population), "collection": collection})
}

fn frame(
    context: &str,
    operation: &str,
    function: &[&str],
    receiver: &str,
    parameters: &[(&str, &str)],
) -> Value {
    json!({
        "context": node_id(context), "operation": operation, "function": function,
        "receiver": receiver,
        "parameters": parameters.iter().map(|(name, rust)| json!({"name": name, "rust_parameter": rust, "view": value_view(INTEGER, vec![])})).collect::<Vec<_>>(),
        "result_view": value_view(INTEGER, vec![]),
    })
}

fn value_view(type_id: &str, members: Vec<Value>) -> Value {
    json!({"type": node_id(type_id), "members": members})
}

fn body(objects: Vec<Value>, populations: Vec<Value>, frames: Vec<Value>) -> Value {
    json!({
        "term": "abstraction_relation",
        "objects": objects, "populations": populations, "frames": frames,
    })
}

fn relationship_binding(
    relationship: &str,
    collection: &[&str],
    source_position: Option<&str>,
    target_position: Option<&str>,
) -> Value {
    json!({
        "relationship": node_id(relationship),
        "collection": collection,
        "source": "from",
        "target": "to",
        "source_position": source_position,
        "target_position": target_position,
    })
}

/// `body` with every array in its canonical order.
fn ordered(mut body: Value) -> Value {
    let id = |value: &Value, member: &str| typed_id(&value[member]);
    let name = |value: &Value| value["name"].as_str().expect("a name").to_owned();
    for entry in body["objects"].as_array_mut().expect("objects").iter_mut() {
        entry["fields"]
            .as_array_mut()
            .expect("fields")
            .sort_by_key(name);
    }
    for entry in body["frames"].as_array_mut().expect("frames").iter_mut() {
        entry["parameters"]
            .as_array_mut()
            .expect("parameters")
            .sort_by_key(name);
    }
    body["objects"]
        .as_array_mut()
        .expect("objects")
        .sort_by_key(|entry| id(entry, "type"));
    body["populations"]
        .as_array_mut()
        .expect("populations")
        .sort_by_key(|entry| id(entry, "population"));
    if let Some(relationships) = body["relationships"].as_array_mut() {
        relationships.sort_by_key(|entry| id(entry, "relationship"));
    }
    body["frames"]
        .as_array_mut()
        .expect("frames")
        .sort_by_key(|entry| {
            (
                id(entry, "context"),
                entry["operation"].as_str().expect("operation").to_owned(),
            )
        });
    body
}

/// AC-1's body: one object, no population and one frame.
fn minimal() -> Value {
    ordered(body(
        vec![object(
            &config_version(),
            &["config_store", "ConfigVersion"],
            &[("version", "version")],
        )],
        vec![],
        vec![frame(
            &config_version(),
            "attemptUpdate",
            &["config_store", "attempt_update"],
            "self",
            &[("next", "next")],
        )],
    ))
}

/// A body with an entry of every array.
pub(crate) fn rich() -> Value {
    ordered(body(
        vec![object(
            &config_version(),
            &["config_store", "ConfigVersion"],
            &[("version", "version"), ("generation", "generation")],
        )],
        vec![population(population_a(), &["config_store", "versions"])],
        vec![frame(
            &config_version(),
            "rebase",
            &["config_store", "rebase"],
            "self",
            &[("from", "from"), ("to", "to")],
        )],
    ))
}

fn relation_key(position: usize) -> String {
    format!("relation/{position}")
}

/// Every entry and recursive value-view type target of `body`, unique and
/// structural ID order.
fn targets(body: &Value) -> Vec<Value> {
    let mut keys = BTreeSet::new();
    for (array, member) in [
        ("objects", "type"),
        ("populations", "population"),
        ("frames", "context"),
        ("relationships", "relationship"),
    ] {
        for entry in body[array].as_array().into_iter().flatten() {
            if let Ok(id) = serde_json::from_value::<CheckedNodeId>(entry[member].clone()) {
                keys.insert(id);
            }
        }
    }
    fn visit_view(view: &Value, keys: &mut BTreeSet<CheckedNodeId>) {
        if let Ok(id) = serde_json::from_value::<CheckedNodeId>(view["type"].clone()) {
            keys.insert(id);
        }
        for member in view["members"].as_array().into_iter().flatten() {
            visit_view(&member["view"], keys);
        }
    }
    for object in body["objects"].as_array().into_iter().flatten() {
        for field in object["fields"].as_array().into_iter().flatten() {
            visit_view(&field["view"], &mut keys);
        }
    }
    for frame in body["frames"].as_array().into_iter().flatten() {
        for parameter in frame["parameters"].as_array().into_iter().flatten() {
            visit_view(&parameter["view"], &mut keys);
        }
        if let Some(view) = frame.get("result_view").filter(|value| !value.is_null()) {
            visit_view(view, &mut keys);
        }
    }
    keys.into_iter()
        .map(|id| serde_json::to_value(id).expect("node id"))
        .collect()
}

fn relation_node_at(body: &Value, position: usize) -> Value {
    relation_node_named(body, &relation_key(position))
}

fn relation_node_named(body: &Value, id: &str) -> Value {
    let mut node = plain(
        id,
        "correspondence",
        "abstraction_relation",
        id,
        &[],
        "declaration",
        body.clone(),
    );
    node["dependencies"] = json!(targets(body));
    node
}

fn relation_node(body: &Value) -> Value {
    relation_node_at(body, 0)
}

fn relationship_key() -> String {
    format!("relationship/{RELATIONSHIP}")
}

fn relationship_body(source_position: Option<&str>, target_position: Option<&str>) -> Value {
    let mut body = rich();
    body["objects"][0]["identity"] = json!({"field": "key"});
    body["relationships"] = json!([relationship_binding(
        &relationship_key(),
        &["config_store", "links"],
        source_position,
        target_position,
    )]);
    ordered(body)
}

fn relationship_package(body: &Value) -> Value {
    let mut package = relations(std::slice::from_ref(body));
    let key = relationship_key();
    let mut node = plain(
        &key,
        "relation",
        "relationship",
        &key,
        &[],
        "declaration",
        empty(),
    );
    node["owner"] = json!({"kind": "model", "identity": IDENTITY, "node": RELATIONSHIP});
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("semantic graph nodes")
        .push(node);
    settled(package)
}

/// `base()` holding one relation node per body.
pub(crate) fn relations(bodies: &[Value]) -> Value {
    with_nodes(
        base(),
        bodies
            .iter()
            .enumerate()
            .map(|(position, body)| relation_node_at(body, position))
            .collect(),
    )
}

fn relations_named(entries: &[(&str, Value)]) -> Value {
    with_nodes(
        base(),
        entries
            .iter()
            .map(|(label, body)| relation_node_named(body, label))
            .collect(),
    )
}

/// The relation node of `body` in `package`.
fn at(package: &Value, body: &Value) -> usize {
    nodes(package)
        .iter()
        .position(|node| node["semantic_form"] == "abstraction_relation" && node["body"] == *body)
        .expect("relation body")
}

// Reading.

fn read(value: &Value) -> CheckedPackageV2ReadResult {
    read_over(value, &domain_document())
}

/// Reads `value` with `document` supplied as the selected domain package.
fn read_over(value: &Value, document: &Value) -> CheckedPackageV2ReadResult {
    let evidence = evidence_with_document(value, IDENTITY, document);
    CheckedPackageV2::read(
        &canonical(value),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    )
}

fn encode_admitted(package: &CheckedPackageV2) -> Vec<u8> {
    encode_checked_package_v2(
        package.name(),
        package.lock(),
        &package.graph().to_owned_wire(),
        CheckedPackageSourceCorrespondenceRef {
            source_map: package.source_map(),
            refinement_step_rows: package.refinement_step_rows(),
        },
        CheckedPackageSidecarsRef {
            temporal_clause_names: package.temporal_clause_names(),
            claim_names: package.claim_names(),
            operation_effects: None,
            operation_bodies: None,
            checked_term_data: package.checked_term_data(),
            temporal_bindings: package.temporal_bindings(),
            schedulability_claims: None,
        },
        package.capability_report(),
        package.diagnostics(),
        Limits::new(u64::MAX),
    )
    .expect("production checked-package encoder bytes")
}

fn admitted(case: &str, value: &Value) -> CheckedPackageV2 {
    match read(value) {
        CheckedPackageV2ReadResult::Admitted(package) => *package,
        other => panic!("{case}: expected admission, read {other:?}"),
    }
}

fn refused(case: &str, value: &Value) -> CheckedPackageRefusal {
    match read(value) {
        CheckedPackageV2ReadResult::Refused(refusal) => refusal,
        other => panic!("{case}: expected a refusal, read {other:?}"),
    }
}

/// Asserts the refusal's code, cause, pointer and (when given) locus identity.
fn expect(
    case: &str,
    value: &Value,
    code: Code,
    cause: Option<Cause>,
    path: &str,
    locus: Option<&str>,
) {
    let refusal = refused(case, value);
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
                .map(|id| serde_json::to_value(id).expect("locus id")),
            Some(node_id(locus)),
            "{case}: {refusal:?}"
        );
    }
}

fn expect_over(
    case: &str,
    value: &Value,
    document: &Value,
    code: Code,
    cause: Option<Cause>,
    path: &str,
    locus: Option<&str>,
) {
    let CheckedPackageV2ReadResult::Refused(refusal) = read_over(value, document) else {
        panic!("{case}: expected a refusal with the supplied domain document");
    };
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
                .map(|id| serde_json::to_value(id).expect("locus id")),
            Some(node_id(locus)),
            "{case}: {refusal:?}"
        );
    }
}

/// `/semantic_graph/nodes/{n}` followed by `suffix`.
fn at_node(position: usize, suffix: &str) -> String {
    format!("/semantic_graph/nodes/{position}{suffix}")
}

/// Trace: FSpec-FR-322-AC-553, FR-038-AC-495.
#[trace("FSpec-FR-322-AC-553", "FR-038-AC-495")]
#[test]
fn compact_model_correspondence_body_is_admitted_and_retained() {
    let literal_type = node_id(INTEGER);
    let body = json!({
        "term": "model_correspondence",
        "literal_types": [literal_type],
        "members": [{"type_ref": 0, "value": 7}],
    });
    let mut value = relations(std::slice::from_ref(&body));
    let position = at(&value, &body);
    value["semantic_graph"]["nodes"][position]["semantic_form"] = json!("model_correspondence");
    value["semantic_graph"]["nodes"][position]["dependencies"] = json!([node_id(INTEGER)]);

    let package = admitted("the compact model-correspondence body", &value);
    let node = package.graph().node(position).expect("position exists");
    assert_eq!(
        serde_json::to_value(&node.resolved_node().body).expect("typed body"),
        body
    );
}

/// Trace: FSpec-FR-322-AC-553, FR-038-AC-495.
#[trace("FSpec-FR-322-AC-553", "FR-038-AC-495")]
#[test]
fn model_correspondence_refuses_repeated_type_literals() {
    let old_body = json!({
        "term": "model_correspondence",
        "members": [{
            "type": node_id(INTEGER), "value_kind": "integer", "value": 7,
        }],
    });
    let mut value = relations(std::slice::from_ref(&old_body));
    let position = at(&value, &old_body);
    value["semantic_graph"]["nodes"][position]["semantic_form"] = json!("model_correspondence");
    value["semantic_graph"]["nodes"][position]["dependencies"] = json!([node_id(INTEGER)]);

    match read(&value) {
        CheckedPackageV2ReadResult::Refused(refusal) => {
            assert_eq!(refusal.code, Code::MalformedWire);
        }
        other => panic!("the old repeated-type body must refuse: {other:?}"),
    }
}

/// Trace: FSpec-FR-322-AC-553, FR-038-AC-495.
#[trace("FSpec-FR-322-AC-553", "FR-038-AC-495")]
#[test]
fn model_correspondence_rejects_closed_shape_and_empty_arrays() {
    let build = |body: &Value, dependencies: Vec<Value>| {
        let mut value = relations(std::slice::from_ref(body));
        let position = at(&value, body);
        value["semantic_graph"]["nodes"][position]["semantic_form"] = json!("model_correspondence");
        value["semantic_graph"]["nodes"][position]["dependencies"] = json!(dependencies);
        (value, position)
    };
    let cases = [
        (
            "extra body field",
            json!({"term":"model_correspondence", "literal_types":[node_id(INTEGER)], "members":[{"type_ref":0,"value":7}], "extra":true}),
            vec![node_id(INTEGER)],
            "/body",
        ),
        (
            "repeated member value kind",
            json!({"term":"model_correspondence", "literal_types":[node_id(INTEGER)], "members":[{"type_ref":0,"value_kind":"integer","value":7}]}),
            vec![node_id(INTEGER)],
            "/body/members/0",
        ),
        (
            "missing literal_types",
            json!({"term":"model_correspondence", "members":[{"type_ref":0,"value":7}]}),
            vec![],
            "/body",
        ),
        (
            "missing members",
            json!({"term":"model_correspondence", "literal_types":[node_id(INTEGER)]}),
            vec![node_id(INTEGER)],
            "/body",
        ),
        (
            "empty literal_types",
            json!({"term":"model_correspondence", "literal_types":[], "members":[{"type_ref":0,"value":7}]}),
            vec![],
            "/body/literal_types",
        ),
        (
            "empty members",
            json!({"term":"model_correspondence", "literal_types":[node_id(INTEGER)], "members":[]}),
            vec![node_id(INTEGER)],
            "/body/members",
        ),
        (
            "non-NodeRef table value",
            json!({"term":"model_correspondence", "literal_types":["not-a-node-ref"], "members":[{"type_ref":0,"value":7}]}),
            vec![],
            "/body/literal_types/0",
        ),
    ];
    for (case, body, dependencies, suffix) in cases {
        let (value, position) = build(&body, dependencies);
        expect(
            case,
            &value,
            Code::MalformedWire,
            None,
            &at_node(position, suffix),
            None,
        );
    }
}

/// Trace: FSpec-FR-322-AC-553, FR-038-AC-495.
#[trace("FSpec-FR-322-AC-553", "FR-038-AC-495")]
#[test]
fn model_correspondence_requires_table_ids_to_resolve_to_type_nodes() {
    let body = json!({
        "term": "model_correspondence",
        "literal_types": [node_id(population_a())],
        "members": [{"type_ref": 0, "value": 7}],
    });
    let mut value = relations(std::slice::from_ref(&body));
    let position = at(&value, &body);
    value["semantic_graph"]["nodes"][position]["semantic_form"] = json!("model_correspondence");
    value["semantic_graph"]["nodes"][position]["dependencies"] = json!([node_id(population_a())]);
    expect(
        "population node in the literal type table",
        &value,
        Code::IllTyped,
        Some(Cause::TypeMismatch),
        &at_node(position, "/body/members/0/value"),
        None,
    );
}

/// Trace: FSpec-FR-322-AC-553, FR-038-AC-495.
#[trace("FSpec-FR-322-AC-553", "FR-038-AC-495")]
#[test]
fn model_correspondence_requires_unsigned_integer_type_refs() {
    for type_ref in [json!("0"), json!(-1)] {
        let body = json!({
            "term": "model_correspondence",
            "literal_types": [node_id(INTEGER)],
            "members": [{"type_ref": type_ref, "value": 7}],
        });
        let mut value = relations(std::slice::from_ref(&body));
        let position = at(&value, &body);
        value["semantic_graph"]["nodes"][position]["semantic_form"] = json!("model_correspondence");
        value["semantic_graph"]["nodes"][position]["dependencies"] = json!([node_id(INTEGER)]);
        expect(
            "non-unsigned-integer type_ref",
            &value,
            Code::MalformedWire,
            None,
            &at_node(position, "/body/members/0/type_ref"),
            None,
        );
    }
}

/// Trace: FSpec-FR-322-AC-553, FR-038-AC-495.
#[trace("FSpec-FR-322-AC-553", "FR-038-AC-495")]
#[test]
fn model_correspondence_checks_each_literal_against_its_table_type() {
    let body = json!({
        "term": "model_correspondence",
        "literal_types": [node_id(INTEGER)],
        "members": [{"type_ref": 0, "value": "not-an-integer"}],
    });
    let mut value = relations(std::slice::from_ref(&body));
    let position = at(&value, &body);
    value["semantic_graph"]["nodes"][position]["semantic_form"] = json!("model_correspondence");
    value["semantic_graph"]["nodes"][position]["dependencies"] = json!([node_id(INTEGER)]);

    expect(
        "an invalid integer payload is refused for its table type",
        &value,
        Code::IllTyped,
        Some(Cause::TypeMismatch),
        &at_node(position, "/body/members/0/value"),
        None,
    );
}

/// Trace: FSpec-FR-322-AC-553, FR-038-AC-495.
#[trace("FSpec-FR-322-AC-553", "FR-038-AC-495")]
#[test]
fn model_correspondence_orders_types_by_canonical_encoded_node_ref_bytes() {
    let mut entries = vec![
        (node_id(INTEGER), json!(7)),
        (node_id(&text_key()), json!("seven")),
    ];
    entries.sort_by_key(|(type_id, _)| canonical(type_id));
    let literal_types = entries
        .iter()
        .map(|(type_id, _)| type_id.clone())
        .collect::<Vec<_>>();
    let members = entries
        .iter()
        .enumerate()
        .map(|(type_ref, (_, value))| json!({"type_ref": type_ref, "value": value}))
        .collect::<Vec<_>>();
    let body = json!({
        "term": "model_correspondence",
        "literal_types": literal_types,
        "members": members,
    });
    let mut value = relations(std::slice::from_ref(&body));
    let position = at(&value, &body);
    value["semantic_graph"]["nodes"][position]["semantic_form"] = json!("model_correspondence");
    value["semantic_graph"]["nodes"][position]["dependencies"] = json!(
        entries
            .iter()
            .map(|(type_id, _)| type_id.clone())
            .collect::<Vec<_>>()
    );
    admitted("canonical encoded-NodeRef order", &value);

    let mut reversed = entries;
    reversed.reverse();
    let bad_body = json!({
        "term": "model_correspondence",
        "literal_types": reversed.iter().map(|(type_id, _)| type_id.clone()).collect::<Vec<_>>(),
        "members": reversed.iter().enumerate().map(|(type_ref, (_, value))| {
            json!({"type_ref": type_ref, "value": value})
        }).collect::<Vec<_>>(),
    });
    let mut bad = relations(std::slice::from_ref(&bad_body));
    let position = at(&bad, &bad_body);
    bad["semantic_graph"]["nodes"][position]["semantic_form"] = json!("model_correspondence");
    bad["semantic_graph"]["nodes"][position]["dependencies"] = json!(
        reversed
            .iter()
            .map(|(type_id, _)| type_id.clone())
            .collect::<Vec<_>>()
    );
    expect(
        "descending canonical type references",
        &bad,
        Code::InvalidSemanticGraph,
        None,
        &at_node(position, "/body/literal_types/1"),
        None,
    );
}

/// Trace: FSpec-FR-322-AC-553, FR-038-AC-495.
#[trace("FSpec-FR-322-AC-553", "FR-038-AC-495")]
#[test]
fn model_correspondence_refuses_duplicate_unused_and_out_of_range_table_rows() {
    let integer = node_id(INTEGER);
    let duplicate_body = json!({
        "term": "model_correspondence",
        "literal_types": [integer.clone(), integer.clone()],
        "members": [{"type_ref": 0, "value": 7}],
    });
    let mut duplicate = relations(std::slice::from_ref(&duplicate_body));
    let position = at(&duplicate, &duplicate_body);
    duplicate["semantic_graph"]["nodes"][position]["semantic_form"] = json!("model_correspondence");
    duplicate["semantic_graph"]["nodes"][position]["dependencies"] = json!([integer.clone()]);
    expect(
        "duplicate type-table entry",
        &duplicate,
        Code::InvalidSemanticGraph,
        None,
        &at_node(position, "/body/literal_types/1"),
        None,
    );

    let out_of_range_body = json!({
        "term": "model_correspondence",
        "literal_types": [integer.clone()],
        "members": [{"type_ref": 1, "value": 7}],
    });
    let mut out_of_range = relations(std::slice::from_ref(&out_of_range_body));
    let position = at(&out_of_range, &out_of_range_body);
    out_of_range["semantic_graph"]["nodes"][position]["semantic_form"] =
        json!("model_correspondence");
    out_of_range["semantic_graph"]["nodes"][position]["dependencies"] = json!([integer.clone()]);
    expect(
        "out-of-range type_ref",
        &out_of_range,
        Code::InvalidSemanticGraph,
        None,
        &at_node(position, "/body/members/0/type_ref"),
        None,
    );

    let mut types = vec![integer.clone(), node_id(&text_key())];
    types.sort_by_key(canonical);
    let integer_ref = types
        .iter()
        .position(|type_id| type_id == &integer)
        .expect("integer type");
    let unused_body = json!({
        "term": "model_correspondence",
        "literal_types": types,
        "members": [{"type_ref": integer_ref, "value": 7}],
    });
    let mut unused = relations(std::slice::from_ref(&unused_body));
    let position = at(&unused, &unused_body);
    unused["semantic_graph"]["nodes"][position]["semantic_form"] = json!("model_correspondence");
    unused["semantic_graph"]["nodes"][position]["dependencies"] =
        unused_body["literal_types"].clone();
    let unused_index = unused_body["literal_types"]
        .as_array()
        .expect("type table")
        .iter()
        .position(|type_id| type_id != &integer)
        .expect("unused table entry");
    expect(
        "unused type-table entry",
        &unused,
        Code::InvalidSemanticGraph,
        None,
        &at_node(position, &format!("/body/literal_types/{unused_index}")),
        None,
    );
}

/// Trace: FSpec-FR-322-AC-553, FR-038-AC-495.
#[trace("FSpec-FR-322-AC-553", "FR-038-AC-495")]
#[test]
fn model_correspondence_large_member_table_obeys_read_work_budget() {
    let body = json!({
        "term": "model_correspondence",
        "literal_types": [node_id(INTEGER)],
        "members": (0..512)
            .map(|_| json!({"type_ref": 0, "value": 7}))
            .collect::<Vec<_>>(),
    });
    let mut value = relations(std::slice::from_ref(&body));
    let position = at(&value, &body);
    value["semantic_graph"]["nodes"][position]["semantic_form"] = json!("model_correspondence");
    value["semantic_graph"]["nodes"][position]["dependencies"] = json!([node_id(INTEGER)]);
    let bytes = canonical(&value);
    let evidence = evidence_with_document(&value, IDENTITY, &domain_document());
    let result = CheckedPackageV2::read_with_budget_bounded(
        &bytes,
        CheckedPackageReadLimits {
            work: 128,
            ..CheckedPackageReadLimits::bounded()
        },
        &evidence,
        &filament_contract_model::exact_fixture::bounds(),
        &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
    );
    let filament_contract_model::CheckedPackageV2BudgetedReadResult::Incomplete(incomplete) =
        result
    else {
        panic!(
            "member validation must stop on its strict work limit without a package: {result:?}"
        );
    };
    assert_eq!(
        incomplete.limit_kind,
        filament_contract_model::CheckedPackageLimit::Work
    );
    assert_eq!(incomplete.limit, 128);
    assert!(incomplete.path.as_ref().is_some_and(|path| {
        path.as_str()
            .starts_with(&at_node(position, "/body/members/"))
    }));
}

/// Trace: FSpec-FR-322-AC-553, FR-038-AC-495.
#[trace("FSpec-FR-322-AC-553", "FR-038-AC-495")]
#[test]
fn model_correspondence_large_type_table_obeys_read_work_budget() {
    let mut literal_types = (0..512)
        .map(|index| {
            structural_id(
                IDENTITY,
                vec![json!("table"), json!(format!("type-{index:04}"))],
                0,
            )
        })
        .collect::<Vec<_>>();
    literal_types.sort_by_key(canonical);
    let members = (0..literal_types.len())
        .map(|type_ref| json!({"type_ref": type_ref, "value": 7}))
        .collect::<Vec<_>>();
    let body = json!({
        "term": "model_correspondence",
        "literal_types": literal_types,
        "members": members,
    });
    let mut value = relations(std::slice::from_ref(&body));
    let position = at(&value, &body);
    value["semantic_graph"]["nodes"][position]["semantic_form"] = json!("model_correspondence");
    value["semantic_graph"]["nodes"][position]["dependencies"] = body["literal_types"].clone();
    let bytes = canonical(&value);
    let evidence = evidence_with_document(&value, IDENTITY, &domain_document());
    let result = CheckedPackageV2::read_with_budget_bounded(
        &bytes,
        CheckedPackageReadLimits {
            work: 128,
            ..CheckedPackageReadLimits::bounded()
        },
        &evidence,
        &filament_contract_model::exact_fixture::bounds(),
        &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
    );
    let filament_contract_model::CheckedPackageV2BudgetedReadResult::Incomplete(incomplete) =
        result
    else {
        panic!("type-table scan must stop on its strict work limit without a package: {result:?}");
    };
    assert_eq!(
        incomplete.limit_kind,
        filament_contract_model::CheckedPackageLimit::Work
    );
    assert_eq!(incomplete.limit, 128);
    assert!(incomplete.path.as_ref().is_some_and(|path| {
        path.as_str()
            .starts_with(&at_node(position, "/body/literal_types/"))
    }));
}

// AC-1.

/// ACs: FR-346-AC-1
#[trace("TC-225", "FR-346-AC-1", "FR-346-AC-10", "FR-349-AC-2")]
#[test]
fn tc_225_the_minimal_abstraction_relation_body_admits_with_its_structural_id() {
    let minimal = minimal();
    let value = relations(std::slice::from_ref(&minimal));
    let package = admitted("the minimal body", &value);
    let position = at(&value, &minimal);
    assert_eq!(
        package.node_kinds()[position],
        CheckedNodeKind::Correspondence(CorrespondenceForm::AbstractionRelation)
    );
    let node = &package
        .graph()
        .node(position)
        .expect("graph position exists")
        .to_owned_wire();
    assert_eq!(node.node_id, typed_node_id(&relation_key(0)));
    assert_eq!(node.semantic_type, node.node_id);
    assert_eq!(
        serde_json::to_value(&node.body).expect("typed relation body"),
        minimal
    );
    let Some(CheckedTerm::AbstractionRelation {
        objects,
        populations,
        frames,
        ..
    }) = package.term(&node.node_id)
    else {
        panic!("admitted relation must have a typed relation body");
    };
    assert_eq!(objects.len(), 1);
    assert_eq!(
        objects[0].fields[0].view.type_id,
        typed_id(&node_id(INTEGER))
    );
    assert!(objects[0].fields[0].view.member_map().is_empty());
    assert!(populations.is_empty());
    assert_eq!(frames.len(), 1);
    assert_eq!(
        serde_json::to_value(package.term(&node.node_id)).expect("typed relation serializes"),
        serde_json::to_value(&node.body).expect("typed relation body")
    );
    assert_eq!(
        node.dependencies,
        vec![
            typed_node_id(&config_version()),
            typed_id(&node_id(INTEGER))
        ],
        "body and value-view targets are unique and node-ID ordered"
    );
}

/// ACs: FR-451-AC-11, FR-451-AC-12
#[trace("TC-412", "FR-451-AC-11", "FR-451-AC-12")]
#[test]
fn tc_412_abstraction_relation_retains_identity_and_relationship_extent_projection() {
    let body = relationship_body(Some("from_position"), None);
    let value = relationship_package(&body);
    let package = admitted("identity and ordered relationship projection", &value);
    let node = &nodes(&value)[at(&value, &body)];
    let Some(CheckedTerm::AbstractionRelation {
        objects,
        relationships,
        ..
    }) = package.term(&typed_id(&node["node_id"]))
    else {
        panic!("admitted relation has typed object and relationship projections");
    };
    assert_eq!(
        objects[0]
            .identity
            .as_ref()
            .map(|identity| identity.field.as_ref()),
        Some("key")
    );
    assert_eq!(relationships.len(), 1);
    assert_eq!(
        relationships[0].relationship,
        typed_id(&node_id(&relationship_key()))
    );
    assert_eq!(
        relationships[0]
            .collection
            .iter()
            .map(|segment| segment.as_ref())
            .collect::<Vec<_>>(),
        ["config_store", "links"]
    );
    assert_eq!(relationships[0].source.as_ref(), "from");
    assert_eq!(relationships[0].target.as_ref(), "to");
    assert_eq!(
        relationships[0].source_position.as_deref(),
        Some("from_position")
    );
    assert_eq!(relationships[0].target_position, None);
    assert_eq!(
        serde_json::to_value(package.term(&typed_id(&node["node_id"])))
            .expect("typed relation serializes"),
        body
    );
}

/// ACs: FR-451-AC-12
#[trace("TC-412", "FR-451-AC-12")]
#[test]
fn tc_412_ordered_relationship_end_requires_its_position_projection() {
    let body = relationship_body(None, None);
    let value = relationship_package(&body);
    let body_position = at(&value, &body);
    expect(
        "missing ordered source position",
        &value,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &at_node(body_position, "/body/relationships/0/source_position"),
        Some(&relationship_key()),
    );
}

/// ACs: FR-451-AC-12
#[trace("TC-412", "FR-451-AC-12")]
#[test]
fn tc_412_relationship_binding_rejects_a_population_target() {
    let mut body = relationship_body(Some("from_position"), None);
    body["relationships"][0]["relationship"] = node_id(population_a());
    let value = relations(std::slice::from_ref(&body));
    let body_position = at(&value, &body);
    expect(
        "population as a relationship target",
        &value,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &at_node(body_position, "/body/relationships/0"),
        Some(population_a()),
    );
}

/// Trace: FR-451-AC-1
#[trace("TC-225", "FR-346-AC-10", "FR-451-AC-1")]
#[test]
fn tc_225_recursive_value_views_are_retained_in_the_admitted_member_map() {
    let mut document = domain_document();
    document["types"][0]["fields"][0]["typeRef"] = json!(ADDRESS);
    let mut relation = minimal();
    relation["objects"][0]["fields"][0]["view"] = value_view(
        &record_key(),
        vec![
            json!({"name":"generation", "rust_name":"generation", "view":value_view(INTEGER, vec![])}),
            json!({"name":"version", "rust_name":"version", "view":value_view(INTEGER, vec![])}),
        ],
    );
    let value = relations(std::slice::from_ref(&relation));
    let package = match read_over(&value, &document) {
        CheckedPackageV2ReadResult::Admitted(package) => *package,
        other => panic!("a recursive value view must admit, read {other:?}"),
    };
    let node = &nodes(&value)[at(&value, &relation)];
    let Some(CheckedTerm::AbstractionRelation { objects, .. }) =
        package.term(&typed_id(&node["node_id"]))
    else {
        panic!("admitted relation has a typed body");
    };
    let field = &objects[0].fields[0];
    assert_eq!(field.view.type_id, typed_id(&node_id(&record_key())));
    assert_eq!(field.view.member_map().len(), 2);
    assert_eq!(field.view.member_map()[0].name.as_ref(), "generation");
    assert_eq!(field.view.member_map()[0].rust_name.as_ref(), "generation");
    assert_eq!(
        field.view.member_map()[0].view.type_id,
        typed_id(&node_id(INTEGER))
    );
    assert_eq!(
        serde_json::to_value(&objects[0]).expect("checked view encodes"),
        relation["objects"][0]
    );
    let encoded = encode_admitted(&package);
    let evidence = evidence_with_document(&value, IDENTITY, &document);
    let round_trip =
        match CheckedPackageV2::read(&encoded, CheckedPackageReadLimits::bounded(), &evidence) {
            CheckedPackageV2ReadResult::Admitted(package) => *package,
            other => panic!("encoded recursive view round trips, read {other:?}"),
        };
    assert_eq!(
        round_trip.term(&typed_id(&node["node_id"])),
        package.term(&typed_id(&node["node_id"]))
    );
    let Some(CheckedTerm::AbstractionRelation { objects, .. }) =
        round_trip.term(&typed_id(&node["node_id"]))
    else {
        panic!("production-encoded relation retains its typed body");
    };
    let member_map = objects[0].fields[0].view.member_map();
    assert_eq!(member_map.len(), 2);
    assert_eq!(member_map[0].view.type_id, typed_id(&node_id(INTEGER)));
    assert_eq!(member_map[1].view.type_id, typed_id(&node_id(INTEGER)));
}

/// Trace: FR-451-AC-1
#[trace("TC-225", "FR-346-AC-4", "FR-346-AC-10", "FR-451-AC-1")]
#[test]
fn tc_225_recursive_value_views_check_child_types_order_dependencies_and_depth() {
    let mut document = domain_document();
    document["types"][0]["fields"][0]["typeRef"] = json!(ADDRESS);
    let mut reset = domain_operation(CONFIG_VERSION, "reset", &[]);
    reset.as_object_mut().expect("operation").remove("returns");
    document["types"][0]["operations"]
        .as_array_mut()
        .expect("operations")
        .push(reset);

    let mut wrong_child = minimal();
    wrong_child["objects"][0]["fields"][0]["view"] = value_view(
        &record_key(),
        vec![json!({
            "name":"generation", "rust_name":"generation",
            "view":value_view(&text_key(), vec![])
        })],
    );
    let wrong_child_package = relations(std::slice::from_ref(&wrong_child));
    let wrong_child_node = at(&wrong_child_package, &wrong_child);
    expect_over(
        "nested view has wrong effective member type",
        &wrong_child_package,
        &document,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &at_node(
            wrong_child_node,
            "/body/objects/0/fields/0/view/members/0/view",
        ),
        Some(&record_key()),
    );

    let mut nested_order = minimal();
    nested_order["objects"][0]["fields"][0]["view"] = value_view(
        INTEGER,
        vec![json!({
            "name":"holder", "rust_name":"holder",
            "view":value_view(INTEGER, vec![
                json!({"name":"zeta", "rust_name":"zeta", "view":value_view(INTEGER, vec![])}),
                json!({"name":"alpha", "rust_name":"alpha", "view":value_view(INTEGER, vec![])}),
            ])
        })],
    );
    let nested_order_package = relations(std::slice::from_ref(&nested_order));
    let nested_order_node = at(&nested_order_package, &nested_order);
    expect(
        "nested value-view member order",
        &nested_order_package,
        Code::InvalidSemanticGraph,
        None,
        &at_node(
            nested_order_node,
            "/body/objects/0/fields/0/view/members/0/view/members",
        ),
        Some(&relation_key(0)),
    );

    let recursive = {
        let mut relation = minimal();
        relation["objects"][0]["fields"][0]["view"] = value_view(
            &record_key(),
            vec![json!({
                "name":"generation", "rust_name":"generation",
                "view":value_view(INTEGER, vec![])
            })],
        );
        relation["frames"][0]["operation"] = json!("reset");
        relation["frames"][0]["parameters"] = json!([]);
        relation["frames"][0]["result_view"] = Value::Null;
        relation
    };
    let mut omitted_dependency = relations(std::slice::from_ref(&recursive));
    let omitted_node = at(&omitted_dependency, &recursive);
    let mut dependencies = targets(&recursive);
    dependencies.retain(|target| target != &node_id(INTEGER));
    omitted_dependency["semantic_graph"]["nodes"][omitted_node]["dependencies"] =
        Value::Array(dependencies);
    expect_over(
        "nested-only omitted dependency",
        &omitted_dependency,
        &document,
        Code::InvalidSemanticGraph,
        None,
        &at_node(omitted_node, ""),
        Some(&relation_key(0)),
    );

    let mut deep = value_view(INTEGER, vec![]);
    deep["unexpected"] = json!(true);
    let mut deep_suffix = String::from("/body/objects/0/fields/0/view");
    for _ in 0..8 {
        deep = value_view(
            INTEGER,
            vec![json!({"name":"nested", "rust_name":"nested", "view":deep})],
        );
        deep_suffix.push_str("/members/0/view");
    }
    let mut deep_relation = minimal();
    deep_relation["objects"][0]["fields"][0]["view"] = deep;
    let deep_package = relations(std::slice::from_ref(&deep_relation));
    let deep_node = at(&deep_package, &deep_relation);
    expect(
        "deep nested malformed value view",
        &deep_package,
        Code::InvalidSemanticGraph,
        None,
        &at_node(deep_node, &deep_suffix),
        None,
    );

    let mut unordered_leaf = value_view(
        INTEGER,
        vec![
            json!({"name":"zeta", "rust_name":"zeta", "view":value_view(INTEGER, vec![])}),
            json!({"name":"alpha", "rust_name":"alpha", "view":value_view(INTEGER, vec![])}),
        ],
    );
    let mut order_suffix = String::from("/body/objects/0/fields/0/view");
    for _ in 0..8 {
        unordered_leaf = value_view(
            INTEGER,
            vec![json!({
                "name":"nested", "rust_name":"nested", "view":unordered_leaf
            })],
        );
        order_suffix.push_str("/members/0/view");
    }
    order_suffix.push_str("/members");
    let mut deep_order = minimal();
    deep_order["objects"][0]["fields"][0]["view"] = unordered_leaf;
    let deep_order_package = relations(std::slice::from_ref(&deep_order));
    let deep_order_node = at(&deep_order_package, &deep_order);
    expect(
        "deep nested member order",
        &deep_order_package,
        Code::InvalidSemanticGraph,
        None,
        &at_node(deep_order_node, &order_suffix),
        Some(&relation_key(0)),
    );

    let mut malformed_type = value_view(INTEGER, vec![]);
    malformed_type["type"] = json!({"unexpected":"node-id member"});
    let mut type_suffix = String::from("/body/objects/0/fields/0/view");
    for _ in 0..8 {
        malformed_type = value_view(
            INTEGER,
            vec![json!({
                "name":"nested", "rust_name":"nested", "view":malformed_type
            })],
        );
        type_suffix.push_str("/members/0/view");
    }
    type_suffix.push_str("/type");
    let mut deep_type = minimal();
    deep_type["objects"][0]["fields"][0]["view"] = malformed_type;
    let deep_type_package = relations(std::slice::from_ref(&deep_type));
    let deep_type_node = at(&deep_type_package, &deep_type);
    expect(
        "deep malformed value-view type key",
        &deep_type_package,
        Code::MalformedWire,
        None,
        &at_node(deep_type_node, &type_suffix),
        Some(&relation_key(0)),
    );
}

/// Trace: FR-451-AC-1
#[trace("TC-225", "FR-346-AC-10", "FR-451-AC-1")]
#[test]
fn tc_225_value_view_member_kinds_are_checked_through_the_strict_package_reader() {
    let cases = [
        (
            "record field",
            record_key(),
            ADDRESS,
            "generation",
            "version",
            "missingField",
            INTEGER.to_owned(),
            text_key(),
            Code::IllTyped,
            Cause::OperatorIneligible,
        ),
        (
            "enum case",
            variant_key(STATUS),
            STATUS,
            "Ready",
            "Idle",
            "MissingCase",
            variant_key(STATUS),
            INTEGER.to_owned(),
            Code::InvalidModelBinding,
            Cause::MalformedDeclaration,
        ),
        (
            "union variant",
            variant_key(RESULT),
            RESULT,
            "Pair",
            "Other",
            "MissingVariant",
            tuple_key(),
            variant_key(STATUS),
            Code::InvalidModelBinding,
            Cause::MalformedDeclaration,
        ),
        (
            "tuple position",
            tuple_key(),
            PAIR,
            "0",
            "1",
            "2",
            INTEGER.to_owned(),
            text_key(),
            Code::InvalidModelBinding,
            Cause::MalformedDeclaration,
        ),
    ];

    for (
        kind,
        root_type,
        fsl_type,
        name,
        renamed,
        unknown,
        child_type,
        wrong_type,
        unknown_code,
        unknown_cause,
    ) in cases
    {
        let mut document = domain_document();
        document["types"][0]["fields"][0]["typeRef"] = json!(fsl_type);
        let relation = |member_name: &str, nested_type: &str| {
            let rust_name = if kind == "tuple position" {
                member_name
            } else {
                "mapped_member"
            };
            let mut body = minimal();
            body["objects"][0]["fields"][0]["view"] = value_view(
                &root_type,
                vec![json!({
                    "name":member_name,
                    "rust_name":rust_name,
                    "view":value_view(nested_type, vec![])
                })],
            );
            body
        };
        for member_name in [name, renamed] {
            let body = relation(member_name, &child_type);
            let package = relations(std::slice::from_ref(&body));
            match read_over(&package, &document) {
                CheckedPackageV2ReadResult::Admitted(_) => {}
                other => panic!("{kind} member {member_name} must admit, read {other:?}"),
            }
        }

        let body = relation(unknown, &child_type);
        let package = relations(std::slice::from_ref(&body));
        let position = at(&package, &body);
        expect_over(
            &format!("unknown {kind} member"),
            &package,
            &document,
            unknown_code,
            Some(unknown_cause),
            &at_node(position, "/body/objects/0/fields/0/view/members/0"),
            Some(&root_type),
        );

        let body = relation(name, &wrong_type);
        let package = relations(std::slice::from_ref(&body));
        let position = at(&package, &body);
        expect_over(
            &format!("wrong {kind} nested type"),
            &package,
            &document,
            Code::InvalidModelBinding,
            Some(Cause::MalformedDeclaration),
            &at_node(position, "/body/objects/0/fields/0/view/members/0/view"),
            Some(&root_type),
        );
    }

    let mut scalar = minimal();
    scalar["objects"][0]["fields"][0]["view"] = value_view(
        INTEGER,
        vec![json!({
            "name":"notAMember",
            "rust_name":"not_a_member",
            "view":value_view(INTEGER, vec![])
        })],
    );
    let package = relations(std::slice::from_ref(&scalar));
    let position = at(&package, &scalar);
    expect(
        "scalar value type has no members",
        &package,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &at_node(position, "/body/objects/0/fields/0/view/members"),
        Some(INTEGER),
    );
}

/// Trace: FR-451-AC-1
#[trace("TC-225", "FR-346-AC-10", "FR-451-AC-1")]
#[test]
fn tc_225_unit_and_non_unit_result_views_follow_the_declared_result_type() {
    let mut document = domain_document();
    let mut reset = domain_operation(CONFIG_VERSION, "reset", &[]);
    reset.as_object_mut().expect("operation").remove("returns");
    document["types"][0]["operations"]
        .as_array_mut()
        .expect("operations")
        .push(reset);

    let mut unit = minimal();
    unit["frames"][0]["operation"] = json!("reset");
    unit["frames"][0]["parameters"] = json!([]);
    unit["frames"][0]["result_view"] = Value::Null;
    let unit_package = relations(std::slice::from_ref(&unit));
    match read_over(&unit_package, &document) {
        CheckedPackageV2ReadResult::Admitted(_) => {}
        other => panic!("unit result with a null view must admit, read {other:?}"),
    }

    let mut unexpected = unit.clone();
    unexpected["frames"][0]["result_view"] = value_view(INTEGER, vec![]);
    let unexpected_package = relations(std::slice::from_ref(&unexpected));
    let unexpected_node = at(&unexpected_package, &unexpected);
    expect_over(
        "unit result has a value view",
        &unexpected_package,
        &document,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &at_node(unexpected_node, "/body/frames/0/result_view"),
        Some(&config_version()),
    );

    // The ordinary attemptUpdate frame remains the non-unit control: its
    // required Integer result is represented by the fixture's value view.
    assert!(matches!(
        read_over(&relations(std::slice::from_ref(&minimal())), &document),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

/// Trace: FR-451-AC-1
#[trace("TC-225", "FR-346-AC-10", "FR-451-AC-1")]
#[test]
fn tc_225_value_views_reject_unknown_fields_and_duplicate_members() {
    let mut unknown = minimal();
    unknown["objects"][0]["fields"][0]["view"]["unexpected"] = json!(true);
    let unknown_value = relations(std::slice::from_ref(&unknown));
    expect(
        "unknown value-view member",
        &unknown_value,
        Code::InvalidSemanticGraph,
        None,
        &at_node(
            at(&unknown_value, &unknown),
            "/body/objects/0/fields/0/view",
        ),
        None,
    );

    let mut missing = minimal();
    missing["objects"][0]["fields"][0]
        .as_object_mut()
        .expect("field entry")
        .remove("view");
    let missing_value = relations(std::slice::from_ref(&missing));
    expect(
        "missing field value view",
        &missing_value,
        Code::InvalidSemanticGraph,
        None,
        &at_node(at(&missing_value, &missing), "/body/objects/0/fields/0"),
        None,
    );

    let mut missing_result = minimal();
    missing_result["frames"][0]
        .as_object_mut()
        .expect("frame entry")
        .remove("result_view");
    let missing_result_value = relations(std::slice::from_ref(&missing_result));
    expect(
        "missing result view",
        &missing_result_value,
        Code::InvalidSemanticGraph,
        None,
        &at_node(at(&missing_result_value, &missing_result), "/body/frames/0"),
        None,
    );

    let mut document = domain_document();
    document["types"][0]["fields"][0]["typeRef"] = json!(ADDRESS);
    let mut duplicate = minimal();
    duplicate["objects"][0]["fields"][0]["view"] = value_view(
        &record_key(),
        vec![
            json!({"name":"generation", "rust_name":"generation", "view":value_view(INTEGER, vec![])}),
            json!({"name":"generation", "rust_name":"other_generation", "view":value_view(INTEGER, vec![])}),
        ],
    );
    let duplicate_value = relations(std::slice::from_ref(&duplicate));
    let CheckedPackageV2ReadResult::Refused(refusal) = read_over(&duplicate_value, &document)
    else {
        panic!("duplicate FSL member mapping must refuse");
    };
    assert_eq!(refusal.code, Code::InvalidModelBinding);
    assert_eq!(refusal.cause, Some(Cause::ConflictingBinding));
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(
            at_node(
                at(&duplicate_value, &duplicate),
                "/body/objects/0/fields/0/view/members/1",
            )
            .as_str()
        )
    );

    let mut duplicate_rust = minimal();
    duplicate_rust["objects"][0]["fields"][0]["view"] = value_view(
        &record_key(),
        vec![
            json!({"name":"generation", "rust_name":"same", "view":value_view(INTEGER, vec![])}),
            json!({"name":"version", "rust_name":"same", "view":value_view(INTEGER, vec![])}),
        ],
    );
    let duplicate_rust_value = relations(std::slice::from_ref(&duplicate_rust));
    let CheckedPackageV2ReadResult::Refused(refusal) = read_over(&duplicate_rust_value, &document)
    else {
        panic!("duplicate Rust member mapping must refuse");
    };
    assert_eq!(refusal.code, Code::InvalidModelBinding);
    assert_eq!(refusal.cause, Some(Cause::ConflictingBinding));
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(
            at_node(
                at(&duplicate_rust_value, &duplicate_rust),
                "/body/objects/0/fields/0/view/members/1",
            )
            .as_str()
        )
    );
}

/// The relation's object-field entry reads the selected type's field table.
/// `Draft` inherits `ConfigVersion`'s two fields and declares `extra`, so a
/// full read of the same selected document costs one more unit when the entry
/// names `Draft`.
#[trace("TC-227", "FR-038-AC-144")]
#[test]
fn tc_227_an_abstraction_field_entry_charges_its_effective_table_end_to_end() {
    let mut document = domain_document();
    document["types"][1]["fields"] = json!([domain_field(DRAFT, "extra")]);
    let smallest = |model: &str| {
        let body = ordered(body(
            vec![object(
                model,
                &["config_store", "Version"],
                &[("version", "version")],
            )],
            vec![],
            vec![],
        ));
        let value = with_nodes(base(), vec![relation_node(&body)]);
        let evidence = evidence_with_document(&value, IDENTITY, &document);
        let read = |work| {
            let mut limits = CheckedPackageReadLimits::bounded();
            limits.work = work;
            CheckedPackageV2::read(&canonical(&value), limits, &evidence)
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
        low
    };
    assert_eq!(smallest(&key(DRAFT)), smallest(&config_version()) + 1);
}

/// ACs: FR-346-AC-1
#[trace("TC-225", "FR-346-AC-1", "FR-346-AC-10")]
#[test]
fn tc_225_empty_tuple_field_and_raw_identifier_bodies_admit() {
    for (case, body) in [
        ("all three arrays empty", body(vec![], vec![], vec![])),
        ("a body with an entry of every array", rich()),
        (
            "a tuple-field index and a raw identifier",
            ordered(body(
                vec![object(
                    &config_version(),
                    &["r#type"],
                    &[("version", "0"), ("generation", "r#type")],
                )],
                vec![population(population_a(), &["r#match", "collection"])],
                vec![frame(
                    &config_version(),
                    "attemptUpdate",
                    &["r#fn"],
                    "r#type",
                    &[("next", "r#next")],
                )],
            )),
        ),
        (
            "a multi-digit tuple-field index",
            ordered(body(
                vec![object(&config_version(), &["pair"], &[("version", "10")])],
                vec![],
                vec![],
            )),
        ),
    ] {
        let value = relations(std::slice::from_ref(&body));
        let package = admitted(case, &value);
        assert_eq!(
            package
                .document_held_id(at(&value, &body))
                .expect("graph node")
                .clone(),
            typed_node_id(&relation_key(0)),
            "{case}"
        );
    }
}

/// ACs: FR-346-AC-1
#[trace("TC-225", "FR-346-AC-1")]
#[test]
fn tc_225_an_unrecognized_correspondence_form_still_refuses_at_semantic_form() {
    let minimal = minimal();
    let value = relations(std::slice::from_ref(&minimal));
    let position = at(&value, &minimal);
    let value = mutated(value, position, |node| {
        node["semantic_form"] = json!("abstraction_relations");
    });
    expect(
        "an unrecognized form",
        &value,
        Code::InvalidSemanticGraph,
        None,
        &at_node(position, "/semantic_form"),
        None,
    );
}

// AC-2.

fn application(operator: &str, identity: &str) -> Value {
    json!({
        "term": "application", "operator": operator,
        "operation": {"identity": identity, "laws": [], "mode": null, "member": null, "leaves": []},
        "result_type": node_id(INTEGER),
        "arguments": [{"term": "reference", "target": node_id(INTEGER)}],
    })
}

/// ACs: FR-346-AC-2
#[trace("TC-225", "FR-346-AC-2", "FR-349-AC-4")]
#[test]
fn tc_225_a_body_off_its_closed_shape_refuses_without_a_cause() {
    type Edit = Box<dyn Fn(&mut Value)>;
    let rich = rich();
    let value = relations(std::slice::from_ref(&rich));
    let n = at(&value, &rich);
    let cases: Vec<(&str, Edit, &str)> = vec![
        (
            "a body missing frames",
            Box::new(|node| {
                node["body"].as_object_mut().expect("body").remove("frames");
            }),
            "/body",
        ),
        (
            "a body with a fourth member",
            Box::new(|node| node["body"]["extra"] = json!([])),
            "/body",
        ),
        (
            "a member of the wrong type",
            Box::new(|node| node["body"]["objects"] = json!(5)),
            "/body",
        ),
        (
            "a term of aggregate",
            Box::new(|node| node["body"]["term"] = json!("aggregate")),
            "/body",
        ),
        (
            "an objects entry missing fields",
            Box::new(|node| {
                node["body"]["objects"][0]
                    .as_object_mut()
                    .expect("entry")
                    .remove("fields");
            }),
            "/body/objects/0",
        ),
        (
            "a type that is not a node key",
            Box::new(|node| node["body"]["objects"][0]["type"] = json!("a name")),
            "/body/objects/0",
        ),
        (
            "an empty rust_type",
            Box::new(|node| node["body"]["objects"][0]["rust_type"] = json!([])),
            "/body/objects/0",
        ),
        (
            "an objects entry with an extra member",
            Box::new(|node| node["body"]["objects"][0]["extra"] = json!(1)),
            "/body/objects/0",
        ),
        (
            "a fields entry missing rust_field",
            Box::new(|node| {
                node["body"]["objects"][0]["fields"][0]
                    .as_object_mut()
                    .expect("entry")
                    .remove("rust_field");
            }),
            "/body/objects/0/fields/0",
        ),
        (
            "a fields name that is not an identifier",
            Box::new(|node| node["body"]["objects"][0]["fields"][0]["name"] = json!("a b")),
            "/body/objects/0/fields/0",
        ),
        (
            "a populations entry missing collection",
            Box::new(|node| {
                node["body"]["populations"][0]
                    .as_object_mut()
                    .expect("entry")
                    .remove("collection");
            }),
            "/body/populations/0",
        ),
        (
            "a frame entry missing receiver",
            Box::new(|node| {
                node["body"]["frames"][0]
                    .as_object_mut()
                    .expect("entry")
                    .remove("receiver");
            }),
            "/body/frames/0",
        ),
        (
            "a function that is an empty array",
            Box::new(|node| node["body"]["frames"][0]["function"] = json!([])),
            "/body/frames/0",
        ),
        (
            "an operation that is not an identifier",
            Box::new(|node| node["body"]["frames"][0]["operation"] = json!("re base")),
            "/body/frames/0",
        ),
        (
            "a parameters entry missing rust_parameter",
            Box::new(|node| {
                node["body"]["frames"][0]["parameters"][1]
                    .as_object_mut()
                    .expect("entry")
                    .remove("rust_parameter");
            }),
            "/body/frames/0/parameters/1",
        ),
    ];
    for (case, edit, suffix) in cases {
        let value = mutated(value.clone(), n, edit);
        expect(
            case,
            &value,
            Code::InvalidSemanticGraph,
            None,
            &at_node(n, suffix),
            Some(&relation_key(0)),
        );
    }
}

/// ACs: FR-346-AC-2
#[trace("TC-225", "FR-346-AC-2")]
#[test]
fn tc_225_an_occurrence_role_or_another_form_off_the_relation_refuses() {
    let minimal = minimal();
    let value = relations(std::slice::from_ref(&minimal));
    let n = at(&value, &minimal);
    let anchored = mutated(value.clone(), n, |node| {
        node["occurrences"] =
            json!([{"role": "declaration", "ordinal": 0}, {"role": "anchor", "ordinal": 0}]);
    });
    expect(
        "an occurrence of role anchor",
        &anchored,
        Code::InvalidSemanticGraph,
        None,
        &at_node(n, "/occurrences/1/role"),
        None,
    );
    let model_correspondence = mutated(value.clone(), n, |node| {
        node["semantic_form"] = json!("model_correspondence");
    });
    expect(
        "a model-correspondence node with an abstraction-relation body",
        &model_correspondence,
        Code::MalformedWire,
        None,
        &at_node(n, "/body"),
        None,
    );
    let source_locus = mutated(value, n, |node| {
        node["semantic_form"] = json!("source_locus")
    });
    expect(
        "a source-locus node carrying the abstraction-relation body",
        &source_locus,
        Code::InvalidSemanticGraph,
        None,
        &at_node(n, "/body"),
        None,
    );
}

/// A relation node whose body root is `root`, keyed and joined as an
/// application node, and the package holding it.
fn rooted_in(root: Value) -> (Value, usize) {
    let id = "relation/m";
    let node = plain(
        id,
        "correspondence",
        "abstraction_relation",
        INTEGER,
        &[],
        "declaration",
        root,
    );
    let mut value = with_nodes(base(), vec![node]);
    settle(&mut value);
    let n = nodes(&value).len() - 1;
    (value, n)
}

/// ACs: FR-346-AC-2
#[trace("TC-225", "FR-346-AC-2")]
#[test]
fn tc_225_an_application_at_the_body_root_refuses_as_operator_ineligible() {
    let state_clause = json!({
        "term": "application", "operator": "state_clause",
        "operation": {"identity": "filament.op.state.clause", "laws": [], "mode": null,
            "member": {"kind": "state_clause", "clause": "invariant"}, "leaves": []},
        "result_type": node_id(INTEGER),
        "arguments": [
            {"term": "aggregate", "members": [{"term": "reference", "target": node_id(INTEGER)}]},
            {"term": "reference", "target": node_id(INTEGER)},
            {"term": "reference", "target": node_id(INTEGER)},
        ],
    });
    // Each body-root placement refusal names the holding node (FR-040-AC-10).
    for (case, root, suffix) in [
        (
            "an ordinary class",
            application("call", "filament.op.function.call"),
            "",
        ),
        (
            "a temporal_formula class",
            application("temporal_formula", "filament.op.temporal.holds"),
            "",
        ),
        ("the state clause class", state_clause, ""),
    ] {
        let (value, n) = rooted_in(root);
        expect(
            case,
            &value,
            Code::IllTyped,
            Some(Cause::OperatorIneligible),
            &at_node(n, suffix),
            Some("relation/m"),
        );
    }
}

/// ACs: FR-346-AC-2
#[trace("TC-225", "FR-346-AC-2")]
#[test]
fn tc_225_an_application_as_a_member_value_refuses_at_strict_wire_validation() {
    let minimal = minimal();
    let value = relations(std::slice::from_ref(&minimal));
    let n = at(&value, &minimal);
    let with_type = |term: Value| {
        mutated(value.clone(), n, move |node| {
            node["body"]["objects"][0]["type"] = term;
        })
    };
    expect(
        "a non-case application",
        &with_type(application("call", "filament.op.function.call")),
        Code::MalformedWire,
        None,
        &at_node(n, "/body/objects/0/type"),
        None,
    );
    expect(
        "a case application",
        &with_type(application("case", "filament.op.expression.case")),
        Code::IllTyped,
        Some(Cause::OperatorIneligible),
        &at_node(n, "/body/objects/0/type/operator"),
        Some(&relation_key(0)),
    );
    // The member that holds it is any member, not only a node key.
    let in_frame = mutated(value.clone(), n, |node| {
        node["body"]["frames"][0]["function"] =
            json!([application("call", "filament.op.function.call")]);
    });
    expect(
        "an application inside a function path",
        &in_frame,
        Code::MalformedWire,
        None,
        &at_node(n, "/body/frames/0/function/0"),
        None,
    );
}

/// A member nested to within a few levels of the strict parse's recursion limit
/// (110 arrays, 117 JSON levels of the 127 the parse reads), far past the nesting
/// of any in-grammar body, is scanned and refused as a body of the wrong shape on
/// a 256 KiB stack, in a debug build too.
/// ACs: FR-346-AC-2
#[trace("TC-225", "FR-346-AC-2")]
#[test]
fn tc_225_a_deeply_nested_member_refuses_as_the_wrong_shape() {
    let minimal = minimal();
    let value = relations(std::slice::from_ref(&minimal));
    let n = at(&value, &minimal);
    let mut nested = json!("leaf");
    for _ in 0..110 {
        nested = json!([nested]);
    }
    let deep = mutated(value, n, |node| {
        node["body"]["objects"][0]["rust_type"] = nested;
    });
    let document = domain_document();
    let evidence = evidence_with_document(&deep, IDENTITY, &document);
    let bytes = canonical(&deep);
    let limits = CheckedPackageReadLimits::bounded();
    // The read runs on a stack far smaller than the frames a native recursion
    // over a body this deep needs, so a walk that recurses aborts the process.
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(
            move || match CheckedPackageV2::read(&bytes, limits, &evidence) {
                CheckedPackageV2ReadResult::Refused(refusal) => {
                    assert_eq!(refusal.code, Code::InvalidSemanticGraph);
                    assert_eq!(
                        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
                        Some(at_node(n, "/body/objects/0").as_str())
                    );
                }
                other => panic!("expected a refusal, read {other:?}"),
            },
        )
        .expect("spawn")
        .join()
        .expect("the read ran to completion");
}

/// The step that refuses a root application is told apart by node-id order:
/// the temporal step runs before the abstraction step over every node, so a
/// temporal-class root is reported ahead of a member defect of a lower node
/// key; an ordinary-class root is the abstraction step's own, and is reported
/// in node-key order with that defect.
/// ACs: FR-346-AC-2
#[trace("TC-225", "FR-346-AC-2")]
#[test]
fn tc_225_a_root_application_is_refused_by_the_step_that_places_it() {
    let temporal = application("temporal_formula", "filament.op.temporal.holds");
    let ordinary = application("call", "filament.op.function.call");
    let root_refusal = |case: &str, value: &Value, rooted_at: usize, root_key: &str| {
        expect(
            case,
            value,
            Code::IllTyped,
            Some(Cause::OperatorIneligible),
            &at_node(rooted_at, ""),
            Some(root_key),
        );
    };
    // The temporal class: the root is reported though a member defect sits on
    // a node of a lower key, which the abstraction step would reach first.
    let (rooted, rooted_at) = rooted_in(temporal);
    let root_key = nodes(&rooted)[rooted_at]["node_id"]["path"][0]
        .as_str()
        .expect("path")
        .to_owned();
    let defect = member_defect("missing");
    let value = with_nodes(rooted, vec![relation_node_named(&defect, "relation/a")]);
    root_refusal(
        "a temporal root and a lower defect",
        &value,
        rooted_at,
        &root_key,
    );
    // The ordinary class: the abstraction step reports the two nodes in key
    // order, the lower first.
    let (rooted, rooted_at) = rooted_in(ordinary);
    let root_key = nodes(&rooted)[rooted_at]["node_id"]["path"][0]
        .as_str()
        .expect("path")
        .to_owned();
    let below = member_defect("missingBelow");
    let value = with_nodes(
        rooted.clone(),
        vec![relation_node_named(&below, "relation/a")],
    );
    assert_eq!(
        refusal_path("an ordinary root and a lower defect", &value),
        at_node(at(&value, &below), "/body/objects/0/fields/0")
    );
    let above = member_defect("missingAbove");
    let value = with_nodes(rooted, vec![relation_node_named(&above, "relation/z")]);
    root_refusal(
        "an ordinary root and a higher defect",
        &value,
        rooted_at,
        &root_key,
    );
}

/// Malformed structural targets refuse at the exact body member.
/// ACs: FR-346-AC-2
#[trace("TC-225", "FR-346-AC-2")]
#[test]
fn tc_225_a_malformed_structural_target_refuses_at_the_target() {
    let rich = rich();
    let value = relations(std::slice::from_ref(&rich));
    let n = at(&value, &rich);
    let keys = [
        (
            "missing ordinal",
            json!({"package": "test/families", "path": ["missing"]}),
        ),
        (
            "wrong package kind",
            json!({"package": 7, "path": ["missing"], "ordinal": 0}),
        ),
        (
            "wrong path segment",
            json!({"package": "test/families", "path": [7], "ordinal": 0}),
        ),
        (
            "extra member",
            json!({"package": "test/families", "path": ["missing"], "ordinal": 0, "digest": "extra"}),
        ),
    ];
    for (case, bad) in keys {
        for (member_at, set) in [
            (
                "/body/objects/0/type",
                (|node: &mut Value, key: Value| node["body"]["objects"][0]["type"] = key)
                    as fn(&mut Value, Value),
            ),
            ("/body/populations/0/population", |node, key| {
                node["body"]["populations"][0]["population"] = key;
            }),
            ("/body/frames/0/context", |node, key| {
                node["body"]["frames"][0]["context"] = key;
            }),
        ] {
            let value = mutated(value.clone(), n, |node| set(node, bad.clone()));
            expect(
                &format!("{case} at {member_at}"),
                &value,
                Code::MalformedWire,
                None,
                &at_node(n, member_at),
                None,
            );
        }
    }
}

// AC-3.

fn state_frame(context: &str) -> Value {
    let body = json!({"term": "frame", "modifies": [], "creates": [], "deletes": [], "deletes_scoped": []});
    let key = format!("state/frame/{context}");
    plain(
        &key,
        "state",
        "frame",
        context,
        &[context],
        "generated",
        body,
    )
}

fn operation_anchor(context: &str, operation: &str, frame_context: &str) -> Value {
    let frame = id_label(&state_frame(frame_context)["node_id"]);
    let mut dependencies = [context.to_owned(), frame.clone()];
    dependencies.sort();
    let literal = json!({"term": "literal", "type": node_id(&text_key()), "value_kind": "text", "value": operation});
    let body = json!({"term": "aggregate", "members": [
        {"term": "binding", "name": "context", "value": {"term": "reference", "target": node_id(context)}},
        {"term": "binding", "name": "operation", "value": literal},
        {"term": "binding", "name": "frame", "value": {"term": "reference", "target": node_id(&frame)}},
    ]});
    let key = format!("state/anchor/{context}/{operation}/{frame_context}");
    plain(
        &key,
        "state",
        "operation_anchor",
        context,
        &[&dependencies[0], &dependencies[1]],
        "anchor",
        body,
    )
}

/// ACs: FR-346-AC-3
#[trace("TC-225", "FR-346-AC-3")]
#[test]
fn tc_225_a_frame_entry_binds_its_pair_with_or_without_a_frame_node() {
    let minimal = minimal();
    let without = relations(std::slice::from_ref(&minimal));
    assert!(
        nodes(&without)
            .iter()
            .all(|node| node["semantic_form"] != "frame"),
        "the package holds no state/frame node"
    );
    admitted("no state/frame node for the pair", &without);
    let context = config_version();
    let with = with_nodes(
        relations(std::slice::from_ref(&minimal)),
        vec![
            state_frame(&context),
            operation_anchor(&context, "attemptUpdate", &context),
        ],
    );
    let package = admitted("a state/frame node and its anchor for the pair", &with);
    // The pairs are read back from the admitted graph: the relation node's
    // frame entry and the anchor's body.
    let pair_of = |package: &CheckedPackageV2| {
        let graph = package.graph().to_owned_wire();
        let entry = graph
            .nodes
            .iter()
            .find(|node| node.semantic_form.as_ref() == "abstraction_relation")
            .map(|node| serde_json::to_value(&node.body).expect("typed relation body"))
            .expect("the relation node");
        let anchor = graph
            .nodes
            .iter()
            .find(|node| node.semantic_form.as_ref() == "operation_anchor")
            .map(|node| serde_json::to_value(&node.body).expect("typed anchor body"))
            .expect("the anchor node");
        (
            (
                entry["frames"][0]["context"].clone(),
                entry["frames"][0]["operation"].clone(),
            ),
            (
                anchor["members"][0]["value"]["target"].clone(),
                anchor["members"][1]["value"]["value"].clone(),
            ),
        )
    };
    let (entry_pair, anchor_pair) = pair_of(&package);
    assert_eq!(entry_pair, anchor_pair);
    // The comparison can fail: an anchor for another operation does not match
    // the entry (and the package still admits, as the entry binds its pair
    // whether or not a frame node holds it).
    let other = with_nodes(
        relations(std::slice::from_ref(&minimal)),
        vec![
            state_frame(&context),
            operation_anchor(&context, "rebase", &context),
        ],
    );
    let other = admitted("an anchor for another operation", &other);
    let (entry_pair, anchor_pair) = pair_of(&other);
    assert_ne!(entry_pair, anchor_pair);
}

// AC-4.

/// ACs: FR-346-AC-4
#[trace("TC-225", "FR-346-AC-4")]
#[test]
fn tc_225_identity_members_that_do_not_hold_refuse_at_the_node() {
    let minimal = minimal();
    let value = relations(std::slice::from_ref(&minimal));
    let n = at(&value, &minimal);
    let own = relation_key(0);
    type Edit = Box<dyn Fn(&mut Value)>;
    let cases: Vec<(&str, Edit)> = vec![
        (
            "a semantic_type other than the node",
            Box::new(|node| node["semantic_type"] = node_id(INTEGER)),
        ),
        (
            "dependencies omitting a body target",
            Box::new(|node| node["dependencies"] = json!([])),
        ),
        (
            "dependencies holding a target the body does not",
            Box::new(|node| {
                let mut dependencies = vec![
                    node_id(&config_version()),
                    node_id(INTEGER),
                    node_id(&text_key()),
                ];
                dependencies.sort_by_key(|id| {
                    serde_json::from_value::<filament_contract_model::CheckedNodeId>(id.clone())
                        .expect("structural id")
                });
                node["dependencies"] = Value::Array(dependencies);
            }),
        ),
    ];
    for (case, edit) in cases {
        let value = mutated(value.clone(), n, edit);
        // The node key may have changed; the locus is whatever the node now
        // carries.
        let locus = nodes(&value)[n]["node_id"]["path"][0]
            .as_str()
            .expect("key")
            .to_owned();
        expect(
            case,
            &value,
            Code::InvalidSemanticGraph,
            None,
            &at_node(n, ""),
            Some(&locus),
        );
    }
    // A valid body edit keeps the structural ID and passes the same joins.
    let edited = mutated(value.clone(), n, |node| {
        node["body"]["objects"][0]["fields"][0]["rust_field"] = json!("other");
    });
    let admitted = admitted("valid body edit with retained id", &edited);
    assert_eq!(
        admitted.document_held_id(n).expect("graph node").clone(),
        typed_node_id(&own)
    );
}

/// ACs: FR-346-AC-4
#[trace("TC-225", "FR-346-AC-4")]
#[test]
fn tc_225_an_array_out_of_its_canonical_order_refuses_at_the_array() {
    let version_object = |ty: &str| object(ty, &["t"], &[("version", "version")]);
    let types = {
        let mut types = [config_version(), key(DRAFT)];
        types.sort();
        types
    };
    let two_objects = body(
        vec![version_object(&types[1]), version_object(&types[0])],
        vec![],
        vec![],
    );
    let populations = {
        let mut keys = [population_a(), population_b()];
        keys.sort();
        body(
            vec![],
            vec![population(keys[1], &["b"]), population(keys[0], &["a"])],
            vec![],
        )
    };
    let frames = {
        let rebase = frame(
            &config_version(),
            "rebase",
            &["f"],
            "self",
            &[("from", "a"), ("to", "b")],
        );
        let attempt = frame(
            &config_version(),
            "attemptUpdate",
            &["g"],
            "self",
            &[("next", "n")],
        );
        body(vec![], vec![], vec![rebase, attempt])
    };
    let fields = body(
        vec![object(
            &config_version(),
            &["t"],
            &[("version", "version"), ("generation", "generation")],
        )],
        vec![],
        vec![],
    );
    let parameters = body(
        vec![],
        vec![],
        vec![frame(
            &config_version(),
            "rebase",
            &["f"],
            "self",
            &[("to", "b"), ("from", "a")],
        )],
    );
    for (case, body, suffix) in [
        (
            "objects out of type identity order",
            two_objects,
            "/body/objects",
        ),
        ("populations out of order", populations, "/body/populations"),
        (
            "two frames of one context in descending operation order",
            frames,
            "/body/frames",
        ),
        ("fields out of name order", fields, "/body/objects/0/fields"),
        (
            "parameters out of name order",
            parameters,
            "/body/frames/0/parameters",
        ),
    ] {
        let value = relations(std::slice::from_ref(&body));
        expect(
            case,
            &value,
            Code::InvalidSemanticGraph,
            None,
            &at_node(at(&value, &body), suffix),
            Some(&relation_key(0)),
        );
    }
}

// AC-5.

/// ACs: FR-346-AC-5, FR-038-AC-155
#[trace("TC-225", "FR-346-AC-5", "FR-038-AC-155")]
#[test]
fn tc_225_a_target_of_the_wrong_kind_or_unselected_owner_refuses_at_the_target() {
    let unselected = model_key_in(OTHER_IDENTITY, CONFIG_VERSION);
    let frame_key = id_label(&state_frame(&config_version())["node_id"]);
    let in_object = |ty: &str| body(vec![object(ty, &["t"], &[])], vec![], vec![]);
    let in_population = |ty: &str| body(vec![], vec![population(ty, &["p"])], vec![]);
    let in_frame = |context: &str| {
        body(
            vec![],
            vec![],
            vec![frame(
                context,
                "attemptUpdate",
                &["f"],
                "self",
                &[("next", "n")],
            )],
        )
    };
    let malformed = (Code::InvalidModelBinding, Cause::MalformedDeclaration);
    let cases = [
        (
            "a type naming a population",
            in_object(population_a()),
            population_a(),
            "/body/objects/0",
            malformed,
        ),
        (
            "a population naming an object type",
            in_population(&config_version()),
            &config_version(),
            "/body/populations/0",
            malformed,
        ),
        (
            "a context naming a state/frame node",
            in_frame(&frame_key),
            &frame_key,
            "/body/frames/0",
            malformed,
        ),
    ];
    for (case, body, locus, suffix, (code, cause)) in cases {
        let value = with_nodes(
            relations(std::slice::from_ref(&body)),
            vec![state_frame(&config_version())],
        );
        expect(
            case,
            &value,
            code,
            Some(cause),
            &at_node(at(&value, &body), suffix),
            Some(locus),
        );
    }
    for (case, body) in [
        ("unselected frame context", in_frame(&unselected)),
        ("unselected object type", in_object(&unselected)),
    ] {
        let mut node = plain(
            &unselected,
            "model",
            "object_type",
            &unselected,
            &[],
            "type",
            empty(),
        );
        node["owner"] = json!({
            "kind": "model", "identity": OTHER_IDENTITY, "node": CONFIG_VERSION,
        });
        let value = with_nodes(
            relations(std::slice::from_ref(&body)),
            vec![state_frame(&config_version()), node],
        );
        let at = position(&value, &unselected);
        expect(
            case,
            &value,
            Code::MissingDeclaration,
            Some(Cause::MissingSelection),
            &at_node(at, "/node_id"),
            Some(&unselected),
        );
    }
}

// AC-6.

/// ACs: FR-346-AC-6
#[trace("TC-225", "FR-346-AC-6")]
#[test]
fn tc_225_a_field_binding_or_rust_spelling_off_its_syntax_refuses_at_the_entry() {
    let cv = config_version();
    let malformed = (Code::InvalidModelBinding, Cause::MalformedDeclaration);
    let attempt = |function: &[&str], receiver: &str| {
        frame(&cv, "attemptUpdate", function, receiver, &[("next", "n")])
    };
    let cases = [
        (
            "a fields name the type does not expose",
            body(
                vec![object(&cv, &["t"], &[("missing", "m")])],
                vec![],
                vec![],
            ),
            "/body/objects/0/fields/0",
            malformed,
        ),
        (
            "a rust_field that is not a name",
            body(
                vec![object(&cv, &["t"], &[("version", "not a name")])],
                vec![],
                vec![],
            ),
            "/body/objects/0/fields/0",
            malformed,
        ),
        (
            "a rust_field with a leading zero",
            body(
                vec![object(&cv, &["t"], &[("version", "01")])],
                vec![],
                vec![],
            ),
            "/body/objects/0/fields/0",
            malformed,
        ),
        (
            "a rust_type segment that starts with a digit",
            body(vec![object(&cv, &["9lives"], &[])], vec![], vec![]),
            "/body/objects/0",
            malformed,
        ),
        (
            "a collection segment that is a keyword",
            body(vec![], vec![population(population_a(), &["fn"])], vec![]),
            "/body/populations/0",
            malformed,
        ),
        (
            "a function segment that is crate",
            body(vec![], vec![], vec![attempt(&["crate", "f"], "self")]),
            "/body/frames/0",
            malformed,
        ),
        (
            "a receiver that is a path",
            body(vec![], vec![], vec![attempt(&["f"], "a::b")]),
            "/body/frames/0",
            malformed,
        ),
        (
            "a rust_parameter that is a keyword",
            body(
                vec![],
                vec![],
                vec![frame(
                    &cv,
                    "attemptUpdate",
                    &["f"],
                    "self",
                    &[("next", "match")],
                )],
            ),
            "/body/frames/0/parameters/0",
            malformed,
        ),
        (
            "two fields entries named version bound to different Rust fields",
            body(
                vec![object(&cv, &["t"], &[("version", "a"), ("version", "b")])],
                vec![],
                vec![],
            ),
            "/body/objects/0/fields/1",
            (Code::InvalidModelBinding, Cause::ConflictingBinding),
        ),
        (
            "a fields name two supertypes both expose",
            body(
                vec![object(&key(BOTH), &["t"], &[("shared", "s")])],
                vec![],
                vec![],
            ),
            "/body/objects/0/fields/0",
            (Code::AmbiguousDeclaration, Cause::AmbiguousName),
        ),
    ];
    for (case, body, suffix, (code, cause)) in cases {
        let body = ordered(body);
        let value = relations(std::slice::from_ref(&body));
        let locus = body["objects"]
            .get(0)
            .map(|entry| &entry["type"])
            .or_else(|| body["frames"].get(0).map(|entry| &entry["context"]))
            .or_else(|| body["populations"].get(0).map(|entry| &entry["population"]))
            .map(id_label)
            .expect("a key");
        expect(
            case,
            &value,
            code,
            Some(cause),
            &at_node(at(&value, &body), suffix),
            Some(&locus),
        );
    }
}

// AC-7.

/// ACs: FR-346-AC-7
#[trace("TC-225", "FR-346-AC-7")]
#[test]
fn tc_225_a_frame_operation_resolves_as_an_anchor_does_and_binds_its_parameters() {
    let cv = config_version();
    let malformed = (Code::InvalidModelBinding, Cause::MalformedDeclaration);
    let missing = (Code::MissingDeclaration, Cause::MissingName);
    let in_frame = |context: &str, operation: &str, receiver: &str, parameters: &[(&str, &str)]| {
        body(
            vec![],
            vec![],
            vec![frame(context, operation, &["f"], receiver, parameters)],
        )
    };
    let cases = [
        (
            "an undeclared operation",
            in_frame(&cv, "noSuchOperation", "self", &[]),
            &cv,
            "/body/frames/0",
            missing,
        ),
        (
            "the name of a field",
            in_frame(&cv, "version", "self", &[]),
            &cv,
            "/body/frames/0",
            missing,
        ),
        (
            "an operation two supertypes both carry",
            in_frame(&key(BOTH), "sharedCall", "self", &[]),
            &key(BOTH),
            "/body/frames/0",
            (Code::AmbiguousDeclaration, Cause::AmbiguousName),
        ),
        (
            "an operation the context only inherits",
            in_frame(&key(DRAFT), "attemptUpdate", "self", &[("next", "n")]),
            &key(DRAFT),
            "/body/frames/0",
            malformed,
        ),
        (
            "a parameters list missing next",
            in_frame(&cv, "attemptUpdate", "self", &[]),
            &cv,
            "/body/frames/0",
            malformed,
        ),
        (
            "a parameters list naming an undeclared parameter",
            in_frame(
                &cv,
                "attemptUpdate",
                "self",
                &[("next", "n"), ("other", "o")],
            ),
            &cv,
            "/body/frames/0",
            malformed,
        ),
        (
            "two rust_parameter values that are equal",
            in_frame(&cv, "rebase", "self", &[("from", "a"), ("to", "a")]),
            &cv,
            "/body/frames/0/parameters/1",
            malformed,
        ),
        (
            "a rust_parameter equal to the receiver",
            in_frame(&cv, "attemptUpdate", "next", &[("next", "next")]),
            &cv,
            "/body/frames/0/parameters/0",
            malformed,
        ),
    ];
    for (case, body, locus, suffix, (code, cause)) in cases {
        let body = ordered(body);
        let value = relations(std::slice::from_ref(&body));
        expect(
            case,
            &value,
            code,
            Some(cause),
            &at_node(at(&value, &body), suffix),
            Some(locus),
        );
    }
}

/// FSpec FR-154-AC-14 validates declared parameter names at the selected domain
/// document before the abstraction relation frame entry is reached.
/// ACs: FR-346-AC-7
#[trace("TC-225", "FR-346-AC-7")]
#[test]
fn tc_225_an_operation_without_valid_parameter_names_refuses_at_selection() {
    let rebase = |parameters: &[(&str, &str)]| {
        body(
            vec![],
            vec![],
            vec![frame(
                &config_version(),
                "rebase",
                &["f"],
                "self",
                parameters,
            )],
        )
    };
    let undeclared = |edit: fn(&mut Value)| {
        let mut document = domain_document();
        edit(&mut document["types"][0]["operations"][1]["params"]);
        document
    };
    let valid_document = domain_document();
    let valid_relation = ordered(rebase(&[("from", "a"), ("to", "b")]));
    let valid_value = with_nodes(base(), vec![relation_node(&valid_relation)]);
    assert!(
        matches!(
            read_over(&valid_value, &valid_document),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "the unchanged declaration and matching frame are admitted"
    );
    let mut case_distinct_document = domain_document();
    let second = &mut case_distinct_document["types"][0]["operations"][1]["params"][1];
    second["identity"] = json!(format!("{CONFIG_VERSION}/rebase/From"));
    second["name"] = json!("From");
    let case_distinct_relation = ordered(rebase(&[("from", "a"), ("From", "b")]));
    let case_distinct_value = with_nodes(base(), vec![relation_node(&case_distinct_relation)]);
    assert!(
        matches!(
            read_over(&case_distinct_value, &case_distinct_document),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "case-distinct declared names and matching frame are admitted"
    );
    let cases: [(&str, Value, Value, Cause); 11] = [
        (
            "a parameter with no name",
            undeclared(|params| {
                params[1].as_object_mut().expect("parameter").remove("name");
            }),
            ordered(rebase(&[("from", "a"), ("to", "b")])),
            Cause::MalformedDeclaration,
        ),
        (
            "a parameter whose name is not a string",
            undeclared(|params| params[1]["name"] = json!(5)),
            ordered(rebase(&[("from", "a"), ("to", "b")])),
            Cause::MalformedDeclaration,
        ),
        (
            "a parameter whose name is null",
            undeclared(|params| params[1]["name"] = Value::Null),
            ordered(rebase(&[("from", "a"), ("to", "b")])),
            Cause::MalformedDeclaration,
        ),
        (
            "a parameter whose name is empty",
            undeclared(|params| params[1]["name"] = json!("")),
            ordered(rebase(&[("from", "a"), ("to", "b")])),
            Cause::MalformedDeclaration,
        ),
        (
            "a parameter whose name has invalid syntax",
            undeclared(|params| params[1]["name"] = json!("2to")),
            ordered(rebase(&[("from", "a"), ("to", "b")])),
            Cause::MalformedDeclaration,
        ),
        (
            "a parameter whose valid name differs from its identity",
            undeclared(|params| params[1]["name"] = json!("other")),
            ordered(rebase(&[("from", "a"), ("to", "b")])),
            Cause::MalformedDeclaration,
        ),
        (
            "two parameters of one name",
            undeclared(|params| params[1]["name"] = json!("from")),
            ordered(rebase(&[("from", "a"), ("to", "b")])),
            Cause::MalformedDeclaration,
        ),
        (
            "two parameters of one name bound twice",
            undeclared(|params| params[1]["name"] = json!("from")),
            ordered(rebase(&[("from", "a"), ("from", "b")])),
            Cause::MalformedDeclaration,
        ),
        (
            "two parameters of one identity",
            undeclared(|params| params[1]["identity"] = params[0]["identity"].clone()),
            ordered(rebase(&[("from", "a"), ("to", "b")])),
            Cause::ConflictingBinding,
        ),
        (
            "an invalid parameter name precedes a missing type reference",
            undeclared(|params| {
                params[1]["name"] = json!("other");
                params[1]["typeRef"] = json!("ix://acme/config/MissingType");
            }),
            ordered(rebase(&[("from", "a"), ("to", "b")])),
            Cause::MalformedDeclaration,
        ),
        (
            "a repeated parameter identity precedes a missing type reference",
            undeclared(|params| {
                params[1]["identity"] = params[0]["identity"].clone();
                params[1]["typeRef"] = json!("ix://acme/config/MissingType");
            }),
            ordered(rebase(&[("from", "a"), ("to", "b")])),
            Cause::ConflictingBinding,
        ),
    ];
    for (case, document, relation, cause) in cases {
        let value = with_nodes(base(), vec![relation_node(&relation)]);
        let refusal = match read_over(&value, &document) {
            CheckedPackageV2ReadResult::Refused(refusal) => refusal,
            other => panic!("{case}: expected a refusal, read {other:?}"),
        };
        assert_eq!(
            refusal.code,
            Code::InvalidModelBinding,
            "{case}: {refusal:?}"
        );
        assert_eq!(refusal.cause, Some(cause), "{case}");
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(
                format!(
                    "/semantic_graph/nodes/{}/owner",
                    nodes(&value)
                        .iter()
                        .position(|node| node["semantic_form"] == "model_root")
                        .expect("model root")
                )
                .as_str()
            ),
            "{case}"
        );
        assert_eq!(
            refusal
                .locus
                .as_ref()
                .map(|id| serde_json::to_value(id).expect("locus id")),
            None,
            "{case}"
        );
    }
}

// AC-8.

/// ACs: FR-346-AC-8
#[trace("TC-225", "FR-346-AC-8")]
#[test]
fn tc_225_a_second_binding_of_one_key_refuses_at_the_second_entry() {
    let cv = config_version();
    let conflict = Some(Cause::ConflictingBinding);
    // Two entries of one key in one node, for each of the three keys.
    let cases = [
        (
            "an object key",
            body(
                vec![object(&cv, &["a"], &[]), object(&cv, &["b"], &[])],
                vec![],
                vec![],
            ),
            "/body/objects/1",
            cv.as_str(),
        ),
        (
            "a population key",
            body(
                vec![],
                vec![
                    population(population_a(), &["a"]),
                    population(population_a(), &["b"]),
                ],
                vec![],
            ),
            "/body/populations/1",
            population_a(),
        ),
        (
            "an operation key",
            body(
                vec![],
                vec![],
                vec![
                    frame(&cv, "attemptUpdate", &["f"], "self", &[("next", "n")]),
                    frame(&cv, "attemptUpdate", &["g"], "self", &[("next", "n")]),
                ],
            ),
            "/body/frames/1",
            cv.as_str(),
        ),
    ];
    for (case, body, suffix, locus) in cases {
        let value = relations(std::slice::from_ref(&body));
        expect(
            case,
            &value,
            Code::InvalidModelBinding,
            conflict,
            &at_node(at(&value, &body), suffix),
            Some(locus),
        );
    }
    // Two nodes: the second in ascending node-id order refuses, for each key.
    let pairs = [
        (
            "an object key across two nodes",
            body(vec![object(&cv, &["a"], &[])], vec![], vec![]),
            body(vec![object(&cv, &["b"], &[])], vec![], vec![]),
            "/body/objects/0",
            cv.as_str(),
        ),
        (
            "a population key across two nodes",
            body(vec![], vec![population(population_a(), &["a"])], vec![]),
            body(vec![], vec![population(population_a(), &["b"])], vec![]),
            "/body/populations/0",
            population_a(),
        ),
        (
            "an operation key across two nodes",
            body(
                vec![],
                vec![],
                vec![frame(
                    &cv,
                    "attemptUpdate",
                    &["f"],
                    "self",
                    &[("next", "n")],
                )],
            ),
            body(
                vec![],
                vec![],
                vec![frame(
                    &cv,
                    "attemptUpdate",
                    &["g"],
                    "self",
                    &[("next", "n")],
                )],
            ),
            "/body/frames/0",
            cv.as_str(),
        ),
    ];
    for (case, first, second, suffix, locus) in pairs {
        let value = relations(&[first.clone(), second.clone()]);
        expect(
            case,
            &value,
            Code::InvalidModelBinding,
            conflict,
            &at_node(at(&value, &second), suffix),
            Some(locus),
        );
    }
}

// AC-9.

/// A package holding a frame node, and an anchor over `context`.
fn with_state(value: Value, frame_context: &str, anchor_context: &str) -> Value {
    with_nodes(
        value,
        vec![
            state_frame(frame_context),
            operation_anchor(anchor_context, "attemptUpdate", frame_context),
        ],
    )
}

/// A `call` application node: every earlier step admits it, and the
/// operation step refuses it.
fn call_node() -> Value {
    let call = application("call", "filament.op.function.call");
    plain(
        "expression/call",
        "expression",
        "call",
        INTEGER,
        &[],
        "generated",
        call,
    )
}

fn settled_value(mut value: Value) -> Value {
    settle(&mut value);
    value
}

/// The path a package is refused at.
fn refusal_path(case: &str, value: &Value) -> String {
    refused(case, value).loci[0]
        .path
        .as_ref()
        .map(|path| path.as_str().to_owned())
        .expect("a pointer")
}

/// A relation body with a member defect: a `fields` name the type does not
/// expose.
fn member_defect(name: &str) -> Value {
    body(
        vec![object(&config_version(), &["t"], &[(name, "m")])],
        vec![],
        vec![],
    )
}

/// A relation body with a target defect: a population naming an object type.
fn target_defect() -> Value {
    body(vec![], vec![population(&config_version(), &["p"])], vec![])
}

/// ACs: FR-346-AC-9
#[trace("TC-225", "FR-346-AC-9")]
#[test]
fn tc_225_a_defect_of_an_earlier_step_is_reported_before_the_abstraction_step() {
    let defective = member_defect("missing");
    let defective_at = |value: &Value| at_node(at(value, &defective), "/body/objects/0/fields/0");
    // The abstraction defect alone refuses at the abstraction step.
    let alone = relations(std::slice::from_ref(&defective));
    assert_eq!(
        refusal_path("abstraction alone", &alone),
        defective_at(&alone)
    );
    // A frame defect: the frame's semantic_type is no object type.
    let frame_defect = with_nodes(alone.clone(), vec![state_frame(INTEGER)]);
    let frame_at = nodes(&frame_defect)
        .iter()
        .position(|node| node["semantic_form"] == "frame")
        .expect("frame node");
    expect(
        "a frame defect and an abstraction defect",
        &frame_defect,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &at_node(frame_at, "/semantic_type"),
        None,
    );
    // A stale abstraction node_id and a frame defect: the frame defect.
    let stale = mutated(
        frame_defect.clone(),
        at(&frame_defect, &defective),
        |node| {
            node["node_id"] = node_id(&"9".repeat(64));
        },
    );
    assert_eq!(
        refusal_path("a stale node_id and a frame defect", &stale),
        at_node(frame_at, "/semantic_type")
    );
    // A state defect: the anchor's context is no object type.
    let state_defect = with_state(alone.clone(), &config_version(), INTEGER);
    let anchor_at = nodes(&state_defect)
        .iter()
        .position(|node| node["semantic_form"] == "operation_anchor")
        .expect("anchor node");
    expect(
        "a state defect and an abstraction defect",
        &state_defect,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &at_node(anchor_at, "/body/members/0/value/target"),
        None,
    );
    // A temporal placement defect: a formula node whose body is no formula.
    let formula_key = "temporal/formula/invalid".to_owned();
    let formula = plain(
        &formula_key,
        "temporal",
        "formula",
        INTEGER,
        &[],
        "expression",
        empty(),
    );
    let temporal_defect = with_nodes(alone, vec![formula]);
    expect(
        "a temporal defect and an abstraction defect",
        &temporal_defect,
        Code::IllTyped,
        Some(Cause::OperatorIneligible),
        &at_node(position(&temporal_defect, &formula_key), ""),
        None,
    );
}

/// ACs: FR-346-AC-9
#[trace("TC-225", "FR-346-AC-9")]
#[test]
fn tc_225_an_abstraction_defect_is_reported_before_the_operation_step() {
    let call = call_node();
    // The operation defect alone: a refusal located at the call node.
    let alone = settled_value(with_nodes(base(), vec![call.clone()]));
    let call_at = nodes(&alone).len() - 1;
    let path = refusal_path("the operation defect alone", &alone);
    assert!(
        path.starts_with(&at_node(call_at, "")),
        "the operation step refuses the call node: {path}"
    );
    // With an abstraction defect the abstraction step refuses first.
    let defective = member_defect("missing");
    let both = settled_value(with_nodes(alone, vec![relation_node(&defective)]));
    assert_eq!(
        refusal_path("an abstraction and an operation defect", &both),
        at_node(at(&both, &defective), "/body/objects/0/fields/0")
    );
    // An ordinary-class application at an abstraction node's body root and an
    // operation defect: the body-root refusal.
    let (rooted, rooted_at) = rooted_in(application("call", "filament.op.function.call"));
    let both = settled_value(with_nodes(rooted, vec![call_node()]));
    expect(
        "a body root and an operation defect",
        &both,
        Code::IllTyped,
        Some(Cause::OperatorIneligible),
        &at_node(rooted_at, ""),
        None,
    );
}

/// ACs: FR-346-AC-9
#[trace("TC-225", "FR-346-AC-9")]
#[test]
fn tc_225_the_checks_of_one_node_run_in_identity_order_target_member_order() {
    let stale = |value: Value, at_body: &Value| {
        let n = at(&value, at_body);
        mutated(value, n, |node| node["node_id"] = node_id(&"9".repeat(64)))
    };
    // An identity defect and a target defect: the identity defect, located at
    // the node, not the target.
    let target = target_defect();
    let value = stale(relations(std::slice::from_ref(&target)), &target);
    let n = position(&value, &"9".repeat(64));
    expect(
        "an identity defect and a target defect",
        &value,
        Code::InvalidSemanticGraph,
        None,
        &at_node(n, ""),
        None,
    );
    // A target defect and a member defect: the target defect, though the
    // member defect's entry comes first in body order.
    let both = body(
        vec![object(&config_version(), &["t"], &[("missing", "m")])],
        vec![population(&config_version(), &["p"])],
        vec![],
    );
    let value = relations(std::slice::from_ref(&both));
    expect(
        "a target defect and a member defect",
        &value,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        &at_node(at(&value, &both), "/body/populations/0"),
        Some(&config_version()),
    );
    // An order defect and a target defect: the order defect.
    let mut types = [config_version(), key(DRAFT)];
    types.sort();
    let reversed = body(
        vec![
            object(&types[1], &["t"], &[]),
            object(&types[0], &["t"], &[]),
        ],
        vec![population(&config_version(), &["p"])],
        vec![],
    );
    let value = relations(std::slice::from_ref(&reversed));
    expect(
        "an order defect and a target defect",
        &value,
        Code::InvalidSemanticGraph,
        None,
        &at_node(at(&value, &reversed), "/body/objects"),
        None,
    );
}

/// ACs: FR-346-AC-9
#[trace("TC-225", "FR-346-AC-9")]
#[test]
fn tc_225_nodes_report_in_node_id_order_and_collisions_only_after_every_node() {
    // Two defective nodes: the lower node_id node's own defect.
    // The nodes are placed in the graph in descending node-key order, so the
    // lower key is the later position and a walk in position order differs.
    let lower = member_defect("missingOne");
    let higher = member_defect("missingTwo");
    let value = relations_named(&[
        ("relation/z", higher.clone()),
        ("relation/a", lower.clone()),
    ]);
    assert!(
        at(&value, &lower) > at(&value, &higher),
        "the lower key is the later position"
    );
    assert_eq!(
        refusal_path("two defective nodes", &value),
        at_node(at(&value, &lower), "/body/objects/0/fields/0")
    );
    // Two nodes that collide on an object key, and a third carrying a member
    // defect: the member defect, wherever the defective node sorts.
    let cv = config_version();
    let first = body(vec![object(&cv, &["a"], &[])], vec![], vec![]);
    let second = body(vec![object(&cv, &["b"], &[])], vec![], vec![]);
    let colliding = relations(&[first.clone(), second.clone()]);
    assert_eq!(
        refusal_path("the collision alone", &colliding),
        at_node(at(&colliding, &second), "/body/objects/0"),
    );
    let defect = member_defect("missing");
    let value = relations(&[first, second, defect.clone()]);
    assert_eq!(
        refusal_path("a collision and a member defect", &value),
        at_node(at(&value, &defect), "/body/objects/0/fields/0"),
        "a key collision is reported after every node's own checks held"
    );
}

// Lowering.

/// Abstraction admission retains the value view and includes its type target
/// in the relation's dependency set; backend lowering is outside this step.
#[trace("TC-225", "FR-346-AC-10")]
#[test]
fn tc_225_an_admitted_relation_node_retains_its_value_views() {
    let minimal = minimal();
    let value = relations(std::slice::from_ref(&minimal));
    let package = admitted("the minimal body", &value);
    let n = at(&value, &minimal);
    let node = package.graph().node(n).expect("position exists");
    assert!(
        package.term(&node.node_id).is_some(),
        "the relation term is retained"
    );
    assert_eq!(
        node.dependencies,
        vec![
            typed_node_id(&config_version()),
            typed_id(&node_id(INTEGER))
        ]
    );
}
