// SPDX-License-Identifier: AGPL-3.0-or-later

use filament_canonical::Limits;
use filament_contract_model::{
    encode_checked_package_with_protocol_requirement_occurrences, CheckedArtifactRef,
    CheckedPackage, CheckedPackageBudgetedReadResult as Budgeted, CheckedPackageEvidence,
    CheckedPackageLimit, CheckedPackagePendingOutcome, CheckedPackageReadLimits,
    CheckedPackageReadResult, CheckedPackageRefusalCause as Cause,
    CheckedPackageRefusalCode as Code, CheckedPackageSidecarsRef,
    CheckedPackageSourceCorrespondenceRef, DefinitionCatalog, NativeJoinBudget,
    PackageReadResource, ACCOUNTING_IDENTITY, CHECKED_PACKAGE,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};

fn fixture(name: &str) -> Value {
    let id = json!({"package": name, "path": ["scalar_type", "boolean"], "ordinal": 0});
    let source = json!({"authority": "test", "identity": name});
    json!({
        "accounting_identity": ACCOUNTING_IDENTITY,
        "contract_version": CHECKED_PACKAGE,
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
    })
}

fn bytes(package: &Value) -> Vec<u8> {
    serde_json::to_vec(package).expect("independent canonical fixture")
}

fn read(package: &Value, evidence: &CheckedPackageEvidence) -> CheckedPackageReadResult {
    CheckedPackage::read(
        &bytes(package),
        CheckedPackageReadLimits::bounded(),
        evidence,
    )
}

fn admitted(result: CheckedPackageReadResult) -> Box<CheckedPackage> {
    let CheckedPackageReadResult::Admitted(graph) = result else {
        panic!("expected complete package, got {result:?}");
    };
    graph
}

fn assert_refusal(result: CheckedPackageReadResult, code: Code, cause: Option<Cause>, at: &str) {
    let CheckedPackageReadResult::Refused(refusal) = result else {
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
#[trace("FR-038-AC-687")]
fn codec_writes_the_complete_canonical_package_at_the_exact_byte_limit() {
    let evidence = CheckedPackageEvidence::new();
    let wire = fixture("test/lib");
    let package = admitted(read(&wire, &evidence));
    assert_eq!(package.accounting_identity(), ACCOUNTING_IDENTITY);
    assert_eq!(package.contract_version(), CHECKED_PACKAGE);
    let graph = package.graph().to_owned_wire();
    let sources = CheckedPackageSourceCorrespondenceRef {
        source_map: package.source_map(),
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
    let lock = package.lock();
    let input = bytes(&wire);
    let sufficient = u64::try_from(input.len()).unwrap();
    let write = |lock: &filament_contract_model::CheckedPackageLock, bound| {
        encode_checked_package_with_protocol_requirement_occurrences(
            package.name(),
            lock,
            &graph,
            sources,
            sidecars,
            None,
            None,
            None,
            None,
            None,
            package.capability_report(),
            package.diagnostics(),
            Limits::new(bound),
        )
    };
    assert!(lock.profile_selections.is_empty());
    assert_eq!(write(lock, sufficient).unwrap(), input);
    assert!(write(lock, sufficient - 1).is_err());

    let mut wrong_format = wire.clone();
    wrong_format["contract_version"] = json!("filament.checked-package/v2");
    assert_refusal(
        read(&wrong_format, &evidence),
        Code::UnknownContractVersion,
        None,
        "/contract_version",
    );
}

#[test]
#[trace("FR-038-AC-2", "FR-038-AC-688")]
fn accounting_binding_refuses_malformed_names() {
    let evidence = CheckedPackageEvidence::new();
    let valid = fixture("test/lib");

    let mut failure = valid.clone();
    failure.as_object_mut().unwrap().remove("accounting_identity");
    assert_refusal(
        read(&failure, &evidence),
        Code::MalformedWire,
        Some(Cause::MissingMember),
        "/accounting_identity",
    );
    for malformed in [
        json!(""),
        json!("filament.value.accounting/v9"),
        json!("filament.value.accounting/v1"),
    ] {
        failure["accounting_identity"] = malformed;
        assert_refusal(
            read(&failure, &evidence),
            Code::MalformedWire,
            Some(Cause::InvalidValue),
            "/accounting_identity",
        );
    }
    failure["accounting_identity"] = json!(1);
    assert_refusal(
        read(&failure, &evidence),
        Code::MalformedWire,
        Some(Cause::WrongValueKind),
        "/accounting_identity",
    );

    let mut failure = valid.clone();
    failure["lock"]["profile_selections"] = json!([{
        "role": "execution_accounting",
        "definition": {"authority": "agent-ix", "identity": ACCOUNTING_IDENTITY}
    }]);
    let CheckedPackageReadResult::Refused(refusal) = read(&failure, &evidence) else {
        panic!("the retired selection role must refuse");
    };
    assert_eq!(refusal.code, Code::MalformedWire);
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        "/lock/profile_selections/0/role"
    );

    let mut retired_binding = valid.clone();
    retired_binding["accounting_policy"] = json!(ACCOUNTING_IDENTITY);
    let CheckedPackageReadResult::Refused(refusal) = read(&retired_binding, &evidence) else {
        panic!("the retired accounting_policy member must refuse");
    };
    assert_eq!(refusal.code, Code::MalformedWire);
    assert_eq!(refusal.cause, None);
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        "/accounting_policy"
    );

    for identity in ["filament.value.accounting/v1", ACCOUNTING_IDENTITY] {
        let mut duplicate_identity = valid.clone();
        duplicate_identity["lock"]["definition_selections"] = json!([{
            "authority": "agent-ix",
            "identity": identity
        }]);
        assert_refusal(
            read(&duplicate_identity, &evidence),
            Code::MalformedWire,
            Some(Cause::InvalidValue),
            "/lock/definition_selections/0/identity",
        );
    }

    for (role, identity, path) in [
        (
            "profile",
            "filament.value.accounting/v1",
            "/lock/profile_selections/0/definition/identity",
        ),
        (
            "assurance_profile",
            "filament.value.accounting/v2",
            "/lock/profile_selections/0/definition/identity",
        ),
    ] {
        let mut duplicate_identity = valid.clone();
        duplicate_identity["lock"]["profile_selections"] = json!([{
            "role": role,
            "definition": {"authority": "agent-ix", "identity": identity}
        }]);
        assert_refusal(
            read(&duplicate_identity, &evidence),
            Code::MalformedWire,
            Some(Cause::InvalidValue),
            path,
        );
    }

    let mut duplicate_edition = valid.clone();
    duplicate_edition["lock"]["edition"]["definition"] = json!({
        "authority": "agent-ix",
        "identity": "filament.value.accounting/v1"
    });
    assert_refusal(
        read(&duplicate_edition, &evidence),
        Code::MalformedWire,
        Some(Cause::InvalidValue),
        "/lock/edition/definition/identity",
    );

    let mut ordinary_references = valid.clone();
    ordinary_references["lock"]["edition"]["definition"] = json!({
        "authority": "agent-ix",
        "identity": "filament.language/edition/v1"
    });
    ordinary_references["lock"]["profile_selections"] = json!([
        {
            "role": "profile",
            "definition": {"authority": "agent-ix", "identity": "filament.profile/value/v1"}
        },
        {
            "role": "assurance_profile",
            "definition": {"authority": "agent-ix", "identity": "filament.profile/assurance/v1"}
        }
    ]);
    ordinary_references["lock"]["definition_selections"] = json!([{
        "authority": "agent-ix",
        "identity": "filament.value.complete/v1"
    }]);
    assert!(matches!(
        read(&ordinary_references, &evidence),
        CheckedPackageReadResult::Admitted(_)
    ));
}

#[test]
#[trace("FR-038-AC-688", "FR-038-AC-689")]
fn checked_packages_join_admitted_dependencies_and_keep_the_input_ceiling() {
    let mut evidence = CheckedPackageEvidence::new();
    let dependency = fixture("test/lib");
    let package = admitted(read(&dependency, &evidence));
    evidence
        .insert_dependency_package("test/lib", std::sync::Arc::from(package))
        .unwrap();
    let mut importer = fixture("test/app");
    importer["lock"]["dependency_selections"] = json!([{"identity":"test/lib"}]);
    let input = bytes(&importer);
    let ceiling = u64::try_from(input.len()).unwrap();
    let mut limits = CheckedPackageReadLimits::bounded();
    limits.bytes = ceiling - 1;
    let short = CheckedPackage::read(&input, limits, &evidence);
    let CheckedPackageReadResult::Incomplete(stop) = short else {
        panic!("expected input-byte incomplete, got {short:?}");
    };
    assert_eq!(stop.limit_kind, CheckedPackageLimit::Bytes);
    assert_eq!(stop.limit, ceiling - 1);
    limits.bytes = ceiling;
    assert_eq!(
        admitted(CheckedPackage::read(&input, limits, &evidence))
            .direct_dependencies()
            .len(),
        1
    );
}

#[test]
#[trace("FR-038-AC-496", "FR-038-AC-689")]
fn catalog_budget_covers_association_and_refusal() {
    let definition = CheckedArtifactRef {
        authority: "test".into(),
        identity: "catalog-selection".into(),
    };
    let mut package = fixture("test/lib");
    package["lock"]["definition_selections"] = json!([&definition]);
    let input = bytes(&package);
    let limits = CheckedPackageReadLimits::bounded();
    let evidence = CheckedPackageEvidence::new();
    let mut known = DefinitionCatalog::new();
    known.insert_selection(definition);
    let empty = DefinitionCatalog::new();
    let read = |catalog, budget: &mut NativeJoinBudget| {
        CheckedPackage::read_catalog_with_budget(&input, limits, &evidence, catalog, budget)
    };
    let mut plain = NativeJoinBudget::unlimited();
    assert!(matches!(
        CheckedPackage::read_with_budget(&input, limits, &evidence, &mut plain),
        Budgeted::Admitted(_)
    ));

    let work = plain.consumed().work + 1;
    let storage = plain.read_storage_consumed();
    let mut exact = NativeJoinBudget::new(work, 0).with_read_storage_limit(storage);
    assert!(matches!(read(&known, &mut exact), Budgeted::Admitted(_)));
    assert!(matches!(
        CheckedPackage::read_with_catalog(&input, limits, &evidence, &known),
        CheckedPackageReadResult::Admitted(_)
    ));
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
