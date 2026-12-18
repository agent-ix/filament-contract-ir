// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! FR-368: join producer-selected source-operation rows to admitted anchors
//! whose context is a source-declared object type.

use super::callable::{
    CheckedCallable, CheckedCallableIdentity, CheckedCallableRead, CheckedCallableReadError,
    CheckedCallableReadErrorCode,
};
use super::source_object::is_source_declared_object_type;
use super::structural::typed_anchor_body;
use super::{
    CheckedModelOperationMeter, CheckedNodeId, CheckedNodeKind, CheckedNodeOwner, CheckedPackageV2,
    CheckedTerm, SelectedOperationMemberError, SelectedOperationMemberErrorCode as Code,
    SelectedSourceObjectOperation, SelectedSourceObjects, StateForm,
};
use ix_trace_rs::implements;
use std::collections::BTreeMap;

/// One FSL-stage source-operation identity row for an admitted
/// `state`/`operation_anchor` whose context is a source-declared object type.
///
/// The row is a producer fact: this type validates its correspondence to the
/// admitted anchor and mints no operation identity of its own.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedSourceOperationRow {
    /// Authority of the declaring type's `SourceOwner`.
    pub source_authority: Box<str>,
    /// `<type>::<operation>`, `<type>` the final segment of the declaring
    /// type's `declaration`.
    pub source_identity: Box<str>,
    /// Full structural identity of the admitted operation anchor.
    pub anchor_id: CheckedNodeId,
    /// The admitted operation anchor; equal to `anchor_id`.
    pub structural_node: CheckedNodeId,
}

/// Validated source-operation rows for one admitted checked package instance.
///
/// A missing row remains missing: no row is ever derived from an operation's
/// name, and no source anchor is matched to a model operation member.
#[derive(Clone, Debug)]
pub struct SelectedSourceOperations<'a> {
    package: &'a CheckedPackageV2,
    rows: BTreeMap<CheckedNodeId, SelectedSourceOperationRow>,
}

/// One selected source operation and its checked source declaration signature.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedSourceOperation<'a> {
    witness: &'a SelectedSourceOperationRow,
    declaration: &'a SelectedSourceObjectOperation,
}

impl CheckedSourceOperation<'_> {
    /// The producer-stated `<type>::<operation>` identity.
    pub fn identity(&self) -> &str {
        &self.declaration.identity
    }

    /// Whether the operation is a query and therefore has a result.
    pub const fn has_result(&self) -> bool {
        self.declaration.query
    }

    /// The operation's parameters in declaration order.
    pub fn parameters(&self) -> &[super::SelectedSourceObjectMember] {
        &self.declaration.parameters
    }

    /// The admitted operation anchor selected for this signature.
    pub fn anchor(&self) -> &CheckedNodeId {
        &self.witness.anchor_id
    }
}

/// A complete source-operation census for one checked source context.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedSourceOperations<'a> {
    operations: Vec<CheckedSourceOperation<'a>>,
    work: u64,
}

impl CheckedSourceOperations<'_> {
    /// Every selected operation in source declaration order.
    pub fn operations(&self) -> &[CheckedSourceOperation<'_>] {
        &self.operations
    }

    /// Work attempted by this complete read, including a denied charge.
    pub const fn work(&self) -> u64 {
        self.work
    }
}

/// Stable reason a complete source-operation census is unavailable.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum CheckedSourceOperationReadErrorCode {
    /// A witness belongs to another checked package instance.
    #[error("foreign package witness")]
    ForeignPackage,
    /// The requested node is not an admitted source object context.
    #[error("unknown source context")]
    UnknownContext,
    /// An operation anchor is malformed or belongs to another context.
    #[error("malformed operation anchor")]
    MalformedAnchor,
    /// A selected source operation has no corresponding signature row.
    #[error("operation signature is unavailable")]
    UnavailableSignature,
    /// A signature has no unique corresponding selected operation anchor.
    #[error("operation witness and signature do not match")]
    MismatchedWitness,
    /// The caller's work provision was exhausted.
    #[error("caller work provision exhausted")]
    WorkLimit,
}

/// Refusal to produce any part of a source-operation census.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("source operation census refused: {code:?} at {context:?} (work {work}, limit {limit})")]
pub struct CheckedSourceOperationReadError {
    /// Stable refusal reason.
    pub code: CheckedSourceOperationReadErrorCode,
    /// Requested source context.
    pub context: CheckedNodeId,
    /// Work attempted, including a denied charge.
    pub work: u64,
    /// Work provision available when the read started.
    pub limit: u64,
}

fn refusal(code: Code, anchor: &CheckedNodeId, consumed_work: u64) -> SelectedOperationMemberError {
    SelectedOperationMemberError {
        code,
        anchor: anchor.clone(),
        consumed_work,
        attempted_work: 0,
    }
}

fn charge(
    consumed: &mut u64,
    limit: u64,
    anchor: &CheckedNodeId,
) -> Result<(), SelectedOperationMemberError> {
    if *consumed >= limit {
        return Err(SelectedOperationMemberError {
            code: Code::WorkLimit,
            anchor: anchor.clone(),
            consumed_work: *consumed,
            attempted_work: 1,
        });
    }
    *consumed += 1;
    Ok(())
}

fn meter_charge(
    meter: &mut dyn CheckedModelOperationMeter,
    work: &mut u64,
    limit: u64,
    context: &CheckedNodeId,
) -> Result<(), CheckedSourceOperationReadError> {
    *work = work.saturating_add(1);
    if meter.charge_work(1) {
        Ok(())
    } else {
        Err(CheckedSourceOperationReadError {
            code: CheckedSourceOperationReadErrorCode::WorkLimit,
            context: context.clone(),
            work: *work,
            limit,
        })
    }
}

impl<'a> SelectedSourceOperations<'a> {
    /// Validate producer rows against the admitted package under a finite work
    /// limit, charging one unit for each row and each `operation_effects` row
    /// inspected. Each defect has the outcome the model operation-member row
    /// gets for it. No partially validated index escapes on refusal. An empty
    /// index is valid and makes every later read return `UnavailableWitness`.
    // The string comparisons check a row's `source_identity` against
    // `<type>::<operation>`.
    #[ix_trace_rs::string_edge]
    pub fn from_stage_rows(
        package: &'a CheckedPackageV2,
        rows: impl IntoIterator<Item = SelectedSourceOperationRow>,
        work_limit: u64,
    ) -> Result<Self, SelectedOperationMemberError> {
        let mut selected = Self {
            package,
            rows: BTreeMap::new(),
        };
        let mut consumed = 0_u64;
        for row in rows {
            let anchor = &row.anchor_id;
            charge(&mut consumed, work_limit, anchor)?;
            if selected.rows.contains_key(anchor) {
                return Err(refusal(Code::ConflictingWitness, anchor, consumed));
            }
            if package.node(anchor).is_none() {
                return Err(refusal(Code::UnknownAnchor, anchor, consumed));
            }
            if package.node_kind(anchor) != Some(CheckedNodeKind::State(StateForm::OperationAnchor))
            {
                return Err(refusal(Code::WrongAnchorForm, anchor, consumed));
            }
            let Some(body) = package.term(anchor).and_then(typed_anchor_body) else {
                return Err(refusal(Code::WrongAnchorForm, anchor, consumed));
            };
            if row.structural_node != row.anchor_id {
                return Err(refusal(Code::MismatchedWitness, anchor, consumed));
            }
            let context = package
                .node(body.context)
                .zip(package.node_kind(body.context))
                .filter(|(node, kind)| is_source_declared_object_type(node, *kind));
            let Some((context, _)) = context else {
                return Err(refusal(Code::UnavailableWitness, anchor, consumed));
            };
            let type_name = context
                .declaration
                .as_ref()
                .and_then(|declaration| declaration.qualified_name.last());
            let authority_matches = matches!(
                &context.owner,
                Some(CheckedNodeOwner::Source { authority, .. })
                    if *authority == row.source_authority
            );
            let identity_matches = type_name.is_some_and(|name| {
                row.source_identity
                    .strip_prefix(name.as_ref())
                    .and_then(|rest| rest.strip_prefix("::"))
                    == Some(body.operation)
            });
            if !authority_matches || !identity_matches {
                return Err(refusal(Code::MismatchedWitness, anchor, consumed));
            }
            if let Some(effects) = package.operation_effect_rows() {
                let mut named = false;
                for effect in effects {
                    charge(&mut consumed, work_limit, anchor)?;
                    if effect.declaring == *body.context
                        && effect.operation.as_ref() == body.operation
                    {
                        named = true;
                        break;
                    }
                }
                if !named {
                    return Err(refusal(Code::MismatchedWitness, anchor, consumed));
                }
            }
            selected.rows.insert(anchor.clone(), row);
        }
        Ok(selected)
    }

    /// Read the validated producer row for an admitted anchor, never finding
    /// an operation by name or accepting a row from another admission.
    pub fn read(
        &self,
        package: &CheckedPackageV2,
        anchor: &CheckedNodeId,
    ) -> Result<&SelectedSourceOperationRow, SelectedOperationMemberError> {
        if !std::ptr::eq(self.package, package) {
            return Err(refusal(Code::ForeignPackage, anchor, 0));
        }
        if package.node(anchor).is_none() {
            return Err(refusal(Code::UnknownAnchor, anchor, 0));
        }
        self.rows
            .get(anchor)
            .ok_or_else(|| refusal(Code::UnavailableWitness, anchor, 0))
    }
}

impl CheckedPackageV2 {
    /// Read the complete operation signature census for a checked source
    /// context, joined to the selected operation-anchor witnesses.
    ///
    /// The source-object witness supplies each operation's ordered parameters
    /// and query/result presence. The source-operation witness joins those
    /// signatures to admitted anchors. No body is read or required.
    ///
    /// Every visit is charged to `meter` before it is performed. The read
    /// returns no partial census if a witness is missing, inconsistent, or
    /// the caller's work provision is exhausted.
    #[implements("FR-367-AC-5", "FR-367-AC-8", "FR-368-AC-1")]
    pub fn source_operations_with_meter<'a>(
        &'a self,
        source_objects: &'a SelectedSourceObjects<'a>,
        source_operations: &'a SelectedSourceOperations<'a>,
        context: &CheckedNodeId,
        meter: &mut dyn CheckedModelOperationMeter,
    ) -> Result<CheckedSourceOperations<'a>, CheckedSourceOperationReadError> {
        use CheckedSourceOperationReadErrorCode as ErrorCode;

        let limit = meter.remaining_work();
        let mut work = 0_u64;
        meter_charge(meter, &mut work, limit, context)?;
        if !std::ptr::eq(source_objects.package(), self)
            || !std::ptr::eq(source_operations.package, self)
        {
            return Err(CheckedSourceOperationReadError {
                code: ErrorCode::ForeignPackage,
                context: context.clone(),
                work,
                limit,
            });
        }
        let source =
            source_objects
                .read(self, context)
                .ok_or_else(|| CheckedSourceOperationReadError {
                    code: ErrorCode::UnknownContext,
                    context: context.clone(),
                    work,
                    limit,
                })?;

        let mut anchors = BTreeMap::new();
        for witness in source_operations.rows.values() {
            meter_charge(meter, &mut work, limit, context)?;
            if self.node(&witness.anchor_id).is_none() {
                return Err(CheckedSourceOperationReadError {
                    code: ErrorCode::MalformedAnchor,
                    context: context.clone(),
                    work,
                    limit,
                });
            }
            meter_charge(meter, &mut work, limit, context)?;
            let Some(anchor) = self.term(&witness.anchor_id).and_then(typed_anchor_body) else {
                return Err(CheckedSourceOperationReadError {
                    code: ErrorCode::MalformedAnchor,
                    context: context.clone(),
                    work,
                    limit,
                });
            };
            meter_charge(meter, &mut work, limit, context)?;
            if anchor.context == context {
                if anchors
                    .insert(witness.source_identity.as_ref(), witness)
                    .is_some()
                {
                    return Err(CheckedSourceOperationReadError {
                        code: ErrorCode::MismatchedWitness,
                        context: context.clone(),
                        work,
                        limit,
                    });
                }
            }
        }

        let mut operations = Vec::with_capacity(source.operations.len());
        for declaration in &source.operations {
            meter_charge(meter, &mut work, limit, context)?;
            let Some(witness) = anchors.remove(declaration.identity.as_ref()) else {
                return Err(CheckedSourceOperationReadError {
                    code: ErrorCode::UnavailableSignature,
                    context: context.clone(),
                    work,
                    limit,
                });
            };
            operations.push(CheckedSourceOperation {
                witness,
                declaration,
            });
        }
        if !anchors.is_empty() {
            return Err(CheckedSourceOperationReadError {
                code: ErrorCode::MismatchedWitness,
                context: context.clone(),
                work,
                limit,
            });
        }

        Ok(CheckedSourceOperations { operations, work })
    }
}

impl CheckedPackageV2 {
    /// Read one source-declared operation anchor joined to its source-operation
    /// row: the callable of its `[<type>, <operation>, "body"]` clause function
    /// under the type's `SourceOwner`, with the anchor's context and frame.
    ///
    /// A source anchor without a row returns `UnavailableWitness`, as
    /// [`CheckedPackageV2::callable_table`] returns it. No partial row is
    /// exposed after a refusal.
    pub fn source_operation_callable(
        &self,
        source_operations: &SelectedSourceOperations<'_>,
        anchor: &CheckedNodeId,
        work_limit: u64,
    ) -> Result<CheckedCallableRead, CheckedCallableReadError> {
        let mut budget = super::callable::Budget::new(work_limit);
        budget.charge(anchor)?;
        let refuse = |budget: &super::callable::Budget, code| {
            super::callable::Budget::refusal(code, anchor, budget.work())
        };
        let row = source_operations.read(self, anchor).map_err(|error| {
            super::callable::Budget::refusal(
                match error.code {
                    Code::UnavailableWitness | Code::UnavailableModelMember => {
                        CheckedCallableReadErrorCode::UnavailableWitness
                    }
                    Code::ForeignPackage | Code::MismatchedWitness | Code::ConflictingWitness => {
                        CheckedCallableReadErrorCode::ForeignSelectedJoin
                    }
                    Code::UnknownAnchor | Code::WrongAnchorForm => {
                        CheckedCallableReadErrorCode::MalformedBody
                    }
                    Code::WorkLimit => CheckedCallableReadErrorCode::WorkLimit,
                },
                anchor,
                budget.work(),
            )
        })?;
        let body = self
            .term(anchor)
            .and_then(typed_anchor_body)
            .ok_or_else(|| refuse(&budget, CheckedCallableReadErrorCode::MalformedBody))?;
        let context = self.node(body.context);
        let owner = context
            .and_then(|context| context.owner.as_ref())
            .ok_or_else(|| refuse(&budget, CheckedCallableReadErrorCode::MalformedBody))?;
        let type_name = context
            .and_then(|context| context.declaration.as_ref())
            .and_then(|declaration| declaration.qualified_name.last())
            .ok_or_else(|| refuse(&budget, CheckedCallableReadErrorCode::MalformedBody))?;
        let mut function = None;
        for node in &self.resolved_graph().nodes {
            budget.charge(&node.node_id)?;
            if node.owner.as_ref() == Some(owner)
                && matches!(
                    self.node_kind(&node.node_id),
                    Some(CheckedNodeKind::Function(_))
                )
                && node.declaration.as_ref().is_some_and(|declaration| {
                    matches!(
                        declaration.qualified_name.as_slice(),
                        [declaring, name, clause]
                            if declaring == type_name
                                && name.as_ref() == body.operation
                                && clause.as_ref() == "body"
                    )
                })
            {
                function = Some(&node.node_id);
                break;
            }
        }
        let function = function
            .ok_or_else(|| refuse(&budget, CheckedCallableReadErrorCode::MissingSelectedJoin))?;
        let parsed = super::callable::parse_function(self, function, &mut budget)?;
        let callable_body = parsed
            .body
            .ok_or_else(|| refuse(&budget, CheckedCallableReadErrorCode::MissingBody))?;
        if self.node_kind(body.frame) != Some(CheckedNodeKind::State(StateForm::Frame))
            || !matches!(self.term(body.frame), Some(CheckedTerm::Frame { .. }))
        {
            return Err(refuse(&budget, CheckedCallableReadErrorCode::MissingFrame));
        }
        Ok(CheckedCallableRead::new(
            Some(CheckedCallable {
                identity: CheckedCallableIdentity::SourceOperation {
                    anchor: anchor.clone(),
                    source_authority: row.source_authority.clone(),
                    source_identity: row.source_identity.clone(),
                },
                parameters: parsed.parameters,
                body: callable_body,
                context: Some(body.context.clone()),
                frame: Some(body.frame.clone()),
            }),
            budget.work(),
        ))
    }
}
