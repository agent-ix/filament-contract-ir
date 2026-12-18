// SPDX-License-Identifier: AGPL-3.0-or-later

use filament_canonical::Limits;
use filament_contract_model::{
    bind_checked_package_v3_lock, encode_checked_package_v2_with_protocol_requirement_occurrences,
    encode_checked_package_v3_with_protocol_requirement_occurrences, CheckedPackageEvidence,
    CheckedPackageLimit, CheckedPackageReadLimits, CheckedPackageRefusalCause as Cause,
    CheckedPackageRefusalCode as Code, CheckedPackageSidecarsRef,
    CheckedPackageSourceCorrespondenceRef, CheckedPackageV2, CheckedPackageV2ReadResult,
    CHECKED_PACKAGE_V2, CHECKED_PACKAGE_V3, PACKAGE_ACCOUNTING_V1, PACKAGE_ACCOUNTING_V2,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};

fn fixture(name: &str, version: &str) -> Value {
    let id = json!({"package": name, "path": ["scalar_type", "boolean"], "ordinal": 0});
    let source = json!({"authority": "test", "identity": name});
    let mut package = json!({
        "contract_version": version,
        "name": name,
        "lock": {
            "sources": [source],
            "edition": {"role": "edition", "definition": {"authority": "test", "identity": "edition"}},
            "profile_selections": [],
            "definition_selections": [],
            "required_features": [],
            "dependency_selections": []
        },
        "semantic_graph": {
            "graph_version": "filament.checked-semantic-graph/v2",
            "nodes": [{
                "node_id": id,
                "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "scalar_type",
                "semantic_form": "boolean",
                "semantic_type": id,
                "dependencies": [],
                "occurrences": [{"role": "type", "ordinal": 0}],
                "body": {"term": "aggregate", "members": []}
            }],
            "operand_rows": [[]]
        },
        "source_map": [{
            "node_id": id, "role": "type", "ordinal": 0,
            "regions": [{"source": source, "start": 0, "end": 1}]
        }],
        "capability_report": [],
        "diagnostics": {"catalog": {"authority": "test", "identity": "diagnostics"}, "entries": []}
    });
    if version == CHECKED_PACKAGE_V3 {
        package["accounting_policy"] = json!(PACKAGE_ACCOUNTING_V2);
        package["lock"]["profile_selections"] = json!([{
            "role": "execution_accounting",
            "definition": {"authority": "agent-ix", "identity": PACKAGE_ACCOUNTING_V2}
        }]);
    }
    package
}

fn bytes(package: &Value) -> Vec<u8> {
    serde_json::to_vec(package).expect("independent canonical fixture")
}

fn read(package: &Value, evidence: &CheckedPackageEvidence) -> CheckedPackageV2ReadResult {
    CheckedPackageV2::read_versioned(
        &bytes(package),
        CheckedPackageReadLimits::bounded(),
        evidence,
    )
}

fn admitted(result: CheckedPackageV2ReadResult) -> Box<CheckedPackageV2> {
    let CheckedPackageV2ReadResult::Admitted(graph) = result else {
        panic!("expected complete package, got {result:?}");
    };
    graph
}

fn assert_refusal(result: CheckedPackageV2ReadResult, code: Code, cause: Option<Cause>, at: &str) {
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("expected refusal at {at}, got {result:?}");
    };
    assert_eq!(refusal.code, code, "{refusal:?}");
    if let Some(cause) = cause {
        assert_eq!(refusal.cause, Some(cause), "{refusal:?}");
    }
    assert_eq!(
        refusal.loci[0]
            .path
            .as_ref()
            .expect("located refusal")
            .to_string(),
        at,
        "{refusal:?}",
    );
}

#[test]
#[trace("FR-038-AC-1", "FR-038-AC-4", "FR-038-AC-25")]
fn both_codecs_write_their_own_complete_canonical_package() {
    let evidence = CheckedPackageEvidence::new();
    let legacy_wire = fixture("test/lib", CHECKED_PACKAGE_V2);
    let successor_wire = fixture("test/lib", CHECKED_PACKAGE_V3);
    let legacy = admitted(read(&legacy_wire, &evidence));
    let successor = admitted(read(&successor_wire, &evidence));
    assert_eq!(legacy.accounting_policy(), PACKAGE_ACCOUNTING_V1);
    assert_eq!(legacy.contract_version(), CHECKED_PACKAGE_V2);
    assert_eq!(successor.accounting_policy(), PACKAGE_ACCOUNTING_V2);
    assert_eq!(successor.contract_version(), CHECKED_PACKAGE_V3);
    assert_eq!(legacy.name(), successor.name());
    assert_ne!(legacy, successor);
    let graph = legacy.graph().to_owned_wire();
    let sources = CheckedPackageSourceCorrespondenceRef {
        source_map: legacy.source_map(),
        refinement_step_rows: None,
    };
    let sidecars = CheckedPackageSidecarsRef {
        checked_term_data: None,
        temporal_bindings: None,
        temporal_clause_names: None,
        claim_names: None,
        schedulability_claims: None,
        operation_effects: None,
        operation_bodies: None,
    };
    let legacy_bytes = encode_checked_package_v2_with_protocol_requirement_occurrences(
        legacy.name(),
        legacy.lock(),
        &graph,
        sources,
        sidecars,
        None,
        None,
        None,
        None,
        None,
        legacy.capability_report(),
        legacy.diagnostics(),
        Limits::new(u64::MAX),
    )
    .expect("write legacy");
    assert_eq!(legacy_bytes, bytes(&legacy_wire));
    let mut successor_lock = legacy.lock().clone();
    bind_checked_package_v3_lock(&mut successor_lock).expect("bind successor lock");
    bind_checked_package_v3_lock(&mut successor_lock).expect("retain existing binding");
    assert_eq!(&successor_lock, successor.lock());
    let write_successor = |bound| {
        encode_checked_package_v3_with_protocol_requirement_occurrences(
            legacy.name(),
            &successor_lock,
            &graph,
            sources,
            sidecars,
            None,
            None,
            None,
            None,
            None,
            legacy.capability_report(),
            legacy.diagnostics(),
            Limits::new(bound),
        )
    };
    let successor_bytes = bytes(&successor_wire);
    let sufficient = u64::try_from(successor_bytes.len()).unwrap();
    assert_eq!(write_successor(sufficient).unwrap(), successor_bytes);
    assert!(write_successor(sufficient - 1).is_err());
    assert_refusal(
        CheckedPackageV2::read(
            &successor_bytes,
            CheckedPackageReadLimits::bounded(),
            &evidence,
        ),
        Code::UnknownContractVersion,
        None,
        "/contract_version",
    );
}

#[test]
#[trace("FR-038-AC-1", "FR-038-AC-2")]
fn accounting_binding_uses_the_discriminator_and_refuses_bad_bindings() {
    let evidence = CheckedPackageEvidence::new();
    let mut legacy = fixture("test/lib", CHECKED_PACKAGE_V2);
    let successor = fixture("test/lib", CHECKED_PACKAGE_V3);
    legacy["accounting_policy"] = json!(PACKAGE_ACCOUNTING_V2);
    assert_refusal(
        read(&legacy, &evidence),
        Code::UnknownMember,
        None,
        "/accounting_policy",
    );
    legacy.as_object_mut().unwrap().remove("accounting_policy");
    legacy["lock"]["profile_selections"] = successor["lock"]["profile_selections"].clone();
    assert_refusal(
        read(&legacy, &evidence),
        Code::MalformedWire,
        None,
        "/lock/profile_selections/0/role",
    );

    let mut failure = successor.clone();
    failure.as_object_mut().unwrap().remove("accounting_policy");
    assert_refusal(
        read(&failure, &evidence),
        Code::MalformedWire,
        Some(Cause::MissingMember),
        "/accounting_policy",
    );
    failure["accounting_policy"] = json!("filament.value.accounting/v9");
    assert_refusal(
        read(&failure, &evidence),
        Code::InvalidPackage,
        Some(Cause::UnsupportedSelection),
        "/accounting_policy",
    );
    failure["accounting_policy"] = json!(PACKAGE_ACCOUNTING_V1);
    assert_refusal(
        read(&failure, &evidence),
        Code::InvalidPackage,
        Some(Cause::InvalidValue),
        "/accounting_policy",
    );

    let mut failure = successor.clone();
    failure["lock"]["profile_selections"] = json!([]);
    assert_refusal(
        read(&failure, &evidence),
        Code::MalformedWire,
        Some(Cause::MissingMember),
        "/lock/profile_selections",
    );
    let selection = successor["lock"]["profile_selections"][0].clone();
    failure["lock"]["profile_selections"] = json!([selection.clone(), selection]);
    assert_refusal(
        read(&failure, &evidence),
        Code::InvalidPackage,
        Some(Cause::ConflictingDefinition),
        "/lock/profile_selections/1",
    );
    let mut failure = successor;
    failure["lock"]["profile_selections"][0]["definition"]["identity"] =
        json!(PACKAGE_ACCOUNTING_V1);
    assert_refusal(
        read(&failure, &evidence),
        Code::InvalidPackage,
        Some(Cause::ConflictingDefinition),
        "/lock/profile_selections/0/definition/identity",
    );
}

#[test]
#[trace("FR-038-AC-3", "FR-038-AC-31")]
fn package_versions_reject_mixed_dependencies_and_keep_the_input_ceiling() {
    for (importer_version, dependency_version) in [
        (CHECKED_PACKAGE_V3, CHECKED_PACKAGE_V2),
        (CHECKED_PACKAGE_V2, CHECKED_PACKAGE_V3),
    ] {
        let mut evidence = CheckedPackageEvidence::new();
        let dependency = fixture("test/lib", dependency_version);
        let package = admitted(read(&dependency, &evidence));
        evidence
            .insert_dependency_package("test/lib", std::sync::Arc::from(package))
            .unwrap();
        let mut importer = fixture("test/app", importer_version);
        importer["lock"]["dependency_selections"] = json!([{"identity":"test/lib"}]);
        assert_refusal(
            read(&importer, &evidence),
            Code::InvalidPackage,
            Some(Cause::ConflictingDefinition),
            "/lock/dependency_selections/0",
        );
        let mut matched = fixture("test/app", dependency_version);
        matched["lock"]["dependency_selections"] = json!([{"identity":"test/lib"}]);
        assert_eq!(
            admitted(read(&matched, &evidence))
                .direct_dependencies()
                .len(),
            1
        );
    }

    let evidence = CheckedPackageEvidence::new();
    for version in [CHECKED_PACKAGE_V2, CHECKED_PACKAGE_V3] {
        let input = bytes(&fixture("test/lib", version));
        let ceiling = u64::try_from(input.len()).unwrap();
        let mut limits = CheckedPackageReadLimits::bounded();
        limits.bytes = ceiling - 1;
        let short = CheckedPackageV2::read_versioned(&input, limits, &evidence);
        let CheckedPackageV2ReadResult::Incomplete(stop) = short else {
            panic!("expected input-byte incomplete, got {short:?}");
        };
        assert_eq!(stop.limit_kind, CheckedPackageLimit::Bytes);
        assert_eq!(stop.limit, ceiling - 1);
        limits.bytes = ceiling;
        admitted(CheckedPackageV2::read_versioned(&input, limits, &evidence));
    }
}
