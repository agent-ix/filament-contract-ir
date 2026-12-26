// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! The source-map comparisons the requirement-record checks make.

use super::super::source_map::validate_source_map_entries;
use super::super::{CheckedPackageEvidence, CheckedPackageReadLimits};
use super::*;
use ix_trace_rs::trace;
use serde_json::{json, Value};

fn name(text: &str) -> Value {
    json!({"package":"p","path":[text],"ordinal":0})
}

fn reference(target: &Value) -> Value {
    json!({"term":"reference","target":target})
}

fn aggregate(members: Vec<Value>) -> Value {
    json!({"term":"aggregate","members":members})
}

fn bindings(members: Vec<(&str, Value)>) -> Value {
    aggregate(
        members
            .into_iter()
            .map(|(name, value)| json!({"term":"binding","name":name,"value":value}))
            .collect(),
    )
}

fn literal(kind: &str, value: Value) -> Value {
    json!({"term":"literal","type":name("boolean"),"value_kind":kind,"value":value})
}

/// A graph and its sidecars as `validate` takes them.
#[derive(Default)]
struct Package {
    nodes: Vec<RawSemanticNodeV2>,
    kinds: Vec<CheckedNodeKind>,
    terms: Vec<CheckedTerm>,
    operand_rows: Vec<Vec<CheckedOperandEntry>>,
    rows: Vec<RequirementItemWireRow>,
}

impl Package {
    /// Adds a node with at most one occurrence and returns its position.
    fn node(
        &mut self,
        node_id: &Value,
        kind: CheckedNodeKind,
        occurrence: Option<(&str, u64)>,
        body: Value,
        operands: &[usize],
    ) -> usize {
        let occurrences = occurrence
            .into_iter()
            .map(|(role, ordinal)| json!({"role":role,"ordinal":ordinal}))
            .collect::<Vec<_>>();
        let node = json!({
            "node_id":node_id,
            "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"claim",
            "semantic_form":"operation_contract",
            "semantic_type":name("boolean"),
            "dependencies":[],
            "occurrences":occurrences,
            "body":{}
        });
        self.nodes
            .push(serde_json::from_value(node).expect("fixture node"));
        self.kinds.push(kind);
        self.terms
            .push(serde_json::from_value(body).expect("fixture body"));
        self.operand_rows.push(
            operands
                .iter()
                .map(|&operand| CheckedOperandEntry::Node(operand as u64))
                .collect(),
        );
        self.nodes.len() - 1
    }

    fn row(&mut self, claim: &Value, role: &str, kind: CapabilityKind, record: &Value) {
        let id = |id: &Value| serde_json::from_value(id.clone()).expect("fixture id");
        self.rows.push(RequirementItemWireRow {
            claim: RequirementClaimKey {
                node: id(claim),
                occurrence: serde_json::from_value(json!({"role":role,"ordinal":0}))
                    .expect("fixture occurrence"),
            },
            kind,
            extent: RequirementExtentWire::Bounded,
            record: Some(id(record)),
        });
    }

    /// `count` operation-contract records, each of its own claim, and `count`
    /// value-validity records, each of its own scalar application in the body
    /// of one function.
    fn with_records(count: usize) -> Self {
        let mut package = Self::default();
        let boolean = name("boolean");
        let boolean_at = package.node(
            &boolean,
            CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean),
            None,
            aggregate(Vec::new()),
            &[],
        );
        for ordinal in 0..count {
            let claim = name(&format!("a{ordinal:05}"));
            let claim_at = package.node(
                &claim,
                CheckedNodeKind::State(super::super::StateForm::StateClause),
                Some(("claim", 0)),
                aggregate(Vec::new()),
                &[],
            );
            let record = json!({"package":"p","path":[
                "claim","operation_contract",{"node":claim_at},"claim","0",
                "bound",{"node":boolean_at},"invariant","true","operation","none",
                "objects","0","populations","0","extent","bounded"
            ],"ordinal":0});
            package.node(
                &record,
                CheckedNodeKind::Claim(super::super::ClaimForm::OperationContract),
                Some(("generated", ordinal as u64)),
                bindings(vec![
                    ("claim", reference(&claim)),
                    (
                        "occurrence",
                        bindings(vec![
                            ("role", literal("string", json!("claim"))),
                            ("ordinal", literal("integer", json!(0))),
                        ]),
                    ),
                    ("result_bound", reference(&boolean)),
                    ("invariant", literal("boolean", json!(true))),
                    ("operation", aggregate(Vec::new())),
                    ("model_objects", aggregate(Vec::new())),
                    ("populations", aggregate(Vec::new())),
                ]),
                &[claim_at, boolean_at],
            );
            package.row(&claim, "claim", CapabilityKind::OperationContract, &record);
        }
        let application = |ordinal: usize| name(&format!("b{ordinal:05}"));
        let owner = name("owner");
        package.node(
            &owner,
            CheckedNodeKind::Function(super::super::FunctionForm::PureFunction),
            None,
            bindings(vec![("body", reference(&application(0)))]),
            &[],
        );
        for ordinal in 0..count {
            let next = (ordinal + 1 < count).then(|| reference(&application(ordinal + 1)));
            package.node(
                &application(ordinal),
                CheckedNodeKind::Expression(super::super::ExpressionForm::Binary),
                Some(("expression", 0)),
                json!({
                    "term":"application","operator":"binary",
                    "operation":{"identity":"filament.op.integer.add","laws":[],"mode":null,
                        "member":null,"leaves":[]},
                    "result_type":boolean,
                    "arguments":next.into_iter().collect::<Vec<_>>()
                }),
                &[],
            );
            let record = name(&format!("record{ordinal:05}"));
            package.node(
                &record,
                CheckedNodeKind::Claim(super::super::ClaimForm::ValueValidity),
                Some(("generated", ordinal as u64)),
                bindings(vec![
                    ("owner", reference(&owner)),
                    ("application", reference(&application(ordinal))),
                    ("occurrence", literal("integer", json!(0))),
                    ("result_bound", reference(&boolean)),
                    ("conversion", aggregate(Vec::new())),
                    ("path_condition", aggregate(Vec::new())),
                    ("extent_roots", aggregate(Vec::new())),
                    ("objects", aggregate(Vec::new())),
                ]),
                &[],
            );
            package.row(
                &application(ordinal),
                "expression",
                CapabilityKind::ValueValidity,
                &record,
            );
        }
        package
    }

    /// Runs the record checks to admission and returns the source-map entries,
    /// the lookups made in them and the keys those lookups compared.
    fn admit(&self) -> (u64, u64, u64) {
        let source: CheckedSourceRef =
            serde_json::from_value(json!({"authority":"test","identity":"source"}))
                .expect("fixture source");
        let source_map = self
            .nodes
            .iter()
            .flat_map(|node| {
                node.occurrences.iter().map(|occurrence| {
                    serde_json::from_value(json!({
                        "node_id":node.node_id,
                        "role":occurrence.role,
                        "ordinal":occurrence.ordinal,
                        "regions":[{"source":source,"start":0,"end":1}]
                    }))
                    .expect("fixture source entry")
                })
            })
            .collect::<Vec<CheckedSourceMapEntry>>();
        let structural_keys = self
            .nodes
            .iter()
            .map(|node| std::sync::Arc::new(node.node_id.clone()))
            .collect::<Vec<_>>();
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        let mut cx = ReadContext::bounded(&bounds, &storage);
        let sources = validate_source_map_entries(
            self.nodes
                .iter()
                .map(|node| (&node.node_id, node.occurrences.as_slice())),
            &source_map,
            std::slice::from_ref(&source),
            CheckedPackageReadLimits::bounded(),
            &mut cx,
        )
        .expect("the source map is the occurrence set");
        let index = GraphIndex::build(self.nodes.iter().map(|node| &node.node_id), &mut cx)
            .expect("fixture graph index");
        read_probe::take(&read_probe::SOURCE_LOOKUPS);
        read_probe::take(&read_probe::SOURCE_KEYS);
        validate(
            Some(&self.rows),
            None,
            &self.nodes,
            &self.kinds,
            &self.terms,
            &index,
            &structural_keys,
            &self.operand_rows,
            &source_map,
            &sources,
            &CheckedPackageEvidence::new(),
            &mut cx,
        )
        .expect("the records admit");
        (
            source_map.len() as u64,
            read_probe::take(&read_probe::SOURCE_LOOKUPS),
            read_probe::take(&read_probe::SOURCE_KEYS),
        )
    }
}

#[trace("TC-488", "FR-038-AC-688")]
#[test]
fn records_find_their_source_entries_by_search_and_not_by_a_scan() {
    const RECORDS: usize = 64;
    let keys = [RECORDS, 2 * RECORDS].map(|count| {
        let (entries, lookups, keys) = Package::with_records(count).admit();
        assert_eq!(entries, 4 * count as u64);
        // An operation contract looks up itself and its claim, a scalar record
        // its application. A scan in place of one of them is a lookup missing.
        assert_eq!(lookups, 3 * count as u64, "{count} records of each kind");
        assert!(
            keys <= lookups * u64::from(entries.ilog2() + 1),
            "{lookups} lookups in {entries} entries compared {keys} keys"
        );
        keys
    });
    assert!(
        keys[1] < 3 * keys[0],
        "{} keys for {RECORDS} records of each kind, {} for twice as many",
        keys[0],
        keys[1]
    );
}
