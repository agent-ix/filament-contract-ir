// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Published STD-621 clock selections, read from the selected FSpec checkout.

use super::*;
use filament_contract_model::{CheckedUseLocationSlot, ClockConfiguration};

fn vectors() -> Value {
    read_json(&proposal_dir_of(&fixtures_dir()).join("temporal-clock-binding-vectors.json"))
        .expect("published temporal clock vectors")
}

fn occurrence_vectors() -> Value {
    read_json(&proposal_dir_of(&fixtures_dir()).join("temporal-clock-occurrence-vectors.json"))
        .expect("published temporal occurrence vectors")
}

fn name_vectors() -> Value {
    read_json(&proposal_dir_of(&fixtures_dir()).join("temporal-clause-name-vectors.json"))
        .expect("published temporal clause name vectors")
}

fn replace_clause(value: &mut Value, clause: &Value, nodes: &[Value]) {
    match value {
        Value::String(text) if text == "<clause>" => *value = clause.clone(),
        Value::String(text) if text.starts_with("<node ") && text.ends_with('>') => {
            let index = text[6..text.len() - 1]
                .parse::<usize>()
                .expect("node index");
            *value = nodes.get(index).expect("placeholder node")["node_id"].clone();
        }
        Value::Array(items) => {
            for item in items {
                replace_clause(item, clause, nodes);
            }
        }
        Value::Object(members) => {
            for member in members.values_mut() {
                replace_clause(member, clause, nodes);
            }
        }
        _ => {}
    }
}

pub(super) fn apply_occurrence_patch(package: &mut Value, patch: &Value, clause: &Value) {
    let path = patch["path"].as_str().expect("patch path");
    let (parent, member) = path.rsplit_once('/').expect("patch member");
    let mut value = patch["value"].clone();
    replace_clause(
        &mut value,
        clause,
        package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes"),
    );
    if patch["op"] == "move" {
        let from = patch["from"].as_str().expect("move source");
        let (source_parent, source_member) = from.rsplit_once('/').expect("move member");
        let source = package.pointer_mut(source_parent).expect("move parent");
        value = source
            .as_array_mut()
            .expect("move source array")
            .remove(source_member.parse::<usize>().expect("source index"));
    }
    let target = package.pointer_mut(parent).expect("patch parent");
    match (patch["op"].as_str().expect("patch operation"), target) {
        ("add" | "move", Value::Array(items)) => {
            items.insert(member.parse::<usize>().expect("insert index"), value);
        }
        ("replace", Value::Array(items)) => {
            items[member.parse::<usize>().expect("replace index")] = value;
        }
        ("replace", Value::Object(members)) => {
            *members.get_mut(member).expect("replacement member") = value;
        }
        ("add", Value::Object(members)) => {
            assert!(
                members.insert(member.to_owned(), value).is_none(),
                "new member"
            );
        }
        ("remove", Value::Object(members)) => {
            members.remove(member).expect("removed member");
        }
        ("remove", Value::Array(items)) => {
            items.remove(member.parse::<usize>().expect("remove index"));
        }
        (operation, _) => panic!("unsupported occurrence patch {operation} at {path}"),
    }
}

pub(super) fn assert_vector_node_locus(
    refusal: &filament_contract_model::CheckedPackageRefusal,
    package: &Value,
    group: &str,
    pointer: &str,
    carrier: &str,
    id: &str,
) {
    let expected = if group != "semantic_refusals" {
        None
    } else if let Some(suffix) = pointer.strip_prefix("/semantic_graph/nodes/") {
        let index = suffix
            .split('/')
            .next()
            .expect("node index")
            .parse::<usize>()
            .expect("node index");
        Some(package["semantic_graph"]["nodes"][index]["node_id"].clone())
    } else if let Some(suffix) = pointer
        .strip_prefix(carrier)
        .and_then(|suffix| suffix.strip_prefix('/'))
    {
        let index = suffix
            .split('/')
            .next()
            .expect("row index")
            .parse::<usize>()
            .expect("row index");
        Some(package[carrier.trim_start_matches('/')][index]["declaration"].clone())
    } else {
        None
    };
    let expected: Option<CheckedNodeId> =
        expected.map(|node| serde_json::from_value(node).expect("structural node locus"));
    assert_eq!(
        refusal.locus.as_ref(),
        expected.as_ref(),
        "{id}: structural node locus"
    );
}

/// Trace: FR-038-AC-437, FR-038-AC-438, FR-038-AC-439, FR-038-AC-440, FR-038-AC-441, TC-048.
#[trace(
    "TC-048",
    "FR-038-AC-437",
    "FR-038-AC-438",
    "FR-038-AC-439",
    "FR-038-AC-440",
    "FR-038-AC-441"
)]
#[test]
fn published_temporal_occurrence_vectors_bind_exact_read_and_write() {
    let published = occurrence_vectors();
    let proposal = proposal_dir_of(&fixtures_dir());
    let base = published["base"].as_str().expect("published base");
    let original = read_json(&proposal.join(base)).expect("published base package");
    let clause = original["semantic_graph"]["nodes"][clause_index(&original)]["node_id"].clone();
    for (group, expected_count) in [
        ("positive", 2),
        ("schema_refusals", 3),
        ("semantic_refusals", 9),
    ] {
        let cases = published[group].as_array().expect("published cases");
        assert_eq!(cases.len(), expected_count, "{group} case count");
        for case in cases {
            let mut package = original.clone();
            for patch in case["patch"].as_array().expect("published patches") {
                apply_occurrence_patch(&mut package, patch, &clause);
            }
            let id = case["id"].as_str().expect("case id");
            let outcome = read_temporal_package(&package);
            if group == "positive" {
                let CheckedPackageV2ReadResult::Admitted(admitted) = outcome else {
                    panic!("{id}: expected admission, got {outcome:?}");
                };
                let rows = admitted.temporal_bindings().expect("two occurrence rows");
                assert_eq!(
                    rows.len(),
                    case["bindings"].as_u64().expect("binding count") as usize,
                    "{id}"
                );
                assert_eq!(
                    rows[0].declaration, rows[1].declaration,
                    "{id}: shared node"
                );
                assert_eq!(
                    (rows[0].occurrence, rows[1].occurrence),
                    (0, 1),
                    "{id}: exact ordinals"
                );
                assert_eq!(
                    rows[0].clock == rows[1].clock,
                    id.contains("same-configuration"),
                    "{id}: configuration distinction"
                );
                let encoded = encode_checked_package_v2(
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
                    admitted.capability_report(),
                    admitted.diagnostics(),
                    filament_canonical::Limits::new(1 << 24),
                )
                .expect("encoded occurrence package");
                let CheckedPackageV2ReadResult::Admitted(round_trip) = read_package_with_document(
                    &serde_json::from_slice(&encoded).expect("encoded JSON"),
                    id,
                    &proposal.join("domain-package-acme-timed-clauses.json"),
                )
                .expect("round-trip read") else {
                    panic!("{id}: encoded package must admit");
                };
                assert_eq!(
                    round_trip.temporal_bindings(),
                    admitted.temporal_bindings(),
                    "{id}: rows retained"
                );
                assert_eq!(
                    round_trip.temporal_clause_names(),
                    admitted.temporal_clause_names(),
                    "{id}: names retained"
                );
            } else {
                let CheckedPackageV2ReadResult::Refused(refusal) = outcome else {
                    panic!("{id}: expected refusal, got {outcome:?}");
                };
                assert_eq!(code_word(refusal.code), case["expected"]["code"], "{id}");
                if let Some(cause) = case["expected"]["cause"].as_str() {
                    assert_eq!(refusal.cause.map(cause_word), Some(cause), "{id}");
                }
                assert_eq!(
                    refusal.loci[0]
                        .path
                        .as_ref()
                        .expect("refusal pointer")
                        .to_string(),
                    case["expected"]["locus"],
                    "{id}"
                );
                assert_vector_node_locus(
                    &refusal,
                    &package,
                    group,
                    case["expected"]["locus"]
                        .as_str()
                        .expect("expected pointer"),
                    "/temporal_bindings",
                    id,
                );
            }
        }
    }
}

/// Trace: FR-038-AC-442, FR-038-AC-443, FR-038-AC-444, FR-038-AC-445, FR-038-AC-446, TC-048.
#[trace(
    "TC-048",
    "FR-038-AC-442",
    "FR-038-AC-443",
    "FR-038-AC-444",
    "FR-038-AC-445",
    "FR-038-AC-446"
)]
#[test]
fn published_temporal_clause_names_admit_and_refuse_at_exact_loci() {
    let published = name_vectors();
    let proposal = proposal_dir_of(&fixtures_dir());
    let base = read_json(&proposal.join(published["base"].as_str().expect("base")))
        .expect("published clause package");
    let clause = base["semantic_graph"]["nodes"][clause_index(&base)]["node_id"].clone();
    for (group, count) in [
        ("positive", 3),
        ("schema_refusals", 9),
        ("shape_refusals", 1),
        ("semantic_refusals", 13),
    ] {
        let cases = published[group].as_array().expect("cases");
        assert_eq!(cases.len(), count, "{group}");
        for case in cases {
            let mut package = base.clone();
            for patch in case["patch"].as_array().expect("patches") {
                apply_occurrence_patch(&mut package, patch, &clause);
            }
            let id = case["id"].as_str().expect("case id");
            let outcome = read_temporal_package(&package);
            if group == "positive" {
                let CheckedPackageV2ReadResult::Admitted(admitted) = outcome else {
                    panic!("{id}: expected admission, got {outcome:?}");
                };
                let names = admitted.temporal_clause_names().expect("admitted names");
                let expected = case["names"].as_array().expect("expected names");
                assert_eq!(names.len(), expected.len(), "{id}");
                for (row, name) in names.iter().zip(expected) {
                    assert_eq!(row.name.as_ref(), name.as_str().expect("name"), "{id}");
                }
                if names.len() == 2 {
                    assert_eq!(names[0].declaration, names[1].declaration, "{id}");
                    assert_eq!((names[0].occurrence, names[1].occurrence), (0, 1), "{id}");
                }
                let encoded = encode_checked_package_v2(
                    admitted.name(),
                    admitted.lock(),
                    &admitted.graph().to_owned_wire(),
                    CheckedPackageSourceCorrespondenceRef {
                        source_map: admitted.source_map(),
                        refinement_step_rows: admitted.refinement_step_rows(),
                    },
                    filament_contract_model::CheckedPackageSidecarsRef {
                        operation_effects: None,
                        operation_bodies: None,
                        checked_term_data: admitted.checked_term_data(),
                        temporal_bindings: admitted.temporal_bindings(),
                        temporal_clause_names: admitted.temporal_clause_names(),
                        claim_names: admitted.claim_names(),
                        schedulability_claims: None,
                    },
                    admitted.capability_report(),
                    admitted.diagnostics(),
                    filament_canonical::Limits::new(1 << 24),
                )
                .expect("encoded named package");
                let output: Value = serde_json::from_slice(&encoded).expect("encoded package");
                assert_eq!(
                    encoded,
                    filament_canonical::to_vec(
                        &crate::fixture_support::wire_form(&package),
                        filament_canonical::Limits::new(1 << 24),
                    )
                    .expect("published package canonical bytes"),
                    "{id}: exact canonical package"
                );
                let CheckedPackageV2ReadResult::Admitted(round_trip) =
                    read_temporal_package(&output)
                else {
                    panic!("{id}: writer read-back must admit");
                };
                assert_eq!(
                    round_trip.temporal_clause_names(),
                    admitted.temporal_clause_names(),
                    "{id}"
                );
            } else {
                let CheckedPackageV2ReadResult::Refused(refusal) = outcome else {
                    panic!("{id}: expected refusal, got {outcome:?}");
                };
                assert_eq!(code_word(refusal.code), case["expected"]["code"], "{id}");
                if let Some(cause) = case["expected"]["cause"].as_str() {
                    assert_eq!(refusal.cause.map(cause_word), Some(cause), "{id}");
                }
                let locus = case["expected"]["locus"]
                    .as_str()
                    .expect("expected pointer");
                assert_eq!(
                    refusal.loci[0].path.as_ref().expect("pointer").to_string(),
                    locus,
                    "{id}"
                );
                assert_vector_node_locus(
                    &refusal,
                    &package,
                    group,
                    locus,
                    "/temporal_clause_names",
                    id,
                );
            }
        }
    }
}

fn clause_index(package: &Value) -> usize {
    package["semantic_graph"]["nodes"]
        .as_array()
        .expect("semantic nodes")
        .iter()
        .position(|node| {
            node["node_tag"] == "temporal" && node["semantic_form"] == "temporal_clause"
        })
        .expect("temporal clause")
}

fn selected_package(case: &Value) -> Value {
    let published = vectors();
    let fixture = published["fixture"].as_str().expect("fixture path");
    let mut package = read_json(&proposal_dir_of(&fixtures_dir()).join(fixture))
        .expect("published temporal clause package");
    let index = clause_index(&package);
    let clause = &package["semantic_graph"]["nodes"][index];
    let old_id = clause["node_id"].clone();
    let old_profile = clause["body"]["operation"]["laws"][0]["definition"]["identity"]
        .as_str()
        .expect("selected clause profile")
        .to_owned();
    let profile = case["profile"].as_str().expect("case profile");
    let path = package["semantic_graph"]["nodes"][index]["node_id"]["path"]
        .as_array_mut()
        .expect("structural path");
    for segment in path {
        if segment.as_str() == Some(old_profile.as_str()) {
            *segment = json!(profile);
        }
    }
    let new_id = package["semantic_graph"]["nodes"][index]["node_id"].clone();
    package["semantic_graph"]["nodes"][index]["body"]["operation"]["laws"][0]["definition"]
        ["identity"] = json!(profile);
    let selections = package["lock"]["profile_selections"]
        .as_array_mut()
        .expect("profile selections");
    let selection = selections
        .iter()
        .find(|row| row["role"] == "temporal_profile")
        .expect("temporal selection")
        .clone();
    if profile != old_profile {
        let mut selected_profile = selection;
        selected_profile["definition"]["identity"] = json!(profile);
        selections.insert(1, selected_profile);
    }
    fixture_support::reassign_node_id(&mut package, &old_id, &new_id);
    package["temporal_bindings"] = json!([{
        "declaration": new_id,
        "occurrence": 0,
        "clock_name": case["clock_name"],
        "clock": case["clock"],
        "source_unit": {"authority": "agent-ix", "identity": "example"}
    }]);
    package
}

fn add_second_clause(package: &mut Value) {
    let index = clause_index(package);
    let first_id = package["semantic_graph"]["nodes"][index]["node_id"].clone();
    let mut second = package["semantic_graph"]["nodes"][index].clone();
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let formula = nodes[28]["node_id"].clone();
    let previous = second["body"]["arguments"][5]["target"].clone();
    second["body"]["arguments"][5]["target"] = formula.clone();
    for dependency in second["dependencies"].as_array_mut().expect("dependencies") {
        if *dependency == previous {
            *dependency = formula.clone();
        }
    }
    for part in second["node_id"]["path"].as_array_mut().expect("path") {
        if *part == json!({"node": 29}) {
            *part = json!({"node": 28});
        }
    }
    let second_id = second["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(second);
    let mut row = package["temporal_bindings"][0].clone();
    row["declaration"] = second_id.clone();
    let rows = package["temporal_bindings"].as_array_mut().expect("rows");
    rows.push(row);
    rows.sort_by(|left, right| {
        let left: CheckedNodeId = serde_json::from_value(left["declaration"].clone()).expect("id");
        let right: CheckedNodeId =
            serde_json::from_value(right["declaration"].clone()).expect("id");
        left.cmp(&right)
    });
    let source_map = package["source_map"].as_array_mut().expect("source map");
    let mut source_entry = source_map
        .iter()
        .find(|entry| entry["node_id"] == first_id)
        .expect("first clause source")
        .clone();
    source_entry["node_id"] = second_id.clone();
    source_map.push(source_entry);
    let mut name = package["temporal_clause_names"][0].clone();
    name["declaration"] = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .last()
        .expect("second clause")["node_id"]
        .clone();
    let names = package["temporal_clause_names"]
        .as_array_mut()
        .expect("names");
    names.push(name);
    names.sort_by(|left, right| {
        let left: CheckedNodeId = serde_json::from_value(left["declaration"].clone()).expect("id");
        let right: CheckedNodeId =
            serde_json::from_value(right["declaration"].clone()).expect("id");
        left.cmp(&right)
    });

    // The second clause consumes the existing Holds use directly. Its source
    // path is the captured path of that expression, independent of its new
    // formula visit number; the copied declaration source contains that region.
    let graph = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .clone();
    let rows = package["checked_term_data"]["use_locations"]
        .as_array_mut()
        .expect("captured consuming uses");
    let mut captured = rows
        .iter()
        .find(|row| {
            row["root"]["declaration"] == first_id
                && row["root"]["slot"] == json!({"kind": "formula"})
                && row["application"] == formula
        })
        .expect("original captured Holds formula use")
        .clone();
    assert_eq!(captured["location"]["up"], 0);
    assert_eq!(captured["term_ordinal"], 0);
    captured["root"]["declaration"] = second_id;
    captured["visit"] = json!(0);
    rows.push(captured);
    rows.sort_by_cached_key(|row| {
        (
            fixture_support::resolved_fixture_id(&row["root"]["declaration"], &graph),
            row["root"]["occurrence"]
                .as_u64()
                .expect("claim occurrence"),
            serde_json::from_value::<CheckedUseLocationSlot>(row["root"]["slot"].clone())
                .expect("closed consuming slot"),
            row["visit"].as_u64().expect("visit"),
        )
    });
}

#[trace("FR-038-AC-657", "FR-038-AC-658", "FR-038-AC-664")]
#[test]
fn second_clause_retains_the_captured_holds_fact_at_its_own_formula_visit() {
    let published = vectors();
    let mut package = selected_package(&published["positive"][0]);
    let first = package["semantic_graph"]["nodes"][clause_index(&package)]["node_id"].clone();
    let holds = package["semantic_graph"]["nodes"][28]["node_id"].clone();
    let original = package["checked_term_data"]["use_locations"]
        .as_array()
        .expect("captured rows")
        .iter()
        .find(|row| row["root"]["declaration"] == first && row["application"] == holds)
        .expect("captured Holds")
        .clone();
    add_second_clause(&mut package);
    let second = package["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()["node_id"]
        .clone();
    let copied = package["checked_term_data"]["use_locations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["root"]["declaration"] == second)
        .expect("new own root");
    assert_eq!(copied["visit"], 0);
    for member in [
        "application",
        "occurrence",
        "region",
        "location",
        "term_ordinal",
    ] {
        assert_eq!(copied[member], original[member], "captured {member}");
    }
    let admitted = admitted(&package, &published["multi_clause_positive"], 2);
    let root = serde_json::from_value(copied["root"].clone()).expect("own root");
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = filament_contract_model::exact_fixture::storage();
    let mut cursor = admitted
        .use_locations_bounded(&root, &bounds, &storage)
        .expect("own factory");
    let selected = cursor.next_location().unwrap().expect("single Holds visit");
    assert_eq!(serde_json::to_value(selected.row).unwrap(), *copied);
    assert_eq!(
        serde_json::to_value(selected.path).unwrap(),
        original["location"]["down"]
    );
    assert!(cursor.next_location().unwrap().is_none());
}

/// FR-322 "Clause source unit": a clause names one unit across its rows even
/// when another clause's row sits between them, so rows [c1/A, c2/A, c1/B]
/// refuse at row 2, the first row of c1 that differs from c1's first row.
#[trace("TC-048", "FR-038-AC-590", "FR-778-AC-12")]
#[test]
fn interleaved_clause_rows_keep_the_first_source_unit_per_clause() {
    let published = vectors();
    let positives = published["positive"].as_array().expect("positive cases");
    let mut package = selected_package(&positives[0]);
    add_second_clause(&mut package);
    let first = package["temporal_bindings"][0]["declaration"].clone();
    let second = package["temporal_bindings"][1]["declaration"].clone();
    // Give the first clause a second claim occurrence, read by a third row.
    let clause_at = package["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .position(|node| node["node_id"] == first)
        .expect("first clause");
    package["semantic_graph"]["nodes"][clause_at]["occurrences"]
        .as_array_mut()
        .unwrap()
        .push(json!({"role": "claim", "ordinal": 1}));
    let source_map = package["source_map"].as_array_mut().unwrap();
    let source_at = source_map
        .iter()
        .position(|row| row["node_id"] == first)
        .expect("first clause source row");
    let mut region = source_map[source_at].clone();
    region["ordinal"] = json!(1);
    region["regions"][0]["start"] = json!(11);
    region["regions"][0]["end"] = json!(12);
    source_map.insert(source_at + 1, region);
    let mut named = package["temporal_clause_names"][0].clone();
    named["occurrence"] = json!(1);
    named["name"] = json!("Clause1");
    named["declaration_region"]["end"] = json!(13);
    package["temporal_clause_names"]
        .as_array_mut()
        .unwrap()
        .insert(1, named);
    let unit = package["temporal_bindings"][0]["source_unit"].clone();
    let other = json!({"authority": "agent-ix", "identity": "other"});
    package["lock"]["sources"]
        .as_array_mut()
        .unwrap()
        .push(other.clone());
    let mut rows = vec![
        package["temporal_bindings"][0].clone(),
        package["temporal_bindings"][1].clone(),
        package["temporal_bindings"][0].clone(),
    ];
    rows[2]["occurrence"] = json!(1);
    rows[2]["source_unit"] = other;
    assert_eq!(rows[1]["source_unit"], unit);
    assert_eq!(rows[1]["declaration"], second);
    package["temporal_bindings"] = json!(rows);
    refused(
        &package,
        &json!({
            "id": "interleaved-clause-rows",
            "expected_code": "invalid_package",
            "expected_cause": "timed-node-reference",
            "locus": "/temporal_bindings/2"
        }),
    );
}

fn read_temporal_package(package: &Value) -> CheckedPackageV2ReadResult {
    let proposal = proposal_dir_of(&fixtures_dir());
    let selected = vector_selected_documents(&proposal).expect("published selected documents");
    let document = proposal.join(positive_document(
        "positive-timed-clause-nodes.json",
        &selected,
    ));
    read_package_with_document(package, "temporal clock package", &document)
        .expect("published package read")
}

fn read_temporal_at_work(package: &Value, work: u64) -> CheckedPackageV2ReadResult {
    let proposal = proposal_dir_of(&fixtures_dir());
    let selected = vector_selected_documents(&proposal).expect("published selected documents");
    let document = proposal.join(positive_document(
        "positive-timed-clause-nodes.json",
        &selected,
    ));
    let mut limits = CheckedPackageReadLimits::bounded();
    limits.work = work;
    read_package_with_document_and_extensions_at_limit(
        package,
        "temporal work boundary",
        &document,
        true,
        limits,
    )
    .expect("published package read")
}

fn first_refusal_work(package: &Value) -> u64 {
    let mut lower = 0;
    let mut upper = CheckedPackageReadLimits::bounded().work;
    assert!(matches!(
        read_temporal_at_work(package, upper),
        CheckedPackageV2ReadResult::Refused(_)
    ));
    while lower < upper {
        let middle = lower + (upper - lower) / 2;
        match read_temporal_at_work(package, middle) {
            CheckedPackageV2ReadResult::Incomplete(_) => lower = middle + 1,
            CheckedPackageV2ReadResult::Refused(_) => upper = middle,
            other => panic!("invalid row admitted at work {middle}: {other:?}"),
        }
    }
    lower
}

/// Trace: FR-038-AC-441, FR-038-AC-447, TC-048.
#[trace("TC-048", "FR-038-AC-441", "FR-038-AC-447")]
#[test]
fn temporal_sidecar_rows_charge_the_first_unavailable_work_visit() {
    let vectors = occurrence_vectors();
    let proposal = proposal_dir_of(&fixtures_dir());
    let mut positive = read_json(&proposal.join(vectors["base"].as_str().expect("base")))
        .expect("published package");
    let clause = positive["semantic_graph"]["nodes"][clause_index(&positive)]["node_id"].clone();
    for patch in vectors["positive"][0]["patch"]
        .as_array()
        .expect("twin patches")
    {
        apply_occurrence_patch(&mut positive, patch, &clause);
    }
    assert!(matches!(
        read_temporal_package(&positive),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    for (member, malformed_pointer, visit_pointer) in [
        (
            "temporal_bindings",
            "/temporal_bindings/1/clock_name",
            "/temporal_bindings/1",
        ),
        (
            "temporal_clause_names",
            "/temporal_clause_names/1/name",
            "/temporal_clause_names/1",
        ),
    ] {
        let mut package = positive.clone();
        let field = if member == "temporal_bindings" {
            "clock_name"
        } else {
            "name"
        };
        package[member][1][field] = json!("");
        let first = first_refusal_work(&package);
        assert!(first > 0, "{member}: boundary has a predecessor");
        let CheckedPackageV2ReadResult::Incomplete(incomplete) =
            read_temporal_at_work(&package, first - 1)
        else {
            panic!("{member}: previous work limit must be incomplete");
        };
        assert_eq!(
            incomplete.limit_kind,
            filament_contract_model::CheckedPackageLimit::Work,
            "{member}"
        );
        assert_eq!(
            (incomplete.limit, incomplete.consumed),
            (first - 1, first),
            "{member}"
        );
        assert_eq!(
            incomplete
                .path
                .as_ref()
                .expect("charged pointer")
                .to_string(),
            visit_pointer,
            "{member}"
        );
        let CheckedPackageV2ReadResult::Refused(refusal) = read_temporal_at_work(&package, first)
        else {
            panic!("{member}: first fully charged row must refuse");
        };
        assert_eq!(refusal.code, Code::MalformedWire, "{member}");
        assert_eq!(
            refusal.loci[0]
                .path
                .as_ref()
                .expect("refusal pointer")
                .to_string(),
            malformed_pointer,
            "{member}"
        );
    }
}

fn admitted(package: &Value, case: &Value, expected_rows: usize) -> Box<CheckedPackageV2> {
    let read = read_temporal_package(package);
    let CheckedPackageV2ReadResult::Admitted(admitted) = read else {
        panic!("{}: {read:?}", case["id"]);
    };
    let rows = admitted.temporal_bindings().expect("typed temporal rows");
    assert_eq!(rows.len(), expected_rows, "{}", case["id"]);
    if expected_rows == 1 {
        let expected: ClockConfiguration =
            serde_json::from_value(case["clock"].clone()).expect("vector clock");
        assert_eq!(rows[0].clock, expected, "{}", case["id"]);
    } else {
        assert_ne!(rows[0].declaration, rows[1].declaration);
    }
    admitted
}

fn refused(package: &Value, case: &Value) {
    let CheckedPackageV2ReadResult::Refused(refusal) = read_temporal_package(package) else {
        panic!("{} must refuse", case["id"]);
    };
    assert_eq!(
        code_word(refusal.code),
        case["expected_code"],
        "{}",
        case["id"]
    );
    if let Some(cause) = case["expected_cause"].as_str() {
        assert_eq!(refusal.cause.map(cause_word), Some(cause), "{}", case["id"]);
    }
    assert_eq!(
        refusal.loci[0]
            .path
            .as_ref()
            .expect("refusal path")
            .to_string(),
        case["locus"],
        "{}",
        case["id"]
    );
}

/// Trace: FSpec FR-322-AC-294, TC-134, TC-233.
#[trace(
    "TC-134",
    "TC-233",
    "TC-1890",
    "FR-322-AC-294",
    "FR-322-AC-359",
    "FR-778-AC-7",
    "FR-038-AC-657",
    "FR-038-AC-658"
)]
#[test]
fn temporal_clock_binding_vectors_read_at_their_exact_loci() {
    let published = vectors();
    let positives = published["positive"].as_array().expect("positive cases");
    assert_eq!(positives.len(), 3);
    for case in positives {
        admitted(&selected_package(case), case, 1);
    }
    let mut multiple = selected_package(&positives[0]);
    add_second_clause(&mut multiple);
    let read = admitted(&multiple, &published["multi_clause_positive"], 2);
    let rows = read.temporal_bindings().expect("two typed clock rows");
    let expected_rows = multiple["temporal_bindings"]
        .as_array()
        .expect("published rows");
    assert_eq!(expected_rows.len(), 2);
    let expected_formula_indices = published["multi_clause_positive"]
        ["canonical_formula_node_indices"]
        .as_array()
        .expect("published formula indices");
    assert_eq!(expected_formula_indices.len(), 2);
    for (index, (row, expected)) in rows.iter().zip(expected_rows).enumerate() {
        let exact_id: CheckedNodeId =
            serde_json::from_value(expected["declaration"].clone()).expect("exact clause ID");
        assert_eq!(
            row.declaration, exact_id,
            "row {index} keeps its declaration"
        );
        assert_eq!(
            expected["declaration"]["path"][7]["node"], expected_formula_indices[index],
            "row {index} names the published formula identity"
        );
        assert_eq!(
            row.clock_name.as_ref(),
            published["multi_clause_positive"]["clock_names"][index]
                .as_str()
                .expect("published clock name")
        );
    }
    assert!(
        read.structural_key(&rows[0].declaration)
            .expect("first structural clause key")
            < read
                .structural_key(&rows[1].declaration)
                .expect("second structural clause key"),
        "the two rows remain in ascending structural key order"
    );
    let second_id = &expected_rows[1]["declaration"];
    let second_node = multiple["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| &node["node_id"] == second_id)
        .expect("second clause node");
    let mut missing_second = multiple.clone();
    missing_second["temporal_bindings"]
        .as_array_mut()
        .expect("rows")
        .remove(1);
    refused(
        &missing_second,
        &json!({
            "id": "TCB-11-missing-second-row",
            "expected_code": "invalid_package",
            "expected_cause": "timed-node-reference",
            "locus": format!("/semantic_graph/nodes/{second_node}/body")
        }),
    );

    for (period, locus) in [
        (
            json!({"kind": "integer", "decimal": "0"}),
            "/temporal_bindings/0/clock/period/decimal",
        ),
        (
            json!({"kind": "rational", "numerator": "2", "denominator": "4"}),
            "/temporal_bindings/0/clock/period",
        ),
    ] {
        let mut package = selected_package(&positives[1]);
        package["temporal_bindings"][0]["clock"]["period"] = period;
        refused(
            &package,
            &json!({"id": "fixed-sample-invalid-period", "expected_code": "malformed_wire", "locus": locus}),
        );
    }

    let schema_refusals = published["schema_refusals"]
        .as_array()
        .expect("schema refusals");
    assert_eq!(schema_refusals.len(), 3);
    for case in schema_refusals {
        let mut package = selected_package(&positives[0]);
        let clock = &mut package["temporal_bindings"][0]["clock"];
        match case["mutation"].as_str().expect("schema mutation") {
            "unknown-kind" => clock["kind"] = json!("unknown"),
            "missing-sequence-authority" => {
                clock
                    .as_object_mut()
                    .expect("clock")
                    .remove("sequence_authority");
            }
            "wrong-sequence-authority-type" => clock["sequence_authority"] = json!(7),
            other => panic!("unhandled schema mutation {other}"),
        }
        refused(&package, case);
    }

    let semantic_refusals = published["semantic_refusals"]
        .as_array()
        .expect("semantic refusals");
    assert_eq!(semantic_refusals.len(), 6);
    for case in semantic_refusals {
        let mut package = selected_package(&positives[0]);
        match case["mutation"].as_str().expect("semantic mutation") {
            "remove-row" => {
                package
                    .as_object_mut()
                    .expect("package")
                    .remove("temporal_bindings");
            }
            "absent-declaration" => {
                package["temporal_bindings"][0]["declaration"] = case["declaration"].clone();
            }
            "wrong-kind-declaration" => {
                let index = case["node_index"].as_u64().expect("node index") as usize;
                package["temporal_bindings"][0]["declaration"] =
                    package["semantic_graph"]["nodes"][index]["node_id"].clone();
            }
            "duplicate-row" => {
                let row = package["temporal_bindings"][0].clone();
                package["temporal_bindings"]
                    .as_array_mut()
                    .expect("rows")
                    .push(row);
            }
            "clock-name-mismatch" => {
                package["temporal_bindings"][0]["clock_name"] = json!("other-clock");
            }
            "profile-configuration-mismatch" => {
                package["temporal_bindings"][0]["clock"] = json!({
                    "kind": "fixed_sample",
                    "epoch": {"kind": "integer", "decimal": "0"},
                    "period": {"kind": "integer", "decimal": "1"},
                    "unit": "seconds"
                });
            }
            other => panic!("unhandled semantic mutation {other}"),
        }
        refused(&package, case);
    }
}

/// Trace: FSpec FR-322-AC-294, TC-134.
#[trace("TC-134", "FR-322-AC-294")]
#[test]
fn temporal_clock_writer_retains_a_configured_clause_row() {
    let published = vectors();
    let case = &published["positive"][0];
    let source = selected_package(case);
    let read = admitted(&source, case, 1);
    let encoded = encode_checked_package_v2(
        read.name(),
        read.lock(),
        &read.graph().to_owned_wire(),
        CheckedPackageSourceCorrespondenceRef {
            source_map: read.source_map(),
            refinement_step_rows: read.refinement_step_rows(),
        },
        filament_contract_model::CheckedPackageSidecarsRef {
            temporal_clause_names: read.temporal_clause_names(),
            claim_names: read.claim_names(),
            operation_effects: None,
            operation_bodies: None,
            checked_term_data: read.checked_term_data(),
            temporal_bindings: read.temporal_bindings(),
            schedulability_claims: None,
        },
        read.capability_report(),
        read.diagnostics(),
        filament_canonical::Limits::new(1 << 24),
    )
    .expect("typed temporal package encodes");
    let written: Value = serde_json::from_slice(&encoded).expect("canonical package JSON");
    assert_eq!(written["temporal_bindings"], source["temporal_bindings"]);
    admitted(&written, case, 1);
}

/// The published finite-hyper cases are applied to a base package an FSL
/// emitter wrote, which is not part of the specification. The explicit
/// live-producer input `TCB_FINITE_HYPER_PACKAGE` names its bytes; the vector
/// file's `finite_hyper_profile_fixture` says how they are captured.
const FINITE_HYPER_PACKAGE: &str = "TCB_FINITE_HYPER_PACKAGE";

/// Published cases whose base package no emitter can write yet: TCB-19 needs a
/// behaviours-domain hyperproperty, whose source does not parse (QSL-2887). The
/// reader tests the same refusal on an in-repo behaviours-domain hyperproperty,
/// `a_behaviours_hyper_body_carries_no_profile_member_and_other_nodes_may_not`.
const UNGENERATED: &[(&str, &str)] = &[("TCB-19-behaviours-hyper-carries-profile", "QSL-2887")];

fn unique_node(package: &Value, tag: &str, form: &str) -> usize {
    let found: Vec<usize> = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .enumerate()
        .filter(|(_, node)| node["node_tag"] == tag && node["semantic_form"] == form)
        .map(|(at, _)| at)
        .collect();
    assert_eq!(found.len(), 1, "one {tag}/{form} node");
    found[0]
}

fn selected_node(package: &Value, selector: &str) -> usize {
    match selector {
        "unique-claim-hyperproperty-node" | "unique-hyperproperty-node" => {
            unique_node(package, "claim", "hyperproperty")
        }
        "unique-temporal-clause-node" => unique_node(package, "temporal", "temporal_clause"),
        other => panic!("unknown node selector {other}"),
    }
}

/// A mutation's value: a `profile_definitions` key's definition, or its
/// verbatim `literal`.
fn mutation_value(mutation: &Value, definitions: &Value) -> Value {
    match (mutation["value"].as_str(), mutation.get("literal")) {
        (Some(key), None) => definitions[key]["definition"].clone(),
        (None, Some(literal)) => literal.clone(),
        other => panic!("a mutation names one value or literal: {other:?}"),
    }
}

fn apply_finite_hyper_mutation(package: &mut Value, mutation: &Value, definitions: &Value) {
    let op = mutation["op"].as_str().expect("op");
    match op {
        "set-body-temporal-profile" | "set-body-member" => {
            let at = selected_node(package, mutation["where"].as_str().expect("where"));
            let member = mutation["member"].as_str().unwrap_or("temporal_profile");
            package["semantic_graph"]["nodes"][at]["body"][member] =
                mutation_value(mutation, definitions);
        }
        "remove-body-temporal-profile" => {
            let at = selected_node(package, mutation["where"].as_str().expect("where"));
            package["semantic_graph"]["nodes"][at]["body"]
                .as_object_mut()
                .expect("body")
                .remove("temporal_profile");
        }
        "set-lock-profile-selections" => {
            package["lock"]["profile_selections"] = Value::Array(
                mutation["value"]
                    .as_array()
                    .expect("selections")
                    .iter()
                    .map(|name| definitions[name.as_str().expect("selection key")].clone())
                    .collect(),
            );
        }
        "set-temporal-binding-clock" => {
            let at = selected_node(
                package,
                mutation["where"]["declaration"]
                    .as_str()
                    .expect("declaration"),
            );
            let declaration = package["semantic_graph"]["nodes"][at]["node_id"].clone();
            let row = package["temporal_bindings"]
                .as_array_mut()
                .expect("rows")
                .iter_mut()
                .find(|row| {
                    row["declaration"] == declaration
                        && row["occurrence"] == mutation["where"]["occurrence"]
                        && row["trace"] == mutation["where"]["trace"]
                })
                .expect("the selected row");
            row["clock"] = mutation["value"].clone();
        }
        other => panic!("unknown finite hyper mutation {other}"),
    }
}

fn finite_hyper_read(package: &Value) -> CheckedPackageV2ReadResult {
    let mut evidence = filament_contract_model::CheckedPackageEvidence::new();
    for feature in package["lock"]["required_features"]
        .as_array()
        .expect("required features")
    {
        evidence.support_feature(feature.as_str().expect("feature"));
    }
    let bytes = fixture_support::canonical(package);
    CheckedPackageV2::read(&bytes, CheckedPackageReadLimits::bounded(), &evidence)
}

#[trace("TC-2028", "FR-322-AC-464")]
#[test]
#[ignore = "needs TCB_FINITE_HYPER_PACKAGE; run by make conformance-fspec-finite-hyper"]
fn finite_hyper_profile_vectors_drive_the_reader() {
    let published = vectors();
    let definitions = &published["finite_hyper_profile_fixture"]["profile_definitions"];
    let base = read_json(Path::new(
        &std::env::var_os(FINITE_HYPER_PACKAGE)
            .unwrap_or_else(|| panic!("{FINITE_HYPER_PACKAGE} names the captured FSL package")),
    ))
    .expect("captured finite hyper package");
    let cases = published["finite_hyper_profile_cases"]
        .as_array()
        .expect("finite hyper cases");
    assert_eq!(cases.len(), 11, "TCB-14 to TCB-24");
    let mut driven = 0;
    for case in cases {
        let id = case["id"].as_str().expect("id");
        if UNGENERATED.iter().any(|(named, _)| *named == id) {
            continue;
        }
        driven += 1;
        let fixture = case["fixture"].as_str().expect("fixture");
        let (mut package, read) = match fixture {
            "finite_hyper_profile_fixture" => (base.clone(), finite_hyper_read as fn(&Value) -> _),
            "positive_temporal_clause_fixture" => {
                let path = published[fixture]["fixture"]
                    .as_str()
                    .expect("fixture file");
                (
                    read_json(&proposal_dir_of(&fixtures_dir()).join(path))
                        .expect("published clause package"),
                    read_temporal_package as fn(&Value) -> _,
                )
            }
            other => panic!("{id}: unknown fixture {other}"),
        };
        for mutation in case["mutations"].as_array().expect("mutations") {
            apply_finite_hyper_mutation(&mut package, mutation, definitions);
        }
        let result = read(&package);
        if case["expected"] == "admitted" {
            let CheckedPackageV2ReadResult::Admitted(admitted) = result else {
                panic!("{id} must be admitted: {result:?}");
            };
            let rows = admitted.temporal_bindings().expect("rows");
            assert_eq!(rows.len(), 2, "{id}");
            for (row, trace) in rows.iter().zip(["a", "b"]) {
                assert_eq!(row.trace.as_deref(), Some(trace), "{id}");
                assert_eq!(&*row.clock_name, "t", "{id}");
                assert_eq!(
                    row.clock,
                    ClockConfiguration::EventPosition {
                        sequence_authority: "test-hyper-events".into()
                    },
                    "{id}"
                );
            }
            continue;
        }
        let CheckedPackageV2ReadResult::Refused(refusal) = result else {
            panic!("{id} must be refused");
        };
        assert_eq!(code_word(refusal.code), case["code"], "{id}");
        assert_eq!(
            refusal.cause.map(cause_word),
            case["cause"].as_str(),
            "{id}"
        );
        let mut locus = case["locus"].as_str().expect("locus").to_owned();
        for (placeholder, selector) in [
            ("{hyperproperty-index}", "unique-hyperproperty-node"),
            ("{temporal-clause-index}", "unique-temporal-clause-node"),
        ] {
            if locus.contains(placeholder) {
                locus = locus.replace(placeholder, &selected_node(&package, selector).to_string());
            }
        }
        assert_eq!(
            refusal.loci[0]
                .path
                .as_ref()
                .expect("refusal path")
                .to_string(),
            locus,
            "{id}"
        );
    }
    assert_eq!(driven, cases.len() - UNGENERATED.len());
}
