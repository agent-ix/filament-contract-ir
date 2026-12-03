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
                            "package": "domain-package", "path": ["parameter", 1], "ordinal": 0,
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
