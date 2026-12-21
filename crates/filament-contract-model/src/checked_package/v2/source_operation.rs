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
    CheckedNodeId, CheckedNodeKind, CheckedNodeOwner, CheckedPackageV2, CheckedTerm,
    SelectedOperationMemberError, SelectedOperationMemberErrorCode as Code,
    SelectedSourceObjectOperation, SelectedSourceObjects, StateForm,
};
use filament_exact::{Bounds, Stop, StorageBudget, StorageLease};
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

/// Bounded selected source-operation rows, retaining their charged storage.
pub struct SelectedSourceOperationsBounded<'a> {
    package: &'a CheckedPackageV2,
    rows: BTreeMap<CheckedNodeId, SelectedSourceOperationRow>,
    _storage: StorageLease,
}

/// Source-operation admission refusal or exact kernel Stop.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum SelectedSourceOperationBoundedError {
    /// A producer row disagrees with the admitted package.
    #[error(transparent)]
    Refused(SelectedOperationMemberError),
    /// Kernel value or storage bounds stopped admission.
    #[error("source operation admission stopped: {0:?}")]
    Stopped(Stop),
}

/// Bounded operation census with storage retained for its operation vector.
pub struct CheckedSourceOperationsBounded<'a> {
    operations: Vec<CheckedSourceOperation<'a>>,
    _storage: StorageLease,
}

/// Bounded source-operation census refusal or kernel Stop.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum CheckedSourceOperationBoundedReadError {
    /// The selected rows or signature census disagree.
    #[error(transparent)]
    Refused(CheckedSourceOperationReadError),
    /// Kernel value or storage bounds stopped the census.
    #[error("source operation census stopped: {0:?}")]
    Stopped(Stop),
}

/// Bounded callable result retaining all owned output storage.
pub struct CheckedSourceOperationCallableBounded {
    read: CheckedCallableRead,
    _storage: StorageLease,
}

/// Bounded callable refusal or exact execution Stop.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum CheckedSourceOperationCallableBoundedError {
    /// The witness, anchor or function body was refused.
    #[error(transparent)]
    Refused(CheckedCallableReadError),
    /// Kernel value or storage bounds stopped the read.
    #[error("source callable stopped: {0:?}")]
    Stopped(Stop),
}

impl CheckedSourceOperationCallableBounded {
    /// The selected callable, when the anchor has one.
    pub fn callable(&self) -> Option<&CheckedCallable> {
        self.read.callable()
    }
}

impl CheckedSourceOperationsBounded<'_> {
    /// Every selected operation in source declaration order.
    pub fn operations(&self) -> &[CheckedSourceOperation<'_>] {
        &self.operations
    }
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

fn visit(
    work: &mut u64,
    limit: u64,
    context: &CheckedNodeId,
) -> Result<(), CheckedSourceOperationReadError> {
    *work = work.saturating_add(1);
    if *work <= limit {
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

fn retain_bytes(
    held: &mut Option<StorageLease>,
    storage: &StorageBudget,
    bytes: u64,
) -> Result<(), Stop> {
    let next = storage.reserve(bytes)?;
    if let Some(current) = held {
        current
            .merge(next)
            .expect("source-operation leases share an owner");
    } else {
        *held = Some(next);
    }
    Ok(())
}

fn source_id_bytes(id: &CheckedNodeId) -> u64 {
    super::native_join_storage::node_owned_bytes(id)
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

impl<'a> SelectedSourceOperations<'a> {
    /// Validate and retain producer rows under kernel value and storage bounds.
    #[implements("FR-368-AC-5", "FR-368-AC-7")]
    pub fn from_stage_rows_bounded(
        package: &'a CheckedPackageV2,
        rows: impl IntoIterator<Item = SelectedSourceOperationRow>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<SelectedSourceOperationsBounded<'a>, SelectedSourceOperationBoundedError> {
        bounds
            .poll()
            .map_err(SelectedSourceOperationBoundedError::Stopped)?;
        let mut held = None;
        let mut selected = BTreeMap::new();
        for row in rows {
            bounds
                .poll()
                .map_err(SelectedSourceOperationBoundedError::Stopped)?;
            let anchor = &row.anchor_id;
            let refusal =
                |code| SelectedSourceOperationBoundedError::Refused(refusal(code, anchor, 0));
            if selected.contains_key(anchor) {
                return Err(refusal(Code::ConflictingWitness));
            }
            if package.node(anchor).is_none() {
                return Err(refusal(Code::UnknownAnchor));
            }
            if package.node_kind(anchor) != Some(CheckedNodeKind::State(StateForm::OperationAnchor))
            {
                return Err(refusal(Code::WrongAnchorForm));
            }
            let Some(body) = package.term(anchor).and_then(typed_anchor_body) else {
                return Err(refusal(Code::WrongAnchorForm));
            };
            if row.structural_node != row.anchor_id {
                return Err(refusal(Code::MismatchedWitness));
            }
            let context = package
                .node(body.context)
                .zip(package.node_kind(body.context))
                .filter(|(context, kind)| is_source_declared_object_type(context, *kind));
            let Some((context, _)) = context else {
                return Err(refusal(Code::UnavailableWitness));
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
                return Err(refusal(Code::MismatchedWitness));
            }
            if let Some(effects) = package.operation_effect_rows() {
                let mut named = false;
                for effect in effects {
                    bounds
                        .poll()
                        .map_err(SelectedSourceOperationBoundedError::Stopped)?;
                    if effect.declaring == *body.context
                        && effect.operation.as_ref() == body.operation
                    {
                        named = true;
                        break;
                    }
                }
                if !named {
                    return Err(refusal(Code::MismatchedWitness));
                }
            }
            let bytes = source_id_bytes(anchor)
                .saturating_mul(3)
                .saturating_add(row.source_authority.len() as u64)
                .saturating_add(row.source_identity.len() as u64)
                .saturating_add(std::mem::size_of::<SelectedSourceOperationRow>() as u64)
                .saturating_add(
                    std::mem::size_of::<(CheckedNodeId, SelectedSourceOperationRow)>() as u64,
                );
            bounds
                .poll()
                .map_err(SelectedSourceOperationBoundedError::Stopped)?;
            retain_bytes(&mut held, storage, bytes)
                .map_err(SelectedSourceOperationBoundedError::Stopped)?;
            selected.insert(anchor.clone(), row);
        }
        let _storage = match held {
            Some(held) => held,
            None => storage
                .reserve(0)
                .map_err(SelectedSourceOperationBoundedError::Stopped)?,
        };
        Ok(SelectedSourceOperationsBounded {
            package,
            rows: selected,
            _storage,
        })
    }
}

impl<'a> SelectedSourceOperationsBounded<'a> {
    /// Reads one admitted source-operation witness.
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
    /// Each discrete visit counts against `limit` before it is performed.
    /// The read returns no partial census if a witness is missing,
    /// inconsistent, or the visit limit is reached.
    #[implements("FR-367-AC-5", "FR-367-AC-8", "FR-368-AC-7")]
    pub fn source_operations<'a>(
        &'a self,
        source_objects: &'a SelectedSourceObjects<'a>,
        source_operations: &'a SelectedSourceOperations<'a>,
        context: &CheckedNodeId,
        limit: u64,
    ) -> Result<CheckedSourceOperations<'a>, CheckedSourceOperationReadError> {
        use CheckedSourceOperationReadErrorCode as ErrorCode;

        let mut work = 0_u64;
        visit(&mut work, limit, context)?;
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
            visit(&mut work, limit, context)?;
            if self.node(&witness.anchor_id).is_none() {
                return Err(CheckedSourceOperationReadError {
                    code: ErrorCode::MalformedAnchor,
                    context: context.clone(),
                    work,
                    limit,
                });
            }
            visit(&mut work, limit, context)?;
            let Some(anchor) = self.term(&witness.anchor_id).and_then(typed_anchor_body) else {
                return Err(CheckedSourceOperationReadError {
                    code: ErrorCode::MalformedAnchor,
                    context: context.clone(),
                    work,
                    limit,
                });
            };
            visit(&mut work, limit, context)?;
            if anchor.context == context
                && anchors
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

        let mut operations = Vec::with_capacity(source.operations.len());
        for declaration in &source.operations {
            visit(&mut work, limit, context)?;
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

    /// Read the complete source-operation signature census under kernel and
    /// storage bounds, retaining the operation vector's lease.
    #[implements("FR-367-AC-5", "FR-367-AC-8", "FR-368-AC-7")]
    pub fn source_operations_bounded<'a>(
        &'a self,
        source_objects: &'a SelectedSourceObjects<'a>,
        source_operations: &'a SelectedSourceOperationsBounded<'a>,
        context: &CheckedNodeId,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<CheckedSourceOperationsBounded<'a>, CheckedSourceOperationBoundedReadError> {
        use CheckedSourceOperationReadErrorCode as ErrorCode;
        let refused = |code| {
            CheckedSourceOperationBoundedReadError::Refused(CheckedSourceOperationReadError {
                code,
                context: context.clone(),
                work: 0,
                limit: 0,
            })
        };
        bounds
            .poll()
            .map_err(CheckedSourceOperationBoundedReadError::Stopped)?;
        if !std::ptr::eq(source_objects.package(), self)
            || !std::ptr::eq(source_operations.package, self)
        {
            return Err(refused(ErrorCode::ForeignPackage));
        }
        let source = source_objects
            .read(self, context)
            .ok_or_else(|| refused(ErrorCode::UnknownContext))?;
        let output_bytes = (source.operations.len() as u128)
            .saturating_mul(std::mem::size_of::<CheckedSourceOperation<'_>>() as u128);
        let index_bytes = (source_operations.rows.len() as u128)
            .saturating_mul(std::mem::size_of::<(&str, &SelectedSourceOperationRow)>() as u128);
        let requested = output_bytes.saturating_add(index_bytes);
        let bytes = u64::try_from(requested).map_err(|_| {
            CheckedSourceOperationBoundedReadError::Stopped(Stop::Physical(
                filament_exact::PhysicalStop::Capacity {
                    requested: filament_exact::Needed::from_size(requested),
                },
            ))
        })?;
        bounds
            .poll()
            .map_err(CheckedSourceOperationBoundedReadError::Stopped)?;
        let lease = storage
            .reserve(bytes)
            .map_err(CheckedSourceOperationBoundedReadError::Stopped)?;
        let mut anchors = BTreeMap::new();
        for witness in source_operations.rows.values() {
            bounds
                .poll()
                .map_err(CheckedSourceOperationBoundedReadError::Stopped)?;
            if self.node(&witness.anchor_id).is_none() {
                return Err(refused(ErrorCode::MalformedAnchor));
            }
            bounds
                .poll()
                .map_err(CheckedSourceOperationBoundedReadError::Stopped)?;
            let Some(anchor) = self.term(&witness.anchor_id).and_then(typed_anchor_body) else {
                return Err(refused(ErrorCode::MalformedAnchor));
            };
            if anchor.context == context
                && anchors
                    .insert(witness.source_identity.as_ref(), witness)
                    .is_some()
            {
                return Err(refused(ErrorCode::MismatchedWitness));
            }
        }
        let mut operations = Vec::with_capacity(source.operations.len());
        for declaration in &source.operations {
            bounds
                .poll()
                .map_err(CheckedSourceOperationBoundedReadError::Stopped)?;
            let Some(witness) = anchors.remove(declaration.identity.as_ref()) else {
                return Err(refused(ErrorCode::UnavailableSignature));
            };
            operations.push(CheckedSourceOperation {
                witness,
                declaration,
            });
        }
        if !anchors.is_empty() {
            return Err(refused(ErrorCode::MismatchedWitness));
        }
        Ok(CheckedSourceOperationsBounded {
            operations,
            _storage: lease,
        })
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

    /// Read one selected source-operation callable under kernel and storage
    /// bounds. Every owned ID and string in the result remains covered by the
    /// retained storage lease.
    #[implements("FR-367-AC-5", "FR-368-AC-7")]
    pub fn source_operation_callable_bounded(
        &self,
        source_operations: &SelectedSourceOperationsBounded<'_>,
        anchor: &CheckedNodeId,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<CheckedSourceOperationCallableBounded, CheckedSourceOperationCallableBoundedError>
    {
        use CheckedCallableReadErrorCode as CallableCode;
        let refused = |code| {
            CheckedSourceOperationCallableBoundedError::Refused(CheckedCallableReadError {
                code,
                locus: anchor.clone(),
                work: 0,
            })
        };
        bounds
            .poll()
            .map_err(CheckedSourceOperationCallableBoundedError::Stopped)?;
        if !std::ptr::eq(source_operations.package, self) {
            return Err(refused(CallableCode::ForeignSelectedJoin));
        }
        let row = source_operations.read(self, anchor).map_err(|error| {
            refused(match error.code {
                Code::UnavailableWitness | Code::UnavailableModelMember => {
                    CallableCode::UnavailableWitness
                }
                Code::ForeignPackage | Code::MismatchedWitness | Code::ConflictingWitness => {
                    CallableCode::ForeignSelectedJoin
                }
                Code::UnknownAnchor | Code::WrongAnchorForm => CallableCode::MalformedBody,
                Code::WorkLimit => CallableCode::WorkLimit,
            })
        })?;
        let body = self
            .term(anchor)
            .and_then(typed_anchor_body)
            .ok_or_else(|| refused(CallableCode::MalformedBody))?;
        let context = self.node(body.context);
        let owner = context
            .and_then(|context| context.owner.as_ref())
            .ok_or_else(|| refused(CallableCode::MalformedBody))?;
        let type_name = context
            .and_then(|context| context.declaration.as_ref())
            .and_then(|declaration| declaration.qualified_name.last())
            .ok_or_else(|| refused(CallableCode::MalformedBody))?;
        let mut function = None;
        for node in &self.resolved_graph().nodes {
            bounds
                .poll()
                .map_err(CheckedSourceOperationCallableBoundedError::Stopped)?;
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
        let function = function.ok_or_else(|| refused(CallableCode::MissingSelectedJoin))?;
        let parsed = super::callable::parse_function_bounded(self, function, bounds, storage)
            .map_err(|error| match error {
                super::callable::CheckedCallableBoundedError::Refused(error) => {
                    CheckedSourceOperationCallableBoundedError::Refused(error)
                }
                super::callable::CheckedCallableBoundedError::Stopped(stop) => {
                    CheckedSourceOperationCallableBoundedError::Stopped(stop)
                }
            })?;
        let callable_body = parsed
            .function
            .body
            .as_ref()
            .ok_or_else(|| refused(CallableCode::MissingBody))?;
        if self.node_kind(body.frame) != Some(CheckedNodeKind::State(StateForm::Frame))
            || !matches!(self.term(body.frame), Some(CheckedTerm::Frame { .. }))
        {
            return Err(refused(CallableCode::MissingFrame));
        }
        let dynamic_bytes = source_id_bytes(anchor) as u128
            + source_id_bytes(body.context) as u128
            + source_id_bytes(body.frame) as u128
            + source_id_bytes(callable_body) as u128
            + row.source_authority.len() as u128
            + row.source_identity.len() as u128
            + std::mem::size_of::<CheckedCallable>() as u128
            + std::mem::size_of::<CheckedCallableRead>() as u128;
        let requested = u64::try_from(dynamic_bytes).map_err(|_| {
            CheckedSourceOperationCallableBoundedError::Stopped(Stop::Physical(
                filament_exact::PhysicalStop::Capacity {
                    requested: filament_exact::Needed::from_size(dynamic_bytes),
                },
            ))
        })?;
        bounds
            .poll()
            .map_err(CheckedSourceOperationCallableBoundedError::Stopped)?;
        let output_storage = storage
            .reserve(requested)
            .map_err(CheckedSourceOperationCallableBoundedError::Stopped)?;
        let callable_body = callable_body.clone();
        let mut lease = parsed._storage;
        lease
            .merge(output_storage)
            .expect("source callable leases share an owner");
        let read = CheckedCallableRead::new(
            Some(CheckedCallable {
                identity: CheckedCallableIdentity::SourceOperation {
                    anchor: anchor.clone(),
                    source_authority: row.source_authority.clone(),
                    source_identity: row.source_identity.clone(),
                },
                parameters: parsed.function.parameters,
                body: callable_body,
                context: Some(body.context.clone()),
                frame: Some(body.frame.clone()),
            }),
            0,
        );
        Ok(CheckedSourceOperationCallableBounded {
            read,
            _storage: lease,
        })
    }
}
