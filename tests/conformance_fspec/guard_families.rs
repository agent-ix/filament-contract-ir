// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Strict admission reads the authored provider package without repairing it.
use super::*;

fn read(wire: &Value, document: &Value) -> CheckedPackageV2ReadResult {
    let proposal = proposal_dir_of(&fixtures_dir());
    let document_bytes = serde_json::to_vec(document).expect("selected document bytes");
    let evidence = fspec_inputs::evidence_for_published(
        wire,
        "scoped guard family",
        &proposal.join("domain-package-acme-guard-families.json"),
        true,
        Some(&document_bytes),
        &fixtures_dir(),
    )
    .expect("authored guard evidence");
    let bytes = serde_json::to_vec(wire).expect("authored canonical JSON");
    crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), &evidence)
}

#[trace("FSpec-FR-322-AC-568", "FSpec-FR-772-AC-3")]
#[test]
fn authored_scoped_guard_family_admits_without_fixture_repair() {
    let proposal = proposal_dir_of(&fixtures_dir());
    let wire = read_json_wire(&fixtures_dir().join("positive-guard-families.json"))
        .expect("authored guard package");
    let document = read_json(&proposal.join("domain-package-acme-guard-families.json"))
        .expect("authored selected document");
    let result = read(&wire, &document);
    assert!(
        matches!(&result, CheckedPackageV2ReadResult::Admitted(_)),
        "authored guard package must admit without repair: {result:#?}"
    );
}

#[trace(
    "FSpec-FR-322-AC-568",
    "FSpec-FR-322-AC-569",
    "FSpec-FR-322-AC-570",
    "FSpec-FR-772-AC-3"
)]
#[test]
fn authored_scoped_guard_family_reader_vectors() {
    let proposal = proposal_dir_of(&fixtures_dir());
    let vectors = read_json_wire(&proposal.join("guard-family-vectors.json"))
        .expect("authored guard vectors");
    let base = read_json_wire(&proposal.join(vectors["fixture"].as_str().expect("fixture path")))
        .expect("guard fixture");
    let document = read_json(&proposal.join(vectors["document"].as_str().expect("document path")))
        .expect("selected guard document");
    let mut defects = Vec::new();
    for case in vectors["reader_cases"].as_array().expect("reader cases") {
        let mut wire = base.clone();
        for patch in case["patch"].as_array().expect("authored patch") {
            fspec_inputs::apply_vector_patch(&mut wire, patch);
        }
        let result = read(&wire, &document);
        if case["expected"] == "admitted" {
            if !matches!(&result, CheckedPackageV2ReadResult::Admitted(_)) {
                defects.push(format!("{}: {result:#?}", case["subject"]));
            }
        } else {
            match result {
                CheckedPackageV2ReadResult::Refused(refusal) => {
                    let got = json!({"code":refusal.code,"cause":refusal.cause,"locus":refusal.loci[0].path.as_ref().map(ToString::to_string)});
                    let expected =
                        json!({"code":case["code"],"cause":case["cause"],"locus":case["locus"]});
                    if got != expected {
                        defects.push(format!("{}: {got} != {expected}", case["subject"]));
                    }
                }
                other => defects.push(format!("{}: {other:#?}", case["subject"])),
            }
        }
    }
    assert!(
        defects.is_empty(),
        "authored scoped reader defects: {defects:#?}"
    );
}

#[trace("FSpec-FR-322-AC-570")]
#[test]
fn existing_bounded_guard_canonical_bytes_survive_reader_writer_roundtrip() {
    let proposal = proposal_dir_of(&fixtures_dir());
    let wire = read_json_wire(&fixtures_dir().join("positive-timed-clause-nodes.json"))
        .expect("legacy bounded package");
    let document = read_json(&proposal.join("domain-package-acme-timed-clauses.json"))
        .expect("legacy selected document");
    let document_bytes = serde_json::to_vec(&document).expect("selected document bytes");
    let evidence = fspec_inputs::evidence_for_published(
        &wire,
        "legacy guard bytes",
        &proposal.join("domain-package-acme-timed-clauses.json"),
        true,
        Some(&document_bytes),
        &fixtures_dir(),
    )
    .expect("legacy evidence");
    let bytes = serde_json::to_vec(&wire).expect("legacy canonical wire bytes");
    let CheckedPackageV2ReadResult::Admitted(package) =
        crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), &evidence)
    else {
        panic!("legacy bounded package must admit");
    };
    let emitted: Value = serde_json::from_slice(&super::timed_model::encode_package(&package))
        .expect("emitted package");
    assert_eq!(
        emitted["semantic_graph"]["nodes"][47],
        wire["semantic_graph"]["nodes"][47]
    );
    assert_eq!(
        emitted["semantic_graph"]["operand_rows"][47],
        wire["semantic_graph"]["operand_rows"][47]
    );
    assert_eq!(
        serde_json::to_vec(&emitted["semantic_graph"]["nodes"][47]).expect("emitted bounded bytes"),
        serde_json::to_vec(&wire["semantic_graph"]["nodes"][47]).expect("authored bounded bytes")
    );
}

#[trace(
    "FSpec-FR-322-AC-95",
    "FSpec-FR-322-AC-280",
    "FSpec-FR-322-AC-568",
    "FSpec-FR-322-AC-570"
)]
#[test]
fn authored_scoped_guard_reordering_keeps_original_keys_and_meaning() {
    let proposal = proposal_dir_of(&fixtures_dir());
    let original = read_json_wire(&fixtures_dir().join("positive-guard-families.json"))
        .expect("authored guard package");
    let document = read_json_wire(&proposal.join("domain-package-acme-guard-families.json"))
        .expect("authored selected document");
    // These two records have no incoming numeric index. Moving their paired
    // rows changes no operand target, node id, reference or source-map byte.
    let rows = original["semantic_graph"]["operand_rows"]
        .as_array()
        .expect("operand rows");
    assert!(rows
        .iter()
        .flat_map(|row| row.as_array().expect("row"))
        .all(|target| target.as_u64() != Some(94) && target.as_u64() != Some(95)));
    let mut reordered = original.clone();
    reordered["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .swap(94, 95);
    reordered["semantic_graph"]["operand_rows"]
        .as_array_mut()
        .expect("operand rows")
        .swap(94, 95);
    assert_eq!(
        reordered["semantic_graph"]["nodes"][95],
        original["semantic_graph"]["nodes"][94]
    );
    assert_eq!(
        reordered["semantic_graph"]["nodes"][94],
        original["semantic_graph"]["nodes"][95]
    );
    assert_eq!(reordered["source_map"], original["source_map"]);
    let mut restored = reordered.clone();
    restored["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .swap(94, 95);
    restored["semantic_graph"]["operand_rows"]
        .as_array_mut()
        .expect("operand rows")
        .swap(94, 95);
    assert_eq!(
        restored, original,
        "only graph record order changes; no key or carrier repair"
    );
    let CheckedPackageV2ReadResult::Admitted(before) = read(&original, &document) else {
        panic!("original guard must admit");
    };
    let result = read(&reordered, &document);
    let CheckedPackageV2ReadResult::Admitted(after) = result else {
        panic!("reordered authored guard must admit without key repair: {result:#?}");
    };
    let before_nodes: std::collections::BTreeMap<_, _> = before
        .resolved_graph()
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            (
                before
                    .structural_key_at(index)
                    .expect("original structural key")
                    .clone(),
                node.clone(),
            )
        })
        .collect();
    let after_nodes: std::collections::BTreeMap<_, _> = after
        .resolved_graph()
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            (
                after
                    .structural_key_at(index)
                    .expect("reordered structural key")
                    .clone(),
                node.clone(),
            )
        })
        .collect();
    assert_eq!(
        before_nodes, after_nodes,
        "every structural key retains the same typed node meaning"
    );
    assert_eq!(
        before.structural_key_at(94),
        after.structural_key_at(95),
        "the scoped guard moves without changing its key"
    );
}
