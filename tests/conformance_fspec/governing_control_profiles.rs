// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Read provider-authored package bytes without changing fields or identities.
use super::*;

fn read_authored(path: &Path, document: &Path) -> CheckedPackageV2ReadResult {
    let bytes = std::fs::read(path).expect("published package bytes");
    let wire: Value = serde_json::from_slice(&bytes).expect("published package JSON");
    let evidence = fspec_inputs::evidence_for_published(
        &wire,
        "governing control profile",
        document,
        true,
        None,
        &fixtures_dir(),
    )
    .expect("authored selected document evidence");
    crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), &evidence)
}

fn vectors() -> (PathBuf, Value) {
    let root = fixtures_dir().join("governing-control-profiles");
    let manifest = read_json(&root.join("vectors.json")).expect("authored control vectors");
    (root, manifest)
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
        let result = read_authored(
            &root.join(case["package"].as_str().unwrap()),
            &root.join(manifest["document"].as_str().unwrap()),
        );
        assert!(
            matches!(&result, CheckedPackageV2ReadResult::Admitted(_)),
            "{}: {result:#?}",
            case["id"]
        );
        count += 1;
    }
    assert_eq!(count, 12);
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
    assert_eq!(count, 18);
    println!("{count} authored negative packages refused at exact loci");
}
