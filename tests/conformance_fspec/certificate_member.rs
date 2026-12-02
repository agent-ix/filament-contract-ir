// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! FR-070: model certificate members against FSpec's published schema.

use super::*;
use filament_contract_model::CertificateMember;
use jsonschema::{Draft, JSONSchema};
use std::collections::BTreeSet;

const CERTIFICATE_DEFINITIONS: [&str; 18] = [
    "ProbabilityCertificate",
    "ZoneCertificate",
    "CertificateIdentity",
    "DbmBound",
    "ComponentReason",
    "RefinementPart",
    "ProbabilityProductKey",
    "LegacyProbabilityCertificate",
    "ProbabilityConditional",
    "DelayLongRunCertificate",
    "DelayLongRunObjective",
    "DelayLongRunRealization",
    "DelayLongRunAnchor",
    "DelayLongRunValueRow",
    "DelayLongRunPolicyRow",
    "DelayLongRunAction",
    "DelayLongRunPostState",
    "DelayLongRunRawKey",
];

fn certificate_properties(
    schema: &Value,
    definitions: &serde_json::Map<String, Value>,
    names: &mut BTreeSet<String>,
) -> Result<(), String> {
    if schema.is_boolean() {
        return Ok(());
    }
    let object = schema
        .as_object()
        .ok_or("certificate schema node must be an object")?;
    if !object.is_empty()
        && ![
            "$ref",
            "properties",
            "items",
            "prefixItems",
            "oneOf",
            "anyOf",
            "allOf",
            "if",
            "then",
            "else",
            "not",
            "type",
            "const",
            "enum",
            "required",
        ]
        .iter()
        .any(|keyword| object.contains_key(*keyword))
    {
        return Err("certificate schema node has no schema keyword".into());
    }
    if let Some(reference) = object.get("$ref") {
        let reference = reference
            .as_str()
            .ok_or("certificate schema $ref must be a string")?;
        if let Some(name) = reference.strip_prefix("#/$defs/") {
            if name.is_empty() || !definitions.contains_key(name) {
                return Err(format!(
                    "certificate schema $ref has no $defs target: {reference}"
                ));
            }
        } else if reference.starts_with('#') {
            return Err(format!(
                "certificate schema $ref is not a $defs reference: {reference}"
            ));
        }
    }
    if let Some(properties) = object.get("properties") {
        let properties = properties
            .as_object()
            .ok_or("certificate schema properties must be an object")?;
        for (name, value) in properties {
            names.insert(name.clone());
            certificate_properties(value, definitions, names)?;
        }
    }
    if let Some(items) = object.get("items") {
        certificate_properties(items, definitions, names)?;
    }
    for alternative in ["oneOf", "anyOf", "allOf", "prefixItems"] {
        if let Some(branches) = object.get(alternative) {
            for branch in branches
                .as_array()
                .ok_or_else(|| format!("certificate schema {alternative} must be an array"))?
            {
                certificate_properties(branch, definitions, names)?;
            }
        }
    }
    for conditional in ["if", "then", "else", "not"] {
        if let Some(schema) = object.get(conditional) {
            certificate_properties(schema, definitions, names)?;
        }
    }
    Ok(())
}

fn malformed_member_enum(schema: &Value) -> Result<Vec<String>, String> {
    let branches = schema["$defs"]["CertificateRejected"]["oneOf"]
        .as_array()
        .ok_or("CertificateRejected.oneOf is missing or malformed")?;
    let matches = branches
        .iter()
        .filter(|branch| {
            branch["properties"]["rule"]["const"] == "malformed"
                && branch["properties"]["at"]["properties"]["member"].is_object()
        })
        .collect::<Vec<_>>();
    let [branch] = matches.as_slice() else {
        return Err(format!(
            "CertificateRejected must have exactly one malformed member branch; found {}",
            matches.len()
        ));
    };
    let values = branch["properties"]["at"]["properties"]["member"]["enum"]
        .as_array()
        .ok_or("malformed member enum is missing or malformed")?;
    if values.is_empty() {
        return Err("malformed member enum is empty".into());
    }
    values
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| "malformed member enum contains a non-string value".into())
        })
        .collect()
}

#[trace("FR-070-AC-1", "FR-070-AC-2", "FR-070-AC-3", "FR-070-AC-4")]
#[test]
fn model_certificate_members_match_fspec_schema() {
    let root = std::env::var(SPECIFICATION_DIR)
        .ok()
        .filter(|root| !root.is_empty())
        .unwrap_or_else(|| {
            panic!("{SPECIFICATION_DIR} must name a filament-specification checkout")
        });
    let path = Path::new(&root).join("proposals/backend-provider-v1/schema.json");
    let schema = read_json(&path).unwrap_or_else(|error| panic!("{error}"));
    let definitions = schema["$defs"]
        .as_object()
        .expect("backend-provider schema must contain $defs");

    let mut properties = BTreeSet::new();
    for name in CERTIFICATE_DEFINITIONS {
        let definition = definitions
            .get(name)
            .unwrap_or_else(|| panic!("backend-provider schema lacks $defs.{name}"));
        certificate_properties(definition, definitions, &mut properties)
            .unwrap_or_else(|error| panic!("$defs.{name}: {error}"));
    }

    let published = malformed_member_enum(&schema).unwrap_or_else(|error| panic!("{error}"));
    let published_set = published.iter().cloned().collect::<BTreeSet<_>>();
    assert_eq!(
        published_set.len(),
        published.len(),
        "duplicate schema member"
    );
    assert_eq!(
        published_set, properties,
        "certificate property closure differs"
    );

    let model = filament_contract_model::CertificateMember::ALL
        .iter()
        .map(|member| member.as_str())
        .collect::<Vec<_>>();
    let model_set = model
        .iter()
        .map(|name| (*name).to_owned())
        .collect::<BTreeSet<_>>();
    assert_eq!(model_set.len(), model.len(), "duplicate model member");
    assert_eq!(model_set, published_set, "model member set differs");
    assert_eq!(model, published, "model member sequence differs");

    fn assert_derives<T: Clone + Copy + std::fmt::Debug + Eq + PartialEq>() {}
    assert_derives::<filament_contract_model::CertificateMember>();
}

#[trace("FR-070-AC-2")]
#[test]
fn certificate_property_refuses_dangling_local_definition() {
    let schema = serde_json::json!({"properties": {"node_id": {"$ref": "#/$defs/DoesNotExist"}}});
    let definitions = serde_json::Map::new();
    let error = certificate_properties(&schema, &definitions, &mut BTreeSet::new())
        .expect_err("dangling certificate reference must fail");
    assert!(
        error.contains("#/$defs/DoesNotExist"),
        "unexpected error: {error}"
    );
}

#[trace("FR-070-AC-2")]
#[test]
fn certificate_property_walks_conditional_schemas() {
    let schema = serde_json::json!({
        "allOf": [{
            "if": {"properties": {"transition": {"type": "null"}}, "required": ["transition"]},
            "then": {"not": {"properties": {"part": {"type": "integer"}}, "required": ["part"]}}
        }]
    });
    let definitions = serde_json::Map::new();
    let mut names = BTreeSet::new();
    certificate_properties(&schema, &definitions, &mut names)
        .expect("conditional certificate schemas are supported");
    assert_eq!(
        names,
        BTreeSet::from(["part".to_owned(), "transition".to_owned()])
    );
}

#[trace("FR-070-AC-2")]
#[test]
fn certificate_property_walks_closed_tuples_and_unconstrained_slots() {
    let schema = serde_json::json!({
        "prefixItems": [
            {},
            {"properties": {"anchor": {"type": "integer"}}}
        ],
        "items": false,
        "properties": {"policy": false}
    });
    let mut names = BTreeSet::new();
    certificate_properties(&schema, &serde_json::Map::new(), &mut names)
        .expect("closed tuple and boolean schemas are supported");
    assert_eq!(
        names,
        BTreeSet::from(["anchor".to_owned(), "policy".to_owned()])
    );
}

#[trace("FR-070-AC-1", "FR-070-AC-4", "FR-331-AC-46")]
#[test]
fn typed_certificate_members_transport_published_malformed_rejections() {
    let root = std::env::var(SPECIFICATION_DIR)
        .ok()
        .filter(|root| !root.is_empty())
        .unwrap_or_else(|| {
            panic!("{SPECIFICATION_DIR} must name a filament-specification checkout")
        });
    let schema = read_json(&Path::new(&root).join("proposals/backend-provider-v1/schema.json"))
        .expect("FSpec backend-provider schema");
    let branch = schema["$defs"]["CertificateRejected"]["oneOf"]
        .as_array()
        .expect("published certificate rejection branches")
        .iter()
        .find(|branch| {
            branch["properties"]["rule"]["const"] == "malformed"
                && branch["properties"]["at"]["properties"]["member"].is_object()
        })
        .expect("published malformed certificate member branch");
    let validator = JSONSchema::options()
        .with_draft(Draft::Draft202012)
        .compile(branch)
        .expect("published malformed certificate member schema compiles");

    for name in malformed_member_enum(&schema).expect("published member enum") {
        let member = CertificateMember::ALL
            .iter()
            .copied()
            .find(|member| member.as_str() == name)
            .unwrap_or_else(|| {
                panic!("published rejection member {name} has no typed representation")
            });
        // Locus serialization belongs to the consumer; the model supplies its spelling.
        let wire = serde_json::to_vec(&json!({
            "type": "certificate-rejected",
            "rule": "malformed",
            "at": {"member": member.as_str()}
        }))
        .expect("certificate rejection encodes");
        let decoded: Value = serde_json::from_slice(&wire).expect("certificate rejection decodes");
        assert_eq!(
            decoded["at"]["member"], name,
            "typed spelling changed in transport"
        );
        assert!(
            validator.is_valid(&decoded),
            "schema refused typed rejection at {name}"
        );
    }

    for name in [
        "initial",
        "initials[0]",
        "position",
        "refinement_name",
        "refinement.node",
    ] {
        assert!(
            CertificateMember::ALL
                .iter()
                .all(|member| member.as_str() != name),
            "non-member {name} has a typed representation"
        );
        assert!(
            !validator.is_valid(&json!({
                "type": "certificate-rejected",
                "rule": "malformed",
                "at": {"member": name}
            })),
            "schema admitted non-member {name}"
        );
    }
}
