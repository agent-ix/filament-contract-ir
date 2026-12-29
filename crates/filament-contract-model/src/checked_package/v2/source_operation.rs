// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! FR-368: join producer-selected source-operation rows to admitted anchors
//! whose context is a source-declared object type.

use super::callable::{
    CheckedCallable, CheckedCallableBoundedRead, CheckedCallableIdentity, CheckedCallableReadError,
    CheckedCallableReadErrorCode,
};
use super::source_object::is_source_declared_object_type;
use super::structural::typed_anchor_body;
use super::{
    CheckedNodeId, CheckedNodeKind, CheckedNodeOwner, CheckedPackageV2, CheckedSemanticNodeV2,
    CheckedTerm, SelectedOperationMemberError, SelectedOperationMemberErrorCode as Code,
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
    read: CheckedCallableBoundedRead,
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

    /// The operation's authored query classification.
    pub const fn is_query(&self) -> bool {
        self.declaration.query
    }

    /// The explicit result fact, with outer absence for an older omitted entry.
    pub fn result(&self) -> Option<Option<&super::SelectedSourceObjectMember>> {
        self.declaration.result.as_ref().map(Option::as_ref)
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

/// The exact body function belonging to a source declaration and operation.
/// A precondition, a postcondition, or another source owner's function does
/// not supply a checked body or its return signature.
#[ix_trace_rs::string_edge]
pub(super) fn checked_source_operation_body<'p>(
    package: &'p CheckedPackageV2,
    declaring: &CheckedNodeId,
    operation: &str,
    bounds: Option<&Bounds>,
) -> Result<Option<&'p CheckedSemanticNodeV2>, Stop> {
    let Some(context) = package.node(declaring) else {
        return Ok(None);
    };
    let Some(owner @ CheckedNodeOwner::Source { .. }) = context.owner.as_ref() else {
        return Ok(None);
    };
    let Some(type_name) = context
        .declaration
        .as_ref()
        .and_then(|declaration| declaration.qualified_name.last())
    else {
        return Ok(None);
    };
    for (node, kind) in package
        .resolved_graph()
        .nodes
        .iter()
        .zip(package.kinds.iter())
    {
        if let Some(bounds) = bounds {
            bounds.poll()?;
        }
        if node.owner.as_ref() == Some(owner)
            && matches!(kind, CheckedNodeKind::Function(_))
            && node.declaration.as_ref().is_some_and(|declaration| {
                matches!(
                    declaration.qualified_name.as_slice(),
                    [declaring, name, clause]
                        if declaring == type_name
                            && name.as_ref() == operation
                            && clause.as_ref() == "body"
                )
            })
        {
            return Ok(Some(node));
        }
    }
    Ok(None)
}

impl SelectedSourceObjects<'_> {
    /// Read the return type of this selected declaration's checked body.
    /// Returns no evidence for a different package instance, a different
    /// declaring member, or an operation without a checked body function.
    #[implements("FSpec-FR-610-AC-12", "FSpec-FR-610-AC-14")]
    #[ix_trace_rs::string_edge]
    pub fn checked_operation_result_type_bounded(
        &self,
        package: &CheckedPackageV2,
        declaring: &CheckedNodeId,
        operation: &SelectedSourceObjectOperation,
        bounds: &Bounds,
    ) -> Result<Option<&CheckedNodeId>, Stop> {
        bounds.poll()?;
        let Some(row) = self.read(package, declaring) else {
            return Ok(None);
        };
        for selected in &row.operations {
            bounds.poll()?;
            if !std::ptr::eq(selected, operation) {
                continue;
            }
            let Some(name) = operation
                .identity
                .strip_prefix(row.source_identity.as_ref())
                .and_then(|rest| rest.strip_prefix("::"))
            else {
                return Ok(None);
            };
            return Ok(checked_source_operation_body(
                self.package(),
                declaring,
                name,
                Some(bounds),
            )?
            .map(|function| &function.semantic_type));
        }
        Ok(None)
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
}

/// Refusal to produce any part of a source-operation census.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("source operation census refused: {code:?} at {context:?}")]
pub struct CheckedSourceOperationReadError {
    /// Stable refusal reason.
    pub code: CheckedSourceOperationReadErrorCode,
    /// Requested source context.
    pub context: CheckedNodeId,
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

fn refusal(code: Code, anchor: &CheckedNodeId) -> SelectedOperationMemberError {
    SelectedOperationMemberError {
        code,
        anchor: anchor.clone(),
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
            let refused =
                |code| SelectedSourceOperationBoundedError::Refused(refusal(code, anchor));
            if selected.contains_key(anchor) {
                return Err(refused(Code::ConflictingWitness));
            }
            if package.node(anchor).is_none() {
                return Err(refused(Code::UnknownAnchor));
            }
            if package.node_kind(anchor) != Some(CheckedNodeKind::State(StateForm::OperationAnchor))
            {
                return Err(refused(Code::WrongAnchorForm));
            }
            let Some(body) = package.term(anchor).and_then(typed_anchor_body) else {
                return Err(refused(Code::WrongAnchorForm));
            };
            if row.structural_node != row.anchor_id {
                return Err(refused(Code::MismatchedWitness));
            }
            let context = package
                .node(body.context)
                .zip(package.node_kind(body.context))
                .filter(|(context, kind)| is_source_declared_object_type(context, *kind));
            let Some((context, _)) = context else {
                return Err(refused(Code::UnavailableWitness));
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
                return Err(refused(Code::MismatchedWitness));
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
                    return Err(refused(Code::MismatchedWitness));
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
            return Err(refusal(Code::ForeignPackage, anchor));
        }
        if package.node(anchor).is_none() {
            return Err(refusal(Code::UnknownAnchor, anchor));
        }
        self.rows
            .get(anchor)
            .ok_or_else(|| refusal(Code::UnavailableWitness, anchor))
    }
}

impl CheckedPackageV2 {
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
            })
        })?;
        let body = self
            .term(anchor)
            .and_then(typed_anchor_body)
            .ok_or_else(|| refused(CallableCode::MalformedBody))?;
        let function =
            checked_source_operation_body(self, body.context, body.operation, Some(bounds))
                .map_err(CheckedSourceOperationCallableBoundedError::Stopped)?
                .map(|function| &function.node_id)
                .ok_or_else(|| refused(CallableCode::MissingSelectedJoin))?;
        let parsed = super::callable::parse_function_bounded(
            self,
            function,
            super::callable::BodyRootPolicy::Ordinary,
            bounds,
            storage,
        )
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
            + std::mem::size_of::<CheckedCallableBoundedRead>() as u128;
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
        let read = CheckedCallableBoundedRead::new(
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
            lease,
        );
        Ok(CheckedSourceOperationCallableBounded { read })
    }
}
