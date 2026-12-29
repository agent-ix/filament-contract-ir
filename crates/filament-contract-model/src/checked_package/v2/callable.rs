// SPDX-License-Identifier: AGPL-3.0-or-later
//! Bounded read of admitted callable bodies and operation frames (FR-354).

use super::structural::typed_anchor_body;
use super::{
    CheckedBindingNameKind, CheckedNodeId, CheckedNodeKind, CheckedNodeOwner, CheckedPackageV2,
    CheckedTerm, FunctionForm, LiteralKind, SelectedOperationIdentity,
    SelectedOperationMemberErrorCode, StateForm, ValueForm,
};
use filament_exact::{Bounds, Needed, PhysicalStop, Stop, StorageBudget, StorageLease};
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

/// A bounded callable result retaining the leases for its owned handles.
pub struct CheckedCallableBoundedRead {
    callable: Option<CheckedCallable>,
    _storage: StorageLease,
}

impl CheckedCallableBoundedRead {
    pub(super) fn new(callable: Option<CheckedCallable>, storage: StorageLease) -> Self {
        Self {
            callable,
            _storage: storage,
        }
    }

    /// The selected callable, when the requested entry has one.
    pub fn callable(&self) -> Option<&CheckedCallable> {
        self.callable.as_ref()
    }
}

/// A complete bounded callable table retaining storage for its output rows.
pub struct CheckedCallableTableBounded {
    rows: Vec<CheckedCallable>,
    _storage: StorageLease,
}

/// Refusal of a complete callable table or exact kernel Stop.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum CheckedCallableTableBoundedError {
    /// A callable or operation witness was semantically refused.
    #[error(transparent)]
    Refused(CheckedCallableReadError),
    /// Kernel cancellation or value/storage bounds stopped the table read.
    #[error("callable table stopped: {0:?}")]
    Stopped(Stop),
}

impl From<CheckedCallableBoundedError> for CheckedCallableTableBoundedError {
    fn from(error: CheckedCallableBoundedError) -> Self {
        match error {
            CheckedCallableBoundedError::Refused(error) => Self::Refused(error),
            CheckedCallableBoundedError::Stopped(stop) => Self::Stopped(stop),
        }
    }
}

impl CheckedCallableTableBounded {
    /// Callable rows in graph order, with functions before operation anchors.
    pub fn rows(&self) -> &[CheckedCallable] {
        &self.rows
    }
}

fn bounded_table_refusal(
    code: CheckedCallableReadErrorCode,
    locus: &CheckedNodeId,
) -> CheckedCallableTableBoundedError {
    CheckedCallableTableBoundedError::Refused(CheckedCallableReadError {
        code,
        locus: locus.clone(),
    })
}

fn capacity_stop(requested: u128) -> CheckedCallableTableBoundedError {
    CheckedCallableTableBoundedError::Stopped(Stop::Physical(PhysicalStop::Capacity {
        requested: Needed::from_size(requested),
    }))
}

fn reserve_joined(
    storage: &StorageBudget,
    held: &mut StorageLease,
    bytes: u64,
) -> Result<(), CheckedCallableBoundedError> {
    let lease = storage
        .reserve(bytes)
        .map_err(CheckedCallableBoundedError::Stopped)?;
    held.merge(lease).expect("callable leases share an owner");
    Ok(())
}

fn reserve_callable_row(
    storage: &StorageBudget,
    held: &mut StorageLease,
    ids: &[&CheckedNodeId],
) -> Result<(), CheckedCallableBoundedError> {
    let bytes = ids.iter().fold(
        std::mem::size_of::<CheckedCallable>() as u64,
        |total, id| total.saturating_add(checked_node_id_bytes(id)),
    );
    reserve_joined(storage, held, bytes)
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
}

/// Typed refusal with the first failing node and charged work.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
#[error("callable projection {code:?} at {locus:?}")]
pub struct CheckedCallableReadError {
    /// Stable refusal code.
    pub code: CheckedCallableReadErrorCode,
    /// First failing admitted node.
    pub locus: CheckedNodeId,
}

/// A bounded callable parse refusal or kernel Stop.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum CheckedCallableBoundedError {
    /// The callable body was semantically refused.
    #[error(transparent)]
    Refused(CheckedCallableReadError),
    /// Kernel value or storage bounds stopped the parse.
    #[error("callable parse stopped: {0:?}")]
    Stopped(Stop),
}

/// Parsed callable facts whose owned parameter IDs retain their storage lease.
pub(super) struct ParsedFunctionBounded<'a> {
    pub(super) function: ParsedFunction<'a>,
    pub(super) _storage: StorageLease,
}

fn checked_node_id_bytes(id: &CheckedNodeId) -> u64 {
    super::native_join_storage::node_owned_bytes(id)
}

pub(super) struct ParsedFunction<'a> {
    pub(super) parameters: Vec<CheckedNodeId>,
    pub(super) body: Option<CheckedNodeId>,
    clause: Option<&'a str>,
}

/// Direct bounded parse of an ordinary function body. Parameter IDs are
/// reserved before they are cloned and the returned lease remains live with
/// the parsed facts.
pub(super) fn parse_function_bounded<'a>(
    package: &'a CheckedPackageV2,
    node: &CheckedNodeId,
    body_policy: BodyRootPolicy,
    bounds: &Bounds,
    storage: &StorageBudget,
) -> Result<ParsedFunctionBounded<'a>, CheckedCallableBoundedError> {
    bounds
        .poll()
        .map_err(CheckedCallableBoundedError::Stopped)?;
    let refuse = || {
        CheckedCallableBoundedError::Refused(CheckedCallableReadError {
            code: CheckedCallableReadErrorCode::MalformedBody,
            locus: node.clone(),
        })
    };
    let Some(CheckedTerm::Aggregate { members, .. }) = package.term(node) else {
        return Err(refuse());
    };
    let mut parameters = None;
    let mut body = None;
    let mut clause = None;
    let mut lease = storage
        .reserve(0)
        .map_err(CheckedCallableBoundedError::Stopped)?;
    for member in members {
        bounds
            .poll()
            .map_err(CheckedCallableBoundedError::Stopped)?;
        let CheckedTerm::Binding { name, value, .. } = member else {
            return Err(refuse());
        };
        match name.kind() {
            CheckedBindingNameKind::Parameters => {
                let CheckedTerm::Aggregate { members, .. } = value.as_ref() else {
                    return Err(refuse());
                };
                let mut requested = (members.len() as u128)
                    .saturating_mul(std::mem::size_of::<CheckedNodeId>() as u128);
                for parameter in members {
                    bounds
                        .poll()
                        .map_err(CheckedCallableBoundedError::Stopped)?;
                    let CheckedTerm::Reference { target } = parameter else {
                        return Err(refuse());
                    };
                    if package.node_kind(target)
                        != Some(CheckedNodeKind::Value(ValueForm::Parameter))
                        || !reference_owner_matches(package, node, target)
                    {
                        return Err(refuse());
                    }
                    requested = requested.saturating_add(checked_node_id_bytes(target) as u128);
                }
                let requested = u64::try_from(requested).map_err(|_| {
                    CheckedCallableBoundedError::Stopped(Stop::Physical(PhysicalStop::Capacity {
                        requested: Needed::from_size(requested),
                    }))
                })?;
                bounds
                    .poll()
                    .map_err(CheckedCallableBoundedError::Stopped)?;
                let next = storage
                    .reserve(requested)
                    .map_err(CheckedCallableBoundedError::Stopped)?;
                lease.merge(next).expect("callable leases share an owner");
                let mut ordered = Vec::with_capacity(members.len());
                for parameter in members {
                    bounds
                        .poll()
                        .map_err(CheckedCallableBoundedError::Stopped)?;
                    let CheckedTerm::Reference { target } = parameter else {
                        return Err(refuse());
                    };
                    ordered.push(target.clone());
                }
                if parameters.replace(ordered).is_some() {
                    return Err(refuse());
                }
            }
            CheckedBindingNameKind::Body => {
                let CheckedTerm::Reference { target } = value.as_ref() else {
                    return Err(refuse());
                };
                if !body_policy.accepts(package.node_kind(target))
                    || !reference_owner_matches(package, node, target)
                    || body.is_some()
                {
                    return Err(refuse());
                }
                let bytes = checked_node_id_bytes(target);
                bounds
                    .poll()
                    .map_err(CheckedCallableBoundedError::Stopped)?;
                let next = storage
                    .reserve(bytes)
                    .map_err(CheckedCallableBoundedError::Stopped)?;
                lease.merge(next).expect("callable leases share an owner");
                body = Some(target.clone());
            }
            CheckedBindingNameKind::Clause => {
                let CheckedTerm::Literal {
                    value_kind: LiteralKind::Text,
                    value,
                    ..
                } = value.as_ref()
                else {
                    return Err(refuse());
                };
                if clause.replace(value.as_str().ok_or_else(refuse)?).is_some() {
                    return Err(refuse());
                }
            }
            CheckedBindingNameKind::Optional | CheckedBindingNameKind::Other(_) => {}
        }
    }
    Ok(ParsedFunctionBounded {
        function: ParsedFunction {
            parameters: parameters.unwrap_or_default(),
            body,
            clause,
        },
        _storage: lease,
    })
}

#[derive(Clone, Copy)]
pub(super) enum BodyRootPolicy {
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
    /// Read one source-declared function under kernel value and storage
    /// bounds. The result retains all storage for owned callable handles.
    pub fn source_callable_bounded(
        &self,
        node: &CheckedNodeId,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<CheckedCallableBoundedRead, CheckedCallableBoundedError> {
        bounds
            .poll()
            .map_err(CheckedCallableBoundedError::Stopped)?;
        let found = self.node(node).ok_or_else(|| {
            CheckedCallableBoundedError::Refused(CheckedCallableReadError {
                code: CheckedCallableReadErrorCode::UnknownNode,
                locus: node.clone(),
            })
        })?;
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
            let lease = storage
                .reserve(0)
                .map_err(CheckedCallableBoundedError::Stopped)?;
            return Ok(CheckedCallableBoundedRead::new(None, lease));
        }
        let parsed = parse_function_bounded(self, node, BodyRootPolicy::Ordinary, bounds, storage)?;
        let identity_bytes = parsed
            .function
            .body
            .as_ref()
            .map_or(0, |_| checked_node_id_bytes(node));
        let bytes = (std::mem::size_of::<CheckedCallableBoundedRead>() as u64)
            .saturating_add(identity_bytes)
            .saturating_add(
                parsed
                    .function
                    .body
                    .as_ref()
                    .map_or(0, |_| std::mem::size_of::<CheckedCallable>() as u64),
            );
        let retained = storage
            .reserve(bytes)
            .map_err(CheckedCallableBoundedError::Stopped)?;
        let mut owned = parsed._storage;
        owned
            .merge(retained)
            .expect("bounded callable leases share one storage owner");
        let callable = parsed.function.body.map(|body| CheckedCallable {
            identity: CheckedCallableIdentity::Function(node.clone()),
            parameters: parsed.function.parameters,
            body,
            context: None,
            frame: None,
        });
        Ok(CheckedCallableBoundedRead::new(callable, owned))
    }

    /// Read selected function bodies and operation anchors under kernel bounds.
    pub fn callable_table_bounded(
        &self,
        selected: &super::operation_witness::SelectedOperationMembersBounded<'_>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<CheckedCallableTableBounded, CheckedCallableTableBoundedError> {
        bounded_callable_table(self, selected, bounds, storage)
    }
}

fn bounded_callable_anchors(
    package: &CheckedPackageV2,
    selected: &super::operation_witness::SelectedOperationMembersBounded<'_>,
    bounds: &Bounds,
    storage: &StorageBudget,
    held: &mut StorageLease,
    rows: &mut Vec<CheckedCallable>,
    bodies: &BTreeMap<(&str, &str), usize>,
) -> Result<(), CheckedCallableTableBoundedError> {
    for (position, node) in package.resolved_graph().nodes.iter().enumerate() {
        bounds
            .poll()
            .map_err(CheckedCallableBoundedError::Stopped)?;
        if package.kinds.get(position) != Some(&CheckedNodeKind::State(StateForm::OperationAnchor))
        {
            continue;
        }
        let anchor = package
            .term(&node.node_id)
            .and_then(typed_anchor_body)
            .ok_or_else(|| {
                bounded_table_refusal(CheckedCallableReadErrorCode::MalformedBody, &node.node_id)
            })?;
        if package
            .models
            .selected_declaration(anchor.context)
            .is_none()
        {
            return Err(bounded_table_refusal(
                CheckedCallableReadErrorCode::UnavailableWitness,
                &node.node_id,
            ));
        }
        let witness = selected
            .read_bounded(package, &node.node_id, bounds, storage)
            .map_err(|error| match error {
                super::operation_witness::SelectedOperationMemberBoundedError::Stopped(stop) => {
                    CheckedCallableTableBoundedError::Stopped(stop)
                }
                super::operation_witness::SelectedOperationMemberBoundedError::Refused(
                    error,
                    lease,
                ) => {
                    held.merge(lease).expect("callable leases share an owner");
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
                    };
                    bounded_table_refusal(code, &node.node_id)
                }
            })?;
        let function = bodies
            .get(&(
                witness.selected_document.as_ref(),
                witness.original_operation_identity.as_ref(),
            ))
            .and_then(|index| rows.get(*index))
            .ok_or_else(|| {
                bounded_table_refusal(
                    CheckedCallableReadErrorCode::MissingSelectedJoin,
                    &node.node_id,
                )
            })?;
        if package.node_kind(anchor.frame) != Some(CheckedNodeKind::State(StateForm::Frame))
            || !matches!(package.term(anchor.frame), Some(CheckedTerm::Frame { .. }))
        {
            return Err(bounded_table_refusal(
                CheckedCallableReadErrorCode::MissingFrame,
                &node.node_id,
            ));
        }
        reserve_callable_row(
            storage,
            held,
            &[&node.node_id, &function.body, anchor.context, anchor.frame],
        )?;
        for parameter in &function.parameters {
            bounds
                .poll()
                .map_err(CheckedCallableBoundedError::Stopped)?;
            reserve_joined(storage, held, checked_node_id_bytes(parameter))?;
        }
        let mut parameters = Vec::new();
        parameters
            .try_reserve(function.parameters.len())
            .map_err(|_| {
                capacity_stop(
                    function.parameters.len() as u128
                        * std::mem::size_of::<CheckedNodeId>() as u128,
                )
            })?;
        for parameter in &function.parameters {
            bounds
                .poll()
                .map_err(CheckedCallableBoundedError::Stopped)?;
            parameters.push(parameter.clone());
        }
        let identity = CheckedCallableIdentity::Operation {
            anchor: node.node_id.clone(),
            member: witness.original_operation_identity.clone(),
            selected: witness.selected_operation_identity.clone(),
        };
        let body = function.body.clone();
        let context = anchor.context.clone();
        let frame = anchor.frame.clone();
        rows.try_reserve(1)
            .map_err(|_| capacity_stop(std::mem::size_of::<CheckedCallable>() as u128))?;
        bounds
            .poll()
            .map_err(CheckedCallableBoundedError::Stopped)?;
        rows.push(CheckedCallable {
            identity,
            parameters,
            body,
            context: Some(context),
            frame: Some(frame),
        });
    }
    Ok(())
}

fn bounded_callable_table(
    package: &CheckedPackageV2,
    selected: &super::operation_witness::SelectedOperationMembersBounded<'_>,
    bounds: &Bounds,
    storage: &StorageBudget,
) -> Result<CheckedCallableTableBounded, CheckedCallableTableBoundedError> {
    let mut held = storage
        .reserve(0)
        .map_err(CheckedCallableBoundedError::Stopped)?;
    let mut rows = Vec::new();
    let mut bodies = BTreeMap::<(&str, &str), usize>::new();
    let mut admitted = BTreeSet::<(&str, &str)>::new();
    for model in package.models.selected_models() {
        bounds
            .poll()
            .map_err(CheckedCallableBoundedError::Stopped)?;
        if package.resolved_graph().nodes.get(model.root).is_none() {
            continue;
        }
        for declaration in model.object_types.values() {
            bounds
                .poll()
                .map_err(CheckedCallableBoundedError::Stopped)?;
            for operation in &declaration.operations {
                bounds
                    .poll()
                    .map_err(CheckedCallableBoundedError::Stopped)?;
                reserve_joined(
                    storage,
                    &mut held,
                    std::mem::size_of::<(&str, &str)>() as u64,
                )?;
                admitted.insert((&model.identity, &operation.identity));
            }
        }
    }
    for (position, node) in package.resolved_graph().nodes.iter().enumerate() {
        bounds
            .poll()
            .map_err(CheckedCallableBoundedError::Stopped)?;
        if !matches!(
            package.kinds.get(position),
            Some(CheckedNodeKind::Function(
                FunctionForm::PureFunction
                    | FunctionForm::Predicate
                    | FunctionForm::RecursiveFunction
            ))
        ) || (node.declaration.is_none()
            && !matches!(node.owner, Some(CheckedNodeOwner::Model { .. })))
        {
            continue;
        }
        let parsed = parse_function_bounded(
            package,
            &node.node_id,
            BodyRootPolicy::Ordinary,
            bounds,
            storage,
        )?;
        let ParsedFunction {
            parameters,
            body,
            clause,
        } = parsed.function;
        held.merge(parsed._storage)
            .expect("callable leases share an owner");
        if let Some(CheckedNodeOwner::Model {
            identity,
            node: member,
        }) = &node.owner
        {
            if clause != Some("body") {
                continue;
            }
            if !admitted.contains(&(identity.as_ref(), member.as_ref())) {
                return Err(bounded_table_refusal(
                    CheckedCallableReadErrorCode::ForeignSelectedJoin,
                    &node.node_id,
                ));
            }
            reserve_joined(
                storage,
                &mut held,
                std::mem::size_of::<((&str, &str), usize)>() as u64,
            )?;
            if bodies.insert((identity, member), rows.len()).is_some() {
                return Err(bounded_table_refusal(
                    CheckedCallableReadErrorCode::AmbiguousBody,
                    &node.node_id,
                ));
            }
        }
        let Some(body) = body else {
            if matches!(node.owner, Some(CheckedNodeOwner::Model { .. })) {
                return Err(bounded_table_refusal(
                    CheckedCallableReadErrorCode::MissingBody,
                    &node.node_id,
                ));
            }
            continue;
        };
        reserve_callable_row(storage, &mut held, &[&node.node_id, &body])?;
        rows.try_reserve(1)
            .map_err(|_| capacity_stop(std::mem::size_of::<CheckedCallable>() as u128))?;
        bounds
            .poll()
            .map_err(CheckedCallableBoundedError::Stopped)?;
        rows.push(CheckedCallable {
            identity: CheckedCallableIdentity::Function(node.node_id.clone()),
            parameters,
            body,
            context: None,
            frame: None,
        });
    }
    bounded_callable_anchors(
        package, selected, bounds, storage, &mut held, &mut rows, &bodies,
    )?;
    Ok(CheckedCallableTableBounded {
        rows,
        _storage: held,
    })
}

/// Read one monitor entry without an independent visit limit. Stops remain
/// distinct from semantic callable refusal, and all returned owned handles
/// keep their storage leases.
pub(super) fn monitor_entry_callable_bounded(
    package: &CheckedPackageV2,
    plan: &CheckedNodeId,
    node: &CheckedNodeId,
    bounds: &Bounds,
    storage: &StorageBudget,
) -> Result<CheckedCallableBoundedRead, CheckedCallableBoundedError> {
    let parsed =
        parse_function_bounded(package, node, BodyRootPolicy::MonitorEntry, bounds, storage)?;
    let body = parsed.function.body.ok_or_else(|| {
        CheckedCallableBoundedError::Refused(CheckedCallableReadError {
            code: CheckedCallableReadErrorCode::MissingBody,
            locus: node.clone(),
        })
    })?;
    bounds
        .poll()
        .map_err(CheckedCallableBoundedError::Stopped)?;
    let bytes = (std::mem::size_of::<CheckedCallableBoundedRead>() as u64)
        .saturating_add(std::mem::size_of::<CheckedCallable>() as u64)
        .saturating_add(checked_node_id_bytes(plan))
        .saturating_add(checked_node_id_bytes(node));
    let retained = storage
        .reserve(bytes)
        .map_err(CheckedCallableBoundedError::Stopped)?;
    let mut owned = parsed._storage;
    owned
        .merge(retained)
        .expect("bounded callable leases share one storage owner");
    let callable = CheckedCallable {
        identity: CheckedCallableIdentity::MonitorEntry {
            plan: plan.clone(),
            entry: node.clone(),
        },
        parameters: parsed.function.parameters,
        body,
        context: None,
        frame: None,
    };
    Ok(CheckedCallableBoundedRead::new(Some(callable), owned))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checked_package::v2::test_support::{id, node_id, private_wire};
    use crate::checked_package::v2::{
        retained_node_index, retained_source_index, CheckedNodeTag, CheckedPackageWireV2,
        RetainedModels, SelectedOperationMembers,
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
            body_rows: crate::checked_package::v2::retained_body_rows(&wire),
            slot_positions: crate::checked_package::v2::retained_slot_positions(&wire),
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
        use filament_exact::{StorageBudget, StorageClass};

        let package = fixture(false);
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = StorageBudget::new(StorageClass::Workspace, 1 << 20);
        let selected =
            SelectedOperationMembers::from_stage_rows_bounded(&package, [], &bounds, &storage)
                .unwrap();
        let table = package
            .callable_table_bounded(&selected, &bounds, &storage)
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
        let cloned_selected =
            SelectedOperationMembers::from_stage_rows_bounded(&cloned, [], &bounds, &storage)
                .unwrap();
        let cloned_table = cloned
            .callable_table_bounded(&cloned_selected, &bounds, &storage)
            .unwrap();
        assert_eq!(table.rows(), cloned_table.rows());
    }

    /// Trace: FR-354-AC-3.
    #[trace("FR-354-AC-3")]
    #[test]
    fn bodyless_declaration_is_not_a_callable_and_dangling_body_refuses() {
        use filament_exact::{StorageBudget, StorageClass};

        let mut package = fixture(false);
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = StorageBudget::new(StorageClass::Workspace, 1 << 20);
        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[3]
            .body = CheckedTerm::Aggregate {
            members: vec![],
            temporal_profile: None,
        };
        let selected =
            SelectedOperationMembers::from_stage_rows_bounded(&package, [], &bounds, &storage)
                .unwrap();
        assert!(package
            .callable_table_bounded(&selected, &bounds, &storage)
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
        let selected =
            SelectedOperationMembers::from_stage_rows_bounded(&package, [], &bounds, &storage)
                .unwrap();
        assert!(matches!(
            package.callable_table_bounded(&selected, &bounds, &storage),
            Err(CheckedCallableTableBoundedError::Refused(
                CheckedCallableReadError {
                    code: CheckedCallableReadErrorCode::MalformedBody,
                    ..
                }
            ))
        ));
    }

    /// Trace: FR-354-AC-3, FR-354-AC-12.
    #[trace("FR-354-AC-3", "FR-354-AC-12")]
    #[test]
    fn callable_rejects_invalid_body_and_foreign_owned_references() {
        use filament_exact::{StorageBudget, StorageClass};

        let mut package = fixture(false);
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = StorageBudget::new(StorageClass::Workspace, 1 << 20);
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
        assert!(matches!(
            package.source_callable_bounded(&node_id('4'), &bounds, &storage),
            Err(CheckedCallableBoundedError::Refused(
                CheckedCallableReadError {
                    code: CheckedCallableReadErrorCode::MalformedBody,
                    ..
                }
            ))
        ));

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
        assert!(matches!(
            package.source_callable_bounded(&node_id('4'), &bounds, &storage),
            Err(CheckedCallableBoundedError::Refused(
                CheckedCallableReadError {
                    code: CheckedCallableReadErrorCode::MalformedBody,
                    ..
                }
            ))
        ));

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
        assert!(matches!(
            package.source_callable_bounded(&node_id('4'), &bounds, &storage),
            Err(CheckedCallableBoundedError::Refused(
                CheckedCallableReadError {
                    code: CheckedCallableReadErrorCode::MalformedBody,
                    ..
                }
            ))
        ));

        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[3]
            .body = malformed(node_id('2'));
        assert!(matches!(
            package.source_callable_bounded(&node_id('4'), &bounds, &storage),
            Err(CheckedCallableBoundedError::Refused(
                CheckedCallableReadError {
                    code: CheckedCallableReadErrorCode::MalformedBody,
                    ..
                }
            ))
        ));
        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[1]
            .owner = None;
        assert!(matches!(
            monitor_entry_callable_bounded(
                &package,
                &node_id('1'),
                &node_id('4'),
                &bounds,
                &storage,
            ),
            Err(CheckedCallableBoundedError::Refused(
                CheckedCallableReadError {
                    code: CheckedCallableReadErrorCode::MalformedBody,
                    ..
                }
            ))
        ));
    }

    /// Trace: FR-354-AC-3, FR-354-AC-7.
    #[trace("FR-354-AC-3", "FR-354-AC-7")]
    #[test]
    fn source_owned_anchor_refuses_without_a_selected_operation_witness() {
        use filament_exact::{StorageBudget, StorageClass};

        let package = fixture(true);
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = StorageBudget::new(StorageClass::Workspace, 1 << 20);
        let selected =
            SelectedOperationMembers::from_stage_rows_bounded(&package, [], &bounds, &storage)
                .unwrap();
        let function = package
            .source_callable_bounded(&node_id('4'), &bounds, &storage)
            .expect("source function read")
            .callable()
            .expect("body function")
            .clone();
        assert_eq!(function.body, node_id('3'));
        let cloned = package.clone();
        let cloned_read = cloned
            .source_callable_bounded(&node_id('4'), &bounds, &storage)
            .unwrap();
        assert_eq!(cloned_read.callable(), Some(&function));
        let absent = package
            .source_callable_bounded(&node_id('7'), &bounds, &storage)
            .unwrap();
        assert_eq!(absent.callable(), None);
        assert!(matches!(
            package.callable_table_bounded(&selected, &bounds, &storage),
            Err(CheckedCallableTableBoundedError::Refused(CheckedCallableReadError {
                code: CheckedCallableReadErrorCode::UnavailableWitness,
                ref locus,
                ..
            })) if *locus == node_id('6')
        ));
        assert!(matches!(
            package.source_callable_bounded(&node_id('9'), &bounds, &storage),
            Err(CheckedCallableBoundedError::Refused(
                CheckedCallableReadError {
                    code: CheckedCallableReadErrorCode::UnknownNode,
                    ..
                }
            ))
        ));
    }

    #[trace("FR-354-AC-3", "FR-354-AC-7")]
    #[test]
    fn bounded_plain_source_callable_keeps_refusal_distinct_from_stop() {
        use filament_exact::{CancelCause, Stop, StorageBudget, StorageClass};

        let package = fixture(true);
        let storage = StorageBudget::new(StorageClass::Workspace, 1 << 20);
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let read = package
            .source_callable_bounded(&node_id('4'), &bounds, &storage)
            .expect("admitted bounded source callable");
        assert_eq!(
            read.callable().map(|callable| &callable.body),
            Some(&node_id('3'))
        );
        assert!(matches!(
            package.source_callable_bounded(&node_id('9'), &bounds, &storage),
            Err(CheckedCallableBoundedError::Refused(
                CheckedCallableReadError {
                    code: CheckedCallableReadErrorCode::UnknownNode,
                    ..
                }
            ))
        ));

        let stopped = crate::checked_package::v2::test_unbounded_bounds();
        stopped.cancel().cancel(CancelCause::Requested);
        assert!(matches!(
            package.source_callable_bounded(&node_id('4'), &stopped, &storage),
            Err(CheckedCallableBoundedError::Stopped(Stop::Cancelled {
                cause: CancelCause::Requested
            }))
        ));
    }

    #[trace("FR-322-AC-454")]
    #[test]
    fn bounded_model_time_keeps_refusal_distinct_from_stop() {
        use filament_exact::{CancelCause, Stop, StorageBudget, StorageClass};

        let package = fixture(true);
        let storage = StorageBudget::new(StorageClass::Workspace, 0);
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        assert!(matches!(
            package.model_time_for_clause_bounded(&node_id('4'), &bounds, &storage),
            Err(
                super::super::timed_model::CheckedModelTimeBoundedError::Refused(
                    super::super::timed_model::CheckedModelTimeReadError {
                        code: super::super::timed_model::CheckedModelTimeReadErrorCode::WrongClause,
                        ..
                    }
                )
            )
        ));
        let stopped = crate::checked_package::v2::test_unbounded_bounds();
        stopped.cancel().cancel(CancelCause::Requested);
        assert!(matches!(
            package.model_time_for_clause_bounded(&node_id('4'), &stopped, &storage),
            Err(
                super::super::timed_model::CheckedModelTimeBoundedError::Stopped(Stop::Cancelled {
                    cause: CancelCause::Requested
                })
            )
        ));
    }

    /// Trace: FR-368-AC-5, FR-368-AC-7.
    #[trace("FR-368-AC-5", "FR-368-AC-7")]
    #[test]
    fn bounded_source_callable_keeps_refusal_distinct_from_stop() {
        use super::super::source_object::{
            SelectedSourceObjectOperation, SelectedSourceObjectRow, SelectedSourceObjects,
        };
        use super::super::source_operation::{
            CheckedSourceOperationCallableBoundedError, SelectedSourceOperationRow,
        };
        use filament_exact::{CancelCause, Stop, StorageBudget, StorageClass};

        let package = fixture(true);
        let anchor = node_id('6');
        let storage = StorageBudget::new(StorageClass::Workspace, 1 << 20);
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let selected =
            super::super::source_operation::SelectedSourceOperations::from_stage_rows_bounded(
                &package,
                [],
                &bounds,
                &storage,
            )
            .expect("empty source-operation selection");
        assert!(matches!(
            package.source_operation_callable_bounded(&selected, &anchor, &bounds, &storage,),
            Err(CheckedSourceOperationCallableBoundedError::Refused(
                CheckedCallableReadError {
                    code: CheckedCallableReadErrorCode::UnavailableWitness,
                    ..
                }
            ))
        ));

        let stopped = crate::checked_package::v2::test_unbounded_bounds();
        stopped.cancel().cancel(CancelCause::Requested);
        assert!(matches!(
            package.source_operation_callable_bounded(&selected, &anchor, &stopped, &storage,),
            Err(CheckedSourceOperationCallableBoundedError::Stopped(
                Stop::Cancelled {
                    cause: CancelCause::Requested
                }
            ))
        ));

        let mut source_package = fixture(true);
        {
            let wire = std::sync::Arc::make_mut(&mut source_package.wire);
            let context = &mut wire.semantic_graph.nodes[0];
            context.node_tag = "model".into();
            context.semantic_form = "object_type".into();
            context.declaration = Some(super::super::CheckedDeclaration {
                qualified_name: vec!["Widget".into()],
            });
            context.owner = Some(super::super::CheckedNodeOwner::Source {
                authority: "test".into(),
                identity: "source".into(),
            });
            wire.semantic_graph.nodes[3].declaration = Some(super::super::CheckedDeclaration {
                qualified_name: vec!["Widget".into(), "advance".into(), "body".into()],
            });
            let mut second_function = wire.semantic_graph.nodes[3].clone();
            second_function.node_id = node_id('9');
            second_function.declaration = Some(super::super::CheckedDeclaration {
                qualified_name: vec!["Widget".into(), "retreat".into(), "body".into()],
            });
            wire.semantic_graph.nodes.push(second_function);
            let mut second_anchor = wire.semantic_graph.nodes[5].clone();
            second_anchor.node_id = node_id('8');
            second_anchor.body = CheckedTerm::aggregate(vec![
                CheckedTerm::binding("context", CheckedTerm::reference(node_id('1'))),
                CheckedTerm::binding(
                    "operation",
                    CheckedTerm::literal_text(node_id('1'), "retreat"),
                ),
                CheckedTerm::binding("frame", CheckedTerm::reference(node_id('5'))),
            ]);
            wire.semantic_graph.nodes.push(second_anchor);
        }
        std::sync::Arc::make_mut(&mut source_package.kinds)[0] =
            super::super::CheckedNodeKind::Model(super::super::ModelForm::ObjectType);
        std::sync::Arc::make_mut(&mut source_package.kinds).extend([
            super::super::CheckedNodeKind::Function(super::super::FunctionForm::PureFunction),
            super::super::CheckedNodeKind::State(StateForm::OperationAnchor),
        ]);
        source_package.node_index = std::sync::Arc::new(retained_node_index(&source_package.wire));
        let selected_storage = StorageBudget::new(StorageClass::Workspace, 1 << 20);
        let selected =
            super::super::source_operation::SelectedSourceOperations::from_stage_rows_bounded(
                &source_package,
                [
                    SelectedSourceOperationRow {
                        source_authority: "test".into(),
                        source_identity: "Widget::advance".into(),
                        anchor_id: node_id('6'),
                        structural_node: node_id('6'),
                    },
                    SelectedSourceOperationRow {
                        source_authority: "test".into(),
                        source_identity: "Widget::retreat".into(),
                        anchor_id: node_id('8'),
                        structural_node: node_id('8'),
                    },
                ],
                &bounds,
                &selected_storage,
            )
            .expect("admitted source-operation witness");
        let storage_denied = StorageBudget::new(StorageClass::Workspace, 0);
        assert!(matches!(
            source_package.source_operation_callable_bounded(
                &selected,
                &anchor,
                &bounds,
                &storage_denied,
            ),
            Err(CheckedSourceOperationCallableBoundedError::Stopped(
                Stop::Physical(_)
            ))
        ));

        let source_objects = SelectedSourceObjects::from_stage_rows_bounded(
            &source_package,
            [SelectedSourceObjectRow {
                structural_node: node_id('1'),
                source_authority: "test".into(),
                source_identity: "Widget".into(),
                is_abstract: false,
                supertypes: Vec::new(),
                identity_fields: Vec::new(),
                members: Vec::new(),
                populations: Vec::new(),
                operations: vec![
                    SelectedSourceObjectOperation {
                        identity: "Widget::advance".into(),
                        query: false,
                        clock_parameters: Vec::new(),
                        parameters: Vec::new(),
                        result: None,
                    },
                    SelectedSourceObjectOperation {
                        identity: "Widget::retreat".into(),
                        query: false,
                        clock_parameters: Vec::new(),
                        parameters: Vec::new(),
                        result: None,
                    },
                ],
            }],
            super::super::source_clock_join::SelectedSourceClockRows::EMPTY,
            &bounds,
            &selected_storage,
        )
        .expect("admitted source-object operation signature");
        let census_storage = StorageBudget::new(StorageClass::Workspace, 1 << 20);
        let census = source_package
            .source_operations_bounded(
                &source_objects,
                &selected,
                &node_id('1'),
                &bounds,
                &census_storage,
            )
            .expect("complete bounded operation census");
        assert_eq!(census.operations().len(), 2);
        assert_eq!(census.operations()[0].identity(), "Widget::advance");
        assert_eq!(census.operations()[1].identity(), "Widget::retreat");
        assert!(census_storage.live() > 0);
        drop(census);
        assert_eq!(census_storage.live(), 0);

        let callable_storage = StorageBudget::new(StorageClass::Workspace, 1 << 20);
        let callable = source_package
            .source_operation_callable_bounded(&selected, &anchor, &bounds, &callable_storage)
            .expect("bounded source callable");
        let callable = callable.callable().expect("admitted callable");
        assert_eq!(callable.parameters, vec![node_id('2')]);
        assert_eq!(callable.body, node_id('3'));
        assert_eq!(callable.context, Some(node_id('1')));
        assert_eq!(callable.frame, Some(node_id('5')));
        assert!(callable_storage.live() > 0);
    }

    /// Trace: FR-354-AC-3, FR-354-AC-7.
    #[trace("FR-354-AC-3", "FR-354-AC-7")]
    #[test]
    fn bounded_callable_table_keeps_refusal_distinct_from_stop() {
        use filament_exact::{CancelCause, Stop, StorageBudget, StorageClass};

        let package = fixture(true);
        let storage = StorageBudget::new(StorageClass::Workspace, 1 << 20);
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let plain_package = fixture(false);
        let plain_selected =
            super::super::operation_witness::SelectedOperationMembers::from_stage_rows_bounded(
                &plain_package,
                [],
                &bounds,
                &storage,
            )
            .expect("empty operation witness index");
        let table = plain_package
            .callable_table_bounded(&plain_selected, &bounds, &storage)
            .expect("plain callable table");
        assert_eq!(table.rows().len(), 1);
        assert!(storage.live() > 0);
        drop(table);
        assert_eq!(storage.live(), 0);
        let selected =
            super::super::operation_witness::SelectedOperationMembers::from_stage_rows_bounded(
                &package,
                [],
                &bounds,
                &storage,
            )
            .expect("empty operation witness index");
        assert!(matches!(
            selected.read_bounded(&package, &node_id('6'), &bounds, &storage),
            Err(super::super::operation_witness::SelectedOperationMemberBoundedError::Refused(
                error,
                _
            )) if error.code == SelectedOperationMemberErrorCode::UnavailableWitness
        ));
        assert!(matches!(
            package.callable_table_bounded(&selected, &bounds, &storage),
            Err(CheckedCallableTableBoundedError::Refused(CheckedCallableReadError {
                code: CheckedCallableReadErrorCode::UnavailableWitness,
                locus,
                ..
            })) if locus == node_id('6')
        ));

        let stopped = crate::checked_package::v2::test_unbounded_bounds();
        stopped.cancel().cancel(CancelCause::Requested);
        assert!(matches!(
            super::super::operation_witness::SelectedOperationMembers::from_stage_rows_bounded(
                &package,
                [],
                &stopped,
                &storage,
            ),
            Err(
                super::super::operation_witness::SelectedOperationMemberBoundedError::Stopped(
                    Stop::Cancelled {
                        cause: CancelCause::Requested
                    }
                )
            )
        ));
        assert!(matches!(
            package.callable_table_bounded(&selected, &stopped, &storage),
            Err(CheckedCallableTableBoundedError::Stopped(Stop::Cancelled {
                cause: CancelCause::Requested
            }))
        ));
    }

    /// Trace: FR-367-AC-5, FR-367-AC-8, FR-368-AC-7.
    #[trace("FR-367-AC-5", "FR-367-AC-8", "FR-368-AC-7")]
    #[test]
    fn bounded_source_operation_census_keeps_refusal_distinct_from_stop() {
        use super::super::source_object::SelectedSourceObjects;
        use super::super::source_operation::{
            CheckedSourceOperationBoundedReadError, SelectedSourceOperations,
        };
        use filament_exact::{CancelCause, Stop, StorageBudget, StorageClass};

        let package = fixture(true);
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = StorageBudget::new(StorageClass::Workspace, 1 << 20);
        let objects = SelectedSourceObjects::from_stage_rows_bounded(
            &package,
            [],
            super::super::source_clock_join::SelectedSourceClockRows::EMPTY,
            &bounds,
            &storage,
        )
        .expect("empty source object selection");
        let operations =
            SelectedSourceOperations::from_stage_rows_bounded(&package, [], &bounds, &storage)
                .expect("empty source operation selection");
        assert!(matches!(
            package.source_operations_bounded(
                &objects,
                &operations,
                &node_id('9'),
                &bounds,
                &storage,
            ),
            Err(CheckedSourceOperationBoundedReadError::Refused(
                super::super::source_operation::CheckedSourceOperationReadError {
                    code: super::super::source_operation::CheckedSourceOperationReadErrorCode::UnknownContext,
                    ..
                }
            ))
        ));

        let stopped = crate::checked_package::v2::test_unbounded_bounds();
        stopped.cancel().cancel(CancelCause::Requested);
        assert!(matches!(
            package.source_operations_bounded(
                &objects,
                &operations,
                &node_id('1'),
                &stopped,
                &storage,
            ),
            Err(CheckedSourceOperationBoundedReadError::Stopped(
                Stop::Cancelled {
                    cause: CancelCause::Requested
                }
            ))
        ));
    }

    /// Trace: FR-038-AC-426, FR-354-AC-7.
    #[trace("FR-038-AC-426", "FR-354-AC-7")]
    #[test]
    fn selective_body_parser_ignores_an_unrelated_malformed_function() {
        use filament_exact::{StorageBudget, StorageClass};

        let mut package = fixture(false);
        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[4]
            .body = CheckedTerm::Reference {
            target: node_id('9'),
        };
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = StorageBudget::new(StorageClass::Workspace, 1 << 20);
        let read = monitor_entry_callable_bounded(
            &package,
            &node_id('1'),
            &node_id('4'),
            &bounds,
            &storage,
        )
        .unwrap();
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
