// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Timed-model wire evidence read from the owning FSpec checkout.
//! Clause and aggregate-order controls exercise the public V2 reader.
use super::*;
use filament_canonical::Limits;
use filament_contract_model::{
    encode_checked_package_v2, CheckedCollectionKind, CheckedMemberType, CheckedNodeId,
    CheckedOccurrenceRole, CheckedTerm,
};

fn published() -> Value {
    read_json(&fixtures_dir().join("positive-timed-model-nodes.json"))
        .expect("published timed model must be available")
}

#[trace("FR-354-AC-18")]
#[test]
fn clock_place_projection_cannot_use_a_timed_graph_mark_for_a_data_field() {
    let wire = published();
    let document_path = proposal_dir_of(&fixtures_dir()).join(DOMAIN_DOCUMENT);
    let mut document = read_json(&document_path).expect("published selected model");
    let order = document["types"]
        .as_array_mut()
        .expect("selected types")
        .iter_mut()
        .find(|ty| ty["identity"] == "ix://acme/orders/Order")
        .expect("Order declaration");
    let clock = order["fields"]
        .as_array_mut()
        .expect("Order fields")
        .iter_mut()
        .find(|field| field["identity"] == "ix://acme/orders/Order/clock")
        .expect("published clock field");
    assert_eq!(clock["typeRef"], "ix://filament/native/Clock");
    clock["typeRef"] = json!("ix://filament/native/Integer");
    let data_document = serde_json::to_vec(&document).expect("selected document bytes");
    let read = read_package_with_document_override(
        &wire,
        "forged clock mark on an ordinary field",
        &document_path,
        true,
        CheckedPackageReadLimits::bounded(),
        Some(&data_document),
    )
    .expect("read forged place");
    let CheckedPackageV2ReadResult::Refused(refusal) = read else {
        panic!("a clock mark cannot override the selected field type: {read:?}");
    };
    assert_eq!(
        (refusal.code, refusal.cause),
        (Code::InvalidPackage, Some(Cause::MalformedClockPlace))
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().expect("locus").to_string(),
        "/semantic_graph/nodes/45/body/members/2/value/members/0"
    );
}

/// Trace: FR-038-AC-323, TC-367.
#[trace("TC-367", "FR-038-AC-323")]
#[test]
fn model_owned_time_dimension_reads_and_wrong_fcd_name_refuses_at_source_unit() {
    let fixtures = fixtures_dir();
    let mut wire = read_json(&fixtures.join("positive-timed-model-nodes.json"))
        .expect("published timed model");
    for node in wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("semantic nodes")
    {
        fixture_support::carry_check_mode(node);
    }
    let mut document = read_json(&proposal_dir_of(&fixtures).join(DOMAIN_DOCUMENT))
        .expect("published selected model");
    let origin = document["types"][0]["origin"].clone();
    let time = "ix://acme/orders/dimension/Time";
    let second = "ix://acme/orders/unit/s";
    document["dimensions"] = json!([{
        "identity":time, "name":"Time", "base":true, "terms":[], "origin":origin
    }]);
    document["units"] = json!([{
        "identity":second, "name":"s", "dimension":time,
        "scale":"1", "offset":"0", "origin":origin
    }]);
    for (position, form, fcd_id) in [(42, "dimension", time), (43, "unit", second)] {
        let old = wire["semantic_graph"]["nodes"][position]["node_id"].clone();
        let new = fixture_support::structural_id(
            "acme/orders",
            vec![json!("scalar_type"), json!(form), json!(fcd_id)],
            0,
        );
        fixture_support::reassign_node_id(&mut wire, &old, &new);
        let node = &mut wire["semantic_graph"]["nodes"][position];
        node["owner"] = json!({"kind":"model","identity":"acme/orders","node":fcd_id});
        node["body"] = json!({"term":"aggregate","members":[]});
        node["occurrences"] = json!([{"role":"generated","ordinal":0}]);
        node.as_object_mut()
            .expect("node object")
            .remove("declaration");
    }
    fixture_support::rebuild_source_map(&mut wire);
    fixture_support::refresh_identity(&mut wire);
    let document_bytes = serde_json::to_vec(&document).expect("selected document JSON");
    let read = |candidate: &Value, selected: &[u8]| {
        read_package_with_document_override(
            candidate,
            "model-owned timed source",
            &proposal_dir_of(&fixtures).join(DOMAIN_DOCUMENT),
            true,
            CheckedPackageReadLimits::bounded(),
            Some(selected),
        )
        .expect("checked package read")
    };
    let result = read(&wire, &document_bytes);
    assert!(
        matches!(&result, CheckedPackageV2ReadResult::Admitted(_)),
        "selected model-owned Time and s must admit: {result:#?}"
    );
    let mut derived_document = document.clone();
    derived_document["dimensions"][0]["base"] = json!(false);
    let derived_bytes = serde_json::to_vec(&derived_document).expect("derived FCD JSON");
    let CheckedPackageV2ReadResult::Refused(derived_refusal) = read(&wire, &derived_bytes) else {
        panic!("dimensionless derived Time must not act as a base time dimension")
    };
    assert_eq!(
        (derived_refusal.code, derived_refusal.cause),
        (Code::IllTyped, Some(Cause::InvalidTimeQuantity))
    );
    let mut wrong_wire = wire.clone();
    let length = "ix://acme/orders/dimension/Length";
    let old = wrong_wire["semantic_graph"]["nodes"][42]["node_id"].clone();
    let replacement = fixture_support::structural_id(
        "acme/orders",
        vec![json!("scalar_type"), json!("dimension"), json!(length)],
        0,
    );
    fixture_support::reassign_node_id(&mut wrong_wire, &old, &replacement);
    wrong_wire["semantic_graph"]["nodes"][42]["owner"]["node"] = json!(length);
    fixture_support::refresh_identity(&mut wrong_wire);
    document["dimensions"][0]["identity"] = json!(length);
    document["dimensions"][0]["name"] = json!("Length");
    document["units"][0]["dimension"] = json!(length);
    let wrong_document = serde_json::to_vec(&document).expect("wrong FCD name JSON");
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_wire, &wrong_document) else {
        panic!("model-owned non-Time source unit must refuse")
    };
    assert_eq!(
        (refusal.code, refusal.cause),
        (Code::IllTyped, Some(Cause::InvalidTimeQuantity))
    );
    assert_eq!(
        refusal.loci[0]
            .path
            .clone()
            .expect("source unit locus")
            .to_string(),
        "/semantic_graph/nodes/44/body/members/1/value/target"
    );
}

pub(super) fn apply_published_timed_patch(package: &mut Value, patch: &Value) {
    // Published patches address the wire: operand rows and operand slots.
    fixture_support::wire_operands(package);
    let path = patch["path"].as_str().expect("published patch path");
    let (parent, member) = path.rsplit_once('/').expect("published patch member");
    let target = package.pointer_mut(parent).expect("published patch parent");
    match (
        patch["op"].as_str().expect("published patch operation"),
        target,
    ) {
        ("replace", Value::Object(map)) => {
            *map.get_mut(member).expect("published replacement") = patch["value"].clone();
        }
        ("replace", Value::Array(items)) => {
            let index = member.parse::<usize>().expect("published array index");
            *items.get_mut(index).expect("published replacement") = patch["value"].clone();
        }
        ("remove", Value::Object(map)) => {
            map.remove(member).expect("published removal member");
        }
        ("add", Value::Array(items)) if member == "-" => items.push(patch["value"].clone()),
        ("add", Value::Array(items)) => {
            let index = member.parse::<usize>().expect("published insertion index");
            items.insert(index, patch["value"].clone());
        }
        ("remove", Value::Array(items)) => {
            let index = member.parse::<usize>().expect("published removal index");
            items.remove(index);
        }
        (operation, _) => panic!("unsupported published patch {operation} at {path}"),
    }
}

/// Trace: FR-038-AC-357, FR-038-AC-360, TC-048.
#[test]
fn timed_clause_admission_retains_one_anchor_occurrence_and_operation_urgency() {
    fn id_at(wire: &Value, index: usize) -> CheckedNodeId {
        serde_json::from_value(wire["semantic_graph"]["nodes"][index]["node_id"].clone())
            .expect("published node id")
    }

    fn member<'a>(body: &'a CheckedTerm, name: &str) -> &'a CheckedTerm {
        let CheckedTerm::Aggregate { members, .. } = body else {
            panic!("retained timed body must be an aggregate")
        };
        let Some(CheckedTerm::Binding { value, .. }) = members.iter().find(|term| {
            matches!(term, CheckedTerm::Binding { name: member_name, .. }
                if member_name.as_ref() == name)
        }) else {
            panic!("retained timed body lacks {name}")
        };
        value
    }

    let wire = read_json(&fixtures_dir().join("positive-timed-clause-nodes.json"))
        .expect("published clause package");
    let document = proposal_dir_of(&fixtures_dir()).join("domain-package-acme-timed-clauses.json");
    let CheckedPackageV2ReadResult::Admitted(package) =
        read_package_with_document(&wire, "positive timed clauses", &document)
            .expect("selected clause read")
    else {
        panic!("published timed clause package must admit")
    };
    let encoded: Value =
        serde_json::from_slice(&encode_package(&package)).expect("typed clause writer JSON");
    assert_eq!(
        encoded,
        crate::fixture_support::wire_form(&wire),
        "all admitted clause bodies retain their exact wire form"
    );
    for (form, kind) in [
        ("clock_constraint", "place"),
        ("clock_constraint", "parameter"),
        ("clock_reset", "place"),
        ("clock_reset", "parameter"),
    ] {
        assert!(
            package.resolved_graph().nodes.iter().any(|node| {
                node.semantic_form.as_ref() == form
                    && matches!(
                        member(&node.body, "kind"),
                        CheckedTerm::Literal { value, .. } if value.as_str() == Some(kind)
                    )
            }),
            "admitted clause fixture lacks {form}/{kind}"
        );
    }
    for form in ["clock_guard", "time_invariant", "clock_place"] {
        assert!(
            package
                .resolved_graph()
                .nodes
                .iter()
                .any(|node| node.semantic_form.as_ref() == form),
            "admitted clause fixture lacks {form}"
        );
    }
    for place in package
        .resolved_graph()
        .nodes
        .iter()
        .filter(|node| node.semantic_form.as_ref() == "clock_place")
    {
        let CheckedTerm::Aggregate { members, .. } = &place.body else {
            panic!("admitted clock place must retain an aggregate body")
        };
        assert_eq!(
            members.len(),
            3,
            "clock place retains model, path and resolved_path"
        );
    }
    let model_id = id_at(&wire, 53);
    for (clause_position, anchor_position) in [(47, 75), (82, 75), (79, 73), (85, 73)] {
        let clause_id = id_at(&wire, clause_position);
        let anchor_id = id_at(&wire, anchor_position);
        assert!(package
            .resolved_graph()
            .nodes
            .iter()
            .any(|node| node.node_id == clause_id));
        assert!(matches!(
            member(package.term(&clause_id).expect("retained clause"), "operation"),
            CheckedTerm::Reference { target } if target == &anchor_id
        ));
        let anchors: Vec<_> = package
            .resolved_graph()
            .nodes
            .iter()
            .filter(|node| node.node_id == anchor_id)
            .collect();
        assert_eq!(
            anchors.len(),
            1,
            "one retained anchor for clause {clause_position}"
        );
        let anchor = anchors[0];
        assert_eq!(anchor.semantic_form.as_ref(), "operation_anchor");
        assert_eq!(anchor.occurrences.len(), 1);
        assert_eq!(anchor.occurrences[0].role, CheckedOccurrenceRole::Anchor);
        assert_eq!(anchor.occurrences[0].ordinal, 0);
        let CheckedTerm::OperationAnchorBody(body) =
            package.term(&anchor_id).expect("retained anchor body")
        else {
            panic!("clause {clause_position} must target an operation anchor")
        };
        assert!(body.execution_point.is_none());
        assert!(matches!(
            &body.members[0],
            CheckedTerm::Binding { name, value, .. }
                if name.as_ref() == "context"
                    && matches!(value.as_ref(), CheckedTerm::Reference { target } if target == &model_id)
        ));
    }

    let urgency_id = id_at(&wire, 50);
    let urgency = package
        .resolved_graph()
        .nodes
        .iter()
        .find(|node| node.node_id == urgency_id)
        .expect("retained operation urgency");
    assert_eq!(urgency.semantic_form.as_ref(), "urgency");
    let urgency_body = package.term(&urgency_id).expect("retained urgency body");
    let CheckedTerm::Aggregate { members, .. } = urgency_body else {
        panic!("operation urgency must retain its aggregate body")
    };
    assert_eq!(members.len(), 3, "operation urgency is model plus name");
    assert!(matches!(
        member(urgency_body, "kind"),
        CheckedTerm::Literal { value, .. } if value.as_str() == Some("operation")
    ));
    assert!(matches!(
        member(urgency_body, "model"),
        CheckedTerm::Reference { target } if target == &model_id
    ));
    assert!(matches!(
        member(urgency_body, "operation_name"),
        CheckedTerm::Literal { value, .. } if value.as_str() == Some("size")
    ));
}

/// Trace: FR-038-AC-3, FR-038-AC-359, TC-048.
#[test]
fn timed_equal_region_rational_order_charges_before_big_integer_work() {
    let fixtures = fixtures_dir();
    let proposal = proposal_dir_of(&fixtures);
    let vectors = read_json(&proposal.join("timed-clause-node-vectors.json"))
        .expect("published clause vectors");
    let case = vectors["cases"]
        .as_array()
        .expect("published cases")
        .iter()
        .find(|case| case["id"] == "CL-47")
        .expect("equal-region rational control");
    let mut package = read_json(&fixtures.join("positive-timed-clause-nodes.json"))
        .expect("published clause fixture");
    for patch in case["patch"].as_array().expect("published patches") {
        apply_published_timed_patch(&mut package, patch);
    }
    let numerator = format!("3{}", "0".repeat(1_000));
    package["semantic_graph"]["nodes"][77]["body"]["members"][5]["value"]["value"] =
        json!(format!("{numerator}/1"));
    sort_timed_graph_dependencies(&mut package);
    let document = proposal.join("domain-package-acme-timed-clauses.json");
    let read_at = |work| {
        let mut limits = CheckedPackageReadLimits::bounded();
        limits.work = work;
        read_package_with_document_and_extensions_at_limit(
            &package,
            "large equal-region rational",
            &document,
            true,
            limits,
        )
        .expect("selected package read")
    };
    let (mut low, mut high) = (0, 10_000_000);
    let at_high = read_at(high);
    assert!(
        matches!(at_high, CheckedPackageV2ReadResult::Admitted(_)),
        "large ratio with work {high}: {at_high:?}"
    );
    while low < high {
        let middle = low + (high - low) / 2;
        match read_at(middle) {
            CheckedPackageV2ReadResult::Admitted(_) => high = middle,
            CheckedPackageV2ReadResult::Incomplete(_) => low = middle + 1,
            other => panic!("expected admission or work exhaustion: {other:?}"),
        }
    }
    assert!(matches!(
        read_at(low),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    let CheckedPackageV2ReadResult::Incomplete(incomplete) = read_at(low - 1) else {
        panic!("one below exact work budget must be incomplete")
    };
    assert_eq!(
        incomplete.limit_kind,
        filament_contract_model::CheckedPackageLimit::Work
    );
    assert_eq!(incomplete.limit, low - 1);
    assert_eq!(incomplete.consumed, low);
    assert!(
        low >= 1_000_000,
        "rational parse and compare must be charged"
    );
}

/// Trace: FR-038-AC-357, FR-038-AC-358, FR-038-AC-359, FR-038-AC-360, FR-038-AC-361, FR-038-AC-362, FR-038-AC-385, FR-038-AC-386, FSpec-FR-322-AC-484, TC-048, FSpec-TC-2063.
/// Provenance: IR-1109, IR-1234 and QSL-2769; FSpec CL-25 through CL-66.
#[trace("FSpec-FR-322-AC-484", "FSpec-TC-2063")]
#[test]
fn timed_clause_published_vectors_match_reader() {
    let fixtures = fixtures_dir();
    let proposal = proposal_dir_of(&fixtures);
    let dense = read_json(&fixtures.join("positive-timed-model-nodes.json"))
        .expect("published dense model fixture");
    let dense_result = read_package(&dense).expect("dense model reader result");
    assert!(
        matches!(dense_result, CheckedPackageV2ReadResult::Admitted(_)),
        "dense model fixture: {dense_result:?}"
    );
    let slot = read_json(&fixtures.join("positive-timed-slot-nodes.json"))
        .expect("published slot fixture");
    let slot_document = proposal.join("domain-package-acme-timed-slots.json");
    let slot_result = read_package_with_document(&slot, "dense slot fixture", &slot_document)
        .expect("slot fixture reader result");
    assert!(
        matches!(slot_result, CheckedPackageV2ReadResult::Admitted(_)),
        "slot fixture: {slot_result:?}"
    );
    let vectors = read_json(&proposal.join("timed-clause-node-vectors.json"))
        .expect("published clause vectors");
    let cases = vectors["cases"].as_array().expect("published clause cases");
    let fixture = read_json(&fixtures.join("positive-timed-clause-nodes.json"))
        .expect("published clause fixture");
    let document = proposal.join("domain-package-acme-timed-clauses.json");
    let selected_document = read_json(&document).expect("published selected clause document");
    for (ordinal, case) in cases.iter().enumerate() {
        let id = case["id"].as_str().expect("clause case id");
        assert_eq!(id, format!("CL-{:02}", ordinal + 1));
        // CL-61 has no reader expectation; CL-55 retains its schema-refusal assertion.
        if id == "CL-61" {
            assert_eq!(case["schema"], "invalid", "{id}: schema-only control");
            continue;
        }
        let mut candidate = fixture.clone();
        if let Some(patches) = case["patch"].as_array() {
            for patch in patches {
                apply_published_timed_patch(&mut candidate, patch);
            }
        }
        let document_override = case["document_patch"].as_array().map(|patches| {
            let mut candidate_document = selected_document.clone();
            for patch in patches {
                apply_published_timed_patch(&mut candidate_document, patch);
            }
            serde_json::to_vec(&candidate_document).expect("patched selected document JSON")
        });
        let read_case = |package: &Value| {
            read_package_with_document_override(
                package,
                id,
                &document,
                true,
                CheckedPackageReadLimits::bounded(),
                document_override.as_deref(),
            )
        };
        let actual = read_case(&candidate).expect("selected clause package read");
        match (case["expected"].as_str(), actual) {
            (Some("admitted"), CheckedPackageV2ReadResult::Admitted(package)) => {
                let encoded: Value = serde_json::from_slice(&encode_package(&package))
                    .expect("admitted clause writer JSON");
                assert_eq!(
                    encoded,
                    crate::fixture_support::wire_form(&candidate),
                    "{id}: clause body and identity retention"
                );
                if id == "CL-65" {
                    let mut missing_quantifier = candidate.clone();
                    let part_members = missing_quantifier
                        .pointer_mut(
                            "/semantic_graph/nodes/47/body/members/1/value/members/0/members",
                        )
                        .and_then(Value::as_array_mut)
                        .expect("CL-65 family guard part members");
                    part_members.remove(2);
                    let CheckedPackageV2ReadResult::Refused(refusal) =
                        read_case(&missing_quantifier)
                            .expect("missing family quantifier package read")
                    else {
                        panic!("CL-65 family part without quantifier must refuse")
                    };
                    assert_eq!(
                        refusal.code,
                        Code::InvalidPackage,
                        "CL-65 missing quantifier"
                    );
                    assert_eq!(
                        refusal.cause,
                        Some(Cause::TimedNodeReference),
                        "CL-65 missing quantifier cause"
                    );
                    assert_eq!(
                        refusal.loci[0]
                            .path
                            .as_ref()
                            .map(ToString::to_string)
                            .as_deref(),
                        Some("/semantic_graph/nodes/47/body/members/1/value/members/0"),
                        "CL-65 missing quantifier locus"
                    );
                }
                if matches!(id, "CL-57" | "CL-59") {
                    let binder_members = if id == "CL-57" {
                        "/semantic_graph/nodes/47/body/members/1/value/members/0/members/1/value/members"
                    } else {
                        "/semantic_graph/nodes/87/body/members/1/value/members"
                    };
                    let mut empty_binders = candidate.clone();
                    *empty_binders
                        .pointer_mut(binder_members)
                        .expect("published quantified binders") = json!([]);
                    let CheckedPackageV2ReadResult::Refused(refusal) =
                        read_case(&empty_binders).expect("empty binder package read")
                    else {
                        panic!("{id}: explicit empty binders must refuse")
                    };
                    assert_eq!(refusal.code, Code::MalformedWire, "{id}: empty binders");
                    assert_eq!(refusal.cause, None, "{id}: empty binder cause");
                    assert_eq!(
                        refusal.loci[0]
                            .path
                            .as_ref()
                            .map(ToString::to_string)
                            .as_deref(),
                        Some(binder_members),
                        "{id}: empty binder locus"
                    );
                }
            }
            (
                Some("refused") | Some("refused-by-schema"),
                CheckedPackageV2ReadResult::Refused(refusal),
            ) => {
                if case["expected"] == "refused" {
                    assert_eq!(
                        Some(code_word(refusal.code)),
                        case["expected_code"].as_str(),
                        "{id}: {refusal:?}"
                    );
                    assert_eq!(
                        refusal.cause.map(cause_word),
                        case["expected_cause"].as_str(),
                        "{id}"
                    );
                    if matches!(id, "CL-58" | "CL-60" | "CL-62") {
                        let node_index = if id == "CL-60" { 87 } else { 47 };
                        let mut resolved = candidate.clone();
                        crate::fixture_support::resolve_operands(&mut resolved);
                        let node_id: CheckedNodeId = serde_json::from_value(
                            resolved["semantic_graph"]["nodes"][node_index]["node_id"].clone(),
                        )
                        .expect("published timed node identity");
                        assert_eq!(refusal.locus, Some(node_id), "{id}: timed node locus");
                    }
                    assert_eq!(
                        refusal.loci[0]
                            .path
                            .as_ref()
                            .map(ToString::to_string)
                            .as_deref(),
                        case["locus"].as_str(),
                        "{id}"
                    );
                } else {
                    assert_eq!(refusal.code, Code::MalformedWire, "{id}: schema refusal");
                    assert_eq!(refusal.cause, None, "{id}: schema refusal cause");
                    assert_eq!(
                        refusal.loci[0]
                            .path
                            .as_ref()
                            .map(ToString::to_string)
                            .as_deref(),
                        case["locus"].as_str(),
                        "{id}: schema refusal locus"
                    );
                }
            }
            (expected, actual) => panic!("{id}: expected {expected:?}, got {actual:?}"),
        }
    }
}

/// Trace: FR-038-AC-358, FR-038-AC-360, FR-038-AC-362, TC-048.
#[test]
fn timed_clause_order_unlisted_join_and_model_wide_stages_are_distinct() {
    let fixtures = fixtures_dir();
    let proposal = proposal_dir_of(&fixtures);
    let vectors = read_json(&proposal.join("timed-clause-node-vectors.json"))
        .expect("published clause vectors");
    let fixture = read_json(&fixtures.join("positive-timed-clause-nodes.json"))
        .expect("published clause fixture");
    let document = proposal.join("domain-package-acme-timed-clauses.json");
    let published_case = |id: &str| {
        let case = vectors["cases"]
            .as_array()
            .expect("clause cases")
            .iter()
            .find(|case| case["id"] == id)
            .expect("published case");
        let mut candidate = fixture.clone();
        for patch in case["patch"].as_array().expect("published patch") {
            apply_published_timed_patch(&mut candidate, patch);
        }
        candidate
    };

    for (id, code, cause, locus) in [
        (
            "CL-25",
            Code::InvalidPackage,
            Cause::TimedNodeReference,
            "/semantic_graph/nodes/46/body/members/1/value/target",
        ),
        (
            "CL-54",
            Code::InvalidModelBinding,
            Cause::MalformedDeclaration,
            "/semantic_graph/nodes/70",
        ),
    ] {
        let CheckedPackageV2ReadResult::Refused(refusal) =
            read_package_with_document(&published_case(id), id, &document)
                .expect("selected package read")
        else {
            panic!("{id}: stage control must refuse");
        };
        assert_eq!((refusal.code, refusal.cause), (code, Some(cause)), "{id}");
        assert_eq!(
            refusal.loci[0].path.clone().unwrap().to_string(),
            locus,
            "{id}"
        );
    }

    let mut order_before_unlisted = published_case("CL-05");
    order_before_unlisted["semantic_graph"]["nodes"][52]["body"]["members"][5]["value"]["members"]
        .as_array_mut()
        .expect("root guards")
        .swap(0, 1);
    fixture_support::settle(&mut order_before_unlisted);
    sort_timed_graph_dependencies(&mut order_before_unlisted);
    fixture_support::settle(&mut order_before_unlisted);
    let CheckedPackageV2ReadResult::Refused(order) =
        read_package_with_document(&order_before_unlisted, "order before unlisted", &document)
            .expect("selected package read")
    else {
        panic!("order defect must refuse before an unlisted clause")
    };
    assert_eq!(
        (order.code, order.cause),
        (Code::InvalidSemanticGraph, None)
    );
    assert_eq!(
        order.loci[0].path.clone().unwrap().to_string(),
        "/semantic_graph/nodes/52/body/members/5/value/members/1"
    );

    let mut unlisted_before_join = published_case("CL-05");
    let frame = unlisted_before_join["semantic_graph"]["nodes"][71]["node_id"].clone();
    let guard = &mut unlisted_before_join["semantic_graph"]["nodes"][86];
    let old = guard["body"]["members"][0]["value"]["target"].clone();
    guard["body"]["members"][0]["value"]["target"] = frame.clone();
    replace_dependency(guard, &old, &frame);
    fixture_support::settle(&mut unlisted_before_join);
    sort_timed_graph_dependencies(&mut unlisted_before_join);
    fixture_support::settle(&mut unlisted_before_join);
    let CheckedPackageV2ReadResult::Refused(unlisted) =
        read_package_with_document(&unlisted_before_join, "unlisted before join", &document)
            .expect("selected package read")
    else {
        panic!("unlisted clause must refuse before a wrong-kind anchor")
    };
    assert_eq!(
        (unlisted.code, unlisted.cause),
        (Code::InvalidPackage, Some(Cause::TimedNodeReference))
    );
    assert_eq!(
        unlisted.loci[0].path.clone().unwrap().to_string(),
        "/semantic_graph/nodes/76/body"
    );

    let mut join_before_model_wide = published_case("CL-06");
    let frame = join_before_model_wide["semantic_graph"]["nodes"][71]["node_id"].clone();
    let guard = &mut join_before_model_wide["semantic_graph"]["nodes"][86];
    let old = guard["body"]["members"][0]["value"]["target"].clone();
    guard["body"]["members"][0]["value"]["target"] = frame.clone();
    replace_dependency(guard, &old, &frame);
    fixture_support::settle(&mut join_before_model_wide);
    sort_timed_graph_dependencies(&mut join_before_model_wide);
    fixture_support::settle(&mut join_before_model_wide);
    let CheckedPackageV2ReadResult::Refused(join) =
        read_package_with_document(&join_before_model_wide, "join before model-wide", &document)
            .expect("selected package read")
    else {
        panic!("wrong-kind anchor must refuse before unused constraint")
    };
    assert_eq!(
        (join.code, join.cause),
        (Code::InvalidPackage, Some(Cause::TimedNodeReference))
    );
    assert_eq!(
        join.loci[0].path.clone().unwrap().to_string(),
        "/semantic_graph/nodes/86/body/members/0/value/target"
    );
}

/// Trace: FR-038-AC-358, TC-048.
#[test]
fn timed_clause_first_of_two_unlisted_nodes_follows_structural_id_order() {
    let fixtures = fixtures_dir();
    let mut wire = read_json(&fixtures.join("positive-timed-clause-nodes.json"))
        .expect("published clause fixture");
    let reset = wire["semantic_graph"]["nodes"][85]["node_id"].clone();
    let constraint = wire["semantic_graph"]["nodes"][76]["node_id"].clone();
    let ids = node_index::fixture_graph_ids(&wire);
    let reset_id: CheckedNodeId = serde_json::from_value(reset.clone()).expect("reset id");
    let constraint_id: CheckedNodeId =
        serde_json::from_value(constraint.clone()).expect("constraint id");
    assert!(
        node_index::fixture_structural_key_for_id(&ids, &constraint_id)
            < node_index::fixture_structural_key_for_id(&ids, &reset_id),
        "the constraint has the earlier structural id"
    );
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("graph nodes")
        .swap(76, 85);
    let root = &mut wire["semantic_graph"]["nodes"][52];
    let resets = root["body"]["members"][4]["value"]["members"]
        .as_array_mut()
        .expect("root resets");
    let reset_count = resets.len();
    resets.retain(|reference| reference["target"] != reset);
    assert_eq!(resets.len(), reset_count - 1);
    let constraints = root["body"]["members"][8]["value"]["members"]
        .as_array_mut()
        .expect("root constraints");
    let constraint_count = constraints.len();
    constraints.retain(|reference| reference["target"] != constraint);
    assert_eq!(constraints.len(), constraint_count - 1);
    root["dependencies"]
        .as_array_mut()
        .expect("root dependencies")
        .retain(|dependency| dependency != &reset && dependency != &constraint);
    sort_timed_graph_dependencies(&mut wire);
    let document = proposal_dir_of(&fixtures).join("domain-package-acme-timed-clauses.json");
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_package_with_document(&wire, "two unlisted timed nodes", &document)
            .expect("selected package read")
    else {
        panic!("the first unlisted timed node must refuse")
    };
    assert_eq!(
        (refusal.code, refusal.cause),
        (Code::InvalidPackage, Some(Cause::TimedNodeReference)),
        "{refusal:?}"
    );
    assert_eq!(
        refusal.loci[0].path.clone().unwrap().to_string(),
        "/semantic_graph/nodes/85/body"
    );
}

fn sort_timed_graph_dependencies(package: &mut Value) {
    fixture_support::resolve_operands(package);
    let ids = node_index::fixture_graph_ids(package);
    for node in package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("graph nodes")
    {
        node_index::sort_fixture_node_refs_with_ids(
            &ids,
            node["dependencies"]
                .as_array_mut()
                .expect("node dependencies"),
        );
    }
}

/// Public-reader evidence over FSpec's selected package and exact AO patches.
#[trace("TC-048", "FR-038-AC-342")]
#[test]
fn timed_aggregate_order_published_vectors_read_at_exact_loci() {
    let fixtures = fixtures_dir();
    let proposal = proposal_dir_of(&fixtures);
    let vectors = read_json(&proposal.join("timed-slot-selector-vectors.json"))
        .expect("published timed slot vectors");
    let cases = vectors["aggregate_order"]["cases"]
        .as_array()
        .expect("published AO cases");
    assert_eq!(cases.len(), 10);
    let fixture = read_json(&fixtures.join("positive-timed-slot-nodes.json"))
        .expect("published timed slot package");
    let document = proposal.join("domain-package-acme-timed-slots.json");
    for case in cases {
        let id = case["id"].as_str().expect("AO id");
        let mut candidate = fixture.clone();
        if let Some(patches) = case["patch"].as_array() {
            for patch in patches {
                apply_published_timed_patch(&mut candidate, patch);
            }
        }
        let actual = read_package_with_document(&candidate, id, &document)
            .expect("published selected package read");
        match (case["expected"].as_str(), actual) {
            (Some("admitted"), CheckedPackageV2ReadResult::Admitted(_)) => {}
            (Some("refused"), CheckedPackageV2ReadResult::Refused(refusal)) => {
                assert_eq!(
                    Some(code_word(refusal.code)),
                    case["expected_code"].as_str(),
                    "{id}"
                );
                assert_eq!(refusal.cause, None, "{id}");
                assert_eq!(
                    refusal.loci[0]
                        .path
                        .as_ref()
                        .map(ToString::to_string)
                        .as_deref(),
                    case["locus"].as_str(),
                    "{id}"
                );
            }
            (expected, actual) => panic!("{id}: expected {expected:?}, got {actual:?}"),
        }
    }
    for id in ["GD-02", "GD-03"] {
        let case = vectors["guards"]
            .as_array()
            .expect("published guard cases")
            .iter()
            .find(|case| case["id"] == id)
            .expect("published guard control");
        let mut candidate = fixture.clone();
        for patch in case["patch"].as_array().expect("published guard patch") {
            apply_published_timed_patch(&mut candidate, patch);
        }
        let CheckedPackageV2ReadResult::Refused(refusal) =
            read_package_with_document(&candidate, id, &document)
                .expect("selected guard control read")
        else {
            panic!("{id}: guard control must refuse");
        };
        assert_eq!(
            Some(code_word(refusal.code)),
            case["expected_code"].as_str(),
            "{id}"
        );
        assert_eq!(
            refusal.cause.map(cause_word),
            case["expected_cause"].as_str(),
            "{id}"
        );
        assert_eq!(
            refusal.loci[0]
                .path
                .as_ref()
                .map(ToString::to_string)
                .as_deref(),
            case["locus"].as_str(),
            "{id}"
        );
    }
}

/// Each published order defect remains present while an earlier reader stage
/// refuses a second, independent defect.
#[trace("TC-048", "FR-038-AC-342")]
#[test]
fn timed_aggregate_order_preserves_earlier_refusal_stages() {
    let fixtures = fixtures_dir();
    let proposal = proposal_dir_of(&fixtures);
    let vectors = read_json(&proposal.join("timed-slot-selector-vectors.json"))
        .expect("published timed slot vectors");
    let original = read_json(&fixtures.join("positive-timed-slot-nodes.json"))
        .expect("published selected package");
    let document = proposal.join("domain-package-acme-timed-slots.json");
    let root_position = original["semantic_graph"]["nodes"]
        .as_array()
        .expect("graph nodes")
        .iter()
        .position(|node| {
            node["node_tag"] == "timed_model" && node["semantic_form"] == "timed_model"
        })
        .expect("timed root");
    let root_at = format!("/semantic_graph/nodes/{root_position}");

    let cases = vectors["aggregate_order"]["cases"]
        .as_array()
        .expect("published AO cases");
    for id in ["AO-02", "AO-03", "AO-04", "AO-06", "AO-07"] {
        let case = cases
            .iter()
            .find(|case| case["id"] == id)
            .expect("published adverse AO case");
        assert_eq!(case["expected"], "refused", "{id}");
        let mut ordered_defect = original.clone();
        for patch in case["patch"].as_array().expect("AO patch") {
            apply_published_timed_patch(&mut ordered_defect, patch);
        }
        let CheckedPackageV2ReadResult::Refused(order_refusal) =
            read_package_with_document(&ordered_defect, id, &document)
                .expect("published AO package read")
        else {
            panic!("{id}: published AO patch must refuse");
        };
        assert_eq!(order_refusal.code, Code::InvalidSemanticGraph, "{id}");
        assert_eq!(order_refusal.cause, None, "{id}");
        assert_eq!(
            order_refusal.loci[0]
                .path
                .as_ref()
                .map(ToString::to_string)
                .as_deref(),
            case["locus"].as_str(),
            "{id}"
        );

        let mut malformed = ordered_defect.clone();
        malformed["semantic_graph"]["nodes"][root_position]["occurrences"] = json!("not-an-array");
        fixture_support::settle(&mut malformed);
        let CheckedPackageV2ReadResult::Refused(refusal) =
            read_package_with_document(&malformed, id, &document)
                .expect("malformed AO package read")
        else {
            panic!("{id}: malformed occurrences must refuse");
        };
        assert_eq!(
            (refusal.code, refusal.cause),
            (Code::MalformedWire, None),
            "{id}"
        );
        assert_eq!(
            refusal.loci[0].path.clone().unwrap().to_string(),
            format!("{root_at}/occurrences"),
            "{id}"
        );

        let mut duplicate = ordered_defect.clone();
        fixture_support::resolve_operands(&mut duplicate);
        let nodes = duplicate["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes");
        let later = nodes.len();
        nodes.push(nodes[0].clone());
        let CheckedPackageV2ReadResult::Refused(refusal) =
            read_package_with_document(&duplicate, id, &document).expect("duplicate-id AO read")
        else {
            panic!("{id}: duplicate structural id must refuse before aggregate order");
        };
        assert_eq!(
            (refusal.code, refusal.cause),
            (Code::InvalidSemanticGraph, None),
            "{id}"
        );
        assert_eq!(
            refusal.loci[0].path.clone().unwrap().to_string(),
            format!("/semantic_graph/nodes/{later}/node_id"),
            "{id}"
        );

        let mut missing_dependency = ordered_defect.clone();
        let first_place = missing_dependency["semantic_graph"]["nodes"][root_position]["body"]
            ["members"][3]["value"]["members"][0]["target"]
            .clone();
        let dependencies = missing_dependency["semantic_graph"]["nodes"][root_position]
            ["dependencies"]
            .as_array_mut()
            .expect("root dependencies");
        let dependency_position = dependencies
            .iter()
            .position(|dependency| *dependency == first_place)
            .expect("referenced place dependency");
        dependencies.remove(dependency_position);
        fixture_support::settle(&mut missing_dependency);
        let CheckedPackageV2ReadResult::Refused(refusal) =
            read_package_with_document(&missing_dependency, id, &document)
                .expect("missing-dependency AO package read")
        else {
            panic!("{id}: missing dependency must refuse");
        };
        assert_eq!(
            (refusal.code, refusal.cause),
            (Code::InvalidSemanticGraph, None),
            "{id}"
        );
        assert_eq!(
            refusal.loci[0].path.clone().unwrap().to_string(),
            format!("{root_at}/dependencies"),
            "{id}"
        );
    }
}

/// Distinct place paths remain ordered by their structural key when their
/// minimum source regions coincide.
#[trace("TC-048", "FR-038-AC-342")]
#[test]
fn timed_aggregate_equal_regions_use_place_path_tie_break() {
    let fixtures = fixtures_dir();
    let proposal = proposal_dir_of(&fixtures);
    let fixture = read_json(&fixtures.join("positive-timed-slot-nodes.json"))
        .expect("published timed slot package");
    let document = proposal.join("domain-package-acme-timed-slots.json");
    let root_position = fixture["semantic_graph"]["nodes"]
        .as_array()
        .expect("graph nodes")
        .iter()
        .position(|node| {
            node["node_tag"] == "timed_model" && node["semantic_form"] == "timed_model"
        })
        .expect("timed root");

    let mut root_equal = fixture.clone();
    let places = &root_equal["semantic_graph"]["nodes"][root_position]["body"]["members"][3]
        ["value"]["members"];
    let first = places[0]["target"].clone();
    let second = places[1]["target"].clone();
    assert_ne!(first, second);
    let entries = root_equal["source_map"].as_array().expect("source map");
    let first_region = entries
        .iter()
        .find(|entry| entry["node_id"] == first)
        .expect("first place source")["regions"][0]
        .clone();
    let second_entry = root_equal["source_map"]
        .as_array_mut()
        .expect("source map")
        .iter_mut()
        .find(|entry| entry["node_id"] == second)
        .expect("second place source");
    second_entry["regions"][0] = first_region;
    let admitted = read_package_with_document(&root_equal, "equal region paths", &document)
        .expect("equal region package read");
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "distinct paths order a shared region: {admitted:?}"
    );
}

/// Trace: TC-048.
#[test]
fn timed_aggregate_repeated_reference_refuses_as_order_defect() {
    let fixtures = fixtures_dir();
    let mut package = read_json(&fixtures.join("positive-timed-model-nodes.json"))
        .expect("published dense timed package");
    let root = 52;
    let places = package["semantic_graph"]["nodes"][root]["body"]["members"][3]["value"]["members"]
        .as_array_mut()
        .expect("root places");
    let first = places[0].clone();
    places.push(first);
    fixture_support::settle(&mut package);
    sort_timed_graph_dependencies(&mut package);
    fixture_support::settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_package(&package).expect("repeated reference package read")
    else {
        panic!("repeated reference must refuse before duplicate-path validation");
    };
    assert_eq!(
        (refusal.code, refusal.cause),
        (Code::InvalidSemanticGraph, None)
    );
    assert_eq!(
        refusal.loci[0].path.clone().unwrap().to_string(),
        format!("/semantic_graph/nodes/{root}/body/members/3/value/members/1")
    );
}

#[trace("TC-048", "FR-038-AC-342")]
#[test]
fn timed_aggregate_source_identity_precedes_region_start() {
    let fixtures = fixtures_dir();
    let proposal = proposal_dir_of(&fixtures);
    let mut package = read_json(&fixtures.join("positive-timed-slot-nodes.json"))
        .expect("published timed slot package");
    let document = proposal.join("domain-package-acme-timed-slots.json");
    let root_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("graph nodes")
        .iter()
        .position(|node| {
            node["node_tag"] == "timed_model" && node["semantic_form"] == "timed_model"
        })
        .expect("timed root");
    let first = package["semantic_graph"]["nodes"][root_position]["body"]["members"][3]["value"]
        ["members"][0]["target"]
        .clone();
    let first_source = package["source_map"]
        .as_array_mut()
        .expect("source map")
        .iter_mut()
        .find(|entry| entry["node_id"] == first)
        .expect("first place source");
    first_source["regions"][0]["source"]["identity"] = json!("A-example");
    first_source["regions"][0]["start"] = json!(5000);
    first_source["regions"][0]["end"] = json!(5001);
    let extra_source = package["source_map"]
        .as_array()
        .expect("source map")
        .iter()
        .find(|entry| entry["node_id"] == first)
        .expect("first place source")["regions"][0]["source"]
        .clone();
    package["lock"]["sources"]
        .as_array_mut()
        .expect("locked sources")
        .push(extra_source);
    let admitted = read_package_with_document(&package, "source identity first", &document)
        .expect("source identity control read");
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "earlier identity precedes later start: {admitted:?}"
    );
    let first_source = package["source_map"]
        .as_array_mut()
        .expect("source map")
        .iter_mut()
        .find(|entry| entry["node_id"] == first)
        .expect("first place source");
    first_source["regions"][0]["source"]["identity"] = json!("z-example");
    first_source["regions"][0]["start"] = json!(0);
    first_source["regions"][0]["end"] = json!(1);
    package["lock"]["sources"][1]["identity"] = json!("z-example");
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_package_with_document(&package, "source identity after", &document)
            .expect("source identity refusal read")
    else {
        panic!("later source identity must refuse before numeric start");
    };
    assert_eq!(
        (refusal.code, refusal.cause),
        (Code::InvalidSemanticGraph, None)
    );
    assert_eq!(
        refusal.loci[0].path.clone().unwrap().to_string(),
        format!("/semantic_graph/nodes/{root_position}/body/members/3/value/members/1")
    );
}

/// Each remaining timed-root aggregate has an admitted two-member control
/// and an identity-current swapped reference that the public reader rejects.
#[trace("TC-048", "FR-038-AC-342")]
#[test]
fn timed_aggregate_each_root_branch_enforces_source_order() {
    let fixtures = fixtures_dir();
    let fixture = read_json(&fixtures.join("positive-timed-clause-nodes.json"))
        .expect("published dense clause package");
    let document = proposal_dir_of(&fixtures).join("domain-package-acme-timed-clauses.json");
    for binding in [4, 5, 6, 8] {
        let mut package = fixture.clone();
        let root_position = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("graph nodes")
            .iter()
            .position(|node| {
                node["node_tag"] == "timed_model" && node["semantic_form"] == "timed_model"
            })
            .expect("timed root");
        let original =
            read_package_with_document(&package, "ordered root clause aggregate", &document)
                .expect("selected package read");
        assert!(
            matches!(original, CheckedPackageV2ReadResult::Admitted(_)),
            "root binding {binding}: {original:?}"
        );
        let members = package["semantic_graph"]["nodes"][root_position]["body"]["members"][binding]
            ["value"]["members"]
            .as_array_mut()
            .expect("root clause aggregate");
        assert!(
            members.len() >= 2,
            "root binding {binding} needs two distinct nodes"
        );
        assert_ne!(members[0]["target"], members[1]["target"]);
        members.swap(0, 1);
        fixture_support::settle(&mut package);
        sort_timed_graph_dependencies(&mut package);
        fixture_support::settle(&mut package);
        let CheckedPackageV2ReadResult::Refused(refusal) =
            read_package_with_document(&package, "reversed root clause aggregate", &document)
                .expect("selected reversed package read")
        else {
            panic!("root binding {binding}: reverse must refuse");
        };
        assert_eq!(
            (refusal.code, refusal.cause),
            (Code::InvalidSemanticGraph, None),
            "root binding {binding}"
        );
        assert_eq!(
            refusal.loci[0].path.clone().unwrap().to_string(),
            format!("/semantic_graph/nodes/{root_position}/body/members/{binding}/value/members/1"),
            "root binding {binding}"
        );
    }
}

/// FSpec FR-322-AC-265 orders equal-region clauses by structural member key.
#[trace("TC-048", "FR-038-AC-342")]
#[test]
fn timed_clause_equal_regions_use_structural_order_before_refusing_repetition() {
    let fixtures = fixtures_dir();
    let fixture = read_json(&fixtures.join("positive-timed-clause-nodes.json"))
        .expect("published dense clause package");
    let document = proposal_dir_of(&fixtures).join("domain-package-acme-timed-clauses.json");
    for binding in [4, 5, 6, 8] {
        let mut package = fixture.clone();
        let root = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["semantic_form"] == "timed_model")
            .expect("timed root");
        let members = &package["semantic_graph"]["nodes"][root]["body"]["members"][binding]
            ["value"]["members"];
        let first = members[0]["target"].clone();
        let second = members[1]["target"].clone();
        assert_ne!(first, second, "binding {binding} needs distinct clauses");
        let first_region = package["source_map"]
            .as_array()
            .expect("source map")
            .iter()
            .find(|entry| entry["node_id"] == first)
            .expect("first clause source")["regions"][0]
            .clone();
        // Tie every occurrence, so the minimum region cannot come from another entry.
        for entry in package["source_map"].as_array_mut().expect("source map") {
            if entry["node_id"] == second {
                entry["regions"] = json!([first_region]);
            }
        }
        if binding == 5 {
            // The published guard pair is source-ordered touch, arm. At a
            // region tie, FSpec's operation-name key orders arm before touch.
            let nodes = package["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes");
            let operation_name = |id: &Value| {
                let guard = nodes
                    .iter()
                    .find(|node| node["node_id"] == *id)
                    .expect("guard");
                let operation = &guard["body"]["members"][0]["value"]["target"];
                let anchor = nodes
                    .iter()
                    .find(|node| node["node_id"] == *operation)
                    .expect("anchor");
                anchor["body"]["members"][1]["value"]["value"].clone()
            };
            assert_eq!(operation_name(&first), json!("touch"));
            assert_eq!(operation_name(&second), json!("arm"));
            package["semantic_graph"]["nodes"][root]["body"]["members"][binding]["value"]
                ["members"]
                .as_array_mut()
                .expect("guard aggregate")
                .swap(0, 1);
        }
        let CheckedPackageV2ReadResult::Admitted(admitted) =
            read_package_with_document(&package, "equal-region distinct clauses", &document)
                .expect("selected package read")
        else {
            panic!("binding {binding}: ordered equal-region clauses must admit");
        };
        let expected = package["semantic_graph"]["nodes"][root]["body"].clone();
        assert_eq!(
            serde_json::to_value(&admitted.resolved_graph().nodes[root].body).expect("typed body"),
            expected
        );
        let encoded = encode_package(&admitted);
        let written: Value = serde_json::from_slice(&encoded).expect("writer JSON");
        assert_eq!(
            written["semantic_graph"]["nodes"][root]["body"],
            crate::fixture_support::wire_form(&package)["semantic_graph"]["nodes"][root]["body"],
            "binding {binding}: writer changed root order"
        );
        let CheckedPackageV2ReadResult::Admitted(reread) =
            read_package_with_document(&written, "written tied-region clauses", &document)
                .expect("written package read")
        else {
            panic!("binding {binding}: writer output must admit");
        };
        assert_eq!(admitted.graph(), reread.graph());

        for repeated in [false, true] {
            let mut adverse = package.clone();
            let members = adverse["semantic_graph"]["nodes"][root]["body"]["members"][binding]
                ["value"]["members"]
                .as_array_mut()
                .expect("clause aggregate");
            if repeated {
                members.insert(1, members[0].clone());
            } else {
                members.swap(0, 1);
            }
            // Swapping or repeating a reference preserves the exact dependency
            // set. Keep the authored tied regions rather than rebuilding them.
            let CheckedPackageV2ReadResult::Refused(refusal) =
                read_package_with_document(&adverse, "adverse equal-region clauses", &document)
                    .expect("selected adverse package read")
            else {
                panic!("binding {binding}, repeated={repeated}: must refuse");
            };
            assert_eq!(
                (refusal.code, refusal.cause),
                (Code::InvalidSemanticGraph, None),
                "binding {binding}, repeated={repeated}"
            );
            assert_eq!(
                refusal.loci[0].path.clone().unwrap().to_string(),
                format!("/semantic_graph/nodes/{root}/body/members/{binding}/value/members/1"),
                "binding {binding}, repeated={repeated}"
            );
        }
    }
}

/// The slot fixture selects the complete FCD document, including its named
/// sequence and map definitions, rather than an isolated node projection.
#[test]
fn timed_slot_selected_package_admits_nested_and_optional_clock_places() {
    let fixtures = fixtures_dir();
    let wire = read_json(&fixtures.join("positive-timed-slot-nodes.json"))
        .expect("published timed slot package");
    let document = proposal_dir_of(&fixtures).join("domain-package-acme-timed-slots.json");
    let result = read_package_with_document(&wire, "timed slot package", &document)
        .expect("selected timed slot evidence");
    let CheckedPackageV2ReadResult::Admitted(package) = result else {
        panic!("selected timed slot package must admit: {result:?}");
    };
    assert_eq!(
        package.resolved_graph().nodes.len(),
        wire["semantic_graph"]["nodes"].as_array().unwrap().len()
    );
    assert_eq!(Some(package.name()), wire["name"].as_str());
    let order = package
        .resolved_graph()
        .nodes
        .iter()
        .find(|node| {
            node.node_tag.as_ref() == "model"
                && node.semantic_form.as_ref() == "object_type"
                && node.owner.as_ref().is_some_and(|owner| {
                    matches!(owner, filament_contract_model::CheckedNodeOwner::Model { node, .. }
                        if node.as_ref() == "ix://acme/orders/Order")
                })
        })
        .expect("selected Order declaration");
    let fields = package
        .model_object_fields(&order.node_id)
        .expect("selected Order fields");
    let g = fields
        .fields()
        .iter()
        .find(|field| field.name() == "g")
        .expect("nested clock field");
    let Some(CheckedMemberType::Collection {
        kind: CheckedCollectionKind::Sequence,
        element: outer,
        bounds: None,
    }) = g.member_type()
    else {
        panic!("g must resolve as an unbounded sequence");
    };
    assert!(matches!(
        outer.as_ref(),
        CheckedMemberType::Collection {
            kind: CheckedCollectionKind::Sequence,
            element,
            bounds: None,
        } if element.as_ref() == &CheckedMemberType::Clock
    ));
    let q = fields
        .fields()
        .iter()
        .find(|field| field.name() == "q")
        .expect("optional clock sequence field");
    assert!(matches!(
        q.member_type(),
        Some(CheckedMemberType::Collection {
            kind: CheckedCollectionKind::Sequence,
            element,
            bounds: Some((0, 2)),
        }) if element.as_ref() == &CheckedMemberType::Option(Box::new(CheckedMemberType::Clock))
    ));
}

pub(super) fn encode_package(package: &CheckedPackageV2) -> Vec<u8> {
    encode_checked_package_v2(
        package.name(),
        package.lock(),
        &package.graph().to_owned_wire(),
        filament_contract_model::CheckedPackageSourceCorrespondenceRef {
            source_map: package.source_map(),
            refinement_step_rows: package.refinement_step_rows(),
        },
        filament_contract_model::CheckedPackageSidecarsRef {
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
        Limits::new(1 << 24),
    )
    .expect("typed writer encodes admitted package")
}

#[trace("TC-048", "FR-038-AC-318", "FR-038-AC-322")]
#[test]
fn timed_model_published_tick_retains_typed_operation_anchor() {
    let wire = read_json(&fixtures_dir().join("positive-tick-timed-model-nodes.json"))
        .expect("published tick model");
    let CheckedPackageV2ReadResult::Admitted(package) = read_package(&wire).expect("tick read")
    else {
        panic!("healthy published tick model must admit");
    };
    let root = wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("tick nodes")
        .iter()
        .find(|node| node["node_tag"] == "timed_model" && node["semantic_form"] == "timed_model")
        .expect("tick root");
    for member in &root["body"]["members"].as_array().expect("root members")[3..] {
        assert_eq!(
            member["value"]["members"],
            json!([]),
            "GD-01 empty aggregate"
        );
    }
    let anchor = package
        .resolved_graph()
        .nodes
        .iter()
        .find(|node| {
            node.node_tag.as_ref() == "state" && node.semantic_form.as_ref() == "operation_anchor"
        })
        .expect("published tick operation anchor");
    let CheckedTerm::OperationAnchorBody(body) =
        package.term(&anchor.node_id).expect("retained anchor")
    else {
        panic!("tick anchor must retain its typed body");
    };
    assert_eq!(body.members.len(), 3);
    assert!(body.execution_point.is_none());
    let bytes = encode_package(&package);
    let encoded: Value = serde_json::from_slice(&bytes).expect("writer JSON");
    assert_eq!(
        encoded,
        crate::fixture_support::wire_form(&wire),
        "typed writer preserves the published tick package"
    );
    assert!(encoded.get("identity_preimage").is_none());
    let CheckedPackageV2ReadResult::Admitted(again) = read_package(&encoded).expect("writer read")
    else {
        panic!("typed writer's tick package must read back");
    };
    assert_eq!(again.graph(), package.graph());
    assert_eq!(again.name(), package.name());
    assert_eq!(again.term(&anchor.node_id), package.term(&anchor.node_id));
    assert_eq!(
        encode_package(&again),
        bytes,
        "tick read/write/read is byte-identical"
    );
}

#[trace("TC-048", "TC-367", "FR-038-AC-480", "FR-038-AC-481")]
#[test]
fn timed_model_published_fixture_round_trips_complete_nodes() {
    let wire = published();
    assert_eq!(
        wire["semantic_graph"]["nodes"][42]["body"],
        json!({"term":"dimension","base":true,"terms":[]}),
        "FSpec #625 source Time carries an explicit base flag"
    );
    assert_eq!(
        wire["semantic_graph"]["nodes"].as_array().unwrap().len(),
        60
    );
    let CheckedPackageV2ReadResult::Admitted(package) = read_package(&wire).unwrap() else {
        panic!(
            "published timed model must admit: {:?}",
            read_package(&wire)
        );
    };
    let timed: Vec<_> = package
        .resolved_graph()
        .nodes
        .iter()
        .filter(|n| n.node_tag.as_ref() == "timed_model")
        .collect();
    assert_eq!(timed.len(), 9);
    let forms: std::collections::BTreeSet<_> =
        timed.iter().map(|n| n.semantic_form.as_ref()).collect();
    assert_eq!(forms.len(), 8);
    for node in timed {
        assert_eq!(node.node_id, node.semantic_type);
        assert_eq!(
            serde_json::to_value(package.term(&node.node_id).expect("retained complete body"))
                .unwrap(),
            serde_json::to_value(&node.body).unwrap()
        );
    }
    let bytes = encode_package(&package);
    let encoded: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(encoded, crate::fixture_support::wire_form(&wire));
    assert_eq!(encoded["semantic_graph"]["nodes"][42]["body"]["base"], true);
    assert!(encoded.get("identity_preimage").is_none());
    let CheckedPackageV2ReadResult::Admitted(again) = read_package(&encoded).unwrap() else {
        panic!("writer output must read back");
    };
    assert_eq!(again.graph(), package.graph());
    assert_eq!(again.name(), package.name());
}

#[trace("TC-048")]
#[test]
fn timed_model_published_schema_vectors_refuse_before_semantic_validation() {
    let vectors = read_json(&fixtures_dir().join("../timed-model-node-vectors.json")).unwrap();
    let rows = vectors["schema_refusals"]
        .as_array()
        .expect("schema vectors");
    assert_eq!(rows.len(), 5);
    for row in rows {
        let mut wire = published();
        let index = vectors["node_indexes"][row["node"].as_str().unwrap()]
            .as_u64()
            .unwrap() as usize;
        let body = &mut wire["semantic_graph"]["nodes"][index]["body"]["members"];
        match row["mutate"].as_str().unwrap() {
            "remove-unit" => {
                body.as_array_mut().unwrap().remove(1);
            }
            "extra-binding" => {
                let extra = body[0].clone();
                body.as_array_mut().unwrap().push(extra);
            }
            "invalid-path-step-kind" => {
                body[1]["value"]["members"][0]["members"][0]["value"]["value"] = json!("slot")
            }
            "swap-model-source" => body.as_array_mut().unwrap().swap(0, 1),
            "empty-path" => body[1]["value"]["members"] = json!([]),
            other => panic!("unhandled published vector {other}"),
        }
        let CheckedPackageV2ReadResult::Refused(refusal) = read_package(&wire).unwrap() else {
            panic!("{} must refuse", row["id"]);
        };
        assert_eq!(
            refusal.code,
            Code::MalformedWire,
            "{}: {refusal:?}",
            row["id"]
        );
        assert!(refusal.loci[0]
            .path
            .as_ref()
            .unwrap()
            .to_string()
            .starts_with(&format!("/semantic_graph/nodes/{index}/body")));
    }
}

#[trace("TC-048", "FSpec-TM-09", "FSpec-TM-21", "FSpec-TM-30", "FR-038-AC-342")]
#[test]
fn timed_model_semantic_vectors_refuse_at_the_published_cause_and_locus() {
    let vectors = read_json(&fixtures_dir().join("../timed-model-node-vectors.json")).unwrap();
    let rows = vectors["semantic_refusals"].as_array().unwrap();
    assert_eq!(
        rows.iter().filter(|row| row["id"] == "TM-30").count(),
        1,
        "published TM-30 control must be present exactly once"
    );
    for row in rows {
        let mutation = row["mutation"].as_str().unwrap();
        if matches!(
            row["id"].as_str(),
            Some("TM-23" | "TM-24" | "TM-25" | "TM-26" | "TM-27" | "TM-28" | "TM-29")
        ) {
            continue;
        }
        let fixture = match row["fixture"].as_str().unwrap_or("dense") {
            "dense" => "positive-timed-model-nodes.json",
            "tick" => "positive-tick-timed-model-nodes.json",
            other => panic!("{}: unknown fixture {other}", row["id"]),
        };
        let mut wire = read_json(&fixtures_dir().join(fixture)).unwrap();
        match mutation {
            "remove-timed-root" => {
                let root_id = wire["semantic_graph"]["nodes"][52]["node_id"].clone();
                wire["semantic_graph"]["nodes"]
                    .as_array_mut()
                    .unwrap()
                    .remove(52);
                wire["source_map"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|entry| entry["node_id"] != root_id);
            }
            "dangling-tick-operation" => {
                let target = fixture_support::node_id("missing-tick-operation");
                let old = wire["semantic_graph"]["nodes"][44]["body"]["members"][3]["value"]
                    ["target"]
                    .clone();
                wire["semantic_graph"]["nodes"][44]["body"]["members"][3]["value"]["target"] =
                    target.clone();
                replace_dependency(&mut wire["semantic_graph"]["nodes"][44], &old, &target);
            }
            "function-as-tick-operation" => {
                let old = wire["semantic_graph"]["nodes"][44]["body"]["members"][3]["value"]
                    ["target"]
                    .clone();
                let target = wire["semantic_graph"]["nodes"][5]["node_id"].clone();
                wire["semantic_graph"]["nodes"][44]["body"]["members"][3]["value"]["target"] =
                    target.clone();
                replace_dependency(&mut wire["semantic_graph"]["nodes"][44], &old, &target);
            }
            "second-place-forged-row" => {
                let mut second = wire["semantic_graph"]["nodes"][45].clone();
                let rows = second["body"]["members"][2]["value"]["members"]
                    .as_array_mut()
                    .expect("resolved path rows");
                let last = rows.last_mut().expect("resolved path row");
                let identity = last["members"][2]["value"]["value"]
                    .as_str()
                    .expect("resolved path identity")
                    .to_owned();
                last["members"][2]["value"]["value"] = json!(format!("{identity}#again"));
                // Keep the clone distinct until the fixture helper mints its
                // content key; otherwise it would rename both place nodes.
                let provisional = fixture_support::node_id("second-place-forged-row");
                assert!(wire["semantic_graph"]["nodes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|node| node["node_id"] != provisional));
                second["node_id"] = provisional.clone();
                second["semantic_type"] = provisional.clone();
                let mut source = wire["source_map"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|entry| {
                        entry["node_id"] == wire["semantic_graph"]["nodes"][45]["node_id"]
                    })
                    .expect("first place source")
                    .clone();
                source["node_id"] = provisional.clone();
                source["regions"][0]["start"] = json!(9000);
                source["regions"][0]["end"] = json!(9001);
                wire["semantic_graph"]["nodes"]
                    .as_array_mut()
                    .unwrap()
                    .insert(59, second);
                let root = &mut wire["semantic_graph"]["nodes"][52];
                root["body"]["members"][3]["value"]["members"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"term": "reference", "target": provisional}));
                root["dependencies"]
                    .as_array_mut()
                    .unwrap()
                    .push(provisional);
                wire["source_map"].as_array_mut().unwrap().push(source);
            }
            "repeated-clock-place-reference" => {
                let places = wire["semantic_graph"]["nodes"][52]["body"]["members"][3]["value"]
                    ["members"]
                    .as_array_mut()
                    .expect("root places");
                let first = places.first().expect("first clock place").clone();
                places.insert(1, first);
                assert_eq!(places[0], places[1], "TM-30 repeats one node reference");
            }
            "noncanonical-place-path" => {
                wire["semantic_graph"]["nodes"][45]["body"]["members"][1]["value"]["members"][0]
                    ["members"][1]["value"]["value"] = json!("not-clock")
            }
            "zero-tick-period" => {
                wire["semantic_graph"]["nodes"][44]["body"]["members"][4]["value"]["value"] =
                    json!("0")
            }
            "missing-clock-resolution-row" => {
                let steps = wire["semantic_graph"]["nodes"][45]["body"]["members"][1]["value"]
                    ["members"]
                    .as_array_mut()
                    .unwrap();
                let duplicate = steps[0].clone();
                steps.push(duplicate);
            }
            "mismatched-clock-path-step" => {
                wire["semantic_graph"]["nodes"][45]["body"]["members"][2]["value"]["members"][0]
                    ["members"][0]["value"]["value"] = json!(1)
            }
            "wrong-clock-collection-metadata" => {
                wire["semantic_graph"]["nodes"][45]["body"]["members"][2]["value"]["members"][0]
                    ["members"][4]["value"]["value"] = json!("sequence")
            }
            "undeclared-clock-member" => {
                wire["semantic_graph"]["nodes"][45]["body"]["members"][2]["value"]["members"][0]
                    ["members"][2]["value"]["value"] = json!("ix://acme/orders/Order/unknown")
            }
            "wrong-terminal-clock-type" => {
                wire["semantic_graph"]["nodes"][45]["body"]["members"][2]["value"]["members"][0]
                    ["members"][3]["value"]["value"] = json!("ix://filament/native/Integer")
            }
            "coherent-forged-selected-chain" => {
                let place = &mut wire["semantic_graph"]["nodes"][45]["body"]["members"];
                place[1]["value"]["members"][1]["members"][1]["value"]["value"] = json!("sequence");
                let rows = &mut place[2]["value"]["members"];
                rows[0]["members"][3]["value"]["value"] = json!("Sequence<Evil>");
                rows[0]["members"][4]["value"]["value"] = json!("sequence");
                rows[1]["members"][1]["value"]["value"] = json!("Evil");
                rows[1]["members"][2]["value"]["value"] = json!("Sequence<Evil>[slot]");
            }
            "tick-model-context-mismatch" => {
                let old = wire["semantic_graph"]["nodes"][44]["body"]["members"][2]["value"]
                    ["target"]
                    .clone();
                let target = wire["semantic_graph"]["nodes"][14]["node_id"].clone();
                wire["semantic_graph"]["nodes"][44]["body"]["members"][2]["value"]["target"] =
                    target.clone();
                replace_dependency(&mut wire["semantic_graph"]["nodes"][44], &old, &target);
            }
            "unresolved-tick-operation" => {
                wire["semantic_graph"]["nodes"][46]["body"]["members"][1]["value"]["value"] =
                    json!("missing")
            }
            other => panic!("{}: unknown semantic vector {other}", row["id"]),
        }
        fixture_support::settle(&mut wire);
        sort_timed_graph_dependencies(&mut wire);
        fixture_support::settle(&mut wire);
        if mutation == "second-place-forged-row" {
            let places =
                &wire["semantic_graph"]["nodes"][52]["body"]["members"][3]["value"]["members"];
            assert_ne!(places[0]["target"], places[1]["target"]);
        }
        let CheckedPackageV2ReadResult::Refused(refusal) = read_package(&wire).unwrap() else {
            panic!("{} must refuse", row["id"]);
        };
        assert_eq!(
            code_word(refusal.code),
            row["expected_code"].as_str().unwrap(),
            "{}: {refusal:?}",
            row["id"]
        );
        assert_eq!(
            refusal.cause.map(cause_word),
            row["expected_cause"].as_str(),
            "{}: {refusal:?}",
            row["id"]
        );
        assert_eq!(
            refusal.loci[0].path.clone().unwrap().to_string(),
            row["locus"].as_str().unwrap(),
            "{}",
            row["id"]
        );
    }
}

#[trace("TC-367", "FR-038-AC-323")]
#[test]
fn timed_model_tm_23_to_tm_29_enforce_dense_time_and_base_time_identity() {
    let vectors = read_json(&fixtures_dir().join("../timed-model-node-vectors.json")).unwrap();
    for row in vectors["semantic_refusals"].as_array().unwrap() {
        let id = row["id"].as_str().unwrap();
        if !matches!(
            id,
            "TM-23" | "TM-24" | "TM-25" | "TM-26" | "TM-27" | "TM-28" | "TM-29"
        ) {
            continue;
        }
        let fixture = match row["fixture"].as_str().unwrap_or("dense") {
            "dense" => "positive-timed-model-nodes.json",
            "tick" => "positive-tick-timed-model-nodes.json",
            other => panic!("{id}: unknown fixture {other}"),
        };
        let mut wire = read_json(&fixtures_dir().join(fixture)).unwrap();
        match row["mutation"].as_str().unwrap() {
            "tick-source-with-clock-place" => {
                let dense = published();
                let mut place = dense["semantic_graph"]["nodes"][45].clone();
                let old_place_id = place["node_id"].clone();
                for segment in place["node_id"]["path"]
                    .as_array_mut()
                    .expect("clock-place path")
                {
                    let Some(dense_index) = segment.get("node").and_then(Value::as_u64) else {
                        continue;
                    };
                    let dense_target = &dense["semantic_graph"]["nodes"]
                        [usize::try_from(dense_index).expect("dense graph index")]["node_id"];
                    let tick_index = wire["semantic_graph"]["nodes"]
                        .as_array()
                        .expect("tick graph")
                        .iter()
                        .position(|node| &node["node_id"] == dense_target)
                        .expect("clock-place operand in tick graph");
                    *segment = json!({"node":tick_index});
                }
                let place_id = place["node_id"].clone();
                fixture_support::reassign_node_id(&mut place, &old_place_id, &place_id);
                wire["semantic_graph"]["nodes"]
                    .as_array_mut()
                    .unwrap()
                    .push(place);
                let root = &mut wire["semantic_graph"]["nodes"][45];
                root["body"]["members"][3]["value"]["members"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"term":"reference", "target":place_id}));
                root["dependencies"].as_array_mut().unwrap().push(place_id);
            }
            "source-unit-length" | "source-unit-derived-non-time" | "source-unit-derived-time" => {
                let mutation = row["mutation"].as_str().unwrap();
                let name = match mutation {
                    "source-unit-length" => "Length",
                    "source-unit-derived-non-time" => "Area",
                    _ => "Duration",
                };
                let time_id = wire["semantic_graph"]["nodes"][42]["node_id"].clone();
                let mut dimension = wire["semantic_graph"]["nodes"][42].clone();
                dimension["declaration"]["qualified_name"] = json!(["Example", name]);
                if name == "Area" || name == "Duration" {
                    let base_id = if name == "Area" {
                        let mut length = dimension.clone();
                        length["declaration"]["qualified_name"] = json!(["Example", "Length"]);
                        let id = fixture_support::structural_id(
                            "example",
                            vec![json!("Example"), json!("Length")],
                            0,
                        );
                        length["node_id"] = id.clone();
                        length["semantic_type"] = id.clone();
                        wire["semantic_graph"]["nodes"]
                            .as_array_mut()
                            .unwrap()
                            .push(length);
                        id
                    } else {
                        time_id
                    };
                    dimension["body"]["base"] = json!(false);
                    dimension["body"]["terms"] = json!([{
                        "dimension_node_id": base_id,
                        "exponent": if name == "Area" { "2" } else { "1" }
                    }]);
                    dimension["dependencies"] = json!([base_id]);
                }
                let dimension_id = fixture_support::structural_id(
                    "example",
                    vec![json!("Example"), json!(name)],
                    0,
                );
                dimension["node_id"] = dimension_id.clone();
                dimension["semantic_type"] = dimension_id.clone();
                wire["semantic_graph"]["nodes"]
                    .as_array_mut()
                    .unwrap()
                    .push(dimension);
                let mut unit = wire["semantic_graph"]["nodes"][43].clone();
                unit["node_id"] = fixture_support::structural_id(
                    "example",
                    vec![json!("Example"), json!("u")],
                    0,
                );
                unit["body"]["dimension_node_id"] = dimension_id.clone();
                unit["semantic_type"] = dimension_id;
                unit["dependencies"] = json!([unit["semantic_type"].clone()]);
                unit["declaration"]["qualified_name"] = json!(["Example", "u"]);
                let unit_id = unit["node_id"].clone();
                wire["semantic_graph"]["nodes"]
                    .as_array_mut()
                    .unwrap()
                    .push(unit);
                let source = &mut wire["semantic_graph"]["nodes"][44];
                let old = source["body"]["members"][1]["value"]["target"].clone();
                source["body"]["members"][1]["value"]["target"] = unit_id.clone();
                let deps = source["dependencies"].as_array_mut().unwrap();
                deps.retain(|dep| dep != &old);
                deps.push(unit_id);
            }
            other => panic!("{id}: unknown mutation {other}"),
        }
        fixture_support::settle(&mut wire);
        sort_timed_graph_dependencies(&mut wire);
        fixture_support::settle(&mut wire);
        let CheckedPackageV2ReadResult::Refused(refusal) = read_package(&wire).unwrap() else {
            panic!("{id} must refuse");
        };
        assert_eq!(
            code_word(refusal.code),
            row["expected_code"].as_str().unwrap(),
            "{id}: {refusal:?}"
        );
        assert_eq!(
            refusal.cause.map(cause_word),
            row["expected_cause"].as_str(),
            "{id}: {refusal:?}"
        );
        assert_eq!(
            refusal.loci[0].path.clone().unwrap().to_string(),
            row["locus"].as_str().unwrap(),
            "{id}"
        );
    }
}

fn replace_dependency(node: &mut Value, old: &Value, new: &Value) {
    for dependency in node["dependencies"].as_array_mut().expect("dependencies") {
        if dependency == old {
            *dependency = new.clone();
        }
    }
}

#[trace("TC-048")]
#[test]
fn timed_model_missing_root_precedes_later_quantity_validation() {
    let mut wire = published();
    let root = wire["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["node_tag"] == "timed_model" && node["semantic_form"] == "timed_model")
        .expect("published root")["node_id"]
        .clone();
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .retain(|node| node["node_id"] != root);
    wire["source_map"]
        .as_array_mut()
        .unwrap()
        .retain(|entry| entry["node_id"] != root);
    fixture_support::settle(&mut wire);
    let CheckedPackageV2ReadResult::Refused(refusal) = read_package(&wire).unwrap() else {
        panic!("a timed clause without a root must refuse");
    };
    assert_eq!(refusal.code, Code::InvalidPackage, "{refusal:?}");
    assert_eq!(refusal.cause, Some(Cause::MissingTimedModel), "{refusal:?}");
    assert!(
        refusal.locus.is_some(),
        "missing root must retain affected node"
    );
}

#[trace("TC-048", "FR-038-AC-321")]
#[test]
fn timed_model_stage_precedence_has_independent_defect_controls() {
    let original = published();
    assert!(matches!(
        read_package(&original).expect("published timed package"),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    let mut timed = original.clone();
    timed["semantic_graph"]["nodes"][45]["body"]["members"][2]["value"]["members"][0]["members"]
        [2]["value"]["value"] = json!("ix://acme/orders/Order/absent-clock");
    fixture_support::settle(&mut timed);

    let mut protocol = original.clone();
    protocol["semantic_graph"]["nodes"][9]["body"]["operation"]["laws"][0]["role"] =
        json!("temporal_profile");
    fixture_support::settle(&mut protocol);

    let mut operation = original.clone();
    operation["semantic_graph"]["nodes"][5]["body"]["operation"]["identity"] =
        json!("filament.op.unknown");
    fixture_support::settle(&mut operation);

    let mut hybrid = original.clone();
    hybrid["semantic_graph"]["nodes"][41]["body"]["members"][0]["value"]["members"][0]["members"]
        [1]["value"]["value"] = json!("clock");
    fixture_support::settle(&mut hybrid);

    let assert_refusal = |candidate: &Value, code, cause, locus: &str| {
        let CheckedPackageV2ReadResult::Refused(refusal) =
            read_package(candidate).expect("combined stage package")
        else {
            panic!("combined stage defect must refuse");
        };
        assert_eq!((refusal.code, refusal.cause), (code, cause));
        if cause == Some(Cause::OperationLawMismatch) {
            // FSpec protocol V10 keeps the primary node and independently
            // supplies the law-row document pointer, not the role pointer.
            assert_eq!(
                refusal
                    .document_pointer
                    .as_ref()
                    .expect("law row detail")
                    .to_string(),
                "/semantic_graph/nodes/9/body/operation/laws/0"
            );
        }
        assert_eq!(
            refusal.loci[0].path.as_ref().expect("locus").to_string(),
            locus
        );
    };
    let timed_locus = "/semantic_graph/nodes/45/body/members/2/value/members/0";
    assert_refusal(
        &timed,
        Code::InvalidPackage,
        Some(Cause::MalformedClockPlace),
        timed_locus,
    );
    assert_refusal(
        &protocol,
        Code::InvalidPackage,
        Some(Cause::OperationLawMismatch),
        "/semantic_graph/nodes/9",
    );
    assert_refusal(
        &operation,
        Code::InvalidPackage,
        Some(Cause::UnknownOperation),
        "/semantic_graph/nodes/5/body/operation/identity",
    );
    assert_refusal(
        &hybrid,
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        "/semantic_graph/nodes/41/body/members/0/value/members/0/members/1/value/value",
    );

    let mut timed_protocol = timed.clone();
    timed_protocol["semantic_graph"]["nodes"][9] = protocol["semantic_graph"]["nodes"][9].clone();
    fixture_support::settle(&mut timed_protocol);
    assert_refusal(
        &timed_protocol,
        Code::InvalidPackage,
        Some(Cause::MalformedClockPlace),
        timed_locus,
    );

    let mut timed_operation = timed.clone();
    timed_operation["semantic_graph"]["nodes"][5] = operation["semantic_graph"]["nodes"][5].clone();
    fixture_support::settle(&mut timed_operation);
    assert_refusal(
        &timed_operation,
        Code::InvalidPackage,
        Some(Cause::MalformedClockPlace),
        timed_locus,
    );

    let mut hybrid_timed = timed.clone();
    hybrid_timed["semantic_graph"]["nodes"][41] = hybrid["semantic_graph"]["nodes"][41].clone();
    fixture_support::settle(&mut hybrid_timed);
    assert_refusal(
        &hybrid_timed,
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        "/semantic_graph/nodes/41/body/members/0/value/members/0/members/1/value/value",
    );

    let mut malformed = hybrid_timed.clone();
    malformed["semantic_graph"]["nodes"][45]["occurrences"] = json!("not-an-array");
    assert_refusal(
        &malformed,
        Code::MalformedWire,
        None,
        "/semantic_graph/nodes/45/occurrences",
    );

    let mut missing_dependency = hybrid_timed;
    missing_dependency["semantic_graph"]["nodes"][45]["dependencies"] = json!([]);
    fixture_support::settle(&mut missing_dependency);
    assert_refusal(
        &missing_dependency,
        Code::InvalidSemanticGraph,
        None,
        "/semantic_graph/nodes/45/dependencies",
    );
}

/// Source occurrence order does not participate in a timed node's structural identity.
#[trace("TC-048")]
#[test]
fn timed_source_occurrence_reordering_retains_structural_node_ids() {
    let mut wire = published();
    let before: Vec<_> = wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("graph nodes")
        .iter()
        .map(|node| node["node_id"].clone())
        .collect();
    let source = wire["semantic_graph"]["nodes"][44]["node_id"].clone();
    let first = wire["source_map"]
        .as_array()
        .expect("source map")
        .iter()
        .find(|entry| entry["node_id"] == source)
        .expect("source occurrence")
        .clone();
    let mut second = first.clone();
    second["ordinal"] = json!(1);
    second["regions"][0]["start"] = json!(2000);
    second["regions"][0]["end"] = json!(2001);
    wire["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(second);
    wire["semantic_graph"]["nodes"][44]["occurrences"] = json!([
        {"role":"expression","ordinal":1},
        {"role":"expression","ordinal":0}
    ]);
    let read = read_package(&wire).expect("source occurrence order read");
    let CheckedPackageV2ReadResult::Admitted(package) = read else {
        panic!("reordered source occurrences must admit: {read:?}");
    };
    let after: Vec<_> = package
        .resolved_graph()
        .nodes
        .iter()
        .map(|node| serde_json::to_value(&node.node_id).expect("node id JSON"))
        .collect();
    assert_eq!(after, before);
}

/// Trace: TC-048.
#[trace("TC-048")]
#[test]
fn timed_graph_shape_and_body_edits_refuse_at_their_own_stage() {
    let original = published();
    assert!(matches!(
        read_package(&original).expect("published timed package"),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    for (position, form) in [
        (44, "time_source"),
        (45, "clock_place"),
        (46, "clock_reset"),
        (47, "clock_guard"),
        (48, "time_invariant"),
        (49, "urgency"),
        (50, "urgency"),
        (51, "clock_constraint"),
        (52, "timed_model"),
    ] {
        assert_eq!(
            original["semantic_graph"]["nodes"][position]["semantic_form"], form,
            "published timed form at node {position}"
        );
        let dependency_locus = format!("/semantic_graph/nodes/{position}/dependencies");
        let assert_graph_refusal = |candidate: &Value, defect: &str| {
            let CheckedPackageV2ReadResult::Refused(refusal) =
                read_package(candidate).expect("timed graph shape read")
            else {
                panic!("{form} {defect} must refuse");
            };
            assert_eq!(
                (refusal.code, refusal.cause),
                (Code::InvalidSemanticGraph, None),
                "{form} {defect}"
            );
            assert_eq!(
                refusal.loci[0].path.as_ref().expect("locus").to_string(),
                dependency_locus,
                "{form} {defect}"
            );
        };

        let mut stale_dependencies = original.clone();
        stale_dependencies["semantic_graph"]["nodes"][position]["dependencies"] = json!([]);
        fixture_support::settle(&mut stale_dependencies);
        assert_graph_refusal(&stale_dependencies, "stale dependency list");
    }

    let mut invalid_body = original.clone();
    invalid_body["semantic_graph"]["nodes"][45]["body"]["members"][2]["value"]["members"][0]
        ["members"][2]["value"]["value"] = json!("ix://acme/orders/Order/absent-clock");
    fixture_support::settle(&mut invalid_body);
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_package(&invalid_body).expect("invalid body read")
    else {
        panic!("meaning-bearing timed body edit must refuse");
    };
    assert_eq!(
        (refusal.code, refusal.cause),
        (Code::InvalidPackage, Some(Cause::MalformedClockPlace))
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().expect("locus").to_string(),
        "/semantic_graph/nodes/45/body/members/2/value/members/0"
    );

    let mut invalid_owner = original;
    invalid_owner["semantic_graph"]["nodes"][52]["owner"]["identity"] = json!("missing-source");
    fixture_support::settle(&mut invalid_owner);
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_package(&invalid_owner).expect("invalid owner read")
    else {
        panic!("meaning-bearing timed owner edit must refuse");
    };
    assert_eq!(
        (refusal.code, refusal.cause),
        (Code::MissingDeclaration, Some(Cause::MissingSelection))
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().expect("locus").to_string(),
        "/semantic_graph/nodes/52/node_id"
    );
}

#[trace("TC-048")]
#[test]
fn timed_model_repeated_reference_precedes_later_quantity_validation() {
    let mut wire = published();
    let root = wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|node| node["node_tag"] == "timed_model" && node["semantic_form"] == "timed_model")
        .expect("published root");
    let places = root["body"]["members"][3]["value"]["members"]
        .as_array_mut()
        .unwrap();
    assert_eq!(places.len(), 1);
    places.push(places[0].clone());
    fixture_support::settle(&mut wire);
    fixture_support::settle(&mut wire);
    let CheckedPackageV2ReadResult::Refused(refusal) = read_package(&wire).unwrap() else {
        panic!("repeated model place must refuse");
    };
    assert_eq!(
        (refusal.code, refusal.cause),
        (Code::InvalidSemanticGraph, None),
        "{refusal:?}"
    );
    assert!(refusal.loci[0]
        .path
        .as_ref()
        .unwrap()
        .to_string()
        .ends_with("/body/members/3/value/members/1"));
}

#[trace("TC-048")]
#[test]
fn timed_model_rebuilt_semantic_defects_keep_paired_causes() {
    for (change, form, member, code, cause) in [
        (
            "zero_period",
            "time_source",
            4,
            Code::IllTyped,
            Cause::InvalidTimeQuantity,
        ),
        (
            "unreduced_bound",
            "clock_constraint",
            5,
            Code::IllTyped,
            Cause::InvalidTimeQuantity,
        ),
        (
            "wrong_predicate",
            "clock_guard",
            1,
            Code::InvalidPackage,
            Cause::TimedNodeReference,
        ),
    ] {
        let mut wire = if change == "zero_period" {
            read_json(&fixtures_dir().join("positive-tick-timed-model-nodes.json")).unwrap()
        } else {
            published()
        };
        let scalar = wire["semantic_graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == "integer")
            .expect("published integer type")["node_id"]
            .clone();
        let node = wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|node| node["node_tag"] == "timed_model" && node["semantic_form"] == form)
            .expect("published timed form");
        match change {
            "zero_period" => node["body"]["members"][member]["value"]["value"] = json!("0/1"),
            "unreduced_bound" => node["body"]["members"][member]["value"]["value"] = json!("6/4"),
            "wrong_predicate" => {
                let predicate = &mut node["body"]["members"][member]["value"]["members"][0]
                    ["members"][0]["value"]["target"];
                let old = predicate.clone();
                *predicate = scalar.clone();
                replace_dependency(node, &old, &scalar);
            }
            _ => unreachable!("test case list is closed"),
        }
        fixture_support::settle(&mut wire);
        sort_timed_graph_dependencies(&mut wire);
        fixture_support::settle(&mut wire);
        let CheckedPackageV2ReadResult::Refused(refusal) = read_package(&wire).unwrap() else {
            panic!("{change} must refuse");
        };
        assert_eq!(
            (refusal.code, refusal.cause),
            (code, Some(cause)),
            "{change}: {refusal:?}"
        );
        assert!(
            refusal.loci[0]
                .path
                .as_ref()
                .unwrap()
                .to_string()
                .contains(&format!("/body/members/{member}/value")),
            "{change}"
        );
    }
}

/// A root that stops listing an existing guard still leaves a real guard node.
/// This control checks GD-03's published code, cause and locus after
/// authenticated package identities are rebuilt.
/// Provenance: IR-1083, FSpec STD-526 GD-03.
#[trace("TC-048", "FR-038-AC-358")]
#[test]
fn timed_model_unlisted_guard_refuses_at_the_timed_join() {
    let vectors = read_json(&fixtures_dir().join("../timed-slot-selector-vectors.json"))
        .expect("published timed slot vectors");
    let gd03 = vectors["guards"]
        .as_array()
        .expect("published guard cases")
        .iter()
        .find(|row| row["id"] == "GD-03")
        .expect("GD-03 row");
    assert_eq!(gd03["expected_code"], "invalid_package");
    assert_eq!(gd03["expected_cause"], "timed-node-reference");
    let mut wire = published();
    let root = wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .iter_mut()
        .find(|node| node["node_tag"] == "timed_model" && node["semantic_form"] == "timed_model")
        .expect("timed root");
    let guard = root["body"]["members"][5]["value"]["members"]
        .as_array_mut()
        .expect("root guards")
        .pop()
        .expect("published guard")["target"]
        .clone();
    root["dependencies"]
        .as_array_mut()
        .expect("root dependencies")
        .retain(|dependency| *dependency != guard);
    fixture_support::settle(&mut wire);
    fixture_support::settle(&mut wire);
    let result = read_package(&wire).expect("read unlisted guard package");
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("GD-03 must refuse, got {result:?}");
    };
    assert_eq!(
        (refusal.code, refusal.cause),
        (Code::InvalidPackage, Some(Cause::TimedNodeReference)),
        "{refusal:?}"
    );
    assert_eq!(
        refusal.loci[0]
            .path
            .as_ref()
            .map(ToString::to_string)
            .as_deref(),
        gd03["locus"].as_str()
    );
}

/// Trace: TC-048.
#[test]
fn timed_root_without_guards_keeps_the_place_template() {
    let mut wire = published();
    let original = read_package(&wire).expect("selected dense package read");
    assert!(matches!(original, CheckedPackageV2ReadResult::Admitted(_)));
    let nodes = wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("graph nodes");
    let mut place = nodes
        .iter()
        .find(|node| node["semantic_form"] == "clock_place")
        .expect("clock place")["node_id"]
        .clone();
    let guard = nodes
        .iter()
        .find(|node| node["semantic_form"] == "clock_guard")
        .expect("clock guard")["node_id"]
        .clone();
    let node_count = nodes.len();
    let guard_position = nodes
        .iter()
        .position(|node| node["node_id"] == guard)
        .expect("clock guard position");
    let root = wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("graph nodes")
        .iter_mut()
        .find(|node| node["semantic_form"] == "timed_model")
        .expect("timed root");
    let guards = root["body"]["members"][5]["value"]["members"]
        .as_array_mut()
        .expect("root guards");
    assert_eq!(guards.len(), 1);
    guards.clear();
    root["dependencies"]
        .as_array_mut()
        .expect("root dependencies")
        .retain(|dependency| dependency != &guard);
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("graph nodes")
        .retain(|node| node["node_id"] != guard);
    wire["source_map"]
        .as_array_mut()
        .expect("source map")
        .retain(|entry| entry["node_id"] != guard);
    // Later nodes move up one graph position, and every index naming one
    // moves with it.
    let positions = (0..node_count)
        .map(|old| match old.cmp(&guard_position) {
            std::cmp::Ordering::Less => old,
            std::cmp::Ordering::Equal => usize::MAX,
            std::cmp::Ordering::Greater => old - 1,
        })
        .collect::<Vec<_>>();
    crate::node_index::remap_graph_indexes(&mut wire, &positions);
    crate::node_index::remap_graph_indexes(&mut place, &positions);
    fixture_support::settle(&mut wire);
    sort_timed_graph_dependencies(&mut wire);
    fixture_support::settle(&mut wire);
    let retained_place = wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("graph nodes")
        .iter()
        .find(|node| node["semantic_form"] == "clock_place")
        .expect("clock place")["node_id"]
        .clone();
    assert_eq!(
        retained_place, place,
        "removing a clause cannot rekey the place template"
    );
    let result = read_package(&wire).expect("guard-free selected package read");
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "{result:?}"
    );
}

/// Whole timed-reference criterion: graph shape remains earlier than typed
/// timed interpretation, while occurrence presentation does not name a node.
#[trace("TC-048", "FR-038-AC-319")]
#[test]
fn timed_reference_shape_and_meaning_are_independent_admission_controls() {
    timed_graph_shape_and_body_edits_refuse_at_their_own_stage();
    timed_source_occurrence_reordering_retains_structural_node_ids();
    // A dependency-consistent missing tick target belongs to the typed join,
    // not the stale-dependency refusal tested above. The owning vector supplies
    // its independently specified code, cause and exact member locus.
    timed_model_semantic_vectors_refuse_at_the_published_cause_and_locus();
}

/// Read the owner's positive models and every semantic refusal, including the
/// separate dense/base-Time group, through the production reader. The vector
/// loci are authoritative; mutation pointers are never used as an oracle.
#[trace("TC-048", "FR-038-AC-320")]
#[test]
fn timed_selected_model_reconstruction_obeys_all_published_paired_refusals() {
    timed_model_published_fixture_round_trips_complete_nodes();
    timed_model_published_tick_retains_typed_operation_anchor();
    timed_model_semantic_vectors_refuse_at_the_published_cause_and_locus();
    timed_model_tm_23_to_tm_29_enforce_dense_time_and_base_time_identity();
    timed_model_missing_root_precedes_later_quantity_validation();
    timed_model_repeated_reference_precedes_later_quantity_validation();
    timed_model_rebuilt_semantic_defects_keep_paired_causes();
}

#[trace("TC-048", "FR-038-AC-320")]
#[test]
fn timed_model_two_bad_places_choose_structural_order_before_wire_position() {
    let mut wire = published();
    let mut second = wire["semantic_graph"]["nodes"][45].clone();
    let key = fixture_support::structural_id("example", vec![json!("0"), json!("clock_place")], 0);
    let original_key = wire["semantic_graph"]["nodes"][45]["node_id"].clone();
    assert!(
        serde_json::from_value::<CheckedNodeId>(key.clone()).unwrap()
            < serde_json::from_value(wire["semantic_graph"]["nodes"][52]["node_id"].clone())
                .unwrap(),
        "the bad place itself precedes the root's aggregate interpretation"
    );
    assert!(
        serde_json::from_value::<CheckedNodeId>(key.clone()).unwrap()
            < serde_json::from_value(original_key.clone()).unwrap()
    );
    second["node_id"] = key.clone();
    second["semantic_type"] = key.clone();
    // A place's model target is checked at that place's own visit. In contrast,
    // resolved-path rows belong to the root's ordered aggregate interpretation.
    let wrong_model = wire["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == "integer")
        .expect("Integer control target")["node_id"]
        .clone();
    let model = second["body"]["members"][0]["value"]["target"].clone();
    second["body"]["members"][0]["value"]["target"] = wrong_model.clone();
    replace_dependency(&mut second, &model, &wrong_model);
    let mut source = wire["source_map"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["node_id"] == original_key)
        .unwrap()
        .clone();
    source["node_id"] = key.clone();
    source["regions"][0]["start"] = json!(9000);
    source["regions"][0]["end"] = json!(9001);
    let second_position = wire["semantic_graph"]["nodes"].as_array().unwrap().len();
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(second);
    wire["source_map"].as_array_mut().unwrap().push(source);
    wire["semantic_graph"]["nodes"][52]["body"]["members"][3]["value"]["members"]
        .as_array_mut()
        .unwrap()
        .push(json!({"term":"reference","target":key}));
    wire["semantic_graph"]["nodes"][52]["dependencies"]
        .as_array_mut()
        .expect("root dependencies")
        .push(key.clone());
    let mut both = wire.clone();
    both["semantic_graph"]["nodes"][45]["body"]["members"][0]["value"]["target"] =
        wrong_model.clone();
    replace_dependency(
        &mut both["semantic_graph"]["nodes"][45],
        &model,
        &wrong_model,
    );
    for candidate in [&mut wire, &mut both] {
        fixture_support::settle(candidate);
        sort_timed_graph_dependencies(candidate);
        fixture_support::settle(candidate);
        let CheckedPackageV2ReadResult::Refused(refusal) =
            read_package(candidate).expect("two-place control")
        else {
            panic!("bad place must refuse")
        };
        assert_eq!(
            (refusal.code, refusal.cause),
            (Code::InvalidPackage, Some(Cause::TimedNodeReference)),
            "{refusal:?}"
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().to_string(),
            format!("/semantic_graph/nodes/{second_position}/body/members/0/value")
        );
    }
}
