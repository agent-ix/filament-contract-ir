// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Read provider-authored package bytes without changing fields or identities.
use super::*;

fn authored_inputs(path: &Path, document: &Path) -> (Vec<u8>, CheckedPackageEvidence) {
    let bytes = std::fs::read(path).expect("published package bytes");
    let wire: Value = serde_json::from_slice(&bytes).expect("published package JSON");
    let mut evidence = CheckedPackageEvidence::new();
    for feature in wire["lock"]["required_features"].as_array().unwrap() {
        evidence.support_feature(feature.as_str().unwrap());
    }
    let document_bytes = std::fs::read(document).expect("original selected model bytes");
    let selected: Value = serde_json::from_slice(&document_bytes).unwrap();
    evidence
        .insert_domain_package_document(
            selected["package"]["identity"]
                .as_str()
                .expect("original model identity"),
            document_bytes,
        )
        .expect("original selected model evidence");
    (bytes, evidence)
}

fn read_authored(path: &Path, document: &Path) -> CheckedPackageV2ReadResult {
    let (bytes, evidence) = authored_inputs(path, document);
    crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), &evidence)
}

#[test]
#[trace("FSpec-FR-322-AC-675", "FR-038-AC-511")]
fn governing_control_authored_reads_obey_exact_and_one_short_caller_budgets() {
    use filament_contract_model::{
        CheckedPackageV2BudgetedReadResult as Budgeted, NativeJoinBudget,
    };
    use filament_exact::{PhysicalStop, Stop};
    let (root, manifest) = vectors();
    for id in [
        "same-kind-authorities-forward",
        "unselected-authority",
        "row-copy",
    ] {
        let case = manifest["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["id"] == id)
            .unwrap();
        let (bytes, evidence) = authored_inputs(
            &root.join(case["package"].as_str().unwrap()),
            &root.join(manifest["document"].as_str().unwrap()),
        );
        let original: Value = serde_json::from_slice(&bytes).unwrap();
        let read = |budget: &mut NativeJoinBudget| {
            crate::fspec_read_proof::read_budget_and_account(
                &bytes,
                CheckedPackageReadLimits::bounded(),
                &evidence,
                budget,
            )
        };
        let mut ample = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let result = read(&mut ample);
        assert!(
            matches!(result, Budgeted::Admitted(_) | Budgeted::Refused(_)),
            "{id}: {result:#?}"
        );
        let work = ample.visits();
        let live = ample.storage().live();
        assert!(live > 0, "{id}: work={work}, live={live}");
        let mut exact = NativeJoinBudget::new(work, u64::MAX);
        let exact_result = read(&mut exact);
        match (&exact_result, &result) {
            (Budgeted::Admitted(exact), Budgeted::Admitted(generous)) => {
                assert_eq!(
                    exact.lock(),
                    generous.lock(),
                    "{id}: complete selected references"
                );
                assert!(
                    exact.graph().to_owned_wire() == generous.graph().to_owned_wire(),
                    "{id}: exact-funded admission retains every body reference and graph payload"
                );
            }
            (Budgeted::Refused(exact), Budgeted::Refused(generous)) => {
                assert_eq!(exact, generous, "{id}: complete refusal details");
            }
            _ => panic!("{id}: exact allowance changed the original outcome"),
        }
        assert_eq!(
            exact.visits(),
            work,
            "{id}: original caller visits retained"
        );
        // A storage bound below the result's lease is a workspace stop.
        let mut short_storage = NativeJoinBudget::new(u64::MAX, live - 1);
        let stopped = read(&mut short_storage);
        assert!(
            matches!(
                stopped,
                Budgeted::Stopped(Stop::Physical(PhysicalStop::WorkspaceLimit { .. }))
            ),
            "{id}: no partial admission or refusal after a storage denial: {stopped:#?}"
        );
        drop(stopped);
        assert_eq!(
            short_storage.storage().live(),
            0,
            "{id}: nothing stays live"
        );
        if work > 0 {
            let mut short = NativeJoinBudget::new(work - 1, u64::MAX);
            let result = read(&mut short);
            assert!(
                matches!(result, Budgeted::Incomplete(_)),
                "{id}: no partial admission or refusal after a visit denial: {result:#?}"
            );
            assert!(
                short.denial_locus().is_some(),
                "{id}: original caller locus retained"
            );
            if let Budgeted::Incomplete(ref incomplete) = result {
                if let Some(path) = &incomplete.path {
                    assert!(
                        original.pointer(path.as_str()).is_some(),
                        "{id}: denial pointer resolves in original bytes: {path}"
                    );
                }
            }
        }
    }
}

fn vectors() -> (PathBuf, Value) {
    let root = fixtures_dir().join("governing-control-profiles");
    let manifest = read_json(&root.join("vectors.json")).expect("authored control vectors");
    (root, manifest)
}

fn assert_authored_order_pair(root: &Path, manifest: &Value, case: &Value) {
    let Some(forward_id) = case.get("reverse_of").and_then(Value::as_str) else {
        return;
    };
    let forward_case = manifest["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| candidate["id"] == forward_id)
        .expect("named forward case");
    for member in ["expected", "code", "cause", "locus"] {
        assert_eq!(
            case[member], forward_case[member],
            "{}: same ordered outcome {member}",
            case["id"]
        );
    }
    let forward = read_json(&root.join(forward_case["package"].as_str().unwrap())).unwrap();
    let reverse = read_json(&root.join(case["package"].as_str().unwrap())).unwrap();
    assert!(
        forward["lock"]["profile_selections"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .eq(reverse["lock"]["profile_selections"].as_array().unwrap()),
        "{}: actual reversed selections",
        case["id"]
    );
    assert!(forward
        .as_object()
        .unwrap()
        .keys()
        .eq(reverse.as_object().unwrap().keys()));
    assert!(forward["lock"]
        .as_object()
        .unwrap()
        .keys()
        .eq(reverse["lock"].as_object().unwrap().keys()));
    for (member, value) in forward.as_object().unwrap() {
        if member == "lock" {
            for (member, value) in value.as_object().unwrap() {
                if member != "profile_selections" {
                    assert_eq!(
                        value, &reverse["lock"][member],
                        "{}: unchanged lock {member}",
                        case["id"]
                    );
                }
            }
        } else {
            assert_eq!(
                value, &reverse[member],
                "{}: unchanged {member}",
                case["id"]
            );
        }
    }
}

#[test]
#[trace(
    "FSpec-FR-322-AC-668",
    "FSpec-FR-322-AC-670",
    "FSpec-FR-322-AC-671",
    "FSpec-FR-322-AC-673",
    "FSpec-FR-322-AC-674"
)]
fn governing_control_authored_positive_packages_read_without_repair() {
    let (root, manifest) = vectors();
    let mut count = 0;
    for case in manifest["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|case| case["expected"] == "admitted")
    {
        assert_authored_order_pair(&root, &manifest, case);
        let result = read_authored(
            &root.join(case["package"].as_str().unwrap()),
            &root.join(manifest["document"].as_str().unwrap()),
        );
        assert!(
            matches!(&result, CheckedPackageV2ReadResult::Admitted(_)),
            "{}: {result:#?}",
            case["id"]
        );
        let CheckedPackageV2ReadResult::Admitted(checked) = result else {
            unreachable!()
        };
        let encoded = encode_checked_package_v2(
            checked.name(),
            checked.lock(),
            &checked.graph().to_owned_wire(),
            CheckedPackageSourceCorrespondenceRef {
                source_map: checked.source_map(),
                refinement_step_rows: checked.refinement_step_rows(),
            },
            filament_contract_model::CheckedPackageSidecarsRef {
                temporal_clause_names: checked.temporal_clause_names(),
                claim_names: checked.claim_names(),
                operation_effects: None,
                operation_bodies: None,
                checked_term_data: checked.checked_term_data(),
                temporal_bindings: checked.temporal_bindings(),
                schedulability_claims: None,
            },
            checked.capability_report(),
            checked.diagnostics(),
            filament_canonical::Limits::new(1 << 24),
        )
        .expect("admitted canonical control material encodes");
        let encoded: Value = serde_json::from_slice(&encoded).unwrap();
        let authored = read_json(&root.join(case["package"].as_str().unwrap())).unwrap();
        assert_eq!(
            encoded["semantic_graph"]["nodes"].as_array().unwrap().len(),
            authored["semantic_graph"]["nodes"]
                .as_array()
                .unwrap()
                .len(),
            "{}: no profile node added",
            case["id"]
        );
        for (position, (encoded, authored)) in encoded["semantic_graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .zip(authored["semantic_graph"]["nodes"].as_array().unwrap())
            .enumerate()
        {
            if let Some(reference) = authored["body"].get("temporal_profile") {
                assert_eq!(
                    &encoded["body"]["temporal_profile"], reference,
                    "{}: full reference at body {position}",
                    case["id"]
                );
                assert_eq!(
                    encoded["node_id"], authored["node_id"],
                    "{}: declared control identity {position}",
                    case["id"]
                );
                assert_eq!(
                    encoded["occurrences"], authored["occurrences"],
                    "{}: original occurrence roles {position}",
                    case["id"]
                );
                assert_eq!(
                    encoded["body"]["arguments"].as_array().unwrap().len(),
                    authored["body"]["arguments"].as_array().unwrap().len(),
                    "{}: no profile argument added",
                    case["id"]
                );
                assert_eq!(
                    encoded["body"]["operation"]["laws"], authored["body"]["operation"]["laws"],
                    "{}: original protocol law retained",
                    case["id"]
                );
            }
        }
        assert_eq!(
            encoded["lock"], authored["lock"],
            "{}: complete selected references retained",
            case["id"]
        );
        count += 1;
    }
    assert_eq!(count, 16);
    println!("{count} authored positive packages admitted");
}

#[test]
#[trace(
    "FSpec-FR-322-AC-668",
    "FSpec-FR-322-AC-669",
    "FSpec-FR-322-AC-671",
    "FSpec-FR-322-AC-672",
    "FSpec-FR-322-AC-673"
)]
fn governing_control_authored_negative_packages_refuse_at_exact_loci() {
    let (root, manifest) = vectors();
    let mut count = 0;
    for case in manifest["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|case| case["expected"] == "refused")
    {
        assert_authored_order_pair(&root, &manifest, case);
        let result = read_authored(
            &root.join(case["package"].as_str().unwrap()),
            &root.join(manifest["document"].as_str().unwrap()),
        );
        let CheckedPackageV2ReadResult::Refused(refusal) = result else {
            panic!("{}: {result:#?}", case["id"])
        };
        let got = json!({"code":refusal.code, "cause":refusal.cause, "locus":refusal.loci[0].path.as_ref().map(ToString::to_string)});
        assert_eq!(
            got,
            json!({"code":case["code"], "cause":case["cause"], "locus":case["locus"]}),
            "{}",
            case["id"]
        );
        count += 1;
    }
    assert_eq!(count, 34);
    println!("{count} authored negative packages refused at exact loci");
}
