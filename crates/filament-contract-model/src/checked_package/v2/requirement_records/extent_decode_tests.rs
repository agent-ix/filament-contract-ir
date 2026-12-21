// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

use super::super::document_de::tests::assert_every_request_is_paid_first;
use ix_trace_rs::trace;
use serde_json::json;

#[trace("FR-358-AC-12", "FR-358-AC-13")]
#[test]
fn bounded_requirement_extents_make_no_unpaid_scratch_request() {
    assert_every_request_is_paid_first(
        "requirement_items",
        json!([{
            "claim": {
                "node": {"package": "p", "path": ["claim"], "ordinal": 0},
                "occurrence": {"role": "claim", "ordinal": 0},
            },
            "kind": "operation-contract",
            "extent": {"classification": "bounded"},
        }]),
    );
}

#[trace("FR-358-AC-12", "FR-358-AC-13")]
#[test]
fn unbounded_requirement_domains_pay_for_paths_and_shared_text_before_allocating() {
    assert_every_request_is_paid_first(
        "requirement_items",
        json!([{
            "claim": {
                "node": {"package": "p", "path": ["claim"], "ordinal": 0},
                "occurrence": {"role": "claim", "ordinal": 0},
            },
            "kind": "temporal-satisfaction",
            "extent": {
                "classification": "unbounded",
                "domains": [{
                    "domain": {
                        "type": "node",
                        "node": {
                            "package": "domain-package", "path": ["parameter", {"node": 1}], "ordinal": 0,
                        },
                        "path": [0, 1, 2],
                    },
                    "kind": "integer",
                }, {
                    "domain": {
                        "type": "population",
                        "member_type": {
                            "package": "model-package", "path": ["object"], "ordinal": 0,
                        },
                        "ordinal": 0,
                    },
                    "kind": "population",
                }],
            },
        }]),
    );
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(tag = "type", deny_unknown_fields)]
enum OriginalDomain {
    #[serde(rename = "node")]
    Node {
        node: crate::checked_package::shared::CheckedNodeId,
        path: Vec<u32>,
    },
    #[serde(rename = "population")]
    Population {
        member_type: crate::checked_package::shared::CheckedNodeId,
        ordinal: u32,
    },
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct OriginalRequirementDomain {
    domain: OriginalDomain,
    kind: super::DomainKind,
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(tag = "classification", deny_unknown_fields)]
enum OriginalExtent {
    #[serde(rename = "bounded")]
    Bounded,
    #[serde(rename = "unbounded")]
    Unbounded {
        domains: Vec<OriginalRequirementDomain>,
    },
}

fn streamed_result<T>(
    input: &str,
) -> Result<serde_json::Value, Box<crate::checked_package::shared::CheckedPackageRefusal>>
where
    T: for<'de> serde::Deserialize<'de> + serde::Serialize,
{
    #[derive(serde::Deserialize)]
    struct Field<T> {
        value: T,
    }
    // Requirement enums occur as fields: the parent map records a detached
    // original-derive payload error after its ContentDeserializer returns.
    let wrapped = format!("{{\"value\":{input}}}");
    let document =
        std::sync::Arc::new(filament_canonical::read(wrapped.as_bytes(), u64::MAX).expect("JSON"));
    let bounds = crate::checked_package::v2::test_unbounded_bounds();
    let storage = filament_exact::StorageBudget::new(
        filament_exact::StorageClass::Workspace,
        u64::MAX,
    );
    let mut context = super::super::ReadContext::bounded(&bounds, &storage);
    match crate::checked_package::common::decode_closed_document::<Field<T>>(
        &document,
        &mut context,
    ) {
        Ok(value) => Ok(serde_json::to_value(value.value).expect("typed wire")),
        Err(crate::checked_package::common::ValidationFailure::Refused(refusal)) => Err(refusal),
        Err(other) => panic!("unexpected decode outcome: {other:?}"),
    }
}

#[trace("FR-358-AC-12", "FR-358-AC-13")]
#[test]
fn streamed_domain_variants_preserve_original_validation_order_and_locus() {
    // The accounting assertion also exercises fields preceding the type tag.
    unbounded_requirement_domains_pay_for_paths_and_shared_text_before_allocating();
    for input in [
        r#"{"node":{"package":"p","path":["n"],"ordinal":0},"path":[0,1],"type":"node"}"#,
        r#"{"type":"node","path":[0,1],"node":{"package":"p","path":["n"],"ordinal":0}}"#,
        r#"{"ordinal":0,"type":"population","member_type":{"package":"p","path":["n"],"ordinal":0}}"#,
        r#"{}"#,
        r#"{"path":[],"type":"node"}"#,
        r#"{"node":{"package":"p","path":[],"ordinal":0},"type":"node"}"#,
        r#"{"extra":0,"type":"node"}"#,
        r#"{"node":false,"type":"wrong"}"#,
        r#"{"node":false,"type":false}"#,
        r#"{"member_type":false,"node":false,"type":"node"}"#,
        r#"{"ordinal":false,"type":"population"}"#,
    ] {
        assert_eq!(
            streamed_result::<super::DomainKey>(input),
            streamed_result::<OriginalDomain>(input),
            "{input}"
        );
    }
    for input in [
        r#"{"type":"node","type":"population","path":[],"node":null}"#,
        r#"{"type":"node","node":null,"node":false,"path":[]}"#,
    ] {
        assert!(serde_json::from_str::<super::DomainKey>(input).is_err());
        assert!(serde_json::from_str::<OriginalDomain>(input).is_err());
    }
}

#[trace("FR-358-AC-12", "FR-358-AC-13")]
#[test]
fn streamed_extents_preserve_original_validation_order_and_locus() {
    bounded_requirement_extents_make_no_unpaid_scratch_request();
    for input in [
        r#"{"classification":"bounded"}"#,
        r#"{"classification":"unbounded","domains":[]}"#,
        r#"{"domains":[],"classification":"unbounded"}"#,
        r#"{}"#,
        r#"{"classification":"unbounded"}"#,
        r#"{"classification":"bounded","domains":null}"#,
        r#"{"classification":"wrong","domains":null}"#,
        r#"{"classification":false,"domains":null}"#,
        r#"{"classification":"unbounded","domains":false,"extra":0}"#,
        r#"{"classification":"unbounded","domains":[{"domain":{"node":false,"type":"wrong"},"kind":"integer"}]}"#,
        r#"{"classification":"unbounded","domains":[{"domain":{"type":"node","path":[]},"kind":"integer"}]}"#,
    ] {
        assert_eq!(
            streamed_result::<super::RequirementExtentWire>(input),
            streamed_result::<OriginalExtent>(input),
            "{input}"
        );
    }
    let duplicate = r#"{"classification":"bounded","classification":"unbounded"}"#;
    assert!(serde_json::from_str::<super::RequirementExtentWire>(duplicate).is_err());
    assert!(serde_json::from_str::<OriginalExtent>(duplicate).is_err());
}
