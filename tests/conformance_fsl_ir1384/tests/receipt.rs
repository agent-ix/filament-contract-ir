// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! FR-361/TC-471 over a genuine FSL tick-monitor plan root: FSL emits the plan and
//! admits its order and progress authority; IR binds the authority row to the
//! selected closure of the same emission.

use std::{env, fs, path::PathBuf};

use filament_checked::model::temporal::TimeSourceKind;
use filament_contract_model as current_ir;
use filament_contract_model::{
    CheckedMonitorClock, CheckedNodeId, CheckedOccurrence, CheckedOccurrenceRole,
    CheckedPackageDispatchResult, CheckedPackageReadLimits, CheckedPackageV2, CheckedRational,
    NativeJoinLocus, NativeJoinLocusSource, SelectedMonitorAuthorityComponent,
    SelectedMonitorAuthorityErrorCode, SelectedMonitorAuthorityRow, SelectedMonitorClosureRows,
    SelectedMonitorTimeSource, SelectedMonitorTypeClosure, SelectedMonitorTypeClosureBoundedError,
    SelectedMonitorTypeClosureError, SelectedMonitorTypeClosureErrorCode,
};
use filament_exact::{Cancel, Integer, Rational};
use filament_observation::authority::{self, clock, progress, SubjectSelection};
use fsl_analyze::monitor_root::{
    emit_plan_root, AdmittedPlanAuthority, PlanAuthoritySelection, PlanAuthorityValidationCaps,
    PlanRoot, PlanRootRequest,
};
use fsl_foundation::SourceIdentity;
use fsl_replay::spine::SpineLimits;
use fsl_replay::{MonitorTarget, TimingObligationSettings};
use fsl_semantics::library::LibraryName;
use ix_trace_rs::trace;
use serde_json::{json, Value};

#[path = "support/observation.rs"]
mod observation;

const LIMITS: CheckedPackageReadLimits = CheckedPackageReadLimits {
    bytes: 1 << 26,
    nodes: 1_000_000,
    edges: 10_000_000,
    occurrences: 10_000_000,
    diagnostics: 10_000,
};

const CURRENT_LIMITS: current_ir::CheckedPackageReadLimits = current_ir::CheckedPackageReadLimits {
    bytes: 1 << 26,
    nodes: 1_000_000,
    edges: 10_000_000,
    occurrences: 10_000_000,
    diagnostics: 10_000,
};

const FORMULA: &str =
    "always (holds(c.versionNumber = 2) implies eventually[0 ms, 3 ms] holds(c.versionNumber = 3))";

fn ratio(numerator: i64, denominator: i64) -> Rational {
    Rational::from_parts(
        &Integer::from(numerator),
        &Integer::from(denominator),
        &current_ir::exact_fixture::bounds(),
        &current_ir::exact_fixture::storage(),
    )
    .expect("nonzero")
}

fn target() -> MonitorTarget {
    MonitorTarget {
        counter: "counter".to_owned(),
        unit: "us".to_owned(),
        width_bits: 12,
        max_reading_gap: 3600,
        uncertainty: ratio(0, 1),
        max_event_rate: Some(ratio(2, 1000)),
        max_activations: 8,
    }
}

fn domain_document(fsl: &std::path::Path) -> Vec<u8> {
    let mut document: Value = serde_json::from_slice(
        &fs::read(fsl.join("examples/config-version/model.semantic-ir.json"))
            .expect("owner domain package by reference"),
    )
    .expect("domain package JSON");
    let frame = &mut document["types"][1]["operations"][0]["frame"];
    let field = frame["modifies"][0].clone();
    *frame = json!({"modifies": [], "modifies_receiver": [field], "creates": [], "deletes": []});
    document.to_string().into_bytes()
}

fn authored(time_source: &str) -> String {
    format!(
        "language \"ix:native\" edition \"1-draft\";\n\
         profile v = \"filament.value.complete/v1\";\n\
         profile t = \"filament.temporal.timed/v1\";\n\
         profile tc = \"filament.temporal.complete/v1\";\n\
         model M = \"example/config-version\";\n\
         dimension Time;\n\
         unit s : Time = rational(1, 1);\n\
         unit ms : Time = rational(1, 1000) * s;\n\
         unit us : Time = rational(1, 1000000) * s;\n\
         {time_source}\n\
         temporal C using t over (c: M::ConfigVersion) clock \"model-time\" on origin {{ {FORMULA} }}\n"
    )
}

fn root_of(fsl: &std::path::Path, time_source: &str) -> PlanRoot {
    let document = domain_document(fsl);
    let bounds = current_ir::exact_fixture::bounds();
    let storage = current_ir::exact_fixture::storage();
    let packages = fsl_model_intake::package_input([document.as_slice()], &bounds, &storage)
        .expect("the FSL model intake admits the domain package");
    let source = SourceIdentity::new("agent-ix", "monitor-root");
    let name = LibraryName::new("fixture").unwrap();
    let text = authored(time_source);
    emit_plan_root(
        &PlanRootRequest {
            source: &source,
            path: "monitor.native",
            bytes: text.as_bytes(),
            packages: &packages,
            package_name: &name,
            limits: SpineLimits::default(),
            clause: "C",
            target: &target(),
            settings: &TimingObligationSettings::default(),
            bounds: &bounds,
            storage: &storage,
        },
        &Cancel::new(),
    )
    .expect("genuine FSL plan root")
}

#[test]
fn current_ir_reader_admits_exact_fsl_bounded_exec_emission_bytes() {
    let fsl = fsl_dir();
    let document = domain_document(fsl.as_path());
    let root = root_of(
        fsl.as_path(),
        "time M tick M::ConfigVersion::attemptUpdate period 2 ms unit ms;",
    );
    let bytes = root.emission().package().bytes();

    let mut evidence = current_ir::CheckedPackageEvidence::new();
    evidence
        .insert_domain_package_document("example/config-version", document)
        .expect("one owner domain document");
    for feature in [
        "filament.value.complete/v1",
        "filament.temporal.timed/v1",
        "filament.temporal.complete/v1",
    ] {
        evidence.support_feature(feature);
    }

    match read_current(bytes, CURRENT_LIMITS, &evidence) {
        current_ir::CheckedPackageDispatchResult::AdmittedV2(package) => {
            assert_eq!(package.monitor_plans().count(), 1);
        }
        other => panic!("current IR refused FSL track/bounded-exec package bytes: {other:?}"),
    }
}

fn node(key: filament_exact::NodeKey) -> progress::NodeIdentity {
    progress::NodeIdentity::from_key(key, authority::Limits::owner_max()).unwrap()
}

fn decimal(value: &Integer) -> String {
    value
        .to_decimal_text(
            &current_ir::exact_fixture::bounds(),
            &current_ir::exact_fixture::storage(),
        )
        .expect("a tick period renders")
        .as_str()
        .to_owned()
}

fn row(root: &PlanRoot) -> progress::AssociationRow {
    let source = &root
        .checked_unit()
        .package()
        .checker_record()
        .time_sources()[0];
    let claim = root.plan().subject();
    progress::AssociationRow {
        model: source.model.clone(),
        model_node: node(source.model_node.clone()),
        claim: progress::ClaimOccurrence::new(
            node(claim.clause_node().clone()),
            claim.occurrence().origin(),
        ),
        source: match &source.source {
            TimeSourceKind::Dense => progress::TimeSource::Dense,
            TimeSourceKind::Tick { operation, period } => progress::TimeSource::Tick {
                operation: operation.clone(),
                operation_node: node(source.tick_operation_anchor.as_ref().unwrap().clone()),
                period_numerator: decimal(period.numerator()),
                period_denominator: decimal(period.denominator()),
            },
        },
        unit: source.unit.clone(),
        unit_node: node(source.unit_node.clone()),
        time_dimension: node(source.time_dimension.clone()),
        observation_source: observation::source().as_str().to_owned(),
        observation_clock: "clock:monitor-events".to_owned(),
        observation_revision: "1".to_owned(),
    }
}

fn caps() -> PlanAuthorityValidationCaps {
    PlanAuthorityValidationCaps {
        read: LIMITS,
        order: filament_canonical::Limits::new(1 << 20),
    }
}

fn read_current(
    bytes: &[u8],
    limits: CheckedPackageReadLimits,
    evidence: &current_ir::CheckedPackageEvidence,
) -> CheckedPackageDispatchResult {
    let bounds = current_ir::exact_fixture::bounds();
    let storage = current_ir::exact_fixture::storage();
    current_ir::read_checked_package_bounded(bytes, limits, evidence, &bounds, &storage)
}

/// A genuine authority and the independently derived values it must carry.
struct Emitted {
    authority: AdmittedPlanAuthority,
    expected_order: Vec<u8>,
    expected_progress: Vec<u8>,
}

#[derive(Debug)]
enum ProjectError {
    Stopped(filament_exact::Stop),
    AdapterRefusal {
        phase: &'static str,
        source: Box<dyn std::error::Error>,
    },
    Closure(SelectedMonitorTypeClosureBoundedError),
}

fn row_error(phase: &'static str, error: fsl_package_base::NativeRowError) -> ProjectError {
    if let Some(stop) = error.stop() {
        ProjectError::Stopped(stop.clone())
    } else {
        ProjectError::AdapterRefusal {
            phase,
            source: Box::new(error),
        }
    }
}

fn identity_error(error: fsl_package_read::IdentityFileRefusal) -> ProjectError {
    match error {
        fsl_package_read::IdentityFileRefusal::Rows(error) => row_error("identity rows", error),
        other => ProjectError::AdapterRefusal {
            phase: "identity rows",
            source: Box::new(other),
        },
    }
}

fn emit(
    fsl: &std::path::Path,
    time_source: &str,
) -> Result<Emitted, fsl_analyze::monitor_root::PlanAuthorityRefusal> {
    let root = root_of(fsl, time_source);
    let (progress, subject) = observation::admitted(Some(vec![row(&root)]));
    let expected_progress = progress.association_canonical_bytes().unwrap().to_vec();
    let expected_order = root
        .model_step_order(
            caps().order,
            &current_ir::exact_fixture::bounds(),
            &mut current_ir::exact_fixture::storage(),
        )
        .unwrap()
        .bytes()
        .to_vec();
    let source = root.checked_unit().source().identity().clone();
    let claim = root.plan().subject().clone();
    let observation_clock: clock::Selection = observation::clock();
    let observation_source = observation::source();
    let selection_subject: &SubjectSelection = &subject;
    let bounds = current_ir::exact_fixture::bounds();
    let storage = current_ir::exact_fixture::storage();
    let authority = root.admit_authority(
        PlanAuthoritySelection {
            source: &source,
            claim: &claim,
            observation_subject: selection_subject,
            observation_clock: &observation_clock,
            observation_source: &observation_source,
        },
        Some(progress),
        caps(),
        &bounds,
        &storage,
    )?;
    Ok(Emitted {
        authority,
        expected_order,
        expected_progress,
    })
}

/// The IR row a driver builds from FSL's authority, changing no byte or value.
fn ir_row(authority: &AdmittedPlanAuthority) -> SelectedMonitorAuthorityRow<'_> {
    let package = authority.admitted_package();
    let clause = package.monitor_plans().next().unwrap().clause().clone();
    let claim = authority.root().plan().subject();
    SelectedMonitorAuthorityRow::try_new(
        authority.admission_binding(),
        clause,
        CheckedOccurrence {
            role: CheckedOccurrenceRole::Claim,
            ordinal: u64::from(claim.occurrence().origin().ordinal()),
        },
        match authority.checked_tick_period() {
            Some(period) => SelectedMonitorTimeSource::Tick {
                period: period.clone(),
            },
            None => SelectedMonitorTimeSource::Dense,
        },
        authority.admitted_order(),
        authority.progress_context(),
    )
    .expect("a genuine authority builds a row")
}

fn project<'a>(
    authority: &'a AdmittedPlanAuthority,
    package: &'a CheckedPackageV2,
    row: &'a SelectedMonitorAuthorityRow<'a>,
    bounds: &filament_exact::Bounds,
    storage: &filament_exact::StorageBudget,
) -> Result<SelectedMonitorTypeClosure<'a>, ProjectError> {
    let root = authority.root();
    let emission = root.emission();
    let identities = Box::leak(Box::new(
        fsl_package_read::source_read::identity_rows(emission, package, bounds, storage)
            .map_err(identity_error)?,
    ));
    let equality = Box::leak(Box::new(
        fsl_package_read::source_read::equality_witness(emission, package, bounds, storage)
            .map_err(|error| row_error("equality rows", error))?,
    ));
    let prepare = Box::leak(Box::new(
        fsl_package_base::NativeLedger::new(bounds, storage).map_err(ProjectError::Stopped)?,
    ));
    let enums: &'static _ = Vec::leak(
        fsl_package_read::source_read::selected_rows::selected_source_enum_rows(emission, prepare)
            .map_err(|error| row_error("source enum rows", error))?,
    );
    let shapes: &'static _ = Vec::leak(
        fsl_package_read::source_read::selected_rows::selected_ir_model_enum_shape_rows(
            emission, prepare,
        )
        .map_err(|error| row_error("model enum shapes", error))?,
    );
    let collections: &'static _ = Vec::leak(
        emission
            .selected_source_collection_rows()
            .iter()
            .enumerate()
            .map(|(index, collection)| {
                fsl_package_base::selected_source_collection_row_to_ir(
                    collection,
                    bounds,
                    storage,
                    NativeJoinLocus {
                        source: NativeJoinLocusSource::AdapterRow(index),
                        form: "monitor_source_collection_row",
                    },
                )
                .map_err(|error| row_error("source collection rows", error))
            })
            .collect::<Result<Vec<_>, _>>()?,
    );
    package
        .monitor_plans()
        .next()
        .expect("one plan root")
        .project_selected_type_closure_bounded(
            SelectedMonitorClosureRows {
                declarations: identities.declarations(),
                fields: identities.fields(),
                model_tuples: emission.selected_tuple_declaration_rows(),
                source_units: emission.selected_source_unit_rows(),
                model_enum_declarations: emission.selected_model_enum_declaration_rows(),
                model_enum_members: emission.selected_model_enum_member_rows(),
                model_unions: emission.selected_model_union_rows(),
                model_enum_shapes: shapes,
                source_records: identities.source_records(),
                source_tuples: emission.selected_source_tuple_rows(),
                source_unions: identities.source_unions(),
                source_enums: enums,
                source_collections: collections,
                equality_applications: equality.applications(),
                equality_facts: equality.facts(),
                authority: row,
            },
            bounds,
            storage,
        )
        .map_err(ProjectError::Closure)
}

fn project_default<'a>(
    authority: &'a AdmittedPlanAuthority,
    package: &'a CheckedPackageV2,
    row: &'a SelectedMonitorAuthorityRow<'a>,
) -> Result<SelectedMonitorTypeClosure<'a>, ProjectError> {
    let bounds = current_ir::exact_fixture::bounds();
    let storage = current_ir::exact_fixture::storage();
    project(authority, package, row, &bounds, &storage)
}

fn refusal(error: &ProjectError) -> &SelectedMonitorTypeClosureError {
    match error {
        ProjectError::Closure(SelectedMonitorTypeClosureBoundedError::Refused(error)) => error,
        ProjectError::Closure(SelectedMonitorTypeClosureBoundedError::Stopped(stop))
        | ProjectError::Stopped(stop) => {
            panic!("expected an authority refusal, operation stopped: {stop:?}")
        }
        ProjectError::AdapterRefusal { phase, source } => {
            panic!("expected an authority refusal, {phase} adapter refused: {source}")
        }
    }
}

fn code(error: &ProjectError) -> SelectedMonitorAuthorityErrorCode {
    let error = refusal(error);
    match error.code {
        SelectedMonitorTypeClosureErrorCode::Authority(code) => code,
        other => panic!("expected an authority refusal, got {other:?}"),
    }
}

fn fsl_dir() -> PathBuf {
    env::var_os("FILAMENT_SPEC_LANGUAGE_DIR")
        .map(PathBuf::from)
        .expect("the lane reads the owner's domain package from FILAMENT_SPEC_LANGUAGE_DIR")
}

#[trace("TC-471", "FR-361-AC-1", "FR-361-AC-4", "FR-361-AC-6")]
#[test]
fn genuine_fsl_authority_binds_dense_and_tick_emissions() {
    let fsl = fsl_dir();
    let fsl = fsl.as_path();
    for (label, declaration, period) in [
        (
            "tick",
            "time M tick M::ConfigVersion::attemptUpdate period 2 ms unit ms;",
            Some(("2", "1")),
        ),
        ("dense", "time M dense unit ms;", None),
    ] {
        let emitted = emit(fsl, declaration).expect("FSL admits the same-emission authority");
        let authority = &emitted.authority;
        let package = authority.admitted_package();
        let row = ir_row(authority);
        let closure = project_default(authority, package, &row)
            .unwrap_or_else(|error| panic!("{label}: healthy emission binds: {error:?}"));
        let receipt = closure.authority();
        let plan = package.monitor_plans().next().unwrap();
        assert_eq!(receipt.clause(), plan.clause(), "{label}");
        assert_eq!(
            receipt.order_value(),
            emitted.expected_order.as_slice(),
            "{label}"
        );
        assert_eq!(
            receipt.progress_association(),
            emitted.expected_progress.as_slice(),
            "{label}"
        );
        assert_eq!(
            receipt.occurrence(),
            receipt.clock().occurrence(),
            "{label}"
        );
        assert_eq!(
            receipt.occurrence().role,
            CheckedOccurrenceRole::Claim,
            "{label}"
        );
        assert_eq!(receipt.clock().clause(), plan.clause(), "{label}");
        let selected = CheckedOccurrence {
            role: CheckedOccurrenceRole::Claim,
            ordinal: u64::from(
                authority
                    .root()
                    .plan()
                    .subject()
                    .occurrence()
                    .origin()
                    .ordinal(),
            ),
        };
        assert_eq!(
            receipt.occurrence(),
            &selected,
            "{label}: FSL-selected occurrence"
        );
        let bounds = current_ir::exact_fixture::bounds();
        let storage = current_ir::exact_fixture::storage();
        let expected_clock = plan
            .clock_for_claim_bounded(plan.clause(), &selected, &bounds, &storage)
            .unwrap();
        assert_eq!(
            receipt.clock(),
            &expected_clock,
            "{label}: selected admitted clock"
        );
        assert!(
            std::ptr::eq(receipt.order_value(), authority.admitted_order()),
            "{label}: borrowed order"
        );
        assert!(
            std::ptr::eq(receipt.progress_association(), authority.progress_context()),
            "{label}: borrowed association"
        );
        let cloned = package.clone();
        let clone_closure = project_default(authority, &cloned, &row)
            .expect("a clone retains the same admission capability");
        assert_eq!(clone_closure.authority(), receipt, "{label}: clone receipt");
        assert!(
            matches!(
                receipt.clock().clock(),
                CheckedMonitorClock::ModelTime { .. }
            ),
            "{label}"
        );
        assert_eq!(
            authority
                .checked_tick_period()
                .map(|p| (&*p.numerator, &*p.denominator)),
            period
        );

        let no_storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 0);
        assert!(
            matches!(
                project(authority, package, &row, &bounds, &no_storage),
                Err(ProjectError::Stopped(filament_exact::Stop::Physical(
                    filament_exact::PhysicalStop::WorkspaceLimit { .. }
                )))
            ),
            "{label}: storage stop remains distinct"
        );
    }
}

#[trace("TC-471", "FR-361-AC-2", "FR-361-AC-6")]
#[test]
fn mismatched_emissions_refuse_with_typed_authority_errors() {
    let fsl = fsl_dir();
    let fsl = fsl.as_path();
    let emitted = emit(
        fsl,
        "time M tick M::ConfigVersion::attemptUpdate period 2 ms unit ms;",
    )
    .expect("FSL admits the same-emission authority");
    let authority = &emitted.authority;
    let package = authority.admitted_package();
    let plan = package.monitor_plans().next().unwrap();
    let genuine = ir_row(authority);
    let claim = CheckedOccurrence {
        role: CheckedOccurrenceRole::Claim,
        ordinal: u64::from(
            authority
                .root()
                .plan()
                .subject()
                .occurrence()
                .origin()
                .ordinal(),
        ),
    };
    let with =
        |clause: CheckedNodeId, occurrence: CheckedOccurrence, time: SelectedMonitorTimeSource| {
            SelectedMonitorAuthorityRow::try_new(
                authority.admission_binding(),
                clause,
                occurrence,
                time,
                authority.admitted_order(),
                authority.progress_context(),
            )
            .unwrap()
        };
    let tick = |numerator: &str, denominator: &str| SelectedMonitorTimeSource::Tick {
        period: CheckedRational {
            numerator: numerator.into(),
            denominator: denominator.into(),
        },
    };

    // An equal, unreduced period is the same exact period.
    let unreduced = with(plan.clause().clone(), claim.clone(), tick("4", "2"));
    assert!(project_default(authority, package, &unreduced).is_ok());

    // A second admission of the same plan root's bytes is a foreign emission.
    let independent = match read_current(
        authority.root().emission().package().bytes(),
        LIMITS,
        authority.root().emission().evidence(),
    ) {
        CheckedPackageDispatchResult::AdmittedV2(package) => package,
        other => panic!("independent strict read: {other:?}"),
    };
    let error = project_default(authority, &independent, &genuine)
        .expect_err("equal bytes of another admission are foreign");
    assert_eq!(
        code(&error),
        SelectedMonitorAuthorityErrorCode::ForeignEmission
    );
    assert_eq!(
        refusal(&error).at.as_deref(),
        Some(independent.monitor_plans().next().unwrap().node_id())
    );

    let other_clause = with(plan.state().clone(), claim.clone(), tick("2", "1"));
    let error = project_default(authority, package, &other_clause).expect_err("clause");
    assert_eq!(
        code(&error),
        SelectedMonitorAuthorityErrorCode::ClauseMismatch
    );
    assert_eq!(refusal(&error).at.as_deref(), Some(plan.node_id()));

    let absent = CheckedOccurrence {
        role: CheckedOccurrenceRole::Claim,
        ordinal: claim.ordinal + 7,
    };
    let other_occurrence = with(plan.clause().clone(), absent.clone(), tick("2", "1"));
    let error = project_default(authority, package, &other_occurrence).expect_err("ordinal");
    assert_eq!(
        code(&error),
        SelectedMonitorAuthorityErrorCode::OccurrenceMismatch
    );
    assert_eq!(refusal(&error).at.as_deref(), Some(plan.clause()));
    assert_eq!(refusal(&error).occurrence, Some(absent));

    for (label, time) in [
        (
            "dense row against a tick source",
            SelectedMonitorTimeSource::Dense,
        ),
        ("different exact period", tick("3", "1")),
        ("different denominator", tick("2", "3")),
        ("zero denominator", tick("0", "0")),
        ("invalid numerator", tick("not-a-number", "1")),
    ] {
        let wrong = with(plan.clause().clone(), claim.clone(), time);
        let error = project_default(authority, package, &wrong).expect_err(label);
        assert_eq!(
            code(&error),
            SelectedMonitorAuthorityErrorCode::TimeSourceMismatch,
            "{label}"
        );
        assert_eq!(
            refusal(&error).at.as_deref(),
            Some(plan.clause()),
            "{label}"
        );
        assert_eq!(refusal(&error).occurrence, Some(claim.clone()), "{label}");
    }

    // The foreign check precedes the clause check.
    let foreign_and_wrong = with(plan.state().clone(), claim.clone(), tick("2", "1"));
    let error = project_default(authority, &independent, &foreign_and_wrong).unwrap_err();
    assert_eq!(
        code(&error),
        SelectedMonitorAuthorityErrorCode::ForeignEmission
    );

    // The dense emission's authority refuses the tick emission's package.
    let dense = emit(fsl, "time M dense unit ms;").expect("FSL admits dense authority");
    let dense_row = ir_row(&dense.authority);
    let error = project_default(authority, package, &dense_row).unwrap_err();
    assert_eq!(
        code(&error),
        SelectedMonitorAuthorityErrorCode::ForeignEmission
    );

    // try_new refuses, in order, a non-claim role, an empty order and an empty association.
    let build = |role, order: &[u8], progress: &[u8]| {
        SelectedMonitorAuthorityRow::try_new(
            authority.admission_binding(),
            plan.clause().clone(),
            CheckedOccurrence { role, ordinal: 0 },
            SelectedMonitorTimeSource::Dense,
            order,
            progress,
        )
        .expect_err("refused row")
        .component
    };
    assert_eq!(
        build(CheckedOccurrenceRole::Expression, b"", b""),
        SelectedMonitorAuthorityComponent::Occurrence
    );
    assert_eq!(
        build(CheckedOccurrenceRole::Claim, b"", b""),
        SelectedMonitorAuthorityComponent::OrderValue
    );
    assert_eq!(
        build(CheckedOccurrenceRole::Claim, b"o", b""),
        SelectedMonitorAuthorityComponent::ProgressAssociation
    );
}

#[trace("TC-471", "FR-361-AC-4")]
#[test]
fn genuine_authority_leases_a_large_clause_and_its_refusal_diagnostic() {
    let emitted = emit(
        fsl_dir().as_path(),
        "time M tick M::ConfigVersion::attemptUpdate period 2 ms unit ms;",
    )
    .expect("FSL admits the same-emission authority");
    let authority = &emitted.authority;
    let package = authority.admitted_package();
    let plan = package.monitor_plans().next().unwrap();
    let mut clause = plan.clause().clone();
    let prefix = "selected-fsl-clause".repeat(2048);
    clause
        .path
        .push(filament_contract_model::CheckedNodePathSegment::Name(
            prefix.clone().into(),
        ));
    let claim = authority.root().plan().subject();
    let row = SelectedMonitorAuthorityRow::try_new(
        authority.admission_binding(),
        clause,
        CheckedOccurrence {
            role: CheckedOccurrenceRole::Claim,
            ordinal: u64::from(claim.occurrence().origin().ordinal()),
        },
        SelectedMonitorTimeSource::Tick {
            period: authority.checked_tick_period().unwrap().clone(),
        },
        authority.admitted_order(),
        authority.progress_context(),
    )
    .unwrap();
    let full = project_default(authority, package, &row).unwrap_err();
    assert_eq!(
        code(&full),
        SelectedMonitorAuthorityErrorCode::ClauseMismatch
    );
    assert_eq!(refusal(&full).at.as_deref(), Some(plan.node_id()));
}
