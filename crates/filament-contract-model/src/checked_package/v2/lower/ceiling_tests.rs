use super::*;
use crate::checked_package::shared::CheckedPackageLimit;
use ix_trace_rs::trace;
use serde_json::json;

fn unbounded_bounds() -> filament_exact::Bounds {
    use filament_exact::{Bounds, Cancel, ValueLimits};

    Bounds::new(
        ValueLimits {
            integer_bits: u64::MAX,
            decimal_digits: u64::MAX,
            scale_expansion: u64::MAX,
            text_input_bytes: u64::MAX,
            text_scalars: u64::MAX,
            normalized_scalars: u64::MAX,
            unit_edges: u64::MAX,
            value_occurrences: u64::MAX,
        },
        Cancel::new(),
    )
}

fn node_id(fill: char) -> serde_json::Value {
    json!({"package": "lowering-test", "path": [fill.to_string()], "ordinal": 0})
}

fn complete_node() -> CompleteContractNodeV2 {
    let node: CheckedSemanticNodeV2 = serde_json::from_value(json!({
        "node_id": node_id('a'),
        "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": "scalar_type",
        "semantic_form": "boolean",
        "semantic_type": node_id('a'),
        "dependencies": [],
        "occurrences": [],
        "body": {"term": "aggregate", "members": []},
    }))
    .expect("typed node");
    CompleteContractNodeV2 {
        semantic_type: node.semantic_type.clone(),
        node,
        node_tag: CheckedNodeTag::ScalarType,
        source_map: Vec::new(),
        dependencies: Vec::new(),
        bounds: Vec::new(),
        claims: Vec::new(),
    }
}

fn retain_graph_indices(package: &mut CheckedPackageV2) {
    package.node_index = super::super::retained_node_index(&package.wire).into();
    let nodes = &package.wire.semantic_graph.nodes;
    let bounds = crate::checked_package::v2::test_unbounded_bounds();
    let storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
    package.structural_keys = super::super::retained_vector(
        super::super::node_index::rebuild_keys(
            nodes.len(),
            |position| &nodes[position].node_id,
            |_, _| unreachable!("fixture graph has only valid node IDs"),
            |_| unreachable!("fixture graph has only valid node IDs"),
            &mut super::super::ReadContext::bounded(&bounds, &storage),
        )
        .expect("fixture structural keys"),
    );
}

/// A complete typed node is byte-charged at the exact canonical boundary.
#[trace("TC-048", "FR-038-AC-95")]
#[test]
fn tc_048_complete_node_measures_exact_canonical_bytes_without_an_identity() {
    let node = complete_node();
    let independent = serde_json::to_value(&node).expect("typed node serializes");
    let bytes = filament_canonical::to_vec(&independent, Limits::new(1 << 20))
        .expect("independent canonical encoding");
    let length = bytes.len() as u64;
    assert_eq!(
        filament_canonical::to_vec(&node, Limits::new(length)).expect("typed encoding"),
        bytes
    );
    assert_eq!(measure_node(&node, length), Ok(length));
    let required = measure_node(&node, length - 1).expect_err("one byte under refuses");
    assert!(required > length - 1 && required <= length);
}

/// Non-byte encoder failures remain typed resource stops with no partial node.
#[trace("TC-048", "FR-038-AC-95")]
#[test]
fn tc_048_non_byte_encoder_failure_reports_one_above_the_limit() {
    struct RefusingWriter;

    impl std::io::Write for RefusingWriter {
        fn write(&mut self, _bytes: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let node = complete_node();
    for ceiling in [1 << 20, u64::MAX] {
        let mut sink = filament_canonical::WriteSink(RefusingWriter);
        let error = filament_canonical::encode(&mut sink, &node, Limits::new(ceiling))
            .expect_err("the complete node encounters the failing writer");
        assert!(matches!(
            &error,
            Error::Sink(error) if error.kind() == std::io::ErrorKind::BrokenPipe
        ));
        assert_eq!(required_bytes(&error, ceiling), ceiling.saturating_add(1));
    }
}

fn package(bytes: u64) -> CheckedPackageV2 {
    let artifact = |identity: &str| json!({"authority": "agent-ix", "identity": identity});
    let source = json!({
        "authority": "agent-ix",
        "identity": "source",
    });
    let node = |fill: char, semantic_type: char, declaration: Option<&str>| {
        let mut node = json!({
            "node_id": node_id(fill),
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "scalar_type",
            "semantic_form": "boolean",
            "semantic_type": node_id(semantic_type),
            "dependencies": [],
            "occurrences": [],
            "body": {"term": "aggregate", "members": []},
        });
        if let Some(name) = declaration {
            node["declaration"] = json!({"qualified_name": [name]});
        }
        node
    };
    let edition = json!({"role": "edition", "definition": artifact("edition")});
    let nodes = json!([
        node('a', 'a', None),
        node('b', 'b', Some(&"x".repeat(20_000))),
        node('c', 'c', None),
        node('d', 'a', None),
    ]);
    let wire: super::super::CheckedPackageWireV2 = serde_json::from_value(json!({
        "contract_version": "filament.checked-package/v2",
        "name": "lowering-test",
        "lock": {
            "sources": [source],
            "edition": edition,
            "profile_selections": [],
            "definition_selections": [],
            "required_features": [],
            "dependency_selections": [],
        },
        "semantic_graph": {"graph_version": "filament.checked-semantic-graph/v2", "nodes": nodes, "operand_rows": vec![Vec::<u64>::new(); nodes.as_array().map_or(0, Vec::len)]},
        "source_map": [],
        "capability_report": [],
        "diagnostics": {"catalog": artifact("diagnostics"), "entries": []},
    }))
    .expect("wire");
    let kinds = vec![CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean); 4];
    let mut package = CheckedPackageV2 {
        use_location_roots: None,
        correlation: Default::default(),
        protocol_requirement_joins: crate::checked_package::v2::retained_vector(Vec::new()),
        schedulability_claim_index: crate::checked_package::v2::retained_vector(Vec::new()),
        body_rows: crate::checked_package::v2::retained_body_rows(&wire),
        slot_positions: crate::checked_package::v2::retained_slot_positions(&wire),
        monitor_plan_index: crate::checked_package::v2::retained_vector(Vec::new()),
        terminal_rows: std::sync::Arc::new(Vec::new()),
        probabilistic_claims: std::sync::Arc::new(Vec::new()),
        timed_model_roots: crate::checked_package::v2::retained_vector(Vec::new()),
        node_index: std::sync::Arc::new(super::super::retained_node_index(&wire)),
        structural_keys: crate::checked_package::v2::retained_vector(Vec::new()),
        slot_view: Default::default(),
        source_index: std::sync::Arc::new(super::super::retained_source_index(&wire)),
        lowering_facts: crate::checked_package::v2::retained_vector(Vec::new()),
        wire: std::sync::Arc::new(wire),
        kinds: std::sync::Arc::new(kinds),
        bytes,
        models: std::sync::Arc::new(Default::default()),
        selected_documents: std::sync::Arc::new(Vec::new()),
        direct_dependencies: Vec::new(),
        closure_index: Default::default(),
        catalog: crate::checked_package::v2::operation_catalog::owned_operation_catalog(),
        admission_binding: Default::default(),
    }
    .retain_original_admission();
    retain_graph_indices(&mut package);
    let index = package
        .resolved_graph()
        .nodes
        .iter()
        .enumerate()
        .map(|(position, node)| (&node.node_id, position))
        .collect();
    package.lowering_facts = super::super::retained_vector(package.scan_lowering_facts(&index));
    package
}

fn profile() -> CompleteLoweringProfileV2 {
    CompleteLoweringProfileV2 {
        reference: super::LoweringProfileRef {
            authority: "filament".into(),
            identity: "complete-v1".into(),
        },
        required_source_selections: Vec::new(),
        supported_tags: BTreeSet::from([CheckedNodeTag::ScalarType]),
        require_bounds: false,
    }
}

#[trace("TC-047", "FR-035-AC-37")]
#[test]
fn bounded_v1_reader_stops_inside_valid_and_malformed_bodies() {
    use super::super::contract_package::{
        ContractDependencies, ContractPackageReadResult, ContractPackageWireV1,
    };
    use crate::CheckedPackageReadLimits;
    use filament_exact::{Cancel, CancelCause, StorageClass};
    use std::sync::{Arc, OnceLock};

    let (source, requested) = shared_closure_package(2, 2);
    let lowered = source
        .lower(
            &requested,
            &profile(),
            &unbounded_bounds(),
            &crate::exact_fixture::storage(),
        )
        .expect("V1 fixture lowers");
    let valid = lowered.package.canonical_bytes().expect("V1 bytes");
    let mut malformed: serde_json::Value = serde_json::from_slice(valid).expect("V1 wire");
    let nodes = malformed["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    let position = nodes.len() - 1;
    nodes[position]["body"]["members"] = json!([{"term": "aggregate", "members": [null]}]);
    let malformed = filament_canonical::to_vec(&malformed, Limits::new(1 << 20))
        .expect("canonical malformed sibling");

    let read = |bytes, bounds: &Bounds, storage: &StorageBudget| {
        ContractPackageWireV1::read_bounded(
            bytes,
            CheckedPackageReadLimits::bounded(),
            &ContractDependencies::new(),
            bounds,
            storage,
        )
    };
    assert!(matches!(
        read(valid, &unbounded_bounds(), &crate::exact_fixture::storage()),
        ContractPackageReadResult::Admitted(_)
    ));
    let ContractPackageReadResult::Refused(refusal) = read(
        &malformed,
        &unbounded_bounds(),
        &crate::exact_fixture::storage(),
    ) else {
        panic!("the uncancelled sibling must refuse during term validation");
    };
    let expected = format!("/semantic_graph/nodes/{position}/body/members/0/members/0");
    assert_eq!(
        refusal.code,
        super::super::CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.primary_path().map(|path| path.as_str()),
        Some(expected.as_str())
    );

    for (bytes, cause, target_walk) in [
        (valid, CancelCause::Requested, position + 1),
        (malformed.as_slice(), CancelCause::Deadline, position + 1),
        (valid, CancelCause::Deadline, 2 * (position + 1)),
    ] {
        BODY_WALKS.with(|walks| walks.set(0));
        let handle = Arc::new(OnceLock::<Cancel>::new());
        let observer = Arc::downgrade(&handle);
        let cancel = Cancel::observing(move || {
            if BODY_WALKS.with(|walks| walks.get()) == target_walk {
                observer.upgrade().unwrap().get().unwrap().cancel(cause);
            }
        });
        handle.set(cancel.clone()).expect("observer handle");
        let bounds = Bounds::new(*unbounded_bounds().limits(), cancel);
        let storage = StorageBudget::new(StorageClass::Workspace, 1 << 28);
        assert!(
            matches!(read(bytes, &bounds, &storage), ContractPackageReadResult::Stopped(Stop::Cancelled { cause: actual }) if actual == cause)
        );
        assert_eq!(BODY_WALKS.with(|walks| walks.get()), target_walk);
        assert_eq!(
            storage.live(),
            0,
            "cancelled admission releases unpublished allocations"
        );
    }

    let authenticate = |bounds: &Bounds, storage: &StorageBudget| {
        ContractPackageWireV1::read_with_source_bounded(
            valid,
            CheckedPackageReadLimits::bounded(),
            &ContractDependencies::new(),
            &source,
            bounds,
            storage,
        )
    };
    // Measure the full authenticated route as well as the strict read.
    let polls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = Arc::clone(&polls);
    let count = Cancel::observing(move || {
        counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    });
    let bounds = Bounds::new(*unbounded_bounds().limits(), count);
    let ContractPackageReadResult::Admitted(admitted) =
        read(valid, &bounds, &crate::exact_fixture::storage())
    else {
        panic!("strict admission must complete before source authentication");
    };
    let after_admission = polls.swap(0, std::sync::atomic::Ordering::Relaxed);
    let wire = admitted.wire();
    let rebuild_storage = crate::exact_fixture::storage();
    super::super::node_index::rebuild_graph_keys(
        &wire.semantic_graph.nodes,
        |_| panic!("strictly admitted keys must rebuild"),
        &mut super::super::ReadContext::bounded(&bounds, &rebuild_storage),
    )
    .expect("output graph keys");
    let rebuild_polls = polls.swap(0, std::sync::atomic::Ordering::Relaxed);
    let key_rebuild_poll = after_admission + source.resolved_graph().nodes.len();
    // Publication follows two visits to each represented row and one accounting visit.
    let publication_poll = key_rebuild_poll
        + rebuild_polls
        + 2 * wire.semantic_graph.nodes.len()
        + wire.feature_accounting.len();
    assert!(matches!(
        authenticate(&bounds, &crate::exact_fixture::storage()),
        Ok(ContractPackageReadResult::Admitted(_))
    ));
    assert_eq!(
        polls.load(std::sync::atomic::Ordering::Relaxed),
        publication_poll + 1
    );
    for target in [key_rebuild_poll, publication_poll] {
        polls.store(0, std::sync::atomic::Ordering::Relaxed);
        let counted = Arc::clone(&polls);
        let handle = Arc::new(OnceLock::<Cancel>::new());
        let observer = Arc::downgrade(&handle);
        let cancel = Cancel::observing(move || {
            if counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == target {
                observer
                    .upgrade()
                    .unwrap()
                    .get()
                    .unwrap()
                    .cancel(CancelCause::Deadline);
            }
        });
        handle.set(cancel.clone()).expect("source observer handle");
        let bounds = Bounds::new(*unbounded_bounds().limits(), cancel);
        let storage = crate::exact_fixture::storage();
        assert!(matches!(
            authenticate(&bounds, &storage),
            Ok(ContractPackageReadResult::Stopped(Stop::Cancelled {
                cause: CancelCause::Deadline
            }))
        ));
        assert_eq!(storage.live(), 0);
    }
}

#[trace("FR-035-AC-1")]
#[test]
fn lowering_returns_caller_cancellation_and_storage_stops() {
    use filament_exact::{
        Bounds, Cancel, CancelCause, PhysicalStop, Stop, StorageBudget, StorageClass, ValueLimits,
    };

    let package = package(u64::MAX);
    let request = requested()[0].clone();
    let cancel = Cancel::new();
    cancel.cancel(CancelCause::Requested);
    let bounds = Bounds::new(
        ValueLimits {
            integer_bits: u64::MAX,
            decimal_digits: u64::MAX,
            scale_expansion: u64::MAX,
            text_input_bytes: u64::MAX,
            text_scalars: u64::MAX,
            normalized_scalars: u64::MAX,
            unit_edges: u64::MAX,
            value_occurrences: u64::MAX,
        },
        cancel,
    );
    assert!(matches!(
        package.lower(
            std::slice::from_ref(&request),
            &profile(),
            &bounds,
            &StorageBudget::new(StorageClass::Workspace, u64::MAX),
        ),
        Err(Stop::Cancelled {
            cause: CancelCause::Requested
        })
    ));

    assert!(matches!(
        package.lower(
            std::slice::from_ref(&request),
            &profile(),
            &unbounded_bounds(),
            &StorageBudget::new(StorageClass::Workspace, 0),
        ),
        Err(Stop::Physical(PhysicalStop::WorkspaceLimit { .. }))
    ));
}

fn shared_closure_package(roots: usize, shared: usize) -> (CheckedPackageV2, Vec<CheckedNodeId>) {
    let mut package = package(u64::MAX);
    let id = |number: usize| {
        json!({
            "package": "lowering-test",
            "path": [format!("node-{number}")],
            "ordinal": 0,
        })
    };
    let nodes = (0..shared + roots)
        .map(|position| {
            let parent = if position == 0 {
                0
            } else if position < shared {
                position - 1
            } else {
                shared - 1
            };
            json!({
                "node_id": id(position),
                "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "scalar_type",
                "semantic_form": "boolean",
                "semantic_type": id(parent),
                "dependencies": [],
                "occurrences": [],
                "body": {"term": "aggregate", "members": []},
            })
        })
        .collect::<Vec<_>>();
    std::sync::Arc::make_mut(&mut package.wire)
        .semantic_graph
        .nodes = serde_json::from_value(json!(nodes)).expect("nodes");
    package.kinds =
        vec![CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean); shared + roots].into();
    retain_graph_indices(&mut package);
    BODY_WALKS.with(|walks| walks.set(0));
    let index = package
        .resolved_graph()
        .nodes
        .iter()
        .enumerate()
        .map(|(position, node)| (&node.node_id, position))
        .collect();
    package.lowering_facts = super::super::retained_vector(package.scan_lowering_facts(&index));
    let requests = (shared..shared + roots)
        .map(|position| serde_json::from_value(id(position)).expect("request"))
        .collect();
    (package, requests)
}

/// Lowering validates no body again: admission's body validations depend on the
/// shared nodes and leaves, not on the number of requested leaves. Each
/// request's read context still charges its full closure.
///
/// Tracing: FR-038-AC-308
#[trace("TC-050", "FR-038-AC-308")]
#[test]
fn shared_closure_body_walks_scale_with_nodes_not_requests() {
    let mut measured = Vec::new();
    for roots in [2, 4, 8] {
        for shared in [4, 8, 16] {
            let (package, requests) = shared_closure_package(roots, shared);
            let admission_walks = BODY_WALKS.with(std::cell::Cell::get);
            let start = std::time::Instant::now();
            let lowered = package
                .lower(
                    &requests,
                    &profile(),
                    &unbounded_bounds(),
                    &filament_exact::StorageBudget::new(
                        filament_exact::StorageClass::Workspace,
                        u64::MAX,
                    ),
                )
                .expect("unbounded test lowering");
            let lower_elapsed_ns = start.elapsed().as_nanos();
            assert_eq!(lowered.records.len(), roots);
            let walks = BODY_WALKS.with(std::cell::Cell::get);
            println!(
                "{}",
                json!({
                    "stage": "after_retained_facts_and_lower",
                    "K": roots,
                    "R": shared,
                    "lowering_fact_scan_body_validations": admission_walks,
                    "additional_lower_body_validations": walks - admission_walks,
                    "lower_elapsed_ns": lower_elapsed_ns.to_string(),
                })
            );
            for (request, batch_record) in requests.iter().zip(&lowered.records) {
                let single = package
                    .lower(
                        std::slice::from_ref(request),
                        &profile(),
                        &unbounded_bounds(),
                        &filament_exact::StorageBudget::new(
                            filament_exact::StorageClass::Workspace,
                            u64::MAX,
                        ),
                    )
                    .expect("unbounded test lowering");
                assert_eq!(batch_record, &single.records[0]);
            }
            measured.push((roots, shared, walks));
        }
    }
    for (roots, shared, walks) in measured {
        assert_eq!(walks, shared + roots, "roots={roots}, shared={shared}");
    }
}

/// Lowering one request costs what its closure reaches, not the size of the
/// graph around it: a leaf over the same shared chain compares about as many
/// node IDs in a graph of a thousand unrelated roots as in a graph of eight.
#[trace("TC-050", "FR-038-AC-308", "FR-038-AC-309")]
#[test]
fn one_request_compares_ids_by_its_closure_not_by_graph_size() {
    let comparisons = |roots: usize| {
        let (package, requests) = shared_closure_package(roots, 8);
        let request = std::slice::from_ref(&requests[0]);
        crate::checked_package::shared::checked_node_comparisons::reset();
        let lowered = package
            .lower(
                request,
                &profile(),
                &unbounded_bounds(),
                &filament_exact::StorageBudget::new(
                    filament_exact::StorageClass::Workspace,
                    u64::MAX,
                ),
            )
            .expect("unbounded test lowering");
        let count = crate::checked_package::shared::checked_node_comparisons::count();
        let [CompleteLoweringRecordV2::Lowered { node }] = &lowered.records[..] else {
            panic!("the leaf lowers: {:?}", lowered.records);
        };
        assert_eq!(
            node.dependencies.len(),
            8,
            "the leaf reaches the shared chain"
        );
        count
    };
    let small = comparisons(8);
    let large = comparisons(1024);
    assert!(
        large < small.saturating_mul(4),
        "one request over 1024 roots compared {large} IDs, over 8 roots {small}"
    );
}

/// Independent record lowering revalidates no body and preserves each request's
/// one-item result.
#[trace("TC-050", "FR-038-AC-309")]
#[test]
fn independently_lowered_records_revalidate_no_body_and_equal_single_requests() {
    let (package, requests) = shared_closure_package(4, 8);
    BODY_WALKS.with(|walks| walks.set(0));
    let records = package
        .lower_independent_records(
            &requests,
            &profile(),
            &unbounded_bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    assert_eq!(records.len(), requests.len());
    assert_eq!(
        BODY_WALKS.with(std::cell::Cell::get),
        0,
        "admission retained body facts"
    );
    for (request, record) in requests.iter().zip(records) {
        let single = package
            .lower(
                std::slice::from_ref(request),
                &profile(),
                &unbounded_bounds(),
                &filament_exact::StorageBudget::new(
                    filament_exact::StorageClass::Workspace,
                    u64::MAX,
                ),
            )
            .expect("unbounded test lowering");
        assert_eq!(record, single.records[0]);
    }
}

/// The grouped package may exceed the retained byte ceiling even when each one-item
/// package fits; independent records keep their separate byte outcomes.
#[trace("TC-048", "FR-038-AC-309")]
#[test]
fn independently_lowered_records_do_not_inherit_a_union_package_byte_failure() {
    let requests = requested();
    let unlimited = package(u64::MAX);
    let single_max = requests
        .iter()
        .map(|request| {
            unlimited
                .lower(
                    std::slice::from_ref(request),
                    &profile(),
                    &unbounded_bounds(),
                    &filament_exact::StorageBudget::new(
                        filament_exact::StorageClass::Workspace,
                        u64::MAX,
                    ),
                )
                .expect("unbounded test lowering")
                .package
                .canonical_bytes()
                .expect("one-item package bytes")
                .len() as u64
        })
        .max()
        .expect("requested items");
    let union_len = unlimited
        .lower(
            &requests,
            &profile(),
            &unbounded_bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering")
        .package
        .canonical_bytes()
        .expect("union package bytes")
        .len() as u64;
    assert!(union_len > single_max);

    let limited = package(single_max);
    let grouped = limited
        .lower(
            &requests,
            &profile(),
            &unbounded_bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    assert!(grouped.records.iter().all(|record| matches!(
        record,
        CompleteLoweringRecordV2::Failed {
            limit_kind: CheckedPackageLimit::Bytes,
            ..
        }
    )));
    let expected = requests
        .iter()
        .map(|request| {
            limited
                .lower(
                    std::slice::from_ref(request),
                    &profile(),
                    &unbounded_bounds(),
                    &filament_exact::StorageBudget::new(
                        filament_exact::StorageClass::Workspace,
                        u64::MAX,
                    ),
                )
                .expect("unbounded test lowering")
                .records
                .into_iter()
                .next()
                .expect("one record")
        })
        .collect::<Vec<_>>();
    let actual = limited
        .lower_independent_records(
            &requests,
            &profile(),
            &unbounded_bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    assert_eq!(actual, expected);
    assert!(
        actual
            .iter()
            .any(|record| matches!(record, CompleteLoweringRecordV2::Lowered { .. }))
    );
}

/// Tracing: FR-038-AC-308
#[trace("TC-050", "FR-038-AC-308")]
#[test]
fn grouped_recursive_shared_closure_keeps_independent_records() {
    let (mut package, requests) = shared_closure_package(3, 4);
    std::sync::Arc::make_mut(&mut package.wire)
        .semantic_graph
        .nodes[0]
        .semantic_type = serde_json::from_value(serde_json::json!({
        "package": "lowering-test",
        "path": ["node-1"],
        "ordinal": 0,
    }))
    .expect("cycle target");
    std::sync::Arc::make_mut(&mut package.wire)
        .semantic_graph
        .nodes[0]
        .recursion_group = Some("shared".into());
    std::sync::Arc::make_mut(&mut package.wire)
        .semantic_graph
        .nodes[1]
        .recursion_group = Some("shared".into());
    let index = package
        .resolved_graph()
        .nodes
        .iter()
        .enumerate()
        .map(|(position, node)| (&node.node_id, position))
        .collect();
    package.lowering_facts = super::super::retained_vector(package.scan_lowering_facts(&index));
    let batch = package
        .lower(
            &requests,
            &profile(),
            &unbounded_bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    assert_eq!(batch.records.len(), 3);
    for (request, record) in requests.iter().zip(&batch.records) {
        let single = package
            .lower(
                std::slice::from_ref(request),
                &profile(),
                &unbounded_bounds(),
                &filament_exact::StorageBudget::new(
                    filament_exact::StorageClass::Workspace,
                    u64::MAX,
                ),
            )
            .expect("unbounded test lowering");
        assert_eq!(record, &single.records[0]);
    }
}

/// A request reaches only what its own edges lead to: a shared node that two
/// leaves type themselves at does not inherit either leaf.
#[trace("TC-050", "FR-038-AC-308")]
#[test]
fn a_request_does_not_inherit_the_nodes_that_reach_it() {
    let (package, leaves) = shared_closure_package(2, 1);
    let shared: CheckedNodeId = serde_json::from_value(json!({
        "package": "lowering-test",
        "path": ["node-0"],
        "ordinal": 0,
    }))
    .expect("shared node");
    let lowered = package
        .lower(
            std::slice::from_ref(&shared),
            &profile(),
            &unbounded_bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    let [CompleteLoweringRecordV2::Lowered { node }] = &lowered.records[..] else {
        panic!("the shared node lowers: {:?}", lowered.records);
    };
    for leaf in &leaves {
        assert!(
            !node.dependencies.contains(leaf),
            "{leaf:?} reaches the shared node but is not reached by it"
        );
    }
    for leaf in &leaves {
        let lowered = package
            .lower(
                std::slice::from_ref(leaf),
                &profile(),
                &unbounded_bounds(),
                &filament_exact::StorageBudget::new(
                    filament_exact::StorageClass::Workspace,
                    u64::MAX,
                ),
            )
            .expect("unbounded test lowering");
        let [CompleteLoweringRecordV2::Lowered { node }] = &lowered.records[..] else {
            panic!("the leaf lowers: {:?}", lowered.records);
        };
        assert_eq!(
            node.dependencies,
            vec![shared.clone()],
            "a leaf reaches the shared node"
        );
    }
}

/// `x`, `y` and `z` of [`package`]: a long node, a short one, and one that
/// reaches a dependency node.
fn requested() -> [CheckedNodeId; 3] {
    ['b', 'c', 'd'].map(|digit| serde_json::from_value(node_id(digit)).expect("structural ID"))
}

fn lowered_ids(records: &[CompleteLoweringRecordV2]) -> Vec<&CheckedNodeId> {
    records
        .iter()
        .filter_map(|record| match record {
            CompleteLoweringRecordV2::Lowered { node } => Some(&node.node.node_id),
            _ => None,
        })
        .collect()
}

/// The emitter's graph input order does not change the canonical package: keyed
/// nodes are ordered by their identities. Request order remains fixed in the
/// accounting records.
#[trace("TC-047", "FR-035-AC-4")]
#[test]
fn tc_047_equivalent_graph_construction_orders_have_one_package_value() {
    let source = package(u64::MAX);
    let selected = profile();
    let result = source
        .lower(
            &requested(),
            &selected,
            &unbounded_bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    let source_maps = super::NodeSourceMaps::new(&source);
    let encode = |nodes: &[CompleteContractNodeV2]| {
        super::super::contract_package::ContractPackageWireV1::from_lowering(
            &source,
            &selected,
            &result.records,
            nodes,
            result.package.dependencies(),
            &source_maps,
            u64::MAX,
        )
        .expect("package encodes")
    };
    let original = result.package.lowered();
    let mut reversed = original.to_vec();
    reversed.reverse();
    assert_ne!(original, reversed, "the graph inputs differ in order");
    let (first, first_bytes) = encode(original);
    let (second, second_bytes) = encode(&reversed);
    assert_eq!(first.wire(), second.wire());
    assert_eq!(first_bytes, second_bytes);
}

/// A lowered package over the ceiling returns nothing of the call: every
/// requested record `failed` for the `bytes` limit with the ceiling as `limit`
/// and a `consumed` above it, no lowered node, no dependency node, no bytes and
/// no id; at the ceiling it lowers. The retained limit is the ceiling `lower`
/// encodes under.
#[trace("TC-048", "FR-038-AC-95")]
#[test]
fn tc_048_a_package_over_the_ceiling_fails_every_record_and_returns_no_package() {
    let whole = package(u64::MAX)
        .lower(
            &requested(),
            &profile(),
            &unbounded_bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    assert_eq!(lowered_ids(&whole.records).len(), 3);
    assert_eq!(whole.package.lowered().len(), 3);
    assert_eq!(whole.package.dependencies().len(), 1, "z reaches a");
    let length = whole.package.canonical_bytes().expect("bytes").len() as u64;

    // The retained limit equal to the package length lowers it.
    let at = package(length)
        .lower(
            &requested(),
            &profile(),
            &unbounded_bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    assert_eq!(at, whole);

    // One byte under: every record `failed` for `bytes`, and no package.
    let under = package(length - 1)
        .lower(
            &requested(),
            &profile(),
            &unbounded_bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    assert_eq!(under.records.len(), 3);
    // The encoder reports the first failed byte charge.
    for (record, request) in under.records.iter().zip(requested()) {
        match record {
            CompleteLoweringRecordV2::Failed {
                node_id,
                limit_kind,
                limit,
                consumed,
            } => {
                assert_eq!(*node_id, request);
                assert_eq!(*limit_kind, CheckedPackageLimit::Bytes);
                assert_eq!(*limit, length - 1);
                assert!(*consumed > length - 1 && *consumed <= length);
            }
            other => panic!("expected a failed record, got {other:?}"),
        }
    }
    assert!(under.package.lowered().is_empty());
    assert!(under.package.dependencies().is_empty());
    assert_eq!(under.package.canonical_bytes(), None);
    assert_eq!(
        under.package.source_package_name(),
        package(u64::MAX).name()
    );
}

/// A node over the ceiling fails only its own record, for `bytes`, and its
/// siblings are the records the same call returns with its request removed.
#[trace("TC-048", "FR-038-AC-95")]
#[test]
fn tc_048_a_node_over_the_ceiling_fails_alone_and_leaves_its_siblings_unchanged() {
    let [x, y, z] = requested();
    // The ceiling the package of `y` and `z` alone needs; `x`'s encoded node, with
    // its long declaration name, is longer.
    let siblings_only = package(u64::MAX)
        .lower(
            &[y.clone(), z.clone()],
            &profile(),
            &unbounded_bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    let siblings_length = siblings_only
        .package
        .canonical_bytes()
        .expect("bytes")
        .len() as u64;
    // `x`'s complete typed node (it is self-typed, so its closure is empty).
    let packaged = package(u64::MAX);
    let reference = packaged
        .lower(
            std::slice::from_ref(&x),
            &profile(),
            &unbounded_bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    let node = match &reference.records[0] {
        CompleteLoweringRecordV2::Lowered { node } => node.as_ref(),
        other => panic!("unlimited reference lowering: {other:?}"),
    };
    // Reserve room for `x`'s failed accounting record in the package. The
    // refused write of `x` is still a run of characters past the limit, not
    // one token byte, so `required` is not `limit + 1`.
    assert!(siblings_length < 10_000);
    let node_length = filament_canonical::to_vec(node, Limits::new(u64::MAX))
        .expect("complete node encodes")
        .len() as u64;
    let ceiling = (10_000..node_length)
        .find(|ceiling| measure_node(node, *ceiling).is_err_and(|required| required >= ceiling + 2))
        .expect("a ceiling inside a string value");
    let result = package(ceiling)
        .lower(
            &[x.clone(), y.clone(), z.clone()],
            &profile(),
            &unbounded_bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    match &result.records[0] {
        CompleteLoweringRecordV2::Failed {
            node_id,
            limit_kind,
            limit,
            consumed,
        } => {
            assert_eq!(*node_id, x);
            assert_eq!(*limit_kind, CheckedPackageLimit::Bytes);
            assert_eq!(*limit, ceiling);
            // `consumed` is the `required` of encoding `x`'s complete node
            // under that ceiling, not an invented `limit + 1`.
            assert_eq!(
                *consumed,
                measure_node(node, ceiling).expect_err("node over limit")
            );
            assert_ne!(*consumed, ceiling + 1);
            assert!(consumed > limit);
        }
        other => panic!("expected `x` failed, got {other:?}"),
    }
    let without = package(ceiling)
        .lower(
            &[y.clone(), z.clone()],
            &profile(),
            &unbounded_bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    assert_eq!(result.records[1..], without.records[..]);
    assert_eq!(lowered_ids(&result.records), [&y, &z]);
    assert_eq!(result.package.lowered(), without.package.lowered());
    assert_eq!(
        result.package.dependencies(),
        without.package.dependencies()
    );
    assert_eq!(without.package, siblings_only.package);
    // The failed `x` record changes this call's accounting and canonical
    // package bytes without changing siblings.
    assert_ne!(
        result.package.canonical_bytes(),
        without.package.canonical_bytes()
    );
}
