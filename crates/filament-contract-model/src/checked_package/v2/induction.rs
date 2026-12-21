// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! The shared induction body and its strict signature check.

use super::graph_storage::GraphIndex;
use super::stage_storage::{self, Path};
use super::{
    BoundedDomainForm, CheckedNodeId, CheckedNodeKind, CheckedNodePathSegment,
    CheckedOccurrenceRole, CheckedPackageRefusalCode, CheckedPackageV2, CheckedTerm, FunctionForm,
    RawSemanticNodeV2, ReadContext, RelationForm, ScalarTypeForm, ValueForm,
};
use crate::checked_package::common::ValidationFailure;
use ix_trace_rs::implements;
use std::sync::Arc;

const MEMBERS: [&str; 4] = ["property", "base", "step", "order"];

/// The four admitted function references of an induction declaration.
#[derive(Clone, Copy, Debug)]
pub struct CheckedInduction<'a> {
    targets: [&'a CheckedNodeId; 4],
}

impl<'a> CheckedInduction<'a> {
    /// The unary property predicate.
    #[implements("FR-038-AC-683")]
    pub fn property(self) -> &'a CheckedNodeId {
        self.targets[0]
    }
    /// The unary base predicate.
    #[implements("FR-038-AC-683")]
    pub fn base(self) -> &'a CheckedNodeId {
        self.targets[1]
    }
    /// The binary step predicate.
    #[implements("FR-038-AC-683")]
    pub fn step(self) -> &'a CheckedNodeId {
        self.targets[2]
    }
    /// The unary integer-valued order function.
    #[implements("FR-038-AC-683")]
    pub fn order(self) -> &'a CheckedNodeId {
        self.targets[3]
    }
}

impl CheckedTerm {
    /// Build the shared, fixed-size induction body from owned function references.
    #[implements("FR-038-AC-683")]
    pub fn induction(
        property: CheckedNodeId,
        base: CheckedNodeId,
        step: CheckedNodeId,
        order: CheckedNodeId,
    ) -> Self {
        Self::Aggregate {
            members: MEMBERS
                .into_iter()
                .zip([property, base, step, order])
                .map(|(name, target)| Self::Binding {
                    name: name.into(),
                    binder: None,
                    value: Box::new(Self::Reference { target }),
                })
                .collect(),
            temporal_profile: None,
        }
    }

    /// Borrow a body with exactly the four ordered induction role bindings.
    #[implements("FR-038-AC-683")]
    pub fn induction_body(&self) -> Option<CheckedInduction<'_>> {
        let Self::Aggregate {
            members,
            temporal_profile: None,
        } = self
        else {
            return None;
        };
        if members.len() != MEMBERS.len() {
            return None;
        }
        let mut targets = [None; 4];
        for ((member, expected), target) in members.iter().zip(MEMBERS).zip(&mut targets) {
            let Self::Binding {
                name,
                binder: None,
                value,
            } = member
            else {
                return None;
            };
            if name.as_ref() != expected {
                return None;
            }
            let Self::Reference { target: found } = value.as_ref() else {
                return None;
            };
            *target = Some(found);
        }
        let [Some(property), Some(base), Some(step), Some(order)] = targets else {
            return None;
        };
        Some(CheckedInduction {
            targets: [property, base, step, order],
        })
    }
}

impl CheckedPackageV2 {
    /// Borrow the validated members of a typed induction node, without allocation.
    #[implements("FR-038-AC-683")]
    pub fn induction_body(&self, node: &CheckedNodeId) -> Option<CheckedInduction<'_>> {
        if self.node_kind(node) != Some(CheckedNodeKind::Relation(RelationForm::Induction)) {
            return None;
        }
        self.term(node)?.induction_body()
    }
}

#[implements("FR-038-AC-683")]
fn failure(
    cx: &mut ReadContext<'_>,
    owner: &RawSemanticNodeV2,
    position: usize,
) -> ValidationFailure {
    stage_storage::refuse_at(
        cx,
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        None,
        Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(position)
            .key("body"),
        &owner.node_id,
    )
}

/// Read only the parameter domains needed by the induction rule. The function
/// bodies remain owned and checked by the ordinary function contract.
#[derive(Clone, Copy)]
struct SignatureGraph<'a, 'g> {
    nodes: &'a [RawSemanticNodeV2],
    kinds: &'a [CheckedNodeKind],
    terms: &'a [Option<CheckedTerm>],
    index: &'a GraphIndex<'g>,
}

#[implements("FR-038-AC-683")]
fn signature(
    graph: SignatureGraph<'_, '_>,
    owner: &RawSemanticNodeV2,
    owner_position: usize,
    function: usize,
    arity: usize,
    cx: &mut ReadContext<'_>,
) -> Result<[Option<usize>; 2], ValidationFailure> {
    let SignatureGraph {
        nodes,
        kinds,
        terms,
        index,
    } = graph;
    let at = Path::root()
        .key("semantic_graph")
        .key("nodes")
        .index(owner_position)
        .key("body");
    let Some(CheckedTerm::Aggregate {
        members,
        temporal_profile: None,
    }) = terms.get(function).and_then(Option::as_ref)
    else {
        return Err(failure(cx, owner, owner_position));
    };
    let mut domains = [None; 2];
    let mut found = false;
    for member in members {
        stage_storage::charge_at(cx, at)?;
        let CheckedTerm::Binding {
            name,
            binder: None,
            value,
        } = member
        else {
            return Err(failure(cx, owner, owner_position));
        };
        if name.as_ref() != "parameters" {
            continue;
        }
        if found {
            return Err(failure(cx, owner, owner_position));
        }
        found = true;
        let CheckedTerm::Aggregate {
            members,
            temporal_profile: None,
        } = value.as_ref()
        else {
            return Err(failure(cx, owner, owner_position));
        };
        if members.len() != arity {
            return Err(failure(cx, owner, owner_position));
        }
        let mut first_parameter = None;
        for (parameter, domain) in members.iter().zip(&mut domains) {
            stage_storage::charge_at(cx, at)?;
            let CheckedTerm::Reference { target } = parameter else {
                return Err(failure(cx, owner, owner_position));
            };
            let Some(position) = index.get_charged(target, cx)? else {
                return Err(failure(cx, owner, owner_position));
            };
            if first_parameter == Some(position) {
                return Err(failure(cx, owner, owner_position));
            }
            first_parameter.get_or_insert(position);
            if kinds.get(position) != Some(&CheckedNodeKind::Value(ValueForm::Parameter)) {
                return Err(failure(cx, owner, owner_position));
            }
            *domain = index.get_charged(&nodes[position].semantic_type, cx)?;
            if domain.is_none() {
                return Err(failure(cx, owner, owner_position));
            }
        }
    }
    if !found {
        return Err(failure(cx, owner, owner_position));
    }
    Ok(domains)
}

#[implements("FR-038-AC-683")]
pub(super) fn validate(
    nodes: &[RawSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    terms: &[Option<CheckedTerm>],
    index: &GraphIndex<'_>,
    keys: &[Arc<CheckedNodeId>],
    cx: &mut ReadContext<'_>,
) -> Result<(), ValidationFailure> {
    let signatures = SignatureGraph {
        nodes,
        kinds,
        terms,
        index,
    };
    for (position, owner) in nodes.iter().enumerate() {
        if kinds.get(position) != Some(&CheckedNodeKind::Relation(RelationForm::Induction)) {
            continue;
        }
        cx.at_node(position, "relation");
        let at = Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(position)
            .key("body");
        stage_storage::charge_at(cx, at)?;
        let Some(body) = terms
            .get(position)
            .and_then(Option::as_ref)
            .and_then(CheckedTerm::induction_body)
        else {
            return Err(failure(cx, owner, position));
        };
        let Some(key) = keys.get(position) else {
            return Err(failure(cx, owner, position));
        };
        let [
            CheckedNodePathSegment::Name(family),
            CheckedNodePathSegment::Name(form),
            CheckedNodePathSegment::Name(name),
            CheckedNodePathSegment::Node(property),
            CheckedNodePathSegment::Node(base),
            CheckedNodePathSegment::Node(step),
            CheckedNodePathSegment::Node(order),
        ] = key.path.as_slice()
        else {
            return Err(failure(cx, owner, position));
        };
        if family.as_ref() != "relation"
            || form.as_ref() != "induction"
            || key.ordinal != 0
            || index.get_charged(&owner.semantic_type, cx)? != Some(position)
            || !owner.declaration.as_ref().is_some_and(|declaration| {
                declaration.qualified_name.len() == 1
                    && declaration.qualified_name[0].as_ref() == name.as_ref()
            })
            || owner.occurrences.len() != 1
            || owner.occurrences[0].role != CheckedOccurrenceRole::Declaration
            || owner.occurrences[0].ordinal != 0
        {
            return Err(failure(cx, owner, position));
        }
        let mut domain = None;
        let mut referenced = [0; 4];
        for (role, (target, identity)) in body
            .targets
            .into_iter()
            .zip([property, base, step, order])
            .enumerate()
        {
            stage_storage::charge_at(cx, at)?;
            let Some(function) = index.get_charged(target, cx)? else {
                return Err(failure(cx, owner, position));
            };
            referenced[role] = function;
            let Some(target_key) = keys.get(function) else {
                return Err(failure(cx, owner, position));
            };
            if !cx.compare_ids(identity, target_key)?.is_eq() {
                return Err(failure(cx, owner, position));
            }
            let valid_kind = if role == 3 {
                matches!(
                    kinds.get(function),
                    Some(CheckedNodeKind::Function(
                        FunctionForm::PureFunction | FunctionForm::RecursiveFunction
                    ))
                )
            } else {
                kinds.get(function) == Some(&CheckedNodeKind::Function(FunctionForm::Predicate))
            };
            let Some(result_type) = index.get_charged(&nodes[function].semantic_type, cx)? else {
                return Err(failure(cx, owner, position));
            };
            let valid_result = if role == 3 {
                matches!(
                    kinds.get(result_type),
                    Some(
                        CheckedNodeKind::ScalarType(ScalarTypeForm::Integer)
                            | CheckedNodeKind::BoundedDomain(BoundedDomainForm::IntegerRange)
                    )
                )
            } else {
                kinds.get(result_type)
                    == Some(&CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean))
            };
            if !valid_kind || !valid_result {
                return Err(failure(cx, owner, position));
            }
            let parameters = signature(
                signatures,
                owner,
                position,
                function,
                if role == 2 { 2 } else { 1 },
                cx,
            )?;
            if role == 0 {
                domain = parameters[0];
            }
            if parameters[0] != domain || (role == 2 && parameters[1] != domain) {
                return Err(failure(cx, owner, position));
            }
        }
        // Four fixed slots keep sorting and deduplication inside the original
        // read context without allocating an input-sized dependency table.
        for right in 1..referenced.len() {
            let mut cursor = right;
            while cursor > 0
                && cx
                    .compare_ids(&keys[referenced[cursor - 1]], &keys[referenced[cursor]])?
                    .is_gt()
            {
                referenced.swap(cursor - 1, cursor);
                cursor -= 1;
            }
        }
        let mut distinct = 0;
        for cursor in 0..referenced.len() {
            if distinct == 0 || referenced[cursor] != referenced[distinct - 1] {
                referenced[distinct] = referenced[cursor];
                distinct += 1;
            }
        }
        if owner.dependencies.len() != distinct {
            return Err(failure(cx, owner, position));
        }
        for (dependency, expected) in owner.dependencies.iter().zip(&referenced[..distinct]) {
            if index.get_charged(dependency, cx)? != Some(*expected) {
                return Err(failure(cx, owner, position));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{CheckedDeclaration, CheckedJson, CheckedOccurrence};
    use super::*;
    use ix_trace_rs::trace;

    fn id(name: &str) -> CheckedNodeId {
        CheckedNodeId {
            package: "test/induction".into(),
            path: vec![CheckedNodePathSegment::Name(name.into())],
            ordinal: 0,
        }
    }

    fn aggregate(members: Vec<CheckedTerm>) -> CheckedTerm {
        CheckedTerm::Aggregate {
            members,
            temporal_profile: None,
        }
    }

    fn function(parameters: &[CheckedNodeId], body: &CheckedNodeId) -> CheckedTerm {
        aggregate(vec![
            CheckedTerm::Binding {
                name: "parameters".into(),
                binder: None,
                value: Box::new(aggregate(
                    parameters
                        .iter()
                        .cloned()
                        .map(|target| CheckedTerm::Reference { target })
                        .collect(),
                )),
            },
            CheckedTerm::Binding {
                name: "body".into(),
                binder: None,
                value: Box::new(CheckedTerm::Reference {
                    target: body.clone(),
                }),
            },
        ])
    }

    struct Fixture {
        nodes: Vec<RawSemanticNodeV2>,
        kinds: Vec<CheckedNodeKind>,
        terms: Vec<Option<CheckedTerm>>,
        keys: Vec<Arc<CheckedNodeId>>,
    }

    impl Fixture {
        fn new() -> Self {
            let ids: Vec<_> = [
                "Boolean", "Integer", "x", "a", "b", "Holds", "IsBase", "Extends", "Measure",
                "True",
            ]
            .into_iter()
            .map(id)
            .collect();
            let mut induction = id("I");
            induction.path = ["relation", "induction", "I"]
                .into_iter()
                .map(|name| CheckedNodePathSegment::Name(name.into()))
                .chain(
                    ids[5..9]
                        .iter()
                        .cloned()
                        .map(|target| CheckedNodePathSegment::Node(Arc::new(target))),
                )
                .collect();
            let keys: Vec<_> = ids
                .iter()
                .cloned()
                .chain([induction])
                .map(Arc::new)
                .collect();
            let kinds = vec![
                CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean),
                CheckedNodeKind::ScalarType(ScalarTypeForm::Integer),
                CheckedNodeKind::Value(ValueForm::Parameter),
                CheckedNodeKind::Value(ValueForm::Parameter),
                CheckedNodeKind::Value(ValueForm::Parameter),
                CheckedNodeKind::Function(FunctionForm::Predicate),
                CheckedNodeKind::Function(FunctionForm::Predicate),
                CheckedNodeKind::Function(FunctionForm::Predicate),
                CheckedNodeKind::Function(FunctionForm::PureFunction),
                CheckedNodeKind::Value(ValueForm::Literal),
                CheckedNodeKind::Relation(RelationForm::Induction),
            ];
            let terms = vec![
                Some(aggregate(vec![])),
                Some(aggregate(vec![])),
                Some(aggregate(vec![])),
                Some(aggregate(vec![])),
                Some(aggregate(vec![])),
                Some(function(&[ids[2].clone()], &ids[9])),
                Some(function(&[ids[2].clone()], &ids[9])),
                Some(function(&[ids[3].clone(), ids[4].clone()], &ids[9])),
                Some(function(&[ids[2].clone()], &ids[2])),
                Some(CheckedTerm::Literal {
                    type_id: ids[0].clone(),
                    value_kind: super::super::LiteralKind::Boolean,
                    value: CheckedJson::from_serializable(&true).unwrap(),
                }),
                Some(CheckedTerm::induction(
                    ids[5].clone(),
                    ids[6].clone(),
                    ids[7].clone(),
                    ids[8].clone(),
                )),
            ];
            let type_positions = [0, 1, 1, 1, 1, 0, 0, 0, 1, 0, 10];
            let nodes = kinds
                .iter()
                .zip(&terms)
                .enumerate()
                .map(|(position, (kind, term))| RawSemanticNodeV2 {
                    node_id: (*keys[position]).clone(),
                    schema_version: "filament.checked-semantic-graph/v2".into(),
                    node_tag: kind.tag().as_wire().into(),
                    semantic_form: kind.form_wire().into(),
                    semantic_type: (*keys[type_positions[position]]).clone(),
                    dependencies: if position == 10 {
                        [7, 5, 6, 8].map(|index| ids[index].clone()).to_vec()
                    } else {
                        vec![]
                    },
                    occurrences: vec![CheckedOccurrence {
                        role: CheckedOccurrenceRole::Declaration,
                        ordinal: 0,
                    }],
                    recursion_group: None,
                    declaration: (position == 10).then(|| CheckedDeclaration {
                        qualified_name: vec!["I".into()],
                    }),
                    owner: None,
                    owner_model: None,
                    check_mode: None,
                    body: CheckedJson::from_serializable(term.as_ref().unwrap()).unwrap(),
                })
                .collect();
            Self {
                nodes,
                kinds,
                terms,
                keys,
            }
        }

        fn check(&self, allowance: u64) -> (Result<(), ValidationFailure>, u64) {
            let index: GraphIndex<'_> = self
                .nodes
                .iter()
                .enumerate()
                .map(|(position, node)| (&node.node_id, position))
                .collect();
            let bounds = crate::checked_package::v2::test_unbounded_bounds();
            let storage = filament_exact::StorageBudget::new(
                filament_exact::StorageClass::Workspace,
                u64::MAX,
            );
            let mut cx = ReadContext::bounded_with_work(&bounds, &storage, allowance);
            let result = validate(
                &self.nodes,
                &self.kinds,
                &self.terms,
                &index,
                &self.keys,
                &mut cx,
            );
            (result, cx.consumed())
        }
    }

    #[test]
    #[trace("FR-038-AC-683", "FR-322-AC-667")]
    fn the_shared_body_round_trips_all_four_member_references() {
        let body = CheckedTerm::induction(id("P"), id("B"), id("S"), id("O"));
        let wire = serde_json::to_value(&body).unwrap();
        assert_eq!(
            wire["members"]
                .as_array()
                .unwrap()
                .iter()
                .map(|member| member["name"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["property", "base", "step", "order"]
        );
        let decoded: CheckedTerm = serde_json::from_value(wire).unwrap();
        let view = decoded.induction_body().unwrap();
        assert_eq!(
            [view.property(), view.base(), view.step(), view.order()],
            [&id("P"), &id("B"), &id("S"), &id("O")]
        );
    }

    #[test]
    #[trace("FR-038-AC-683", "FR-322-AC-667")]
    fn induction_members_keep_the_original_work_allowance() {
        let fixture = Fixture::new();
        let (result, used) = fixture.check(u64::MAX);
        result.expect("matching predicates and integer order admit");
        fixture.check(used).0.expect("exact allowance admits");
        let Err(ValidationFailure::Incomplete(record)) = fixture.check(used - 1).0 else {
            panic!("one denied step must preserve the original incomplete outcome");
        };
        assert_eq!(record.limit_kind, super::super::CheckedPackageLimit::Work);
        assert!(
            record
                .path
                .as_ref()
                .unwrap()
                .as_str()
                .starts_with("/semantic_graph/nodes/10")
        );
    }

    #[test]
    #[trace("FR-038-AC-683", "FR-322-AC-667")]
    fn malformed_induction_roles_signatures_and_identity_are_refused() {
        for defect in 0..7 {
            let mut fixture = Fixture::new();
            match defect {
                0 => {
                    if let Some(CheckedTerm::Aggregate { members, .. }) = &mut fixture.terms[10] {
                        members.swap(0, 1);
                    }
                }
                1 => fixture.kinds[5] = CheckedNodeKind::Function(FunctionForm::PureFunction),
                2 => fixture.terms[7] = Some(function(&[id("a")], &id("True"))),
                3 => fixture.nodes[4].semantic_type = id("Boolean"),
                4 => fixture.nodes[8].semantic_type = id("Boolean"),
                5 => Arc::make_mut(&mut fixture.keys[10]).path.swap(3, 4),
                _ => fixture.terms[7] = Some(function(&[id("a"), id("a")], &id("True"))),
            }
            let Err(ValidationFailure::Refused(refusal)) = fixture.check(u64::MAX).0 else {
                panic!("defect {defect} must refuse")
            };
            assert_eq!(
                refusal.code,
                CheckedPackageRefusalCode::InvalidSemanticGraph
            );
            assert_eq!(
                refusal.loci[0].path.as_ref().unwrap().as_str(),
                "/semantic_graph/nodes/10/body"
            );
        }
    }

    #[test]
    #[trace("FR-038-AC-683", "FR-322-AC-667")]
    fn the_induction_relation_form_is_part_of_public_v2() {
        assert_eq!(
            RelationForm::from_wire("induction").map(RelationForm::as_wire),
            Some("induction")
        );
    }
}
