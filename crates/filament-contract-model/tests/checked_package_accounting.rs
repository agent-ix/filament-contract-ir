// SPDX-License-Identifier: AGPL-3.0-or-later

use filament_canonical::Limits;
use filament_contract_model::{
    bind_checked_package_v3_lock, encode_checked_package_v2_with_protocol_requirement_occurrences,
    encode_checked_package_v3_with_protocol_requirement_occurrences,
    read_versioned_checked_package_with_catalog_and_budget, CheckedArtifactRef,
    CheckedPackageEvidence, CheckedPackageLimit, CheckedPackagePendingOutcome,
    CheckedPackageReadLimits, CheckedPackageRefusalCause as Cause,
    CheckedPackageRefusalCode as Code, CheckedPackageSidecarsRef,
    CheckedPackageSourceCorrespondenceRef, CheckedPackageV2,
    CheckedPackageV2BudgetedReadResult as Budgeted, CheckedPackageV2ReadResult, DefinitionCatalog,
    NativeJoinBudget, PackageReadResource, CHECKED_PACKAGE_V2, CHECKED_PACKAGE_V3,
    PACKAGE_ACCOUNTING_V1, PACKAGE_ACCOUNTING_V2,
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
#[trace("FR-038-AC-1", "FR-038-AC-4", "FR-038-AC-25", "FR-038-AC-687")]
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
#[trace("FR-038-AC-1", "FR-038-AC-2", "FR-038-AC-687", "FR-038-AC-688")]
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
    legacy["a_unknown"] = json!(true);
    for reader in [CheckedPackageV2::read, CheckedPackageV2::read_versioned] {
        assert_refusal(
            reader(
                &bytes(&legacy),
                CheckedPackageReadLimits::bounded(),
                &evidence,
            ),
            Code::UnknownMember,
            None,
            "/a_unknown",
        );
    }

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
    for member in ["authority", "identity"] {
        let mut failure = successor.clone();
        failure["lock"]["profile_selections"][0]["definition"][member] = json!("");
        assert_refusal(
            read(&failure, &evidence),
            Code::MalformedWire,
            Some(Cause::InvalidValue),
            &format!("/lock/profile_selections/0/definition/{member}"),
        );
    }
    let mut foreign = successor.clone();
    foreign["lock"]["profile_selections"][0]["definition"]["authority"] = json!("test");
    assert_refusal(
        read(&foreign, &evidence),
        Code::InvalidPackage,
        Some(Cause::UnsupportedSelection),
        "/lock/profile_selections/0/definition/authority",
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
#[trace("FR-038-AC-3", "FR-038-AC-31", "FR-038-AC-688", "FR-038-AC-689")]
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

#[test]
#[trace("FR-038-AC-496", "FR-038-AC-689")]
fn versioned_catalog_budget_covers_association_and_refusal() {
    let definition = CheckedArtifactRef {
        authority: "test".into(),
        identity: "catalog-selection".into(),
    };
    let mut package = fixture("test/lib", CHECKED_PACKAGE_V3);
    package["lock"]["definition_selections"] = json!([&definition]);
    let input = bytes(&package);
    let limits = CheckedPackageReadLimits::bounded();
    let evidence = CheckedPackageEvidence::new();
    let mut known = DefinitionCatalog::new();
    known.insert_selection(definition);
    let empty = DefinitionCatalog::new();
    let read = |catalog, budget: &mut NativeJoinBudget| {
        read_versioned_checked_package_with_catalog_and_budget(
            &input, limits, &evidence, catalog, budget,
        )
    };
    let mut plain = NativeJoinBudget::unlimited();
    assert!(matches!(
        CheckedPackageV2::read_versioned_with_budget(&input, limits, &evidence, &mut plain),
        Budgeted::Admitted(_)
    ));

    let work = plain.consumed().work + 1;
    let storage = plain.read_storage_consumed();
    let mut exact = NativeJoinBudget::new(work, 0).with_read_storage_limit(storage);
    assert!(matches!(read(&known, &mut exact), Budgeted::Admitted(_)));
    assert_eq!(exact.last_success_delta().unwrap().work, work);
    assert_eq!(exact.last_success_read_storage_delta(), Some(storage));

    let mut rejected = NativeJoinBudget::unlimited();
    let expected_rejection = read(&empty, &mut rejected);
    assert!(matches!(
        &expected_rejection,
        Budgeted::Refused(refusal)
            if refusal.code == Code::UnknownProfile
                && refusal.cause == Some(Cause::UnsupportedSelection)
                && refusal.loci[0].path.as_ref().unwrap().as_str() == "/lock/definition_selections/0"
    ));
    assert!(rejected.consumed().work > work);
    assert!(rejected.read_storage_consumed() > storage);
    let reject_work = rejected.consumed().work;
    let reject_storage = rejected.read_storage_consumed();
    let mut exact_rejection =
        NativeJoinBudget::new(reject_work, 0).with_read_storage_limit(reject_storage);
    assert_eq!(read(&empty, &mut exact_rejection), expected_rejection);

    for (catalog, work, storage, pending_refusal) in [
        (&known, work, storage, None),
        (
            &empty,
            reject_work,
            reject_storage,
            Some(CheckedPackagePendingOutcome::Refused(Code::UnknownProfile)),
        ),
    ] {
        let mut short_work = NativeJoinBudget::new(work - 1, 0).with_read_storage_limit(u64::MAX);
        assert!(matches!(
            read(catalog, &mut short_work),
            Budgeted::BudgetIncomplete(stop)
                if stop.denied.resource == PackageReadResource::Work
                    && stop.path.as_ref().unwrap().as_str() == "/lock/definition_selections/0"
        ));
        let mut short_storage = NativeJoinBudget::new(work, 0).with_read_storage_limit(storage - 1);
        match read(catalog, &mut short_storage) {
            Budgeted::Exhausted(stop) => {
                assert_eq!(stop.denied.resource, PackageReadResource::ReadStorage);
                assert_eq!(stop.pending, pending_refusal);
            }
            Budgeted::BudgetIncomplete(stop) if pending_refusal.is_none() => {
                assert_eq!(stop.denied.resource, PackageReadResource::ReadStorage);
            }
            other => panic!("expected denied read storage, got {other:?}"),
        }
        for budget in [short_work, short_storage] {
            assert_eq!(budget.last_success_delta(), None);
            assert_eq!(budget.last_success_read_storage_delta(), None);
            assert!(budget.consumed().work <= budget.work_limit());
            assert!(budget.read_storage_consumed() <= budget.read_storage_limit());
        }
    }
    for budget in [rejected, exact_rejection] {
        assert_eq!(budget.last_success_delta(), None);
        assert_eq!(budget.last_success_read_storage_delta(), None);
        assert_eq!(budget.consumed().work, reject_work);
        assert_eq!(budget.read_storage_consumed(), reject_storage);
    }
}
