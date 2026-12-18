// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Structural V2 node identities: the reader retains authored positions,
//! rejects duplicates, and does not derive identifiers from node bodies.
//! The published multi-package and graph-order vectors run in conformance_fspec.

use crate::support::checked_package::{
    canonical, evidence_for, evidence_with_document, family_model_document, index_fixture_node_ids,
    reassign_node_id, settle, structural_id, v2_all_families, v2_nominal, v2_reference_chain,
};
use filament_contract_model::{
    CheckedFieldReadForm, CheckedMemberType, CheckedNodeId, CheckedOperationMember,
    CheckedPackageEvidence, CheckedPackageLimit, CheckedPackageReadLimits,
    CheckedPackageRefusalCause, CheckedPackageRefusalCode, CheckedPackageV2ReadResult, CheckedTerm,
    ContractBodyRefusalV1, ContractFeatureRecordV1,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};

fn local_package() -> Value {
    let mut package = v2_all_families();
    let node = package["semantic_graph"]["nodes"][0].clone();
    let id = node["node_id"].clone();
    package["semantic_graph"]["nodes"] = json!([node]);
    package["source_map"] = json!(package["source_map"]
        .as_array()
        .expect("source map")
        .iter()
        .filter(|entry| entry["node_id"] == id)
        .cloned()
        .collect::<Vec<_>>());
    crate::support::checked_package::refresh_temporal_bindings(&mut package);
    crate::support::checked_package::rebuild_use_locations(&mut package);
    package
}

fn read(package: &Value) -> CheckedPackageV2ReadResult {
    crate::read_and_account(
        &canonical(package),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(package),
    )
}

fn read_with_work(package: &Value, work: u64) -> CheckedPackageV2ReadResult {
    let mut limits = CheckedPackageReadLimits::bounded();
    limits.work = work;
    crate::read_and_account(&canonical(package), limits, &evidence_for(package))
}

fn minimum_work(package: &Value) -> u64 {
    let mut low = 0_u64;
    let mut high = CheckedPackageReadLimits::bounded().work;
    assert!(matches!(
        read_with_work(package, high),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        match read_with_work(package, mid) {
            CheckedPackageV2ReadResult::Admitted(_) => high = mid,
            CheckedPackageV2ReadResult::Incomplete(incomplete)
                if incomplete.limit_kind == CheckedPackageLimit::Work =>
            {
                low = mid
            }
            other => panic!("unexpected work result at {mid}: {other:?}"),
        }
    }
    high
}

struct ChainCounter;
impl crate::fspec_read_proof::Counter for ChainCounter {
    fn measure(read: impl FnOnce()) -> u64 {
        crate::measure_fspec_read_requests(read)
    }
}

fn chain_read(
    bytes: &[u8],
    evidence: &CheckedPackageEvidence,
    nodes: u64,
    work: u64,
) -> crate::fspec_read_proof::Observation {
    let limits = CheckedPackageReadLimits {
        bytes: 1 << 36,
        nodes: nodes * 2,
        edges: nodes * 16,
        occurrences: nodes * 16,
        diagnostics: 1 << 20,
        work,
    };
    crate::fspec_read_proof::measure_at::<ChainCounter>(bytes, evidence, limits, work, u64::MAX)
}

#[cfg(feature = "test-support")]
#[derive(Clone, Copy, Debug, Default)]
struct ChainWork {
    admitted: u128,
    graph: u128,
    last_work: Option<filament_contract_model::NativeBudgetEvent>,
    first_denied: Option<filament_contract_model::NativeBudgetEvent>,
}

#[cfg(feature = "test-support")]
thread_local! {
    static CHAIN_WORK: std::cell::Cell<ChainWork> = const { std::cell::Cell::new(ChainWork {
        admitted: 0, graph: 0, last_work: None, first_denied: None,
    }) };
}

#[cfg(feature = "test-support")]
fn record_chain_work(event: filament_contract_model::NativeBudgetEvent) {
    use filament_contract_model::{NativeBudgetResource, NativeJoinLocusSource, PackageReadStage};
    CHAIN_WORK.with(|slot| {
        let mut work = slot.get();
        if !event.admitted && work.first_denied.is_none() {
            work.first_denied = Some(event);
        }
        if event.resource == NativeBudgetResource::Work {
            work.last_work = Some(event);
            if event.admitted {
                work.admitted += event.amount;
                // Consuming-use lookups search the retained keys and are paid at the
                // graph site under form `use_locations`; FR-038-AC-149 prices graph
                // member, reference, body-term and owner-join visits, which stay affine.
                if event.locus.is_some_and(|locus| {
                    locus.form != "use_locations"
                        && matches!(
                            locus.source,
                            NativeJoinLocusSource::PackageRead(PackageReadStage::Graph, _)
                        )
                }) {
                    work.graph += event.amount;
                }
            }
        }
        slot.set(work);
    });
}

#[cfg(feature = "test-support")]
fn recorded_chain_read(
    bytes: &[u8],
    evidence: &CheckedPackageEvidence,
    nodes: u64,
    work: u64,
) -> (crate::fspec_read_proof::Observation, ChainWork) {
    let previous = CHAIN_WORK.replace(ChainWork::default());
    let observed = filament_contract_model::with_native_budget_observer(record_chain_work, || {
        chain_read(bytes, evidence, nodes, work)
    });
    let paid = CHAIN_WORK.replace(previous);
    assert_eq!(paid.admitted, u128::from(observed.budget.consumed().work));
    (observed, paid)
}

fn index_of(package: &Value, tag: &str, form: &str) -> usize {
    package["semantic_graph"]["nodes"]
        .as_array()
        .expect("graph nodes")
        .iter()
        .position(|node| node["node_tag"] == tag && node["semantic_form"] == form)
        .unwrap_or_else(|| panic!("missing {tag}/{form}"))
}

fn append_shape(package: &mut Value, tag: &str, form: &str, mut node: Value) -> usize {
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("graph nodes")
        .len();
    let id = structural_id(
        package["name"].as_str().expect("package name"),
        vec![json!("derived-shape"), json!(form)],
        0,
    );
    node["node_id"] = id.clone();
    node["node_tag"] = json!(tag);
    node["semantic_form"] = json!(form);
    if tag == "scalar_type" || tag == "composite_type" {
        node["semantic_type"] = id.clone();
    }
    let mut source = package["source_map"][0].clone();
    source["node_id"] = id;
    source["role"] = node["occurrences"][0]["role"].clone();
    source["ordinal"] = node["occurrences"][0]["ordinal"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("graph nodes")
        .push(node);
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(source);
    position
}

fn append_authored(package: &mut Value, node: Value) -> usize {
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("graph nodes")
        .len();
    let mut source = package["source_map"][0].clone();
    source["node_id"] = node["node_id"].clone();
    source["role"] = node["occurrences"][0]["role"].clone();
    source["ordinal"] = node["occurrences"][0]["ordinal"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("graph nodes")
        .push(node);
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(source);
    position
}

fn all_ten_shapes() -> (Value, Vec<(&'static str, usize)>) {
    let mut package = v2_all_families();
    let selected = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("graph nodes")
        .iter()
        .filter(|node| {
            matches!(
                (node["node_tag"].as_str(), node["semantic_form"].as_str()),
                (Some("scalar_type"), Some("boolean" | "integer"))
                    | (Some("composite_type"), Some("option"))
                    | (Some("bounded_domain"), Some("integer_range"))
                    | (Some("model"), Some("object_type" | "model_root"))
            )
        })
        .cloned()
        .collect::<Vec<_>>();
    let selected_ids = selected
        .iter()
        .map(|node| node["node_id"].clone())
        .collect::<Vec<_>>();
    package["semantic_graph"]["nodes"] = json!(selected);
    package["source_map"] = json!(package["source_map"]
        .as_array()
        .expect("source map")
        .iter()
        .filter(|entry| selected_ids.contains(&entry["node_id"]))
        .cloned()
        .collect::<Vec<_>>());
    let boolean = package["semantic_graph"]["nodes"][index_of(&package, "scalar_type", "boolean")]
        ["node_id"]
        .clone();
    let integer = package["semantic_graph"]["nodes"][index_of(&package, "scalar_type", "integer")]
        ["node_id"]
        .clone();
    let object = package["semantic_graph"]["nodes"][index_of(&package, "model", "object_type")]
        ["node_id"]
        .clone();
    let mut positions = vec![
        ("boolean", index_of(&package, "scalar_type", "boolean")),
        ("integer", index_of(&package, "scalar_type", "integer")),
        ("option", index_of(&package, "composite_type", "option")),
        (
            "integer_range",
            index_of(&package, "bounded_domain", "integer_range"),
        ),
    ];
    let template =
        package["semantic_graph"]["nodes"][index_of(&package, "composite_type", "option")].clone();
    for form in ["reference", "set", "bag", "sequence", "ordered_set"] {
        let mut node = template.clone();
        node["body"]["members"][0]["target"] = if form == "reference" {
            object.clone()
        } else {
            boolean.clone()
        };
        let position = append_shape(&mut package, "composite_type", form, node);
        positions.push((form, position));
    }
    let mut bounds = package["semantic_graph"]["nodes"]
        [index_of(&package, "bounded_domain", "integer_range")]
    .clone();
    bounds["semantic_type"] = package["semantic_graph"]["nodes"]
        [index_of(&package, "composite_type", "set")]["node_id"]
        .clone();
    bounds["body"]["members"][0]["value"]["value"] = json!("0");
    bounds["body"]["members"][1]["value"]["value"] = json!("3");
    bounds["body"]["members"][0]["value"]["type"] = integer.clone();
    bounds["body"]["members"][1]["value"]["type"] = integer;
    let position = append_shape(&mut package, "bounded_domain", "collection_bounds", bounds);
    positions.push(("collection_bounds", position));
    settle(&mut package);
    (package, positions)
}

#[trace("TC-226", "FR-038-AC-134")]
#[test]
fn full_in_repo_family_inventory_admits_and_retains_authored_ids() {
    let (chain_bytes, _) = v2_reference_chain(2);
    let chain: Value = serde_json::from_slice(&chain_bytes).expect("reference-chain JSON");
    for (label, package) in [
        ("all families", v2_all_families()),
        ("nominal", v2_nominal()),
        ("reference chain", chain),
    ] {
        let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package) else {
            panic!("{label} fixture must admit: {:?}", read(&package));
        };
        let published = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("fixture nodes");
        assert_eq!(admitted.graph().node_count(), published.len(), "{label}");
        for (position, (node, wire)) in admitted.graph().nodes().zip(published).enumerate() {
            let node = node.to_owned_wire();
            assert_eq!(
                serde_json::to_value(&node.node_id).expect("node id"),
                wire["node_id"],
                "{label}: node {position}"
            );
            assert_eq!(
                serde_json::to_value(&node.owner).expect("owner"),
                wire["owner"],
                "{label}: node {position}"
            );
            assert_eq!(
                serde_json::to_value(&node.body).expect("body"),
                wire["body"],
                "{label}: node {position}"
            );
        }
    }
}

#[trace("TC-226", "FR-038-AC-134")]
#[test]
fn broken_structural_reference_refuses_without_a_placeholder_key() {
    let (mut package, _) = all_ten_shapes();
    let position = index_of(&package, "composite_type", "set");
    let missing = structural_id("test/families", vec![json!("Missing")], 0);
    package["semantic_graph"]["nodes"][position]["body"]["members"][0]["target"] = missing;
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("unresolved structural target must refuse");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        "{refusal:?}"
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!(
            "/semantic_graph/nodes/{position}/body/members/0/target"
        )),
        "{refusal:?}"
    );
}

fn assert_derived_refusal(package: &Value, position: usize) {
    let CheckedPackageV2ReadResult::Refused(refusal) = read(package) else {
        panic!("derived shape at node {position} must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidDerivedShape)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{position}/node_id"))
    );
    assert_eq!(
        refusal.locus,
        Some(
            serde_json::from_value(package["semantic_graph"]["nodes"][position]["node_id"].clone())
                .expect("authored structural locus")
        )
    );
}

#[trace("TC-226", "FR-038-AC-124", "FR-038-AC-125")]
#[test]
fn ten_derived_shapes_admit_with_structural_ids_and_refuse_wrong_types() {
    let (package, positions) = all_ten_shapes();
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "ten valid shapes: {:?}",
        read(&package)
    );
    let boolean = package["semantic_graph"]["nodes"][index_of(&package, "scalar_type", "boolean")]
        ["node_id"]
        .clone();
    let integer = package["semantic_graph"]["nodes"][index_of(&package, "scalar_type", "integer")]
        ["node_id"]
        .clone();
    for (form, position) in positions {
        let mut wrong = package.clone();
        let node = &mut wrong["semantic_graph"]["nodes"][position];
        if form == "integer_range" || form == "collection_bounds" || form == "integer" {
            node["semantic_type"] = boolean.clone();
        } else {
            node["semantic_type"] = integer.clone();
        }
        assert_derived_refusal(&wrong, position);
    }
    for form in ["integer_range", "collection_bounds"] {
        let position = index_of(&package, "bounded_domain", form);
        let mut wrong = package.clone();
        wrong["semantic_graph"]["nodes"][position]["body"]["members"][0]["value"]["type"] =
            boolean.clone();
        assert_derived_refusal(&wrong, position);
    }
}

#[trace("TC-226", "FR-038-AC-124")]
#[test]
fn ten_derived_shapes_refuse_open_or_malformed_bodies_at_their_nodes() {
    let (package, positions) = all_ten_shapes();
    let boolean = package["semantic_graph"]["nodes"][index_of(&package, "scalar_type", "boolean")]
        ["node_id"]
        .clone();
    for (form, position) in positions {
        let mut missing = package.clone();
        let members = missing["semantic_graph"]["nodes"][position]["body"]["members"]
            .as_array_mut()
            .expect("aggregate members");
        if matches!(form, "boolean" | "integer") {
            members.push(json!({"term":"reference","target":boolean}));
        } else {
            members.pop();
        }
        assert_derived_refusal(&missing, position);
    }

    for form in [
        "option",
        "reference",
        "set",
        "bag",
        "sequence",
        "ordered_set",
    ] {
        let position = index_of(&package, "composite_type", form);
        let mut extra = package.clone();
        let member = extra["semantic_graph"]["nodes"][position]["body"]["members"][0].clone();
        extra["semantic_graph"]["nodes"][position]["body"]["members"]
            .as_array_mut()
            .expect("reference member")
            .push(member);
        assert_derived_refusal(&extra, position);

        let mut wrong_term = package.clone();
        wrong_term["semantic_graph"]["nodes"][position]["body"]["members"][0] = json!({
            "term":"literal", "type":boolean, "value_kind":"boolean", "value":true
        });
        assert_derived_refusal(&wrong_term, position);
    }

    for form in ["integer_range", "collection_bounds"] {
        let position = index_of(&package, "bounded_domain", form);
        let mut reversed = package.clone();
        reversed["semantic_graph"]["nodes"][position]["body"]["members"]
            .as_array_mut()
            .expect("bounds members")
            .swap(0, 1);
        assert_derived_refusal(&reversed, position);

        let mut extra = package.clone();
        let member = extra["semantic_graph"]["nodes"][position]["body"]["members"][1].clone();
        extra["semantic_graph"]["nodes"][position]["body"]["members"]
            .as_array_mut()
            .expect("bounds members")
            .push(member);
        assert_derived_refusal(&extra, position);

        for malformed in ["01", "+1", "-0", "1.0", "one"] {
            let mut changed = package.clone();
            changed["semantic_graph"]["nodes"][position]["body"]["members"][0]["value"]["value"] =
                json!(malformed);
            assert_derived_refusal(&changed, position);
        }
    }
}

#[trace("TC-226", "FR-038-AC-128")]
#[test]
fn integer_range_extreme_bound_text_is_retained_without_rounding() {
    let (mut package, _) = all_ten_shapes();
    let position = index_of(&package, "bounded_domain", "integer_range");
    for (min, max) in [
        ("0", "0"),
        (
            "-170141183460469231731687303715884105728",
            "170141183460469231731687303715884105727",
        ),
        (
            "-170141183460469231731687303715884105729",
            "170141183460469231731687303715884105728",
        ),
        ("-5", "7"),
    ] {
        package["semantic_graph"]["nodes"][position]["body"]["members"][0]["value"]["value"] =
            json!(min);
        package["semantic_graph"]["nodes"][position]["body"]["members"][1]["value"]["value"] =
            json!(max);
        let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package) else {
            panic!("canonical decimal endpoints {min}..{max} must admit");
        };
        let retained = serde_json::to_value(
            &admitted
                .graph()
                .node(position)
                .expect("graph position exists")
                .to_owned_wire()
                .body,
        )
        .expect("typed body serialization");
        assert_eq!(retained["members"][0]["value"]["value"], min);
        assert_eq!(retained["members"][1]["value"]["value"], max);
    }
}

#[trace("TC-226", "FR-038-AC-128")]
#[test]
fn declared_record_field_joins_the_exact_integer_range_members() {
    let (mut package, _) = all_ten_shapes();
    let range = index_of(&package, "bounded_domain", "integer_range");
    let range_id = package["semantic_graph"]["nodes"][range]["node_id"].clone();
    let source = package["lock"]["sources"][0].clone();
    let name = package["name"].as_str().expect("package name").to_owned();
    let record_id = structural_id(&name, vec![json!("CountRecord")], 0);
    let mut record = package["semantic_graph"]["nodes"][0].clone();
    record["node_id"] = record_id.clone();
    record["node_tag"] = json!("composite_type");
    record["semantic_form"] = json!("record");
    record["semantic_type"] = record_id;
    record["dependencies"] = json!([range_id]);
    record["occurrences"] = json!([{"role":"declaration","ordinal":0}]);
    record["declaration"] = json!({"qualified_name":["CountRecord"]});
    record["owner"] =
        json!({"kind":"source","authority":source["authority"],"identity":source["identity"]});
    record["body"] = json!({"term":"aggregate","members":[
        {"term":"binding","name":"count","value":{"term":"reference","target":range_id}}
    ]});
    let record_position = append_authored(&mut package, record);
    for (min, max) in [
        ("0", "0"),
        (
            "-170141183460469231731687303715884105728",
            "170141183460469231731687303715884105727",
        ),
        (
            "-170141183460469231731687303715884105729",
            "170141183460469231731687303715884105728",
        ),
    ] {
        package["semantic_graph"]["nodes"][range]["body"]["members"][0]["value"]["value"] =
            json!(min);
        package["semantic_graph"]["nodes"][range]["body"]["members"][1]["value"]["value"] =
            json!(max);
        let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package) else {
            panic!(
                "declared count field at {min}..{max} must admit: {:?}",
                read(&package)
            );
        };
        let retained_range = serde_json::to_value(
            &admitted
                .graph()
                .node(range)
                .expect("graph position exists")
                .to_owned_wire()
                .body,
        )
        .expect("range body");
        assert_eq!(retained_range["members"][0]["value"]["value"], min);
        assert_eq!(retained_range["members"][1]["value"]["value"], max);
        let retained_record = serde_json::to_value(
            &admitted
                .graph()
                .node(record_position)
                .expect("graph position exists")
                .to_owned_wire()
                .body,
        )
        .expect("record body");
        assert_eq!(
            retained_record["members"][0]["value"]["target"],
            package["semantic_graph"]["nodes"][range]["node_id"]
        );
    }
}

#[trace("TC-226", "FR-038-AC-128")]
#[test]
fn selected_model_field_range_joins_exact_body_members() {
    let (mut package, _) = all_ten_shapes();
    let range = index_of(&package, "bounded_domain", "integer_range");
    let object = index_of(&package, "model", "object_type");
    let range_id = package["semantic_graph"]["nodes"][range]["node_id"].clone();
    let object_id = package["semantic_graph"]["nodes"][object]["node_id"].clone();
    let reference = index_of(&package, "composite_type", "reference");
    let reference_id = package["semantic_graph"]["nodes"][reference]["node_id"].clone();
    let typed_object: CheckedNodeId =
        serde_json::from_value(object_id.clone()).expect("Account id");
    let mut document = family_model_document();
    let identity = "test/families";
    let count = "ix://test/families/Count";
    document["constructs"]
        .as_array_mut()
        .expect("model constructs")
        .push(json!({
            "kind":{"module":identity,"name":"count"},
            "construct":{"meaning":"filament.meaning.model.value-type/v1"}
        }));
    document["types"][0]["fields"]
        .as_array_mut()
        .expect("Account fields")
        .push(json!({
            "identity":"ix://test/families/Account/count", "name":"count", "typeRef":count,
            "presence":"required", "nullable":false, "defaultKind":"none",
            "multiplicity":{"lower":1,"upper":1,"ordered":false,"unique":true}
        }));
    document["types"]
        .as_array_mut()
        .expect("model types")
        .push(json!({
            "identity":count,"displayName":"Count",
            "kind":{"module":identity,"name":"count"},
            "roles":[],"extensions":[],"unknownPolicy":"reject","scalar":"integer",
            "constraints":[
                {"keyword":"min","operands":{"value":"0"}},
                {"keyword":"max","operands":{"value":"0"}}
            ]
        }));

    let mut deref = package["semantic_graph"]["nodes"][0].clone();
    deref["node_id"] = structural_id(identity, vec![json!("expression"), json!("count-deref")], 0);
    deref["node_tag"] = json!("expression");
    deref["semantic_form"] = json!("deref");
    deref["semantic_type"] = object_id.clone();
    deref["dependencies"] = json!([reference_id]);
    deref["occurrences"] = json!([{"role":"expression", "ordinal":0}]);
    deref["body"] = json!({
        "term":"application", "operator":"deref",
        "operation":{"identity":"filament.op.model.deref","laws":[],"mode":null,
            "member":null,"leaves":[]},
        "result_type":object_id,
        "arguments":[{"term":"reference","target":reference_id}]
    });
    let deref_id = deref["node_id"].clone();
    append_authored(&mut package, deref);

    let mut query = package["semantic_graph"]["nodes"][0].clone();
    query["node_id"] = structural_id(identity, vec![json!("expression"), json!("count-query")], 0);
    query["node_tag"] = json!("expression");
    query["semantic_form"] = json!("query");
    query["semantic_type"] = range_id.clone();
    query["dependencies"] = json!([deref_id]);
    query["body"] = json!({
        "term":"application", "operator":"query",
        "operation":{"identity":"filament.op.record.project","laws":[],"mode":null,
            "member":{"kind":"field","declaration":object_id,"name":"count",
                "read_form":"bare"},
            "leaves":[]},
        "result_type":range_id,"arguments":[{"term":"reference","target":deref_id}]
    });
    let query_position = append_authored(&mut package, query);
    let integer = index_of(&package, "scalar_type", "integer");
    let original_integer = package["semantic_graph"]["nodes"][integer]["node_id"].clone();
    let integer_id = structural_id(identity, vec![json!("scalar_type"), json!("integer")], 0);
    reassign_node_id(&mut package, &original_integer, &integer_id);
    settle(&mut package);

    for (min, max) in [
        ("0", "0"),
        (
            "-170141183460469231731687303715884105728",
            "170141183460469231731687303715884105727",
        ),
    ] {
        let original_range = package["semantic_graph"]["nodes"][range]["node_id"].clone();
        let declared_range = structural_id(
            identity,
            vec![
                json!("bounded_domain"),
                json!("integer_range"),
                json!("min"),
                integer_id.clone(),
                json!(min),
                json!("max"),
                json!(max),
            ],
            0,
        );
        reassign_node_id(&mut package, &original_range, &declared_range);
        document["types"][3]["constraints"][0]["operands"]["value"] = json!(min);
        document["types"][3]["constraints"][1]["operands"]["value"] = json!(max);
        package["semantic_graph"]["nodes"][range]["body"]["members"][0]["value"]["value"] =
            json!(min);
        package["semantic_graph"]["nodes"][range]["body"]["members"][1]["value"]["value"] =
            json!(max);
        let mut wire = package.clone();
        index_fixture_node_ids(&mut wire);
        let evidence = evidence_with_document(&wire, identity, &document);
        let result = crate::read_and_account(
            &canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &evidence,
        );
        let CheckedPackageV2ReadResult::Admitted(admitted) = result else {
            panic!("selected field {min}..{max} must admit: {result:?}");
        };
        let CheckedTerm::Application { operation, .. } = &admitted
            .graph()
            .node(query_position)
            .expect("graph position exists")
            .to_owned_wire()
            .body
        else {
            panic!("selected field read must be an application");
        };
        assert!(matches!(
            operation.read().expect("admitted field read").member,
            Some(CheckedOperationMember::Field {
                read_form: Some(CheckedFieldReadForm::Bare),
                ..
            })
        ));
        let selected = admitted
            .model_object_fields(&typed_object)
            .expect("Account fields");
        assert_eq!(
            selected
                .field("count")
                .and_then(|field| field.member_type()),
            Some(&CheckedMemberType::IntRange {
                lower: min.parse().expect("i128 min"),
                upper: max.parse().expect("i128 max"),
            }),
        );

        let mut altered = wire.clone();
        altered["semantic_graph"]["nodes"][range]["body"]["members"][1]["value"]["value"] =
            json!("1");
        let refusal = crate::read_and_account(
            &canonical(&altered),
            CheckedPackageReadLimits::bounded(),
            &evidence_with_document(&altered, identity, &document),
        );
        assert!(
            matches!(refusal, CheckedPackageV2ReadResult::Refused(_)),
            "altered body bound must not satisfy selected field {min}..{max}: {refusal:?}"
        );
    }
}

#[trace("TC-048", "FR-038-AC-364")]
#[test]
fn structural_identity_is_retained_without_body_derivation() {
    let first = local_package();
    let mut changed = first.clone();
    changed["semantic_graph"]["nodes"][0]["semantic_form"] = json!("integer");
    let CheckedPackageV2ReadResult::Admitted(first_read) = read(&first) else {
        panic!("original scalar must admit: {:?}", read(&first));
    };
    let CheckedPackageV2ReadResult::Admitted(changed_read) = read(&changed) else {
        panic!("changed scalar must admit: {:?}", read(&changed));
    };
    assert_eq!(
        first_read.document_held_id(0).expect("graph node").clone(),
        changed_read
            .document_held_id(0)
            .expect("graph node")
            .clone()
    );
    assert_ne!(
        first_read.graph().node(0).expect("graph position exists"),
        changed_read.graph().node(0).expect("graph position exists")
    );
    assert_eq!(
        serde_json::to_value(
            changed_read
                .document_held_id(0)
                .expect("graph node")
                .clone()
        )
        .expect("node id"),
        first["semantic_graph"]["nodes"][0]["node_id"]
    );
}

#[trace("TC-048")]
#[test]
fn second_equal_structural_node_id_refuses_at_that_node() {
    let mut package = local_package();
    let duplicate = package["semantic_graph"]["nodes"][0].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(duplicate);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("duplicate node id must refuse: {:?}", read(&package));
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some("/semantic_graph/nodes/1/node_id".to_owned())
    );
}

#[trace("TC-048", "FR-038-AC-364")]
#[test]
fn a_distinct_path_is_a_distinct_node_even_with_equal_bodies() {
    let mut package = local_package();
    let mut second = package["semantic_graph"]["nodes"][0].clone();
    second["node_id"]["path"] = json!(["other-boolean"]);
    second["semantic_type"] = second["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(second.clone());
    let mut source = package["source_map"][0].clone();
    source["node_id"] = second["node_id"].clone();
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(source);
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package) else {
        panic!("distinct structural path must admit: {:?}", read(&package));
    };
    assert_ne!(
        admitted.document_held_id(0).expect("graph node").clone(),
        admitted.document_held_id(1).expect("graph node").clone()
    );
    assert_eq!(
        admitted
            .graph()
            .node(0)
            .expect("graph position exists")
            .to_owned_wire()
            .body,
        admitted
            .graph()
            .node(1)
            .expect("graph position exists")
            .to_owned_wire()
            .body
    );
}

#[trace("TC-226", "FR-038-AC-127")]
#[test]
fn derived_shape_order_uses_structural_ids_after_graph_shape() {
    let (package, _) = all_ten_shapes();
    let mut two_bad = package.clone();
    let boolean = index_of(&two_bad, "scalar_type", "boolean");
    let set = index_of(&two_bad, "composite_type", "set");
    let boolean_id: CheckedNodeId =
        serde_json::from_value(two_bad["semantic_graph"]["nodes"][boolean]["node_id"].clone())
            .expect("Boolean id");
    let set_id: CheckedNodeId =
        serde_json::from_value(two_bad["semantic_graph"]["nodes"][set]["node_id"].clone())
            .expect("Set id");
    assert!(boolean_id < set_id);
    two_bad["semantic_graph"]["nodes"][boolean]["body"]["members"] =
        json!([{"term":"reference","target":set_id}]);
    two_bad["semantic_graph"]["nodes"][set]["body"]["members"] = json!([]);
    two_bad["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .swap(boolean, set);
    let boolean_position = index_of(&two_bad, "scalar_type", "boolean");
    let set_position = index_of(&two_bad, "composite_type", "set");
    assert!(boolean_position > set_position, "reverse graph order");
    assert_derived_refusal(&two_bad, boolean_position);

    let mut duplicate_and_bad = package.clone();
    let duplicate = duplicate_and_bad["semantic_graph"]["nodes"][boolean].clone();
    duplicate_and_bad["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(duplicate);
    duplicate_and_bad["semantic_graph"]["nodes"][set]["body"]["members"] = json!([]);
    let duplicate_position = duplicate_and_bad["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&duplicate_and_bad) else {
        panic!("duplicate graph id must refuse before derived body");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!(
            "/semantic_graph/nodes/{duplicate_position}/node_id"
        ))
    );
}

#[trace("TC-226", "FR-038-AC-127")]
#[test]
fn source_owner_join_precedes_derived_shape_refusal() {
    let (mut package, option, record) = list_group();
    package["semantic_graph"]["nodes"][record]["owner"]["identity"] = json!("unselected-source");
    package["semantic_graph"]["nodes"][option]["body"]["members"] = json!([]);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("unselected source owner and malformed Option must refuse");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::MissingDeclaration,
        "{refusal:?}"
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{record}/node_id")),
        "{refusal:?}"
    );
}

#[trace("TC-226", "FR-038-AC-127", "FR-038-AC-155")]
#[test]
fn independent_graph_shape_refuses_before_source_owner_join() {
    let (mut package, option, record) = list_group();
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    let mut parameter = v2_all_families()["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "value" && node["semantic_form"] == "parameter")
        .expect("parameter")
        .clone();
    parameter["node_id"] = structural_id(
        package["name"].as_str().expect("package name"),
        vec![json!("malformed-parameter")],
        0,
    );
    let option_id = package["semantic_graph"]["nodes"][option]["node_id"].clone();
    parameter["semantic_type"] = option_id.clone();
    parameter["dependencies"] = json!([option_id]);
    let parameter = append_authored(&mut package, parameter);
    package["semantic_graph"]["nodes"][record]["owner"]["identity"] = json!("unselected-source");
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("independent graph-shape and owner defects must refuse");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(refusal.cause, None);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{parameter}/body")),
    );
}

#[trace("TC-228", "FR-038-AC-155", "FR-038-AC-343")]
#[test]
fn source_owner_refusal_precedes_its_dangling_semantic_type() {
    let (mut package, _, record) = list_group();
    let selected_source = package["semantic_graph"]["nodes"][record]["owner"]["identity"].clone();
    let missing_type = structural_id(
        package["name"].as_str().expect("package name"),
        vec![json!("missing-type")],
        0,
    );
    package["semantic_graph"]["nodes"][record]["semantic_type"] = missing_type;
    package["semantic_graph"]["nodes"][record]["owner"]["identity"] = json!("unselected-source");

    let CheckedPackageV2ReadResult::Refused(owner_refusal) = read(&package) else {
        panic!("unselected source owner must refuse before its dangling type");
    };
    assert_eq!(
        owner_refusal.code,
        CheckedPackageRefusalCode::MissingDeclaration
    );
    assert_eq!(
        owner_refusal.cause,
        Some(CheckedPackageRefusalCause::MissingSelection)
    );
    assert_eq!(
        owner_refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{record}/node_id")),
    );

    package["semantic_graph"]["nodes"][record]["owner"]["identity"] = selected_source;
    let CheckedPackageV2ReadResult::Refused(edge_refusal) = read(&package) else {
        panic!("repairing only the owner must expose its dangling type");
    };
    assert_eq!(
        edge_refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(edge_refusal.cause, None);
    assert_eq!(
        edge_refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{record}/semantic_type")),
    );
}

#[trace("TC-226", "FR-038-AC-127")]
#[test]
fn derived_shape_refusal_precedes_dependent_frame_check() {
    let mut frame_only = v2_all_families();
    let frame = index_of(&frame_only, "state", "frame");
    let modifies = frame_only["semantic_graph"]["nodes"][frame]["body"]["modifies"]
        .as_array_mut()
        .expect("frame modifications");
    let field = modifies
        .iter_mut()
        .find(|entry| entry["kind"] == "field")
        .expect("frame field modification");
    field["name"] = json!("missing_field");
    settle(&mut frame_only);
    let CheckedPackageV2ReadResult::Refused(frame_refusal) = read(&frame_only) else {
        panic!("invalid frame field must refuse");
    };
    assert_ne!(
        frame_refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidDerivedShape),
        "independent frame defect: {frame_refusal:?}"
    );

    let mut both = frame_only;
    let boolean = index_of(&both, "scalar_type", "boolean");
    both["semantic_graph"]["nodes"][boolean]["body"]["members"] = json!([
        {"term":"reference","target":both["semantic_graph"]["nodes"][boolean]["node_id"]}
    ]);
    settle(&mut both);
    assert_derived_refusal(&both, boolean);
}

#[trace("TC-226", "FR-038-AC-127")]
#[test]
fn derived_shape_refusal_precedes_declaration_state_temporal_abstraction_and_operation_checks() {
    let mut duplicate_declaration = v2_all_families();
    let function = duplicate_declaration["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["declaration"]["qualified_name"] == json!(["Example", "Function"]))
        .expect("declared function");
    let mut second = duplicate_declaration["semantic_graph"]["nodes"][function].clone();
    second["node_id"]["ordinal"] = json!(1);
    append_authored(&mut duplicate_declaration, second);
    settle(&mut duplicate_declaration);
    let CheckedPackageV2ReadResult::Refused(declaration_refusal) = read(&duplicate_declaration)
    else {
        panic!("duplicate qualified function name must refuse");
    };
    assert_eq!(
        declaration_refusal.code,
        CheckedPackageRefusalCode::AmbiguousDeclaration
    );

    let mut unknown_operation = v2_all_families();
    let call_position = unknown_operation["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["body"]["term"] == "application" && node["node_tag"] == "function")
        .expect("function call application");
    unknown_operation["semantic_graph"]["nodes"][call_position]["body"]["operation"]["identity"] =
        json!("filament.op.unselected.invalid");
    settle(&mut unknown_operation);
    let CheckedPackageV2ReadResult::Refused(operation_refusal) = read(&unknown_operation) else {
        panic!("unknown operation must refuse");
    };
    assert_ne!(
        operation_refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidDerivedShape)
    );

    let mut unknown_temporal = v2_all_families();
    let clause = index_of(&unknown_temporal, "temporal", "temporal_clause");
    unknown_temporal["semantic_graph"]["nodes"][clause]["body"]["operation"]["laws"][0]
        ["definition"]["identity"] = json!("filament.fixture.temporal-profile/v1");
    settle(&mut unknown_temporal);
    let CheckedPackageV2ReadResult::Refused(temporal_refusal) = read(&unknown_temporal) else {
        panic!("unknown temporal profile must refuse");
    };
    assert_eq!(
        temporal_refusal.code,
        CheckedPackageRefusalCode::UnknownProfile
    );

    let mut invalid_state_placement = v2_all_families();
    let source_clause = index_of(&invalid_state_placement, "temporal", "temporal_clause");
    let snapshot = index_of(&invalid_state_placement, "state", "snapshot");
    let mut clause_body =
        invalid_state_placement["semantic_graph"]["nodes"][source_clause]["body"].clone();
    clause_body["operation"]["identity"] = json!("filament.op.state.clause");
    invalid_state_placement["semantic_graph"]["nodes"][snapshot]["body"] = clause_body;
    settle(&mut invalid_state_placement);
    let CheckedPackageV2ReadResult::Refused(state_refusal) = read(&invalid_state_placement) else {
        panic!("state clause application on snapshot must refuse");
    };
    assert_eq!(state_refusal.code, CheckedPackageRefusalCode::IllTyped);
    assert_eq!(
        state_refusal.cause,
        Some(CheckedPackageRefusalCause::OperatorIneligible)
    );

    let mut invalid_abstraction = v2_all_families();
    let name = invalid_abstraction["name"]
        .as_str()
        .expect("package name")
        .to_owned();
    let relation_id = structural_id(
        &name,
        vec![json!("correspondence"), json!("abstraction_relation")],
        0,
    );
    let mut relation = invalid_abstraction["semantic_graph"]["nodes"][0].clone();
    relation["node_id"] = relation_id.clone();
    relation["node_tag"] = json!("correspondence");
    relation["semantic_form"] = json!("abstraction_relation");
    relation["semantic_type"] = relation_id;
    relation["dependencies"] = json!([]);
    relation["occurrences"] = json!([{"role":"declaration","ordinal":0}]);
    relation["body"] = json!({"term":"aggregate","members":[]});
    let relation_position = append_authored(&mut invalid_abstraction, relation);
    settle(&mut invalid_abstraction);
    let CheckedPackageV2ReadResult::Refused(abstraction_refusal) = read(&invalid_abstraction)
    else {
        panic!("empty abstraction relation must refuse");
    };
    assert_ne!(
        abstraction_refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidDerivedShape)
    );
    assert_eq!(
        abstraction_refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        abstraction_refusal.loci[0]
            .path
            .as_ref()
            .map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{relation_position}/body")),
        "{abstraction_refusal:?}"
    );

    for mut package in [
        duplicate_declaration,
        unknown_operation,
        unknown_temporal,
        invalid_state_placement,
        invalid_abstraction,
    ] {
        let boolean = index_of(&package, "scalar_type", "boolean");
        package["semantic_graph"]["nodes"][boolean]["body"]["members"] = json!([
            {"term":"reference","target":package["semantic_graph"]["nodes"][boolean]["node_id"]}
        ]);
        settle(&mut package);
        assert_derived_refusal(&package, boolean);
    }
}

#[trace("TC-048", "FR-038-AC-185", "FR-038-AC-367")]
#[test]
fn pregraph_refusal_invents_no_structural_node_locus() {
    let mut package = local_package();
    package["semantic_graph"]["nodes"][0]
        .as_object_mut()
        .expect("node")
        .remove("node_id");
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("missing required node_id must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
    assert_eq!(refusal.locus, None);
    let display = refusal.to_string();
    assert!(!display.contains("expected_node_id"));
    let serialized = serde_json::to_value(&refusal).expect("public refusal serialization");
    assert!(serialized["locus"].is_null());
    assert!(serialized.get("expected_node_id").is_none());
}

#[trace("TC-048", "FR-038-AC-185", "FR-038-AC-367")]
#[test]
fn public_refusal_projection_retains_typed_fields_and_authentic_locus() {
    let (mut package, _) = all_ten_shapes();
    let set = index_of(&package, "composite_type", "set");
    package["semantic_graph"]["nodes"][set]["body"]["members"] = json!([]);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("malformed Set must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidDerivedShape)
    );
    assert_eq!(
        refusal.locus,
        Some(
            serde_json::from_value(package["semantic_graph"]["nodes"][set]["node_id"].clone())
                .expect("authored Set id")
        )
    );
    let projection = ContractBodyRefusalV1::from(&refusal);
    assert_eq!(projection.code, refusal.code);
    assert_eq!(projection.path, refusal.loci[0].path);
    assert_eq!(projection.cause, refusal.cause);
    assert_eq!(projection.locus, refusal.locus);
    assert_eq!(projection.contract_version, refusal.contract_version);
    assert_eq!(projection.document_pointer, refusal.document_pointer);
    let serialized = serde_json::to_value(&projection).expect("public refusal projection");
    assert!(serialized.get("expected_node_id").is_none());
    assert!(serialized.get("actual_digest").is_none());
    assert!(refusal.to_string().contains("InvalidDerivedShape"));
    let id = refusal.locus.clone().expect("authentic Set locus");
    let record = ContractFeatureRecordV1::InvalidBody {
        node_id: id.clone(),
        body_node_id: id,
        refusal: projection,
    };
    let wire = serde_json::to_value(&record).expect("contract feature record");
    let decoded: ContractFeatureRecordV1 =
        serde_json::from_value(wire).expect("contract feature readback");
    assert_eq!(decoded, record);

    package["contract_version"] = json!("filament.checked-package/v2");
    let CheckedPackageV2ReadResult::Refused(version) = read(&package) else {
        panic!("unknown contract version must refuse before graph admission");
    };
    assert_eq!(
        version.code,
        CheckedPackageRefusalCode::UnknownContractVersion
    );
    assert!(version.locus.is_none());
    let forwarded = ContractBodyRefusalV1::from(&version);
    assert_eq!(forwarded.contract_version, version.contract_version);
    assert_eq!(forwarded.path, version.loci[0].path);
    assert!(forwarded.locus.is_none());
}

fn self_option_group(ordinal: u64) -> (Value, usize) {
    let mut package = local_package();
    let mut option = package["semantic_graph"]["nodes"][0].clone();
    option["body"] = json!({"term":"aggregate","members":[]});
    option["recursion_group"] = json!("self-option");
    let position = append_shape(&mut package, "composite_type", "option", option);
    package["semantic_graph"]["nodes"][position]["node_id"]["ordinal"] = json!(ordinal);
    let self_id = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    package["semantic_graph"]["nodes"][position]["semantic_type"] = self_id.clone();
    package["semantic_graph"]["nodes"][position]["dependencies"] = json!([self_id]);
    package["semantic_graph"]["nodes"][position]["body"]["members"] =
        json!([{"term":"reference","target":self_id}]);
    settle(&mut package);
    (package, position)
}

#[trace("TC-226", "FR-038-AC-145", "FR-038-AC-146")]
#[test]
fn owner_free_self_option_group_obeys_closed_shape_checks() {
    let (package, position) = self_option_group(7);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "valid self-option group: {:?}",
        read(&package)
    );
    let mut malformed = package.clone();
    malformed["semantic_graph"]["nodes"][position]["body"]["members"] = json!([]);
    assert_derived_refusal(&malformed, position);

    let mut ungrouped = package;
    ungrouped["semantic_graph"]["nodes"][position]
        .as_object_mut()
        .expect("option node")
        .remove("recursion_group");
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&ungrouped) else {
        panic!("unlabelled self-reference must refuse");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{position}")),
        "{refusal:?}"
    );
}

#[trace("TC-226", "FR-038-AC-146", "FR-038-AC-147")]
#[test]
fn lone_labelled_scalar_range_and_reference_keep_closed_shapes() {
    let (base, _) = all_ten_shapes();
    let boolean_id = base["semantic_graph"]["nodes"][index_of(&base, "scalar_type", "boolean")]
        ["node_id"]
        .clone();
    for (tag, form) in [
        ("scalar_type", "boolean"),
        ("scalar_type", "integer"),
        ("bounded_domain", "integer_range"),
        ("composite_type", "reference"),
    ] {
        let position = index_of(&base, tag, form);
        let mut labelled = base.clone();
        labelled["semantic_graph"]["nodes"][position]["recursion_group"] =
            json!(format!("lone-{form}"));
        assert!(
            matches!(read(&labelled), CheckedPackageV2ReadResult::Admitted(_)),
            "valid lone-labelled {form}: {:?}",
            read(&labelled)
        );
        let mut malformed = labelled;
        match form {
            "boolean" | "integer" => {
                malformed["semantic_graph"]["nodes"][position]["body"]["members"] =
                    json!([{"term":"reference","target":boolean_id}]);
            }
            "integer_range" => {
                malformed["semantic_graph"]["nodes"][position]["body"]["members"][0]["value"]
                    ["value"] = json!("01");
            }
            "reference" => {
                malformed["semantic_graph"]["nodes"][position]["body"]["members"][0]["target"] =
                    boolean_id.clone();
            }
            _ => unreachable!("four closed shapes"),
        }
        assert_derived_refusal(&malformed, position);
    }
}

fn list_group() -> (Value, usize, usize) {
    let mut package = local_package();
    let name = package["name"].as_str().expect("package name");
    let list_id = structural_id(name, vec![json!("List")], 4);
    let option_id = structural_id(name, vec![json!("List")], 9);
    let mut option = package["semantic_graph"]["nodes"][0].clone();
    option["node_id"] = option_id.clone();
    option["node_tag"] = json!("composite_type");
    option["semantic_form"] = json!("option");
    option["semantic_type"] = option_id.clone();
    option["dependencies"] = json!([list_id]);
    option["recursion_group"] = json!("List");
    option["body"] = json!({"term":"aggregate","members":[
        {"term":"reference","target":list_id}
    ]});
    let option_position = append_authored(&mut package, option);

    let source = package["lock"]["sources"][0].clone();
    let mut record = package["semantic_graph"]["nodes"][0].clone();
    record["node_id"] = list_id.clone();
    record["node_tag"] = json!("composite_type");
    record["semantic_form"] = json!("record");
    record["semantic_type"] = list_id;
    record["dependencies"] = json!([option_id]);
    record["occurrences"] = json!([{"role":"declaration","ordinal":0}]);
    record["recursion_group"] = json!("List");
    record["declaration"] = json!({"qualified_name":["List"]});
    record["owner"] =
        json!({"kind":"source","authority":source["authority"],"identity":source["identity"]});
    record["body"] = json!({"term":"aggregate","members":[
        {"term":"binding","name":"next","value":{
            "term":"aggregate","members":[
                {"term":"binding","name":"optional","value":{
                    "term":"reference","target":option_id
                }}
            ]
        }}
    ]});
    let record_position = append_authored(&mut package, record);
    settle(&mut package);
    (package, option_position, record_position)
}

#[trace("TC-226", "FR-038-AC-145", "FR-038-AC-150")]
#[test]
fn declared_list_group_admits_with_independent_node_ordinals() {
    let (package, option, record) = list_group();
    let CheckedPackageV2ReadResult::Admitted(original_read) = read(&package) else {
        panic!("declared List group: {:?}", read(&package));
    };
    assert_eq!(
        package["semantic_graph"]["nodes"][option]["node_id"]["ordinal"],
        9
    );
    assert_eq!(
        package["semantic_graph"]["nodes"][record]["node_id"]["ordinal"],
        4
    );

    let mut permuted = package.clone();
    permuted["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("group nodes")
        .swap(option, record);
    let CheckedPackageV2ReadResult::Admitted(permuted_read) = read(&permuted) else {
        panic!(
            "consistent graph permutation retains producer-assigned node ids: {:?}",
            read(&permuted)
        );
    };
    assert_ne!(
        original_read, permuted_read,
        "graph order remains in the admitted package"
    );
    let mut missing_join = package;
    missing_join["semantic_graph"]["nodes"][record]["body"]["members"][0]["value"]["members"][0]
        ["value"]["target"]["ordinal"] = json!(99);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&missing_join) else {
        panic!("wrong group reference ordinal must refuse");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
}

/// The group identity is the retained structural id, including for anonymous
/// members and an off-cycle member; graph order is independent of that id.
#[trace("TC-226", "FR-046-AC-3", "FR-048-AC-3")]
#[test]
fn structural_group_members_retain_exact_paths_and_references() {
    let (self_group, self_position) = self_option_group(7);
    let self_node = &self_group["semantic_graph"]["nodes"][self_position];
    let self_id = &self_node["node_id"];
    assert_eq!(self_node["dependencies"][0], *self_id);
    assert_eq!(self_node["body"]["members"][0]["target"], *self_id);
    let CheckedPackageV2ReadResult::Admitted(self_read) = read(&self_group) else {
        panic!("producer-chosen self-group path must admit");
    };
    let retained_self = &self_read
        .graph()
        .node(self_position)
        .expect("graph position exists")
        .to_owned_wire();
    assert_eq!(
        serde_json::to_value(&retained_self.node_id).expect("typed self id"),
        *self_id
    );
    assert_eq!(
        serde_json::to_value(&retained_self.dependencies).expect("typed self dependencies"),
        self_node["dependencies"]
    );
    assert_eq!(
        serde_json::to_value(&retained_self.body).expect("typed self body"),
        self_node["body"]
    );

    let (list, option, record) = list_group();
    let nodes = list["semantic_graph"]["nodes"]
        .as_array()
        .expect("List nodes");
    let option_id = nodes[option]["node_id"].clone();
    let record_id = nodes[record]["node_id"].clone();
    assert_eq!(nodes[option]["recursion_group"], json!("List"));
    assert_eq!(nodes[record]["recursion_group"], json!("List"));
    assert_eq!(
        nodes[record]["declaration"]["qualified_name"],
        json!(["List"])
    );
    assert_eq!(option_id["path"], record_id["path"]);
    assert_eq!(option_id["ordinal"], json!(9));
    assert_eq!(record_id["ordinal"], json!(4));
    assert_eq!(nodes[option]["dependencies"][0], record_id);
    assert_eq!(nodes[option]["body"]["members"][0]["target"], record_id);
    assert_eq!(nodes[record]["dependencies"][0], option_id);
    assert_eq!(
        nodes[record]["body"]["members"][0]["value"]["members"][0]["value"]["target"],
        option_id
    );
    let CheckedPackageV2ReadResult::Admitted(original) = read(&list) else {
        panic!("declared and anonymous List members must admit");
    };
    for (position, expected_id) in [(option, &option_id), (record, &record_id)] {
        assert_eq!(
            serde_json::to_value(
                original
                    .document_held_id(position)
                    .expect("graph node")
                    .clone()
            )
            .expect("typed id"),
            *expected_id
        );
        assert_eq!(
            serde_json::to_value(
                &original
                    .graph()
                    .node(position)
                    .expect("graph position exists")
                    .to_owned_wire()
                    .body
            )
            .expect("typed body"),
            nodes[position]["body"]
        );
    }
    let mut permuted = list.clone();
    permuted["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("List nodes")
        .swap(option, record);
    let CheckedPackageV2ReadResult::Admitted(changed) = read(&permuted) else {
        panic!("List permutation must admit");
    };
    assert_ne!(original.graph(), changed.graph());
    assert_eq!(
        original
            .graph()
            .node(option)
            .expect("graph position exists"),
        changed.graph().node(record).expect("graph position exists")
    );
    assert_eq!(
        original
            .graph()
            .node(record)
            .expect("graph position exists"),
        changed.graph().node(option).expect("graph position exists")
    );

    let (tree, off_cycle) = off_cycle_tree_group();
    let off_cycle_node = &tree["semantic_graph"]["nodes"][off_cycle];
    assert_eq!(off_cycle_node["recursion_group"], json!("Tree"));
    assert_eq!(
        off_cycle_node["body"]["members"][0]["target"],
        off_cycle_node["dependencies"][0]
    );
    let CheckedPackageV2ReadResult::Admitted(tree_read) = read(&tree) else {
        panic!("off-cycle member under shared label must admit");
    };
    let retained_off_cycle = &tree_read
        .graph()
        .node(off_cycle)
        .expect("graph position exists")
        .to_owned_wire();
    assert_eq!(
        serde_json::to_value(&retained_off_cycle.node_id).expect("typed off-cycle id"),
        off_cycle_node["node_id"]
    );
    assert_eq!(
        serde_json::to_value(&retained_off_cycle.dependencies)
            .expect("typed off-cycle dependencies"),
        off_cycle_node["dependencies"]
    );
    assert_eq!(
        serde_json::to_value(&retained_off_cycle.body).expect("typed off-cycle body"),
        off_cycle_node["body"]
    );

    let mut unresolved = list.clone();
    unresolved["semantic_graph"]["nodes"][option]["body"]["members"][0]["target"]["ordinal"] =
        json!(99);
    let CheckedPackageV2ReadResult::Refused(missing) = read(&unresolved) else {
        panic!("unresolved exact group target must refuse");
    };
    assert_eq!(
        missing.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        missing.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!(
            "/semantic_graph/nodes/{option}/body/members/0/target"
        )),
        "{missing:?}"
    );
    let mut malformed_body = list.clone();
    malformed_body["semantic_graph"]["nodes"][option]["body"]["members"] = json!([]);
    assert_derived_refusal(&malformed_body, option);
    let mut empty_label = list.clone();
    empty_label["semantic_graph"]["nodes"][option]["recursion_group"] = json!("");
    let CheckedPackageV2ReadResult::Refused(empty) = read(&empty_label) else {
        panic!("empty recursion label must refuse");
    };
    assert_eq!(empty.code, CheckedPackageRefusalCode::MalformedWire);
    assert_eq!(
        empty.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{option}/recursion_group"))
    );
    let mut mismatched_label = list.clone();
    mismatched_label["semantic_graph"]["nodes"][record]["recursion_group"] = json!("Other");
    let CheckedPackageV2ReadResult::Refused(mismatched) = read(&mismatched_label) else {
        panic!("cyclic members with distinct labels must refuse");
    };
    assert_eq!(
        mismatched.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        mismatched.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{record}/recursion_group"))
    );
    let mut duplicate = list;
    let repeated_node = duplicate["semantic_graph"]["nodes"][option].clone();
    duplicate["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("List nodes")
        .push(repeated_node);
    let CheckedPackageV2ReadResult::Refused(repeated) = read(&duplicate) else {
        panic!("repeated structural group id must refuse");
    };
    assert_eq!(
        repeated.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        repeated.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!(
            "/semantic_graph/nodes/{}/node_id",
            duplicate["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes")
                .len()
                - 1
        ))
    );
}

#[trace("TC-226", "FR-038-AC-147", "FR-038-AC-150")]
#[test]
fn malformed_group_member_structural_ordinals_refuse_at_the_ordinal() {
    let (package, option, _) = list_group();
    for ordinal in [json!(9_007_199_254_740_992_u64), json!("9")] {
        let mut malformed = package.clone();
        malformed["semantic_graph"]["nodes"][option]["node_id"]["ordinal"] = ordinal;
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&malformed) else {
            panic!(
                "malformed group member ordinal must refuse: {:?}",
                read(&malformed)
            );
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
        assert_eq!(
            refusal.loci[0].path.as_ref().map(ToString::to_string),
            Some(format!("/semantic_graph/nodes/{option}/node_id/ordinal")),
            "{refusal:?}"
        );
    }
}

#[trace("TC-226", "FR-038-AC-147")]
#[test]
fn malformed_nested_semantic_type_ordinal_refuses_at_the_ordinal() {
    let mut package = v2_all_families();
    let position = index_of(&package, "scalar_type", "boolean");
    package["semantic_graph"]["nodes"][position]["semantic_type"]["ordinal"] =
        json!(9_007_199_254_740_992_u64);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("invalid nested semantic type ordinal must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
    assert_eq!(refusal.cause, None, "{refusal:?}");
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!(
            "/semantic_graph/nodes/{position}/semantic_type/ordinal"
        )),
        "{refusal:?}"
    );
}

#[trace("TC-226", "FR-038-AC-147")]
#[test]
fn inline_path_operand_refuses_at_the_segment() {
    let mut package = v2_all_families();
    let position = index_of(&package, "scalar_type", "boolean");
    let package_name = package["name"].clone();
    package["semantic_graph"]["nodes"][position]["semantic_type"]["path"] = json!([{
        "package": package_name,
        "path": ["boolean"],
        "ordinal": 9_007_199_254_740_992_u64,
    }]);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("invalid path operand ordinal must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
    assert_eq!(refusal.cause, None, "{refusal:?}");
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!(
            "/semantic_graph/nodes/{position}/semantic_type/path/0"
        )),
        "{refusal:?}"
    );
}

#[trace("TC-226", "FR-038-AC-147", "FR-038-AC-150")]
#[test]
fn mismatched_cycle_label_refuses_at_the_member() {
    let (mut package, _, record) = list_group();
    package["semantic_graph"]["nodes"][record]["recursion_group"] = json!("Other");
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("different labels in one List cycle must refuse");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{record}/recursion_group")),
        "{refusal:?}"
    );
}

fn large_cyclic_component() -> Value {
    const MEMBERS: usize = 512;
    let (mut package, option, record) = list_group();
    let name = package["name"].as_str().expect("package name").to_owned();
    let record_id = package["semantic_graph"]["nodes"][record]["node_id"].clone();
    let prototype = package["semantic_graph"]["nodes"][option].clone();
    let ids = (0..MEMBERS)
        .map(|index| {
            structural_id(
                &name,
                vec![json!("List")],
                9 + u64::try_from(index).expect("group member ordinal"),
            )
        })
        .collect::<Vec<_>>();
    for index in 0..MEMBERS {
        let target = ids
            .get(index + 1)
            .cloned()
            .unwrap_or_else(|| record_id.clone());
        if index == 0 {
            package["semantic_graph"]["nodes"][option]["dependencies"] = json!([target]);
            package["semantic_graph"]["nodes"][option]["body"]["members"][0]["target"] = target;
        } else {
            let mut node = prototype.clone();
            node["node_id"] = ids[index].clone();
            node["semantic_type"] = ids[index].clone();
            node["dependencies"] = json!([target]);
            node["body"]["members"][0]["target"] = target;
            append_authored(&mut package, node);
        }
    }
    settle(&mut package);
    package
}

#[trace("TC-226", "FR-038-AC-149")]
#[test]
fn large_cyclic_component_has_exact_first_unpaid_work() {
    let package = large_cyclic_component();
    let minimum = minimum_work(&package);
    assert!(minimum > 512, "every member requires work");
    let CheckedPackageV2ReadResult::Incomplete(incomplete) = read_with_work(&package, minimum - 1)
    else {
        panic!("one less than the admitted work must be incomplete");
    };
    assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
    assert_eq!(incomplete.limit, minimum - 1);
    assert_eq!(incomplete.consumed, minimum - 1);
    assert!(incomplete.path.is_some(), "first unpaid position");
}

#[trace("TC-226", "FR-038-AC-149")]
#[test]
fn hundred_thousand_reference_chain_has_exact_first_unpaid_work() {
    #[cfg(feature = "test-support")]
    use crate::fspec_read_proof::ReadViewScope;
    use filament_contract_model::{
        CheckedPackageV2BudgetedReadResult, NativeJoinChargeKind, PackageReadResource,
    };
    const LENGTH: usize = 100_000;
    filament_contract_model::initialize_operation_catalog().expect("catalogue reads");
    let base = v2_all_families();
    let evidence = evidence_for(&base);
    let base_nodes = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();

    // Graph visits scale with the chain; consuming-use work also searches
    // existing keys, so the complete reader need not have affine work.
    #[cfg(feature = "test-support")]
    let expected_graph_work = {
        let graph_work = [1_usize, 2, 3, 1_000].map(|length| {
            let (bytes, _) = v2_reference_chain(length);
            let nodes = u64::try_from(length + base_nodes).expect("node count");
            let (observed, paid) = recorded_chain_read(&bytes, &evidence, nodes, u64::MAX);
            assert!(matches!(
                observed.result,
                CheckedPackageV2BudgetedReadResult::Admitted(_)
            ));
            assert!(paid.first_denied.is_none());
            eprintln!(
                "chain length={length} graph_work={} total_work={}",
                paid.graph, paid.admitted
            );
            paid.graph
        });
        let [one, two, three, thousand] = graph_work;
        let per_reference = two - one;
        assert!(per_reference > 0, "each reference requires graph work");
        assert_eq!(three - two, per_reference);
        assert_eq!(thousand - one, 999 * per_reference);
        one + (LENGTH as u128 - 1) * per_reference
    };

    let (bytes, _) = v2_reference_chain(LENGTH);
    let nodes = u64::try_from(LENGTH + base_nodes).expect("node count");
    let ample = chain_read(&bytes, &evidence, nodes, u64::MAX);
    let CheckedPackageV2BudgetedReadResult::Admitted(package) = &ample.result else {
        panic!("full chain must admit: {:?}", ample.result);
    };
    assert_eq!(package.graph().node_count(), LENGTH + base_nodes);
    let minimum = ample.budget.consumed().work;
    assert!(minimum > 0);

    #[cfg(feature = "test-support")]
    let terminal = {
        let (observed, paid) = recorded_chain_read(&bytes, &evidence, nodes, u64::MAX);
        ReadViewScope::Core.budgeted(&ample.result, &observed.result, "passive chain observer");
        assert_eq!(ample.budget, observed.budget);
        assert_eq!(ample.requested, observed.requested);
        assert!(paid.first_denied.is_none());
        assert_eq!(paid.graph, expected_graph_work);
        eprintln!(
            "chain length={LENGTH} graph_work={} total_work={minimum}",
            paid.graph
        );
        paid.last_work.expect("actual final Work request")
    };
    drop(ample);

    let exact = chain_read(&bytes, &evidence, nodes, minimum);
    let CheckedPackageV2BudgetedReadResult::Admitted(package) = &exact.result else {
        panic!("exact actual chain work must admit: {:?}", exact.result);
    };
    assert_eq!(package.graph().node_count(), LENGTH + base_nodes);
    assert_eq!(exact.budget.consumed().work, minimum);
    assert!(exact.budget.first_unpaid().is_none());
    drop(exact);

    #[cfg(feature = "test-support")]
    let (short, unpaid) = recorded_chain_read(&bytes, &evidence, nodes, minimum - 1);
    #[cfg(not(feature = "test-support"))]
    let short = chain_read(&bytes, &evidence, nodes, minimum - 1);
    let CheckedPackageV2BudgetedReadResult::BudgetIncomplete(incomplete) = &short.result else {
        panic!(
            "one less than actual chain work must be incomplete: {:?}",
            short.result
        );
    };
    assert_eq!(incomplete.denied.resource, PackageReadResource::Work);
    assert_eq!(incomplete.limit, minimum - 1);
    assert_eq!(incomplete.consumed, short.budget.consumed().work);
    let denied = short
        .budget
        .first_unpaid()
        .expect("first unpaid chain work");
    assert_eq!(denied.kind, NativeJoinChargeKind::Work);
    assert_eq!(denied.amount, incomplete.denied.amount);
    assert_eq!(
        u128::from(short.budget.consumed().work) + denied.amount,
        u128::from(minimum)
    );
    assert!(short.budget.first_unpaid_read_storage().is_none());
    assert!(
        incomplete
            .path
            .as_ref()
            .is_some_and(|path| path.to_string().starts_with("/semantic_graph/nodes/")),
        "first unpaid chain visit: {incomplete:?}"
    );
    #[cfg(feature = "test-support")]
    {
        use filament_contract_model::{NativeJoinLocusSource, PackageReadStage};

        let actual = unpaid.first_denied.expect("actual first denied request");
        assert_eq!(unpaid.last_work, Some(actual));
        assert_eq!(actual.resource, terminal.resource);
        assert_eq!(actual.amount, terminal.amount);
        assert_eq!(actual.consumed_before, terminal.consumed_before);
        assert_eq!(actual.locus, terminal.locus);
        assert_eq!(short.budget.first_unpaid_locus(), terminal.locus);
        assert_eq!(short.budget.consumed().work, actual.consumed_before);
        let locus = terminal.locus.expect("final graph owner charge");
        let NativeJoinLocusSource::PackageRead(PackageReadStage::Graph, index) = locus.source
        else {
            panic!("final chain visit must name its graph owner: {locus:?}");
        };
        assert_eq!(locus.form, "declarations");
        assert_eq!(
            incomplete.path.as_ref().map(ToString::to_string),
            Some(format!("/semantic_graph/nodes/{index}/owner")),
        );
        eprintln!(
            "chain one-short limit={} consumed={} path={:?} event={actual:?}",
            incomplete.limit, incomplete.consumed, incomplete.path
        );
    }
}

fn tree_group() -> (Value, usize, usize, usize) {
    let mut package = local_package();
    let name = package["name"].as_str().expect("package name").to_owned();
    let tree = structural_id(&name, vec![json!("Tree")], 11);
    let sequence = structural_id(&name, vec![json!("Tree")], 14);
    let bounds = structural_id(&name, vec![json!("Tree")], 23);
    let integer = v2_all_families()["semantic_graph"]["nodes"]
        .as_array()
        .expect("family nodes")
        .iter()
        .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == "integer")
        .expect("Integer node")
        .clone();
    let integer_id = integer["node_id"].clone();
    append_authored(&mut package, integer);

    let source = package["lock"]["sources"][0].clone();
    let mut record = package["semantic_graph"]["nodes"][0].clone();
    record["node_id"] = tree.clone();
    record["node_tag"] = json!("composite_type");
    record["semantic_form"] = json!("record");
    record["semantic_type"] = tree.clone();
    record["dependencies"] = json!([bounds]);
    record["occurrences"] = json!([{"role":"declaration","ordinal":0}]);
    record["recursion_group"] = json!("Tree");
    record["declaration"] = json!({"qualified_name":["Tree"]});
    record["owner"] =
        json!({"kind":"source","authority":source["authority"],"identity":source["identity"]});
    record["body"] = json!({"term":"aggregate","members":[
        {"term":"binding","name":"kids","value":{
            "term":"reference","target":bounds
        }}
    ]});
    let record_position = append_authored(&mut package, record);

    let mut sequence_node = package["semantic_graph"]["nodes"][0].clone();
    sequence_node["node_id"] = sequence.clone();
    sequence_node["node_tag"] = json!("composite_type");
    sequence_node["semantic_form"] = json!("sequence");
    sequence_node["semantic_type"] = sequence.clone();
    sequence_node["dependencies"] = json!([tree]);
    sequence_node["recursion_group"] = json!("Tree");
    sequence_node["body"] = json!({"term":"aggregate","members":[
        {"term":"reference","target":tree}
    ]});
    let sequence_position = append_authored(&mut package, sequence_node);

    let mut bounds_node = package["semantic_graph"]["nodes"][0].clone();
    bounds_node["node_id"] = bounds.clone();
    bounds_node["node_tag"] = json!("bounded_domain");
    bounds_node["semantic_form"] = json!("collection_bounds");
    bounds_node["semantic_type"] = sequence.clone();
    bounds_node["dependencies"] = json!([sequence]);
    bounds_node["recursion_group"] = json!("Tree");
    bounds_node["body"] = json!({"term":"aggregate","members":[
        {"term":"binding","name":"min","value":{
            "term":"literal","type":integer_id,"value_kind":"integer","value":"0"
        }},
        {"term":"binding","name":"max","value":{
            "term":"literal","type":integer_id,"value_kind":"integer","value":"3"
        }}
    ]});
    let bounds_position = append_authored(&mut package, bounds_node);
    settle(&mut package);
    (package, record_position, sequence_position, bounds_position)
}

#[trace("TC-226", "FR-038-AC-145", "FR-038-AC-147")]
#[test]
fn declared_tree_group_checks_sequence_and_bounded_members() {
    let (package, record, sequence, bounds) = tree_group();
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "declared Tree group: {:?}",
        read(&package)
    );
    assert_eq!(
        package["semantic_graph"]["nodes"][record]["node_id"]["ordinal"],
        11
    );
    assert_eq!(
        package["semantic_graph"]["nodes"][sequence]["node_id"]["ordinal"],
        14
    );
    assert_eq!(
        package["semantic_graph"]["nodes"][bounds]["node_id"]["ordinal"],
        23
    );
    let mut malformed = package.clone();
    malformed["semantic_graph"]["nodes"][bounds]["body"]["members"][1]["name"] = json!("other");
    assert_derived_refusal(&malformed, bounds);
    let mut unresolved = package;
    unresolved["semantic_graph"]["nodes"][sequence]["body"]["members"][0]["target"]["ordinal"] =
        json!(99);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&unresolved) else {
        panic!("unresolved Tree reference must refuse");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
}

fn off_cycle_tree_group() -> (Value, usize) {
    let (mut package, _, _, _) = tree_group();
    let mut range = v2_all_families()["semantic_graph"]["nodes"]
        .as_array()
        .expect("family nodes")
        .iter()
        .find(|node| {
            node["node_tag"] == "bounded_domain" && node["semantic_form"] == "integer_range"
        })
        .expect("integer range")
        .clone();
    let range_id = structural_id(
        package["name"].as_str().expect("package name"),
        vec![json!("range"), json!("0"), json!("1000")],
        5,
    );
    range["node_id"] = range_id.clone();
    append_authored(&mut package, range);

    let mut set = package["semantic_graph"]["nodes"][0].clone();
    let set_id = structural_id(
        package["name"].as_str().expect("package name"),
        vec![json!("Tree")],
        31,
    );
    set["node_id"] = set_id.clone();
    set["node_tag"] = json!("composite_type");
    set["semantic_form"] = json!("set");
    set["semantic_type"] = set_id;
    set["dependencies"] = json!([range_id]);
    set["recursion_group"] = json!("Tree");
    set["body"] = json!({"term":"aggregate","members":[
        {"term":"reference","target":range_id}
    ]});
    let position = append_authored(&mut package, set);
    settle(&mut package);
    (package, position)
}

#[trace("TC-226", "FR-038-AC-147", "FR-038-AC-150")]
#[test]
fn off_cycle_set_member_participates_in_tree_group_checks() {
    let (package, position) = off_cycle_tree_group();
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "off-cycle member with Tree label: {:?}",
        read(&package)
    );
    let mut malformed = package.clone();
    malformed["semantic_graph"]["nodes"][position]["body"]["members"] = json!([]);
    assert_derived_refusal(&malformed, position);
    let mut missing = package;
    missing["semantic_graph"]["nodes"][position]["body"]["members"][0]["target"]["ordinal"] =
        json!(99);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&missing) else {
        panic!("off-cycle unresolved reference must refuse");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
}

#[trace("TC-226", "FR-038-AC-149")]
#[test]
fn recursive_group_reader_has_an_exact_work_boundary() {
    for (name, package) in [
        ("List", list_group().0),
        ("Tree", tree_group().0),
        ("Tree with off-cycle Set", off_cycle_tree_group().0),
    ] {
        let mut low = 0_u64;
        let mut high = CheckedPackageReadLimits::bounded().work;
        assert!(matches!(
            read_with_work(&package, high),
            CheckedPackageV2ReadResult::Admitted(_)
        ));
        while low + 1 < high {
            let mid = low + (high - low) / 2;
            match read_with_work(&package, mid) {
                CheckedPackageV2ReadResult::Admitted(_) => high = mid,
                CheckedPackageV2ReadResult::Incomplete(incomplete)
                    if incomplete.limit_kind == CheckedPackageLimit::Work =>
                {
                    low = mid;
                }
                other => panic!("{name}: unexpected work result at {mid}: {other:?}"),
            }
        }
        assert!(high > 0, "{name}: group visits consume work");
        assert!(matches!(
            read_with_work(&package, high),
            CheckedPackageV2ReadResult::Admitted(_)
        ));
        let CheckedPackageV2ReadResult::Incomplete(incomplete) = read_with_work(&package, high - 1)
        else {
            panic!("{name}: one less work must be incomplete");
        };
        assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
        assert_eq!(incomplete.limit, high - 1);
        assert_eq!(incomplete.consumed, high - 1);
        assert!(incomplete.path.is_some(), "{name}: failing visit position");
    }
}

#[trace("TC-226", "FR-038-AC-382")]
#[test]
fn text_bounds_refuses_an_integer_range_base_and_body() {
    let (mut package, _) = all_ten_shapes();
    let position = index_of(&package, "bounded_domain", "integer_range");
    package["semantic_graph"]["nodes"][position]["semantic_form"] = json!("text_bounds");
    let result = read(&package);
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("text bounds over an integer-range base must refuse: {result:?}");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(refusal.cause, None);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{position}/body"))
    );
    assert_eq!(
        refusal.locus,
        Some(
            serde_json::from_value(package["semantic_graph"]["nodes"][position]["node_id"].clone())
                .expect("checked node")
        )
    );
}

#[trace("TC-226", "FR-038-AC-382")]
#[test]
fn text_bounds_preserves_its_text_base_and_own_bounds() {
    let (mut package, _) = all_ten_shapes();
    let integer = index_of(&package, "scalar_type", "integer");
    let scalar = package["semantic_graph"]["nodes"][integer].clone();
    let text = append_shape(&mut package, "scalar_type", "text", scalar);
    let text_id = package["semantic_graph"]["nodes"][text]["node_id"].clone();
    let range = index_of(&package, "bounded_domain", "integer_range");
    let mut bound = package["semantic_graph"]["nodes"][range].clone();
    bound["semantic_type"] = text_id.clone();
    bound["dependencies"] = json!([text_id]);
    bound["body"]["members"][0]["value"]["value"] = json!("0");
    bound["body"]["members"][1]["value"]["value"] = json!("16");
    bound["body"]["members"]
        .as_array_mut()
        .expect("bound members")
        .push(json!({
            "term": "binding", "name": "text_profile", "value": {
                "term": "literal", "type": text_id, "value_kind": "text", "value": "nfc"
            }
        }));
    let position = append_shape(&mut package, "bounded_domain", "text_bounds", bound);
    settle(&mut package);
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package) else {
        panic!("text bounds must admit: {:?}", read(&package));
    };
    let node = &admitted
        .graph()
        .node(position)
        .expect("graph position exists")
        .to_owned_wire();
    assert_eq!(
        serde_json::to_value(&node.semantic_type).expect("type"),
        text_id
    );
    assert_eq!(
        serde_json::to_value(&node.body).expect("body"),
        package["semantic_graph"]["nodes"][position]["body"]
    );
}
