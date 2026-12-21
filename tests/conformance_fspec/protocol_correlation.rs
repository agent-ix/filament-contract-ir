// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! FSpec FR-831 / TC-2113: the published `protocol-correlation-vectors.json`
//! through the production strict reader and the typed correlation read.
//!
//! The packages are FSpec's: the base fixture plus the vectors' published RFC
//! 6902 edits, read from the `filament-specification` checkout the harness
//! names. Nothing of them is copied into this repository. Each case's `expect`
//! is compared with what the reader and the typed read return, never with a
//! value derived from the reader's own output.

use super::{
    cause_word, code_word, fixtures_dir, fspec_inputs, proposal_dir_of, read_json_wire,
    DOMAIN_DOCUMENT,
};
use filament_contract_model::{
    CheckedNodeId, CheckedPackageEvidence, CheckedPackageReadLimits, CheckedPackageRefusal,
    CheckedPackageV2, CheckedPackageV2BudgetedReadResult, CheckedProtocolRefusalDetail,
    ProtocolCorrelationProvenance, ProtocolCorrelationReadError,
    UnavailableCorrelationProvenance,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};
use std::sync::Arc;

const MEMBER: &str = "protocol_correlation_occurrences";

fn vectors() -> Value {
    read_json_wire(&proposal_dir_of(&fixtures_dir()).join("protocol-correlation-vectors.json"))
        .expect("FSpec protocol correlation vectors")
}

/// Applies published RFC 6902 `add`, `replace` and `remove` operations.
fn apply(package: &mut Value, ops: &[Value]) {
    for op in ops {
        let path = op["path"].as_str().expect("path");
        let (parent, last) = path.rsplit_once('/').expect("absolute pointer");
        let target = package
            .pointer_mut(parent)
            .unwrap_or_else(|| panic!("{path}: parent exists"));
        match (op["op"].as_str().expect("op"), target) {
            ("add" | "replace", Value::Object(map)) => {
                map.insert(last.to_owned(), op["value"].clone());
            }
            ("add", Value::Array(items)) => {
                let at = if last == "-" {
                    items.len()
                } else {
                    last.parse().expect("index")
                };
                items.insert(at, op["value"].clone());
            }
            ("replace", Value::Array(items)) => {
                items[last.parse::<usize>().expect("index")] = op["value"].clone();
            }
            ("remove", Value::Object(map)) => {
                map.remove(last).expect("member exists");
            }
            ("remove", Value::Array(items)) => {
                items.remove(last.parse::<usize>().expect("index"));
            }
            (other, _) => panic!("{path}: unsupported {other}"),
        }
    }
}

/// The complete package a vectors package names: the published base (wire form,
/// operand rows included) plus its edits, or the complete fixture file.
fn package(vectors: &Value, name: &str) -> Value {
    let entry = &vectors["packages"][name];
    let fixture = entry["fixture"].as_str().expect("fixture");
    let file = fixture.strip_prefix("fixtures/").expect("fixtures/ path");
    let mut package = read_json_wire(&fixtures_dir().join(file)).expect("published fixture");
    apply(&mut package, entry["ops"].as_array().expect("ops"));
    package
}

fn case_package(vectors: &Value, case: &Value) -> Value {
    let mut package = package(vectors, case["package"].as_str().expect("package"));
    apply(&mut package, case["edit"].as_array().expect("edit"));
    package
}

fn evidence(package: &Value) -> CheckedPackageEvidence {
    let document = proposal_dir_of(&fixtures_dir()).join(DOMAIN_DOCUMENT);
    fspec_inputs::evidence_for_published(
        package,
        "protocol correlation",
        &document,
        true,
        None,
        &fixtures_dir(),
    )
    .expect("evidence for the published package")
}

fn bytes(package: &Value) -> Vec<u8> {
    crate::fixture_support::canonical(package)
}

fn read(package: &Value) -> CheckedPackageV2BudgetedReadResult {
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = filament_contract_model::exact_fixture::storage();
    CheckedPackageV2::read_with_budget_bounded(
        &bytes(package),
        CheckedPackageReadLimits::bounded(),
        &evidence(package),
        &bounds,
        &storage,
    )
}

fn read_with_evidence(
    package: &Value,
    evidence: &CheckedPackageEvidence,
) -> CheckedPackageV2BudgetedReadResult {
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = filament_contract_model::exact_fixture::storage();
    CheckedPackageV2::read_with_budget_bounded(
        &bytes(package),
        CheckedPackageReadLimits::bounded(),
        evidence,
        &bounds,
        &storage,
    )
}

fn admitted(package: &Value) -> CheckedPackageV2 {
    match read(package) {
        CheckedPackageV2BudgetedReadResult::Admitted(package) => *package,
        other => panic!("expected admission, got {other:?}"),
    }
}

fn refused(package: &Value) -> CheckedPackageRefusal {
    match read(package) {
        CheckedPackageV2BudgetedReadResult::Refused(refusal) => refusal,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// The dependency a `PC-ROOT` read selects: `PC-DEP` read as its own package.
fn dependency(vectors: &Value, member: Option<&Value>) -> Arc<CheckedPackageV2> {
    let mut dep = package(vectors, "PC-DEP");
    if let Some(rows) = member {
        dep[MEMBER] = rows.clone();
    }
    Arc::new(admitted(&dep))
}

/// Reads `package`, supplying the `PC-DEP` dependency when it selects one.
fn read_case(
    vectors: &Value,
    package: &Value,
) -> CheckedPackageV2BudgetedReadResult {
    read_case_over(vectors, package, None)
}

/// [`read_case`] with the selected dependency carrying `member`.
fn read_case_over(
    vectors: &Value,
    package: &Value,
    member: Option<&Value>,
) -> CheckedPackageV2BudgetedReadResult {
    let mut evidence = evidence(package);
    if package["lock"]["dependency_selections"]
        .as_array()
        .is_some_and(|rows| rows.iter().any(|row| row["identity"] == "acme/flow"))
    {
        evidence
            .insert_dependency_package("acme/flow", dependency(vectors, member))
            .expect("dependency evidence");
    }
    read_with_evidence(package, &evidence)
}

fn admitted_case(vectors: &Value, package: &Value) -> CheckedPackageV2 {
    match read_case(vectors, package) {
        CheckedPackageV2BudgetedReadResult::Admitted(package) => *package,
        other => panic!("expected admission, got {other:?}"),
    }
}

/// A typed read as the vectors write it.
fn typed_read(package: &CheckedPackageV2) -> Value {
    match package.protocol_correlation_provenance() {
        ProtocolCorrelationProvenance::Unavailable(unavailable) => {
            json!({"outcome": unavailable.as_str()})
        }
        ProtocolCorrelationProvenance::Complete(table) => {
            let groups: Vec<Value> = table
                .groups()
                .map(|group| {
                    let clauses: Vec<Value> = group
                        .clauses()
                        .iter()
                        .map(|row| {
                            json!({
                                "source_ordinal": row.source_ordinal,
                                "canonical_index": row.canonical_index,
                                "alias": row.alias,
                            })
                        })
                        .collect();
                    json!({
                        "control": group.control(),
                        "occurrence": group.occurrence(),
                        "source_map_entry": group.source_entry(),
                        "clauses": clauses,
                    })
                })
                .collect();
            json!({"outcome": "complete", "groups": groups})
        }
    }
}

/// The expected read of a vector, without the `package` annotation the
/// dependency case adds.
fn expected_read(expect: &Value) -> Value {
    let mut read = expect["read"].clone();
    read.as_object_mut().expect("read").remove("package");
    read
}

fn pointer_of(refusal: &CheckedPackageRefusal) -> String {
    refusal.loci[0]
        .path
        .as_ref()
        .expect("refusal locus")
        .to_string()
}

fn assert_refusal(id: &str, refusal: &CheckedPackageRefusal, expect: &Value) {
    assert_eq!(code_word(refusal.code), expect["code"], "{id}: code");
    assert_eq!(
        refusal.cause.map(cause_word),
        expect["cause"].as_str(),
        "{id}: cause"
    );
    assert_eq!(
        pointer_of(refusal),
        expect["locus"].as_str().unwrap(),
        "{id}: locus"
    );
}

fn case<'a>(vectors: &'a Value, group: &str, id: &str) -> &'a Value {
    vectors[group]
        .as_array()
        .expect("group")
        .iter()
        .find(|case| case["id"] == id)
        .unwrap_or_else(|| panic!("{id}"))
}

/// Trace: FR-378-AC-1
/// Provenance: FSpec FR-831-AC-1, FR-831-AC-2, FR-831-AC-3, FR-831-AC-9
#[trace("FR-378-AC-1")]
#[test]
fn correlation_positive_vectors_read_as_published() {
    let vectors = vectors();
    let positive = vectors["positive"].as_array().expect("positive");
    assert_eq!(positive.len(), 12, "every published positive case runs");
    for case in positive {
        let id = case["id"].as_str().expect("id");
        let package = case_package(&vectors, case);
        // A dependency case reads the dependency as its own package; the other
        // cases read the root named by the case.
        let admitted = if case["package"] == "PC-ROOT" {
            admitted_case(&vectors, &package)
        } else {
            admitted(&package)
        };
        let expected = &case["expect"];
        let expected_read = expected_read(expected);
        let actual = if id == "CO-P12-root-member-dependency-without" {
            // The root's table is `[]`; the dependency it selects carries none.
            let root = typed_read(&admitted);
            let dependency = admitted
                .direct_dependencies()
                .next()
                .expect("selected dependency");
            assert_eq!(
                typed_read(dependency),
                json!({"outcome": UnavailableCorrelationProvenance::NAME}),
                "{id}: a dependency without a member is unavailable whatever the root carries"
            );
            root
        } else {
            typed_read(&admitted)
        };
        assert_eq!(actual, expected_read, "{id}");
        if id == "CO-P11-root-without-member-over-dependency" {
            assert_eq!(admitted.direct_dependencies().count(), 1, "{id}");
        }
    }
}

/// Trace: FR-378-AC-1
/// Provenance: FSpec FR-831-AC-9
#[trace("FR-378-AC-1")]
#[test]
fn correlation_dependency_is_read_from_its_own_member() {
    let vectors = vectors();
    let case = case(&vectors, "positive", "CO-P10-dependency-own-table");
    // The dependency's own member, edit applied to PC-DEP.
    let package = case_package(&vectors, case);
    let own = admitted(&package);
    assert_eq!(typed_read(&own), expected_read(&case["expect"]));
    // A root that names the dependency's control refuses; the root never
    // supplies a dependency control from its own member.
    let root_case = case_named(
        &vectors,
        "reader_refusals",
        "CO-R03-root-names-dependency-control",
    );
    let root = case_package(&vectors, root_case);
    let mut evidence = evidence(&root);
    evidence
        .insert_dependency_package("acme/flow", Arc::new(own))
        .expect("dependency evidence");
    let CheckedPackageV2BudgetedReadResult::Refused(refusal) =
        read_with_evidence(&root, &evidence)
    else {
        panic!("a root member naming a dependency control refuses");
    };
    assert_refusal("CO-R03", &refusal, &root_case["expect"]);
}

fn case_named<'a>(vectors: &'a Value, group: &str, id: &str) -> &'a Value {
    case(vectors, group, id)
}

/// Trace: FR-378-AC-2
/// Provenance: FSpec FR-831-AC-3, FR-831-AC-4, FR-831-AC-5, FR-831-AC-9
#[trace("FR-378-AC-2")]
#[test]
fn correlation_reader_refusals_name_code_cause_and_locus() {
    let vectors = vectors();
    let cases = vectors["reader_refusals"].as_array().expect("refusals");
    assert_eq!(cases.len(), 21, "every published refusal case runs");
    for case in cases {
        let id = case["id"].as_str().expect("id");
        let package = case_package(&vectors, case);
        let result = read_case(&vectors, &package);
        let CheckedPackageV2BudgetedReadResult::Refused(refusal) = result else {
            panic!("{id}: expected a refusal, got {result:?}");
        };
        let expect = &case["expect"];
        assert_refusal(id, &refusal, expect);
        if let Some(retained) = expect.get("retained") {
            assert_eq!(
                refusal
                    .locus
                    .as_ref()
                    .map(|control| serde_json::to_value(control).unwrap()),
                Some(retained["control"].clone()),
                "{id}: retained control"
            );
            let Some(detail) = refusal.protocol_detail.as_deref() else {
                panic!("{id}: retained occurrence and index");
            };
            let CheckedProtocolRefusalDetail::CorrelationCoverage {
                control,
                occurrence,
                canonical_index,
            } = detail
            else {
                panic!("{id}: coverage detail, got {detail:?}");
            };
            assert_eq!(
                serde_json::to_value(control).unwrap(),
                retained["control"],
                "{id}"
            );
            assert_eq!(
                serde_json::to_value(occurrence).unwrap(),
                retained["occurrence"],
                "{id}"
            );
            assert_eq!(json!(canonical_index), retained["canonical_index"], "{id}");
        }
    }
}

/// Trace: FR-378-AC-2
/// Provenance: FSpec FR-831-AC-6
#[trace("FR-378-AC-2")]
#[test]
fn correlation_schema_decisions_are_malformed_wire_at_the_first_error() {
    let vectors = vectors();
    let invalid = vectors["schema_invalid"]
        .as_array()
        .expect("schema_invalid");
    assert_eq!(invalid.len(), 12, "every published schema case runs");
    for case in invalid {
        let id = case["id"].as_str().expect("id");
        let package = case_package(&vectors, case);
        let refusal = refused(&package);
        assert_eq!(code_word(refusal.code), "malformed_wire", "{id}");
        assert_eq!(
            pointer_of(&refusal),
            case["expect"]["locus"].as_str().expect("locus"),
            "{id}: first schema error path"
        );
    }
    let valid = vectors["schema_valid"].as_array().expect("schema_valid");
    assert_eq!(valid.len(), 3);
    // Schema-valid is not reader-admitted: `[]` over nonempty related (CO-R20)
    // and a safe-integer ordinal gap (CO-S02) are schema-valid and refused by
    // the reader; only the rows of CO-P04 admit.
    let expected = [
        (
            "CO-S00-present-empty",
            Some(("invalid-value", "/protocol_correlation_occurrences")),
        ),
        ("CO-S01-every-form", None),
        (
            "CO-S02-max-safe-ordinal",
            Some((
                "invalid-value",
                "/protocol_correlation_occurrences/0/source_ordinal",
            )),
        ),
    ];
    for case in valid {
        let id = case["id"].as_str().expect("id");
        let package = case_package(&vectors, case);
        let (_, refusal) = expected
            .iter()
            .find(|(name, _)| *name == id)
            .map(|(n, r)| (n, r))
            .expect(id);
        match refusal {
            None => {
                assert!(
                    matches!(
                        admitted(&package).protocol_correlation_provenance(),
                        ProtocolCorrelationProvenance::Complete(_)
                    ),
                    "{id}"
                );
            }
            Some((cause, locus)) => {
                let refusal = refused(&package);
                assert_eq!(code_word(refusal.code), "invalid_package", "{id}");
                assert_eq!(refusal.cause.map(cause_word), Some(*cause), "{id}");
                assert_eq!(pointer_of(&refusal), *locus, "{id}");
            }
        }
    }
}

/// Trace: FR-378-AC-3
/// Provenance: FSpec FR-831-AC-1, FR-831-AC-12
#[trace("FR-378-AC-3")]
#[test]
fn correlation_consumer_refuses_an_absent_member_over_nonempty_related_only() {
    let vectors = vectors();
    let cases = vectors["consumer"]["cases"].as_array().expect("consumer");
    assert!(!cases.is_empty());
    for case in cases {
        let id = case["id"].as_str().expect("id");
        let package = case_package(&vectors, case);
        let admitted = admitted(&package);
        let control: CheckedNodeId =
            serde_json::from_value(case["needs"]["control"].clone()).expect("needed control");
        let result = admitted.protocol_correlation_clauses(&control);
        let expect = &case["expect"];
        match expect["outcome"].as_str().expect("outcome") {
            "refuse" => {
                assert_eq!(
                    expect["name"],
                    UnavailableCorrelationProvenance::NAME,
                    "{id}"
                );
                assert_eq!(
                    result.err(),
                    Some(ProtocolCorrelationReadError::Unavailable(
                        UnavailableCorrelationProvenance
                    )),
                    "{id}"
                );
            }
            "proceed" => {
                let rows = result.unwrap_or_else(|error| panic!("{id}: {error}"));
                let actual: Vec<Value> = rows
                    .iter()
                    .map(|row| {
                        json!({
                            "source_ordinal": row.source_ordinal,
                            "canonical_index": row.canonical_index,
                            "alias": row.alias,
                        })
                    })
                    .collect();
                assert_eq!(json!(actual), expect["clauses"], "{id}");
            }
            other => panic!("{id}: unknown outcome {other}"),
        }
    }
}

/// Trace: FR-378-AC-5
#[trace("FR-378-AC-5")]
#[test]
fn correlation_member_is_the_only_difference_between_invariance_pairs() {
    let vectors = vectors();
    let cases = vectors["invariance"].as_array().expect("invariance");
    assert_eq!(cases.len(), 3, "every published invariance case runs");
    for case in cases {
        let id = case["id"].as_str().expect("id");
        let name = case["package"].as_str().expect("package");
        let build = |edit: &str| {
            let mut package = package(&vectors, name);
            apply(&mut package, case[edit].as_array().expect("edit"));
            package
        };
        let (a, b) = (build("editA"), build("editB"));
        let (read_a, read_b) = (admitted(&a), admitted(&b));
        let strip = |package: &Value| {
            let mut package = package.clone();
            package.as_object_mut().expect("object").remove(MEMBER);
            package
        };
        assert_eq!(strip(&a), strip(&b), "{id}: every other member is equal");
        assert_ne!(a.get(MEMBER), b.get(MEMBER), "{id}: the member differs");
        assert_ne!(bytes(&a), bytes(&b), "{id}: the package bytes differ");
        assert_eq!(
            read_a.direct_dependencies().count(),
            read_b.direct_dependencies().count(),
            "{id}"
        );
        assert_ne!(
            typed_read(&read_a),
            typed_read(&read_b),
            "{id}: only the provenance read differs"
        );
    }
}

/// Trace: FR-378-AC-1
#[trace("FR-378-AC-1")]
#[test]
fn correlation_group_carries_every_region_of_its_source_map_entry() {
    let vectors = vectors();
    let case = case_named(&vectors, "positive", "CO-P04-every-form");
    let mut package = case_package(&vectors, case);
    let entry = package["source_map"]
        .as_array_mut()
        .expect("source_map")
        .iter_mut()
        .find(|entry| {
            entry["role"] == "declaration"
                && entry["node_id"]["path"]
                    .as_array()
                    .and_then(|path| path.last())
                    == Some(&json!("Advised"))
        })
        .expect("the Advised declaration entry");
    let regions = entry["regions"].as_array_mut().expect("regions");
    let mut second = regions[0].clone();
    second["start"] = json!(300);
    second["end"] = json!(301);
    regions.push(second);
    let expected_entry = entry.clone();
    let read = typed_read(&admitted(&package));
    let groups = read["groups"].as_array().expect("groups");
    let group = groups
        .iter()
        .find(|group| {
            group["control"]["path"].as_array().and_then(|p| p.last()) == Some(&json!("Advised"))
        })
        .expect("Advised group");
    assert_eq!(group["source_map_entry"], expected_entry);
    assert_eq!(
        group["source_map_entry"]["regions"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );
}

/// Trace: FR-378-AC-1
/// Provenance: FSpec FR-831-AC-9
#[trace("FR-378-AC-1")]
#[test]
fn correlation_root_without_member_reads_the_dependency_member_from_the_dependency() {
    let vectors = vectors();
    let own = case(&vectors, "positive", "CO-P10-dependency-own-table");
    let rows = own["edit"][0]["value"].clone();
    assert!(rows.as_array().is_some_and(|rows| !rows.is_empty()));
    let root = case_package(
        &vectors,
        case(
            &vectors,
            "positive",
            "CO-P11-root-without-member-over-dependency",
        ),
    );
    assert!(root.get(MEMBER).is_none(), "the root carries no member");
    let CheckedPackageV2BudgetedReadResult::Admitted(root_read) =
        read_case_over(&vectors, &root, Some(&rows))
    else {
        panic!("the root admits over a dependency with a member");
    };
    assert_eq!(
        typed_read(&root_read),
        json!({"outcome": UnavailableCorrelationProvenance::NAME}),
        "the root has no member and inherits none"
    );
    let dependency = root_read.direct_dependencies().next().expect("dependency");
    let read = typed_read(dependency);
    assert_eq!(
        read,
        expected_read(&own["expect"]),
        "the dependency's own table"
    );
    // The group's whole entry is the dependency's own, not the root's.
    let group = &read["groups"][0];
    assert_eq!(
        group["source_map_entry"]["node_id"], group["control"],
        "the entry belongs to the dependency's control"
    );
}

/// Trace: FR-378-AC-3
/// Provenance: FSpec FR-831-AC-1
#[trace("FR-378-AC-3")]
#[test]
fn correlation_clause_read_answers_only_for_eligible_controls_of_the_package() {
    let vectors = vectors();
    let complete = case_package(&vectors, case(&vectors, "positive", "CO-P04-every-form"));
    let package = admitted(&complete);
    let id = |value: &Value| -> CheckedNodeId {
        serde_json::from_value(value.clone()).expect("node id")
    };
    // A node the package does not hold, a foreign package's node, and the
    // controls whose operators FR-831 does not make eligible.
    for name in [
        "CO-R01-absent-control",
        "CO-R02-foreign-package-control",
        "CO-R04-role-control",
        "CO-R05-check-control",
        "CO-R06-commit-control",
        "CO-R07-sequence-control",
    ] {
        let refused = case(&vectors, "reader_refusals", name);
        let control = id(&refused["edit"][0]["value"][0]["control"]);
        assert_eq!(
            package.protocol_correlation_clauses(&control).err(),
            Some(ProtocolCorrelationReadError::NotAnEligibleControl),
            "{name}"
        );
        assert_eq!(
            ProtocolCorrelationReadError::NotAnEligibleControl.to_string(),
            "not_an_eligible_control"
        );
        let ProtocolCorrelationProvenance::Complete(table) =
            package.protocol_correlation_provenance()
        else {
            panic!("the package carries the member");
        };
        assert!(table.group(&control, 0).is_none(), "{name}: no group");
    }
    // An eligible control answers with its clauses in source order, and the
    // group is found by control and occurrence ordinal.
    let advised = id(&json!({
        "package": "example",
        "path": ["Example", "OrderFlow", "run", "Main", "Advised"],
        "ordinal": 0
    }));
    let clauses = package
        .protocol_correlation_clauses(&advised)
        .expect("an eligible control");
    assert_eq!(
        clauses.iter().map(|row| &*row.alias).collect::<Vec<_>>(),
        ["notice", "holder"]
    );
    let ProtocolCorrelationProvenance::Complete(table) = package.protocol_correlation_provenance()
    else {
        panic!("complete");
    };
    assert_eq!(table.len(), 6);
    assert!(!table.is_empty());
    assert_eq!(
        table.group(&advised, 0).map(|group| group.clauses().len()),
        Some(2)
    );
    assert!(table.group(&advised, 1).is_none(), "no second occurrence");
}
