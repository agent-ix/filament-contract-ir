// SPDX-License-Identifier: AGPL-3.0-or-later
//! Bounded read of admitted callable bodies and operation frames (FR-354).

use super::structural::typed_anchor_body;
use super::{
    CheckedBindingNameKind, CheckedNodeId, CheckedNodeKind, CheckedNodeOwner, CheckedPackageV2,
    CheckedTerm, FunctionForm, LiteralKind, SelectedOperationIdentity,
    SelectedOperationMemberErrorCode, SelectedOperationMembers, StateForm, ValueForm,
};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

/// The admitted identity under which a callable body is read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckedCallableIdentity {
    /// A declared function or a selected model-owned body function.
    Function(CheckedNodeId),
    /// An anonymous entry reached through an admitted monitor plan.
    MonitorEntry {
        /// The admitted monitor-plan root.
        plan: CheckedNodeId,
        /// The selected entry function.
        entry: CheckedNodeId,
    },
    /// A source-declared operation anchor joined to its source-operation row.
    SourceOperation {
        /// The admitted operation anchor.
        anchor: CheckedNodeId,
        /// Authority of the declaring type's `SourceOwner`.
        source_authority: Box<str>,
        /// `<type>::<operation>` as the producer's row states it.
        source_identity: Box<str>,
    },
    /// An operation anchor joined to its original and stage-selected member identities.
    Operation {
        /// The admitted operation anchor.
        anchor: CheckedNodeId,
        /// Original IR identity of the selected model operation member.
        member: Box<str>,
        /// Operation identity selected by the checking stage.
        selected: SelectedOperationIdentity,
    },
}

/// A complete admitted callable read. Handles resolve only in the package read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedCallable {
    /// The function or operation identity.
    pub identity: CheckedCallableIdentity,
    /// Parameter node handles in producer order.
    pub parameters: Vec<CheckedNodeId>,
    /// The admitted callable body node. Ordinary functions may return an
    /// expression or value node; monitor entries return an expression node.
    pub body: CheckedNodeId,
    /// The model context for an operation, absent for a plain function.
    pub context: Option<CheckedNodeId>,
    /// The admitted frame node, absent for a pure function. An empty frame is
    /// represented by `Some` pointing to an empty `CheckedTerm::Frame`.
    pub frame: Option<CheckedNodeId>,
}

/// A selective callable result and its charged projection work.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedCallableRead {
    callable: Option<CheckedCallable>,
    work: u64,
}

impl CheckedCallableRead {
    pub(super) fn new(callable: Option<CheckedCallable>, work: u64) -> Self {
        Self { callable, work }
    }

    /// The selected callable, if the requested node defines one.
    pub fn callable(&self) -> Option<&CheckedCallable> {
        self.callable.as_ref()
    }

    /// Number of charged projection visits, including an absent result.
    pub const fn work(&self) -> u64 {
        self.work
    }
}

/// One complete table or no table at all on refusal.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedCallableTable {
    rows: Vec<CheckedCallable>,
    work: u64,
}

impl CheckedCallableTable {
    /// Callable rows in graph order, with functions before operation anchors.
    pub fn rows(&self) -> &[CheckedCallable] {
        &self.rows
    }

    /// Number of charged projection visits.
    pub const fn work(&self) -> u64 {
        self.work
    }
}

/// Stable reason a callable projection cannot return a complete table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedCallableReadErrorCode {
    /// The requested node does not belong to this admitted package.
    UnknownNode,
    /// A selected callable has no body reference.
    MissingBody,
    /// A body or parameter reference is absent or of the wrong admitted form.
    MalformedBody,
    /// More than one body claims the same selected operation member.
    AmbiguousBody,
    /// An anchor has no canonical selected-operation witness row.
    UnavailableWitness,
    /// A selected model operation has no matching body function.
    MissingSelectedJoin,
    /// A body function or anchor claims a different selected owner.
    ForeignSelectedJoin,
    /// An operation anchor has no valid admitted frame node.
    MissingFrame,
    /// The caller's work limit was exceeded.
    WorkLimit,
}

/// Typed refusal with the first failing node and charged work.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
#[error("callable projection {code:?} at {locus:?} after {work} work units")]
pub struct CheckedCallableReadError {
    /// Stable refusal code.
    pub code: CheckedCallableReadErrorCode,
    /// First failing admitted node.
    pub locus: CheckedNodeId,
    /// Charged work, including the charge that exceeded the limit.
    pub work: u64,
}

pub(super) struct Budget {
    work: u64,
    limit: u64,
}

impl Budget {
    pub(super) fn new(limit: u64) -> Self {
        Self { work: 0, limit }
    }

    pub(super) fn work(&self) -> u64 {
        self.work
    }

    pub(super) fn refusal(
        code: CheckedCallableReadErrorCode,
        locus: &CheckedNodeId,
        work: u64,
    ) -> CheckedCallableReadError {
        CheckedCallableReadError {
            code,
            locus: locus.clone(),
            work,
        }
    }

    pub(super) fn charge(&mut self, locus: &CheckedNodeId) -> Result<(), CheckedCallableReadError> {
        self.work = self.work.saturating_add(1);
        if self.work > self.limit {
            return Err(self.error(CheckedCallableReadErrorCode::WorkLimit, locus));
        }
        Ok(())
    }

    fn error(
        &self,
        code: CheckedCallableReadErrorCode,
        locus: &CheckedNodeId,
    ) -> CheckedCallableReadError {
        CheckedCallableReadError {
            code,
            locus: locus.clone(),
            work: self.work,
        }
    }
}

pub(super) struct ParsedFunction<'a> {
    pub(super) parameters: Vec<CheckedNodeId>,
    pub(super) body: Option<CheckedNodeId>,
    clause: Option<&'a str>,
}

/// An ordinary function's parameters and body root.
pub(super) fn parse_function<'a>(
    package: &'a CheckedPackageV2,
    node: &CheckedNodeId,
    budget: &mut Budget,
) -> Result<ParsedFunction<'a>, CheckedCallableReadError> {
    function_body(package, node, budget, BodyRootPolicy::Ordinary)
}

#[derive(Clone, Copy)]
enum BodyRootPolicy {
    Ordinary,
    MonitorEntry,
}

impl BodyRootPolicy {
    fn accepts(self, kind: Option<CheckedNodeKind>) -> bool {
        match self {
            Self::Ordinary => matches!(
                kind,
                Some(CheckedNodeKind::Expression(_) | CheckedNodeKind::Value(_))
            ),
            Self::MonitorEntry => matches!(kind, Some(CheckedNodeKind::Expression(_))),
        }
    }
}

fn function_body<'a>(
    package: &'a CheckedPackageV2,
    node: &CheckedNodeId,
    budget: &mut Budget,
    body_root_policy: BodyRootPolicy,
) -> Result<ParsedFunction<'a>, CheckedCallableReadError> {
    let Some(CheckedTerm::Aggregate { members, .. }) = package.term(node) else {
        return Err(budget.error(CheckedCallableReadErrorCode::MalformedBody, node));
    };
    let mut parameters = None;
    let mut body = None;
    let mut clause = None;
    for member in members {
        budget.charge(node)?;
        let CheckedTerm::Binding { name, value, .. } = member else {
            return Err(budget.error(CheckedCallableReadErrorCode::MalformedBody, node));
        };
        match name.kind() {
            CheckedBindingNameKind::Parameters => {
                let CheckedTerm::Aggregate { members, .. } = value.as_ref() else {
                    return Err(budget.error(CheckedCallableReadErrorCode::MalformedBody, node));
                };
                let mut ordered = Vec::new();
                for parameter in members {
                    budget.charge(node)?;
                    let CheckedTerm::Reference { target } = parameter else {
                        return Err(budget.error(CheckedCallableReadErrorCode::MalformedBody, node));
                    };
                    if package.node_kind(target)
                        != Some(CheckedNodeKind::Value(ValueForm::Parameter))
                        || !reference_owner_matches(package, node, target)
                    {
                        return Err(budget.error(CheckedCallableReadErrorCode::MalformedBody, node));
                    }
                    ordered.push(target.clone());
                }
                if parameters.replace(ordered).is_some() {
                    return Err(budget.error(CheckedCallableReadErrorCode::MalformedBody, node));
                }
            }
            CheckedBindingNameKind::Body => {
                let CheckedTerm::Reference { target } = value.as_ref() else {
                    return Err(budget.error(CheckedCallableReadErrorCode::MalformedBody, node));
                };
                if !body_root_policy.accepts(package.node_kind(target))
                    || !reference_owner_matches(package, node, target)
                    || body.replace(target.clone()).is_some()
                {
                    return Err(budget.error(CheckedCallableReadErrorCode::MalformedBody, node));
                }
            }
            CheckedBindingNameKind::Clause => {
                let CheckedTerm::Literal {
                    value_kind: LiteralKind::Text,
                    value,
                    ..
                } = value.as_ref()
                else {
                    return Err(budget.error(CheckedCallableReadErrorCode::MalformedBody, node));
                };
                if clause
                    .replace(value.as_str().ok_or_else(|| {
                        budget.error(CheckedCallableReadErrorCode::MalformedBody, node)
                    })?)
                    .is_some()
                {
                    return Err(budget.error(CheckedCallableReadErrorCode::MalformedBody, node));
                }
            }
            CheckedBindingNameKind::Optional | CheckedBindingNameKind::Other(_) => {}
        }
    }
    Ok(ParsedFunction {
        parameters: parameters.unwrap_or_default(),
        body,
        clause,
    })
}

fn reference_owner_matches(
    package: &CheckedPackageV2,
    function: &CheckedNodeId,
    target: &CheckedNodeId,
) -> bool {
    let Some(referenced) = package.node(target) else {
        return false;
    };
    referenced.owner.is_none()
        || package
            .node(function)
            .is_some_and(|function| referenced.owner == function.owner)
}

impl CheckedPackageV2 {
    /// Read one executable source-declared function without operation rows.
    ///
    /// A present node that is not an executable source function has no
    /// callable in the read result. This read does not scan unrelated nodes.
    pub fn source_callable(
        &self,
        node: &CheckedNodeId,
        work_limit: u64,
    ) -> Result<CheckedCallableRead, CheckedCallableReadError> {
        let mut budget = Budget {
            work: 0,
            limit: work_limit,
        };
        budget.charge(node)?;
        let found = self
            .node(node)
            .ok_or_else(|| budget.error(CheckedCallableReadErrorCode::UnknownNode, node))?;
        if !matches!(
            self.node_kind(node),
            Some(CheckedNodeKind::Function(
                FunctionForm::PureFunction
                    | FunctionForm::Predicate
                    | FunctionForm::RecursiveFunction
            ))
        ) || found.declaration.is_none()
            || !matches!(found.owner, Some(CheckedNodeOwner::Source { .. }))
        {
            return Ok(CheckedCallableRead {
                callable: None,
                work: budget.work,
            });
        }
        let parsed = function_body(self, node, &mut budget, BodyRootPolicy::Ordinary)?;
        Ok(CheckedCallableRead {
            callable: parsed.body.map(|body| CheckedCallable {
                identity: CheckedCallableIdentity::Function(node.clone()),
                parameters: parsed.parameters,
                body,
                context: None,
                frame: None,
            }),
            work: budget.work,
        })
    }

    /// Read selected function bodies and model operation anchors as one bounded table.
    ///
    /// Source-owned anchors without a witnessed selected operation member
    /// return `UnavailableWitness`. No row is exposed after any refusal.
    pub fn callable_table(
        &self,
        selected_operations: &SelectedOperationMembers<'_>,
        work_limit: u64,
    ) -> Result<CheckedCallableTable, CheckedCallableReadError> {
        let mut budget = Budget {
            work: 0,
            limit: work_limit,
        };
        let mut rows = Vec::new();
        let mut model_bodies = BTreeMap::<(&str, &str), usize>::new();
        let mut admitted_operations = BTreeSet::<(&str, &str)>::new();
        for model in self.models.selected_models() {
            let Some(root) = self.resolved_graph().nodes.get(model.root) else {
                continue;
            };
            budget.charge(&root.node_id)?;
            for declaration in model.object_types.values() {
                budget.charge(&root.node_id)?;
                for operation in &declaration.operations {
                    budget.charge(&root.node_id)?;
                    admitted_operations.insert((&model.identity, &operation.identity));
                }
            }
        }
        for (position, node) in self.resolved_graph().nodes.iter().enumerate() {
            budget.charge(&node.node_id)?;
            if !matches!(
                self.kinds.get(position),
                Some(CheckedNodeKind::Function(
                    FunctionForm::PureFunction
                        | FunctionForm::Predicate
                        | FunctionForm::RecursiveFunction
                ))
            ) {
                continue;
            }
            let selected = node.declaration.is_some()
                || matches!(node.owner, Some(CheckedNodeOwner::Model { .. }));
            if !selected {
                continue;
            }
            let ParsedFunction {
                parameters,
                body,
                clause,
            } = function_body(self, &node.node_id, &mut budget, BodyRootPolicy::Ordinary)?;
            if let Some(CheckedNodeOwner::Model {
                identity,
                node: member,
            }) = &node.owner
            {
                if clause != Some("body") {
                    continue;
                }
                if !admitted_operations.contains(&(identity.as_ref(), member.as_ref())) {
                    return Err(budget.error(
                        CheckedCallableReadErrorCode::ForeignSelectedJoin,
                        &node.node_id,
                    ));
                }
                if model_bodies
                    .insert((identity, member), rows.len())
                    .is_some()
                {
                    return Err(
                        budget.error(CheckedCallableReadErrorCode::AmbiguousBody, &node.node_id)
                    );
                }
            }
            let Some(body) = body else {
                // A declaration without an executable body is not a callable
                // definition. A selected operation body clause must have one.
                if matches!(node.owner, Some(CheckedNodeOwner::Model { .. })) {
                    return Err(
                        budget.error(CheckedCallableReadErrorCode::MissingBody, &node.node_id)
                    );
                }
                continue;
            };
            rows.push(CheckedCallable {
                identity: CheckedCallableIdentity::Function(node.node_id.clone()),
                parameters,
                body,
                context: None,
                frame: None,
            });
        }
        for (position, node) in self.resolved_graph().nodes.iter().enumerate() {
            budget.charge(&node.node_id)?;
            if self.kinds.get(position) != Some(&CheckedNodeKind::State(StateForm::OperationAnchor))
            {
                continue;
            }
            let anchor = self
                .term(&node.node_id)
                .and_then(typed_anchor_body)
                .ok_or_else(|| {
                    budget.error(CheckedCallableReadErrorCode::MalformedBody, &node.node_id)
                })?;
            if self.models.selected_declaration(anchor.context).is_none() {
                return Err(budget.error(
                    CheckedCallableReadErrorCode::UnavailableWitness,
                    &node.node_id,
                ));
            }
            let witness = selected_operations
                .read(self, &node.node_id)
                .map_err(|error| {
                    let code = match error.code {
                        SelectedOperationMemberErrorCode::UnavailableWitness
                        | SelectedOperationMemberErrorCode::UnavailableModelMember => {
                            CheckedCallableReadErrorCode::UnavailableWitness
                        }
                        SelectedOperationMemberErrorCode::ForeignPackage
                        | SelectedOperationMemberErrorCode::MismatchedWitness
                        | SelectedOperationMemberErrorCode::ConflictingWitness => {
                            CheckedCallableReadErrorCode::ForeignSelectedJoin
                        }
                        SelectedOperationMemberErrorCode::UnknownAnchor
                        | SelectedOperationMemberErrorCode::WrongAnchorForm => {
                            CheckedCallableReadErrorCode::MalformedBody
                        }
                        SelectedOperationMemberErrorCode::WorkLimit => {
                            CheckedCallableReadErrorCode::WorkLimit
                        }
                    };
                    budget.error(code, &node.node_id)
                })?;
            let function = model_bodies
                .get(&(
                    witness.selected_document.as_ref(),
                    witness.original_operation_identity.as_ref(),
                ))
                .and_then(|index| rows.get(*index))
                .ok_or_else(|| {
                    budget.error(
                        CheckedCallableReadErrorCode::MissingSelectedJoin,
                        &node.node_id,
                    )
                })?;
            if self.node_kind(anchor.frame) != Some(CheckedNodeKind::State(StateForm::Frame))
                || !matches!(self.term(anchor.frame), Some(CheckedTerm::Frame { .. }))
            {
                return Err(budget.error(CheckedCallableReadErrorCode::MissingFrame, &node.node_id));
            }
            let mut parameters = Vec::new();
            for parameter in &function.parameters {
                budget.charge(&node.node_id)?;
                parameters.push(parameter.clone());
            }
            rows.push(CheckedCallable {
                identity: CheckedCallableIdentity::Operation {
                    anchor: node.node_id.clone(),
                    member: witness.original_operation_identity.clone(),
                    selected: witness.selected_operation_identity.clone(),
                },
                parameters,
                body: function.body.clone(),
                context: Some(anchor.context.clone()),
                frame: Some(anchor.frame.clone()),
            });
        }
        Ok(CheckedCallableTable {
            rows,
            work: budget.work,
        })
    }
}

pub(super) fn monitor_entry_callable(
    package: &CheckedPackageV2,
    plan: &CheckedNodeId,
    node: &CheckedNodeId,
    work_limit: u64,
) -> Result<CheckedCallableRead, CheckedCallableReadError> {
    let mut budget = Budget {
        work: 0,
        limit: work_limit,
    };
    budget.charge(node)?;
    let parsed = function_body(package, node, &mut budget, BodyRootPolicy::MonitorEntry)?;
    let body = parsed
        .body
        .ok_or_else(|| budget.error(CheckedCallableReadErrorCode::MissingBody, node))?;
    Ok(CheckedCallableRead {
        callable: Some(CheckedCallable {
            identity: CheckedCallableIdentity::MonitorEntry {
                plan: plan.clone(),
                entry: node.clone(),
            },
            parameters: parsed.parameters,
            body,
            context: None,
            frame: None,
        }),
        work: budget.work,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checked_package::v2::test_support::{id, node_id, private_wire};
    use crate::checked_package::v2::{
        retained_node_index, retained_source_index, CheckedNodeTag, CheckedPackageWireV2,
        RetainedModels,
    };
    use ix_trace_rs::trace;
    use serde_json::{json, Value};

    fn fixture(with_anchor: bool) -> CheckedPackageV2 {
        let empty = || json!({"term": "aggregate", "members": []});
        let reference = |target: char| json!({"term": "reference", "target": id(target)});
        let node = |digit: char, tag: &str, form: &str, ty: char, body: Value| {
            json!({
                "node_id": id(digit), "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": tag, "semantic_form": form, "semantic_type": id(ty),
                "dependencies": [], "occurrences": [{"role": "expression", "ordinal": 0}],
                "body": body,
            })
        };
        let mut function = node(
            '4',
            "function",
            "pure_function",
            '1',
            json!({"term": "aggregate", "members": [
                {"term": "binding", "name": "parameters", "value": {
                    "term": "aggregate", "members": [reference('2')]}},
                {"term": "binding", "name": "body", "value": reference('3')},
            ]}),
        );
        function["declaration"] = json!({"qualified_name": ["calculate"]});
        function["owner"] = json!({
            "kind": "source", "authority": "test", "identity": "source"
        });
        let mut nodes = vec![
            node('1', "scalar_type", "text", '1', empty()),
            node('2', "value", "parameter", '1', empty()),
            node('3', "expression", "reference", '1', reference('1')),
            function,
            // A function-tagged application is not a callable definition.
            node('7', "function", "predicate", '1', empty()),
        ];
        if with_anchor {
            nodes.push(node(
                '5',
                "state",
                "frame",
                '1',
                json!({
                    "term": "frame", "modifies": [], "creates": [],
                    "deletes": [], "deletes_scoped": []
                }),
            ));
            nodes.push(node('6', "state", "operation_anchor", '1', json!({
                "term": "aggregate", "members": [
                    {"term": "binding", "name": "context", "value": reference('1')},
                    {"term": "binding", "name": "operation", "value": {
                        "term": "literal", "type": id('1'), "value_kind": "text", "value": "advance"}},
                    {"term": "binding", "name": "frame", "value": reference('5')},
                ]
            })));
        }
        let wire: CheckedPackageWireV2 = private_wire(json!({
            "contract_version": "filament.checked-package/v2", "name": "test",
            "lock": {
                "sources": [],
                "edition": {"role": "edition", "definition": {
                    "authority": "test", "identity": "edition"}},
                "profile_selections": [], "definition_selections": [],
                "required_features": [], "dependency_selections": [],
            },
            "semantic_graph": {"graph_version": "filament.checked-semantic-graph/v2", "nodes": nodes},
            "source_map": [], "capability_report": [],
            "diagnostics": {"catalog": {"authority": "test", "identity": "diagnostics"},
                            "entries": []},
        }));
        let kinds = wire
            .semantic_graph
            .nodes
            .iter()
            .map(|node| {
                let tag = CheckedNodeTag::from_wire(&node.node_tag).expect("fixture tag");
                CheckedNodeKind::decode(tag, &node.semantic_form).expect("fixture form")
            })
            .collect();
        CheckedPackageV2 {
            use_location_roots: None,
            correlation: Default::default(),
            protocol_requirement_joins: crate::checked_package::v2::retained_vector(Vec::new()),
            schedulability_claim_index: crate::checked_package::v2::retained_vector(Vec::new()),
            monitor_plan_index: crate::checked_package::v2::retained_vector(Vec::new()),
            terminal_rows: std::sync::Arc::new(Vec::new()),
            probabilistic_claims: std::sync::Arc::new(Vec::new()),
            timed_model_roots: crate::checked_package::v2::retained_vector(Vec::new()),
            node_index: std::sync::Arc::new(retained_node_index(&wire)),
            structural_keys: crate::checked_package::v2::retained_vector(Vec::new()),
            slot_view: Default::default(),
            source_index: std::sync::Arc::new(retained_source_index(&wire)),
            lowering_facts: crate::checked_package::v2::retained_vector(Vec::new()),
            wire: std::sync::Arc::new(wire),
            kinds: std::sync::Arc::new(kinds),
            bytes: 1 << 20,
            models: std::sync::Arc::new(RetainedModels::default()),
            selected_documents: std::sync::Arc::new(Vec::new()),
            direct_dependencies: Vec::new(),
            closure_index: Default::default(),
            catalog: crate::checked_package::v2::operation_catalog::owned_operation_catalog(),
            admission_binding: Default::default(),
        }
        .retain_original_admission()
    }

    /// Trace: FR-354-AC-3, FR-354-AC-7.
    #[trace("FR-354-AC-3", "FR-354-AC-7")]
    #[test]
    fn selected_function_body_is_ordered_bounded_and_clone_stable() {
        let package = fixture(false);
        let selected = SelectedOperationMembers::from_stage_rows(&package, [], 0).unwrap();
        let table = package
            .callable_table(&selected, 100)
            .expect("selected function");
        assert_eq!(table.rows().len(), 1);
        assert_eq!(
            table.rows()[0].identity,
            CheckedCallableIdentity::Function(node_id('4'))
        );
        assert_eq!(table.rows()[0].parameters, vec![node_id('2')]);
        assert_eq!(table.rows()[0].body, node_id('3'));
        assert_eq!(table.rows()[0].frame, None);
        let cloned = package.clone();
        let cloned_selected = SelectedOperationMembers::from_stage_rows(&cloned, [], 0).unwrap();
        assert_eq!(
            package.callable_table(&selected, 100),
            cloned.callable_table(&cloned_selected, 100)
        );
        let denied = package
            .callable_table(&selected, table.work() - 1)
            .expect_err("one under work");
        assert_eq!(denied.code, CheckedCallableReadErrorCode::WorkLimit);
        assert_eq!(denied.work, table.work());
    }

    /// Trace: FR-354-AC-3.
    #[trace("FR-354-AC-3")]
    #[test]
    fn bodyless_declaration_is_not_a_callable_and_dangling_body_refuses() {
        let mut package = fixture(false);
        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[3]
            .body = CheckedTerm::Aggregate {
            members: vec![],
            temporal_profile: None,
        };
        let selected = SelectedOperationMembers::from_stage_rows(&package, [], 0).unwrap();
        assert!(package
            .callable_table(&selected, 100)
            .expect("declaration only")
            .rows()
            .is_empty());
        drop(selected);
        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[3]
            .body = CheckedTerm::Aggregate {
            members: vec![CheckedTerm::Binding {
                name: "body".into(),
                binder: None,
                value: Box::new(CheckedTerm::Reference {
                    target: node_id('9'),
                }),
            }],
            temporal_profile: None,
        };
        let selected = SelectedOperationMembers::from_stage_rows(&package, [], 0).unwrap();
        assert_eq!(
            package
                .callable_table(&selected, 100)
                .expect_err("dangling body")
                .code,
            CheckedCallableReadErrorCode::MalformedBody,
        );
    }

    /// Trace: FR-354-AC-3, FR-354-AC-12.
    #[trace("FR-354-AC-3", "FR-354-AC-12")]
    #[test]
    fn callable_rejects_invalid_body_and_foreign_owned_references() {
        let mut package = fixture(false);
        let malformed = |target| CheckedTerm::Aggregate {
            members: vec![CheckedTerm::Binding {
                name: "body".into(),
                binder: None,
                value: Box::new(CheckedTerm::Reference { target }),
            }],
            temporal_profile: None,
        };
        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[3]
            .body = malformed(node_id('1'));
        assert_eq!(
            package
                .source_callable(&node_id('4'), 100)
                .expect_err("scalar type is not a callable body")
                .code,
            CheckedCallableReadErrorCode::MalformedBody,
        );

        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[3]
            .body = malformed(node_id('3'));
        let foreign_owner = CheckedNodeOwner::Source {
            authority: "test".into(),
            identity: "other".into(),
        };
        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[2]
            .owner = Some(foreign_owner.clone());
        assert_eq!(
            package
                .source_callable(&node_id('4'), 100)
                .expect_err("body belongs to another source")
                .code,
            CheckedCallableReadErrorCode::MalformedBody,
        );

        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[2]
            .owner = None;
        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[1]
            .owner = Some(foreign_owner);
        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[3]
            .body = CheckedTerm::Aggregate {
            members: vec![
                CheckedTerm::Binding {
                    name: "parameters".into(),
                    binder: None,
                    value: Box::new(CheckedTerm::Aggregate {
                        members: vec![CheckedTerm::Reference {
                            target: node_id('2'),
                        }],
                        temporal_profile: None,
                    }),
                },
                CheckedTerm::Binding {
                    name: "body".into(),
                    binder: None,
                    value: Box::new(CheckedTerm::Reference {
                        target: node_id('3'),
                    }),
                },
            ],
            temporal_profile: None,
        };
        assert_eq!(
            package
                .source_callable(&node_id('4'), 100)
                .expect_err("parameter belongs to another source")
                .code,
            CheckedCallableReadErrorCode::MalformedBody,
        );

        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[3]
            .body = malformed(node_id('2'));
        assert_eq!(
            package
                .source_callable(&node_id('4'), 100)
                .expect_err("direct value belongs to another source")
                .code,
            CheckedCallableReadErrorCode::MalformedBody,
        );
        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[1]
            .owner = None;
        assert_eq!(
            monitor_entry_callable(&package, &node_id('1'), &node_id('4'), 100)
                .expect_err("monitor entries require an expression body")
                .code,
            CheckedCallableReadErrorCode::MalformedBody,
        );
    }

    /// Trace: FR-354-AC-3, FR-354-AC-7.
    #[trace("FR-354-AC-3", "FR-354-AC-7")]
    #[test]
    fn source_owned_anchor_refuses_without_a_selected_operation_witness() {
        let package = fixture(true);
        let selected = SelectedOperationMembers::from_stage_rows(&package, [], 0).unwrap();
        let function = package
            .source_callable(&node_id('4'), 100)
            .expect("source function read")
            .callable()
            .expect("body function")
            .clone();
        assert_eq!(function.body, node_id('3'));
        let read = package
            .source_callable(&node_id('4'), 4)
            .expect("exact work");
        assert_eq!(read.work(), 4);
        assert_eq!(read.callable(), Some(&function));
        let denied = package.source_callable(&node_id('4'), 3).unwrap_err();
        assert_eq!(denied.code, CheckedCallableReadErrorCode::WorkLimit);
        assert_eq!(denied.work, 4);
        assert_eq!(denied.locus, node_id('4'));
        let cloned = package.clone();
        assert_eq!(cloned.source_callable(&node_id('4'), 4), Ok(read));
        let absent = package.source_callable(&node_id('7'), 1).unwrap();
        assert_eq!(absent.work(), 1);
        assert_eq!(absent.callable(), None);
        let error = package
            .callable_table(&selected, 100)
            .expect_err("source anchor");
        assert_eq!(error.code, CheckedCallableReadErrorCode::UnavailableWitness);
        assert_eq!(error.locus, node_id('6'));
        assert_eq!(
            package
                .source_callable(&node_id('9'), 100)
                .expect_err("foreign id")
                .code,
            CheckedCallableReadErrorCode::UnknownNode,
        );
    }

    /// Trace: FR-038-AC-426, FR-354-AC-7.
    #[trace("FR-038-AC-426", "FR-354-AC-7")]
    #[test]
    fn selective_body_parser_ignores_an_unrelated_malformed_function() {
        let mut package = fixture(false);
        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[4]
            .body = CheckedTerm::Reference {
            target: node_id('9'),
        };
        let read = monitor_entry_callable(&package, &node_id('1'), &node_id('4'), 4).unwrap();
        assert_eq!(read.work(), 4);
        let callable = read.callable().expect("selected body");
        assert_eq!(
            callable.identity,
            CheckedCallableIdentity::MonitorEntry {
                plan: node_id('1'),
                entry: node_id('4'),
            }
        );
        assert_eq!(callable.body, node_id('3'));
        assert_eq!(callable.parameters, vec![node_id('2')]);
    }
}
