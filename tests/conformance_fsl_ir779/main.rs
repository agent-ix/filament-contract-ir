// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! TC-450's authoritative FSL producer route: compile FR-062 RR-13 and query
//! the current FSL `RequirementItem::path_condition()` API before mapping into IR.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

use filament_contract_model::{
    CheckedNodeId, CheckedOccurrenceRole, CheckedPackageEvidence, CheckedPackageReadLimits,
    CheckedPackageV2, CheckedPackageV2ReadResult, CompleteLoweringProfileV2, ContractDependencies,
    ContractGuardContextViewV1, ContractOccurrenceKeyV1, ContractPackageReadResult,
    ContractPackageV1, ContractPackageWireV1, ContractPathGuardV1, ContractRootViewV1,
    ContractSourceKeyV1, LoweringProfileRef,
};
use ix_trace_rs::trace;
use serde_json::{Value, json};

const SOURCE: &str = concat!(
    "language \"ix:native\" edition \"1-draft\";\n",
    "profile v = \"filament.value.complete/v1\";\n",
    "function rr13 using v(x: Int[0, 9], y: Int[-9, 9]): Rational[-9, 9; 1, 9] pure { if y != 0 then x / y else rational(0, 1) }\n",
    "function rr13_else using v(x: Int[0, 9], y: Int[-9, 9]): Rational[-9, 9; 1, 9] pure { if y != 0 then x / y else x / 1 }\n",
);

const AUTHORITY: &str = "agent-ix";
const IDENTITY: &str = "test:ir779-rr13";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).expect("remove owned FSL producer scratch");
    }
}

/// The FSL workspace's own declaration of `name`, so the helper resolves
/// through the copied FSL lock.
fn workspace_dependency(workspace: &str, name: &str) -> String {
    let prefix = format!("{name} = ");
    workspace
        .lines()
        .find(|line| line.starts_with(&prefix))
        .unwrap_or_else(|| panic!("FSL workspace declares {name}"))
        .to_owned()
}

fn fsl_items(fsl: &Path, scratch: &Path) -> Value {
    let helper_dir = scratch.join("fsl-helper");
    fs::create_dir_all(helper_dir.join("src")).expect("create helper project");
    let workspace = fs::read_to_string(fsl.join("Cargo.toml")).expect("read FSL workspace");
    let path_dependency =
        |name: &str| format!("{name} = {{ path = \"{}\" }}\n", fsl.join(name).display());
    let manifest = format!(
        "[package]\nname = \"ir779-fsl-items\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n{}{}{}{}{}{}{}\nserde_json = \"1\"\n",
        path_dependency("fsl-cst"),
        path_dependency("fsl-forms"),
        path_dependency("fsl-foundation"),
        path_dependency("fsl-semantics"),
        path_dependency("fsl-route"),
        path_dependency("fsl-eval"),
        workspace_dependency(&workspace, "filament-semantic-value"),
    );
    fs::write(helper_dir.join("Cargo.toml"), manifest).expect("write local helper manifest");
    fs::copy(fsl.join("Cargo.lock"), helper_dir.join("Cargo.lock"))
        .expect("reuse the current FSL workspace dependency resolution");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/conformance_fsl_ir779/fsl_items.rs"),
        helper_dir.join("src/main.rs"),
    )
    .expect("copy tracked FSL API harness into owned scratch");
    let source_path = scratch.join("rr13.native");
    fs::write(&source_path, SOURCE).expect("write FR-062 RR-13 source");
    let target = env::var_os("FILAMENT_SPEC_LANGUAGE_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| fsl.join("target/ir779-fsl-helper"));
    let output = Command::new(env!("CARGO"))
        .args(["run", "--offline", "--quiet", "--manifest-path"])
        .arg(helper_dir.join("Cargo.toml"))
        .args(["--", source_path.to_str().expect("UTF-8 scratch path")])
        // The v0.3.0 path-linked helper crates predate a stricter
        // `unreachable_pub` lint in this toolchain. Cap lints only while
        // building this generated test helper; the shipped FSL binary and
        // outer Contract IR checks remain unchanged.
        .env("RUSTFLAGS", "--cap-lints warn")
        .env("CARGO_TARGET_DIR", target)
        .output()
        .expect("run FSL checked-item API helper");
    assert!(
        output.status.success(),
        "FSL item helper failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("FSL helper emits item JSON")
}

fn compile_request(scratch: &Path) -> PathBuf {
    let source_path = scratch.join("rr13.native");
    let request = json!({"format": "native-compile/1", "request": {
        "models": [],
        "program": {"source": {
            "file": "rr13.native",
            "authority": AUTHORITY,
            "identity": IDENTITY,
            "document": "IR779RR13",
            "formal_revision": 1,
        }}
    }});
    let path = scratch.join("compile.json");
    fs::write(&path, serde_json::to_vec(&request).expect("request JSON"))
        .expect("write FSL compile request");
    assert!(source_path.is_file());
    path
}

fn profile() -> CompleteLoweringProfileV2 {
    CompleteLoweringProfileV2 {
        reference: LoweringProfileRef {
            authority: "filament".into(),
            identity: "ir779-fsl-rr13".into(),
        },
        required_source_selections: Vec::new(),
        supported_tags: filament_contract_model::CheckedNodeTag::ALL
            .iter()
            .copied()
            .collect(),
        require_bounds: false,
    }
}

fn lower(source: &CheckedPackageV2, roots: &[CheckedNodeId]) -> ContractPackageV1 {
    let result = source
        .lower(
            roots,
            &profile(),
            &filament_exact::Bounds::unbounded(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    match ContractPackageWireV1::read(
        result.package.canonical_bytes().expect("FR-330 bytes"),
        CheckedPackageReadLimits::bounded(),
        &ContractDependencies::new(),
    ) {
        ContractPackageReadResult::Admitted(package) => *package,
        other => panic!("one FSL-rooted FR-330 package admits: {other:?}"),
    }
}

/// Each graph node's structural key as JSON, the form the FSL API names a
/// node by, paired with the resolved ID the package reads it by.
fn structural_ids(checked: &CheckedPackageV2) -> Vec<(Value, CheckedNodeId)> {
    checked
        .graph()
        .nodes()
        .map(|node| {
            let id = node.resolved_node().node_id.clone();
            let key = ContractSourceKeyV1::from_v2_request(checked, &id)
                .expect("graph node has a structural key");
            let key = serde_json::to_value(key.structural_key()).expect("structural key JSON");
            (key, id)
        })
        .collect()
}

fn item_occurrence(
    item: &Value,
    field: &str,
    ids: &[(Value, CheckedNodeId)],
) -> Option<ContractOccurrenceKeyV1> {
    let occurrence = &item[field];
    assert_eq!(occurrence["role"], "expression");
    let (_, node_id) = ids.iter().find(|(key, _)| *key == occurrence["node"])?;
    Some(ContractOccurrenceKeyV1 {
        node_id: node_id.clone(),
        role: CheckedOccurrenceRole::Expression,
        ordinal: occurrence["ordinal"].as_u64().expect("ordinal"),
    })
}

/// The lowered package's occurrence for a source occurrence: its reached
/// root's admitted source entry with the same role and ordinal.
fn admitted_occurrence(
    source: &CheckedPackageV2,
    package: &ContractPackageV1,
    requested: &ContractOccurrenceKeyV1,
) -> ContractOccurrenceKeyV1 {
    let key = ContractSourceKeyV1::from_v2_request(source, &requested.node_id)
        .expect("FSL occurrence has a source structural key");
    let ContractRootViewV1::Lowered(reached) = package
        .reached_closure(&key)
        .expect("admitted source-key view")
    else {
        panic!("requested occurrence must be lowered");
    };
    let sources = package
        .source_occurrences(&reached.root.node_id)
        .expect("represented source map");
    let matches = sources
        .iter()
        .filter(|entry| entry.role == requested.role && entry.ordinal == requested.ordinal)
        .collect::<Vec<_>>();
    let [entry] = matches.as_slice() else {
        panic!("one admitted source occurrence matches the FSL role and ordinal");
    };
    ContractOccurrenceKeyV1 {
        node_id: entry.node_id.clone(),
        role: entry.role.clone(),
        ordinal: entry.ordinal,
    }
}

#[trace("TC-450", "FR-050-AC-1")]
#[test]
fn tc_450_fsl_rr13_items_map_their_checked_path_conditions_into_admitted_ir() {
    let fsl = env::var_os("FILAMENT_SPEC_LANGUAGE_DIR")
        .map(PathBuf::from)
        .expect("TC-450 FSL producer target requires FILAMENT_SPEC_LANGUAGE_DIR");
    let producer = env::var_os("FILAMENT_SPEC_LANGUAGE_BIN")
        .map(PathBuf::from)
        .expect("TC-450 FSL producer target requires FILAMENT_SPEC_LANGUAGE_BIN");
    assert!(
        producer.is_file(),
        "FILAMENT_SPEC_LANGUAGE_BIN must name the fsl CLI"
    );
    let scratch = Scratch(env::temp_dir().join(format!("ir779-fsl-{}", std::process::id())));
    fs::create_dir(&scratch.0).expect("create producer scratch");
    let fsl_items = fsl_items(&fsl, &scratch.0);
    let request = compile_request(&scratch.0);
    let package_file = scratch.0.join("package.json");
    let emitted = Command::new(&producer)
        .arg("compile")
        .arg("--output")
        .arg(&package_file)
        .arg(request)
        .output()
        .expect("run FSL FR-322 producer");
    assert!(
        emitted.status.success(),
        "{}",
        String::from_utf8_lossy(&emitted.stderr)
    );
    let mut evidence = CheckedPackageEvidence::new();
    evidence.support_feature("filament.value.complete/v1");
    let bytes = fs::read(&package_file).expect("FSL writes the package to --output");
    let checked =
        match CheckedPackageV2::read(&bytes, CheckedPackageReadLimits::bounded(), &evidence) {
            CheckedPackageV2ReadResult::Admitted(package) => *package,
            other => panic!("fresh FSL FR-322 output admits: {other:?}"),
        };

    let ids = structural_ids(&checked);
    let guarded_items = fsl_items
        .as_array()
        .expect("FSL RequirementItems")
        .iter()
        .filter(|item| {
            !item["guards"].as_array().is_none_or(Vec::is_empty)
                && item_occurrence(item, "application", &ids).is_some()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        guarded_items.len(),
        3,
        "RR-13 plus both checked branch items"
    );
    let mut holds_seen = Vec::new();
    let mut guard_polarities = Vec::new();
    for item in guarded_items {
        let application =
            item_occurrence(item, "application", &ids).expect("represented application");
        let fsl_guards = item["guards"].as_array().expect("path condition");
        assert_eq!(fsl_guards.len(), 1);
        let guard_occurrence = item_occurrence(&fsl_guards[0], "occurrence", &ids)
            .expect("FSL item guard is represented");
        let holds = fsl_guards[0]["holds"].as_bool().expect("guard polarity");
        holds_seen.push(holds);
        guard_polarities.push((guard_occurrence.clone(), holds));
        let application_node = checked
            .graph()
            .nodes()
            .find(|node| node.resolved_node().node_id == application.node_id)
            .expect("FSL item application is represented");
        assert_eq!(
            serde_json::to_value(application_node.resolved_body())
                .expect("typed application body")
                .pointer("/operation/identity")
                .and_then(Value::as_str),
            Some("filament.op.rational.div")
        );
        let roots = [
            application.node_id.clone(),
            guard_occurrence.node_id.clone(),
        ];
        let package = lower(&checked, &roots);
        let application = admitted_occurrence(&checked, &package, &application);
        let guard_occurrence = admitted_occurrence(&checked, &package, &guard_occurrence);
        let guards = [ContractPathGuardV1 {
            occurrence: guard_occurrence.clone(),
            holds,
        }];
        let ContractGuardContextViewV1::Lowered(view) = package
            .guard_context(&application.node_id, &application, &guards)
            .expect("FSL-checked guard admits")
        else {
            panic!("RR-13 application lowers");
        };
        assert_eq!(view.application, application);
        assert_eq!(view.guards.len(), 1);
        assert_eq!(view.guards[0].occurrence, guard_occurrence);
        assert_eq!(view.guards[0].holds, holds);
        assert_eq!(
            view.guards[0].source.node_id,
            view.guards[0].occurrence.node_id
        );
        assert!(
            package
                .source_occurrences(&view.guards[0].expression.node_id)
                .is_some_and(|sources| sources.contains(&view.guards[0].source))
        );
        assert_eq!(
            view.guards[0].source.role,
            CheckedOccurrenceRole::Expression
        );
        assert_eq!(
            view.guards[0].source.ordinal,
            view.guards[0].occurrence.ordinal
        );
    }
    holds_seen.sort_unstable();
    assert_eq!(holds_seen, [false, true, true]);
    assert!(
        guard_polarities.iter().any(|(occurrence, holds)| {
            *holds
                && guard_polarities
                    .iter()
                    .any(|(other_occurrence, other_holds)| {
                        !other_holds && occurrence == other_occurrence
                    })
        }),
        "FSL retains opposite polarity for the same checked guard occurrence"
    );
}
