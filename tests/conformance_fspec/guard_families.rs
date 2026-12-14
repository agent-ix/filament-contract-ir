// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Strict admission reads the authored provider package without repairing it.
use super::*;

mod fixes;

fn evidence(wire: &Value, document: &Value) -> CheckedPackageEvidence {
    let proposal = proposal_dir_of(&fixtures_dir());
    let document_bytes = serde_json::to_vec(document).expect("selected document bytes");
    fspec_inputs::evidence_for_published(
        wire,
        "scoped guard family",
        &proposal.join("domain-package-acme-guard-families.json"),
        true,
        Some(&document_bytes),
        &fixtures_dir(),
    )
    .expect("authored guard evidence")
}

fn read(wire: &Value, document: &Value) -> CheckedPackageV2ReadResult {
    let evidence = evidence(wire, document);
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

#[trace("FSpec-FR-322-AC-568", "FSpec-FR-322-AC-570")]
#[test]
fn authored_child_zero_identities_stay_independent_under_two_outer_families() {
    let proposal = proposal_dir_of(&fixtures_dir());
    let vectors = read_json_wire(&proposal.join("guard-family-vectors.json")).unwrap();
    let base = read_json_wire(&proposal.join(vectors["fixture"].as_str().unwrap())).unwrap();
    let document = read_json_wire(&proposal.join(vectors["document"].as_str().unwrap())).unwrap();
    let mut paths = Vec::new();
    for subject in [
        "two-families-each-each",
        "two-families-some-each",
        "two-families-each-some",
        "two-families-some-some",
    ] {
        let case = vectors["reader_cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["subject"] == subject)
            .unwrap();
        let mut wire = base.clone();
        for patch in case["patch"].as_array().unwrap() {
            fspec_inputs::apply_vector_patch(&mut wire, patch);
        }
        let result = read(&wire, &document);
        let CheckedPackageV2ReadResult::Admitted(package) = result else {
            panic!("{subject}: {result:#?}");
        };
        let key = serde_json::to_value(package.structural_key_at(94).unwrap()).unwrap();
        let path = key["path"].as_array().unwrap().clone();
        let family_positions: Vec<_> = path
            .windows(2)
            .filter(|pair| pair[0] == "family")
            .map(|pair| pair[1].clone())
            .collect();
        assert_eq!(
            family_positions,
            vec![json!("0"), json!("0"), json!("1"), json!("0")]
        );
        paths.push(path);
    }
    let quantifiers: Vec<_> = paths[0]
        .iter()
        .enumerate()
        .filter(|(_, value)| **value == "quantifier")
        .map(|(index, _)| index + 1)
        .collect();
    assert_eq!(quantifiers.len(), 4);
    for (variant, expected) in [
        (1, vec![quantifiers[1]]),
        (2, vec![quantifiers[3]]),
        (3, vec![quantifiers[1], quantifiers[3]]),
    ] {
        let differences: Vec<_> = paths[0]
            .iter()
            .zip(&paths[variant])
            .enumerate()
            .filter(|(_, (left, right))| left != right)
            .map(|(index, _)| index)
            .collect();
        assert_eq!(
            differences, expected,
            "reader preserves each recursive identity position"
        );
    }
    assert_ne!(paths[1], paths[2]);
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
    fn remap(value: &mut Value, indexes: &[usize]) {
        match value {
            Value::Object(fields) => {
                // A package-qualified foreign graph keeps its own indexes.
                if fields.len() == 2
                    && fields.contains_key("package")
                    && fields
                        .get("node")
                        .is_some_and(|node| node.get("path").is_some())
                {
                    return;
                }
                if fields.len() == 1 {
                    if let Some(index) = fields.get("node").and_then(Value::as_u64) {
                        fields.insert(
                            "node".into(),
                            json!(indexes[usize::try_from(index).unwrap()]),
                        );
                        return;
                    }
                }
                for value in fields.values_mut() {
                    remap(value, indexes);
                }
            }
            Value::Array(values) => {
                for value in values {
                    remap(value, indexes);
                }
            }
            _ => {}
        }
    }
    fn permute(original: &Value, order: &[usize]) -> (Value, Vec<usize>) {
        let mut indexes = vec![0; order.len()];
        for (new, old) in order.iter().copied().enumerate() {
            indexes[old] = new;
        }
        let mut candidate = original.clone();
        for (name, value) in candidate.as_object_mut().unwrap() {
            if name != "semantic_graph" {
                remap(value, &indexes);
            }
        }
        candidate["semantic_graph"]["nodes"] = order
            .iter()
            .map(|old| original["semantic_graph"]["nodes"][*old].clone())
            .collect();
        candidate["semantic_graph"]["operand_rows"] = order
            .iter()
            .map(|old| {
                original["semantic_graph"]["operand_rows"][*old]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|index| json!(indexes[usize::try_from(index.as_u64().unwrap()).unwrap()]))
                    .collect::<Vec<_>>()
            })
            .collect();
        (candidate, indexes)
    }
    let proposal = proposal_dir_of(&fixtures_dir());
    let original = read_json_wire(&fixtures_dir().join("positive-guard-families.json"))
        .expect("authored guard package");
    let document = read_json_wire(&proposal.join("domain-package-acme-guard-families.json"))
        .expect("authored selected document");
    let CheckedPackageV2ReadResult::Admitted(before) = read(&original, &document) else {
        panic!("original guard must admit");
    };
    let count = before.resolved_graph().nodes.len();
    let mut sorted: Vec<_> = (0..count).collect();
    sorted.sort_by_key(|index| before.structural_key_at(*index).unwrap());
    for (label, order) in [
        ("reversed", (0..count).rev().collect::<Vec<_>>()),
        ("sorted", sorted),
    ] {
        let (candidate, indexes) = permute(&original, &order);
        let (restored, _) = permute(&candidate, &indexes);
        assert_eq!(
            restored, original,
            "only graph order and local indexes change"
        );
        assert_eq!(
            candidate["lock"]["dependency_selections"], original["lock"]["dependency_selections"],
            "dependency positions are unchanged"
        );
        assert_ne!(candidate, original, "{label} changes the node sequence");
        if label == "reversed" {
            assert!(
                candidate["semantic_graph"]["operand_rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .enumerate()
                    .any(|(holder, row)| row
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|target| target.as_u64().unwrap() > holder as u64)),
                "reversal admits forward operand references"
            );
        }
        let result = read(&candidate, &document);
        let CheckedPackageV2ReadResult::Admitted(after) = result else {
            panic!("{label} must admit without key repair: {result:#?}");
        };
        for old in 0..count {
            let new = indexes[old];
            assert_eq!(
                candidate["semantic_graph"]["nodes"][new], original["semantic_graph"]["nodes"][old],
                "{label}: original node bytes at {old}"
            );
            assert_eq!(
                after.structural_key_at(new),
                before.structural_key_at(old),
                "{label}: rebuilt key at {old}"
            );
            assert_eq!(
                serde_json::to_vec(&candidate["semantic_graph"]["nodes"][new]).unwrap(),
                serde_json::to_vec(&original["semantic_graph"]["nodes"][old]).unwrap(),
                "{label}: unchanged canonical node bytes at {old}"
            );
            // Admitted values retain graph indexes. Compare their observed
            // meaning in the original coordinate frame after admission;
            // neither input nor its authored keys are repaired.
            let mut observed = serde_json::to_value(&after.resolved_graph().nodes[new]).unwrap();
            remap(&mut observed, &order);
            assert_eq!(
                observed,
                serde_json::to_value(&before.resolved_graph().nodes[old]).unwrap(),
                "{label}: typed node meaning at {old}"
            );
        }
        if label == "sorted" {
            assert!(
                (1..count).all(|at| after.structural_key_at(at - 1) <= after.structural_key_at(at)),
                "ascending structural-node-id order"
            );
        }
    }
}
