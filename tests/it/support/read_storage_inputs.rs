// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Actual adverse inputs for the whole-public-read allocation oracle.
//! All setup, including admission of host-supplied dependencies, happens
//! before the caller arms its allocation counter.

use super::checked_package::{
    canonical, domain_package_document, evidence_for, family_key, fixture_source,
    index_fixture_node_ids, node_id, rebuild_source_map, select_model, settle, v2_all_families,
    v2_reference_chain,
};
use filament_contract_model::{
    CheckedPackageEvidence, CheckedPackageReadLimits, CheckedPackageV2ReadResult,
};
use serde_json::{json, Value};

pub struct Input {
    pub bytes: Vec<u8>,
    pub evidence: CheckedPackageEvidence,
}

fn input(mut value: Value) -> Input {
    let evidence = evidence_for(&value);
    index_fixture_node_ids(&mut value);
    Input {
        bytes: canonical(&value),
        evidence,
    }
}

pub fn chain_100000() -> Input {
    let (bytes, _) = v2_reference_chain(100_000);
    Input {
        bytes,
        evidence: evidence_for(&v2_all_families()),
    }
}

fn flat_value() -> Value {
    let mut value = v2_all_families();
    let template = value["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "expression" && node["semantic_form"] == "reference")
        .expect("real reference fixture")
        .clone();
    let nodes = value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    for i in 0..10_000 {
        let mut node = template.clone();
        node["node_id"] = node_id(&format!("allocation-flat/{i:05}"));
        nodes.push(node);
    }
    rebuild_source_map(&mut value);
    assert!(value["source_map"].as_array().expect("source map").len() >= 10_000);
    value
}

/// Covers both the 10000-node flat graph and 10000 concrete source-map rows.
pub fn flat_graph_and_source_map_10000() -> Input {
    input(flat_value())
}

/// Exercises the body-location validator with many independent function
/// walks. Each function owns one function-call application, and
/// `rebuild_body_locations` emits one captured row for each application.
pub fn body_location_walks(count: usize) -> Input {
    assert!(count > 0);
    let mut value = v2_all_families();
    let function_template = value["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| {
            node["node_tag"] == "function" && node["declaration"]["qualified_name"].is_array()
        })
        .expect("function declaration fixture")
        .clone();
    let nodes = value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    let callee = node_id("qualified:Example/Function");
    for index in 0..count {
        let function_id = node_id(&format!("allocation-body/function/{index:05}"));
        let application_id = node_id(&format!("allocation-body/application/{index:05}"));
        let mut function = function_template.clone();
        function["node_id"] = function_id.clone();
        function["declaration"]["qualified_name"] =
            json!(["AllocationBody", format!("f{index:05}")]);
        function["dependencies"] = json!([application_id]);
        function["body"] = json!({"term":"aggregate","members":[{
            "term":"binding","name":"body","value":{"term":"reference","target":application_id}
        }]});
        let application = json!({
            "node_id": application_id,
            "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"expression",
            "semantic_form":"call",
            "semantic_type":node_id(&family_key("aaaa")),
            "dependencies":[callee],
            "occurrences":[{"role":"expression","ordinal":0}],
            "body":{
                "term":"application","operator":"call",
                "operation":{"identity":"filament.op.function.call","laws":[],"mode":null,"member":null,"leaves":[]},
                "result_type":node_id(&family_key("aaaa")),
                "arguments":[{"term":"reference","target":callee}]
            }
        });
        nodes.push(function);
        nodes.push(application);
    }
    settle(&mut value);
    input(value)
}

pub fn dependencies_10000() -> Input {
    let mut value = flat_value();
    let nodes = value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    let values = nodes
        .iter()
        .filter(|node| {
            node["node_id"]["path"]
                .to_string()
                .contains("allocation-flat")
        })
        .map(|node| node["node_id"].clone())
        .collect::<Vec<_>>();
    assert_eq!(values.len(), 10_000);
    let template = nodes
        .iter()
        .find(|node| node["node_tag"] == "expression" && node["semantic_form"] == "reference")
        .expect("reference")
        .clone();
    let tuple = node_id("allocation-tuple/type");
    let mut ty = template.clone();
    ty["node_id"] = tuple.clone();
    ty["node_tag"] = json!("composite_type");
    ty["semantic_form"] = json!("tuple");
    ty["semantic_type"] = tuple.clone();
    // The flat nodes are `reference` type nodes, so each one is its own
    // operand type: the tuple type declares position i as flat node i, and the
    // tuple value (FR-347 position conformance) references that same node.
    ty["dependencies"] = json!(values);
    ty["occurrences"] = json!([{"role":"type","ordinal":0}]);
    ty["body"] = json!({"term":"aggregate","members":values.iter().map(|id|json!({"term":"reference","target":id})).collect::<Vec<_>>()});
    nodes.push(ty);
    let mut row = template;
    row["node_id"] = node_id("allocation-tuple/value");
    row["node_tag"] = json!("value");
    row["semantic_form"] = json!("tuple_value");
    row["semantic_type"] = tuple;
    row["dependencies"] = json!(values);
    row["body"] = json!({"term":"aggregate","members":values.iter().map(|id|json!({"term":"reference","target":id})).collect::<Vec<_>>()});
    assert_eq!(
        row["dependencies"].as_array().expect("dependencies").len(),
        10_000
    );
    nodes.push(row);
    rebuild_source_map(&mut value);
    input(value)
}

pub fn string_one_mebibyte() -> Input {
    string_of(1 << 20)
}

/// The all-families package whose first lock source identity is a string of
/// `length` bytes.
pub fn string_of(length: usize) -> Input {
    fn replace(value: &mut Value, old: &str, new: &str) {
        match value {
            Value::String(s) if s == old => *s = new.to_owned(),
            Value::Array(rows) => {
                for row in rows {
                    replace(row, old, new)
                }
            }
            Value::Object(fields) => {
                for child in fields.values_mut() {
                    replace(child, old, new)
                }
            }
            _ => {}
        }
    }
    let mut value = v2_all_families();
    let old = value["lock"]["sources"][0]["identity"]
        .as_str()
        .expect("source identity")
        .to_owned();
    let large = "s".repeat(length);
    replace(&mut value, &old, &large);
    assert_eq!(
        value["lock"]["sources"][0]["identity"]
            .as_str()
            .expect("single string")
            .len(),
        length
    );
    input(value)
}

pub fn diagnostics_10000() -> Input {
    let mut value = v2_all_families();
    let target = value["semantic_graph"]["nodes"][0]["node_id"].clone();
    let source = fixture_source();
    value["diagnostics"]["entries"]=json!((0..10_000).map(|i|json!({"stage":"package_read","code":"invalid_package","cause_tag":"invalid-value",
        "details":[{"term":"reference","target":target}],"loci":[{"source":source,"start":i,"end":i+1}]})).collect::<Vec<_>>());
    input(value)
}

fn empty_package(name: &str) -> Value {
    let mut value = v2_all_families();
    value["name"] = json!(name);
    value["semantic_graph"]["nodes"] = json!([]);
    value["semantic_graph"]["operand_rows"] = json!([]);
    value["source_map"] = json!([]);
    value
}

fn named_package(name: &str) -> Value {
    let mut value = v2_all_families();
    value["name"] = json!(name);
    index_fixture_node_ids(&mut value);
    value
}

pub fn direct_dependencies_64() -> Input {
    let mut value = named_package("allocation-root");
    let mut evidence = evidence_for(&value);
    let mut selections = Vec::new();
    for i in 0..64 {
        let identity = format!("allocation-dependency-{i:02}");
        let dependency = named_package(&identity);
        let bytes = canonical(&dependency);
        let result = crate::read_and_account(
            &bytes,
            CheckedPackageReadLimits::bounded(),
            &evidence_for(&dependency),
        );
        let CheckedPackageV2ReadResult::Admitted(package) = result else {
            panic!("dependency fixture {identity} must admit: {result:?}");
        };
        evidence
            .insert_dependency_package(identity.clone(), package)
            .expect("unique dependency evidence");
        selections.push(json!({"identity":identity}));
    }
    value["lock"]["dependency_selections"] = json!(selections);
    assert_eq!(
        value["lock"]["dependency_selections"]
            .as_array()
            .expect("selections")
            .len(),
        64
    );
    Input {
        bytes: canonical(&value),
        evidence,
    }
}

pub fn selected_models_two_512k() -> Input {
    let mut value = empty_package("allocation-model-root");
    let mut evidence = evidence_for(&value);
    for identity in ["allocation/model-a", "allocation/model-b"] {
        select_model(&mut value, identity);
        let ty = json!({"identity":format!("ix://{identity}/Large"),"displayName":"",
            "kind":{"module":identity,"name":"entity"},"roles":[],"constraints":[],"extensions":[],"unknownPolicy":"reject","supertypes":[],"fields":[],"operations":[]});
        let mut document = domain_package_document(identity, "1", vec![ty]);
        document["constructs"] = json!([{"kind":{"module":identity,"name":"entity"},"construct":{"meaning":"filament.meaning.model.object-type/v1"}}]);
        let padding = (512 << 10) - canonical(&document).len();
        document["types"][0]["displayName"] = json!("m".repeat(padding));
        let bytes = canonical(&document);
        assert_eq!(bytes.len(), 512 << 10);
        evidence
            .insert_domain_package_document(identity, bytes)
            .expect("distinct models");
    }
    index_fixture_node_ids(&mut value);
    Input {
        bytes: canonical(&value),
        evidence,
    }
}

/// Adds many literal bodies that the strict reader detaches into its retained
/// checked-JSON document. This exercises the `json_payload` reservation path
/// at capacities large enough to exceed the whole-read allowance when unreserved.
pub fn retained_literal_payloads(count: usize) -> Input {
    assert!(count > 0);
    let mut value = v2_all_families();
    let template = value["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_id"] == node_id(&family_key("dddd")))
        .expect("literal value node")
        .clone();
    let nodes = value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    for index in 0..count {
        let mut node = template.clone();
        node["node_id"] = node_id(&format!("allocation-payload/{index:05}"));
        nodes.push(node);
    }
    rebuild_source_map(&mut value);
    input(value)
}
