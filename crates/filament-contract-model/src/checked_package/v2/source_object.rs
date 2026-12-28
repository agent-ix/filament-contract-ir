// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Source-declared object types (FR-362 through FR-368).

// Refusals carry the kernel `Stop` and their diagnostics inline, so a
// caller receives the original stop without a further allocation.
#![allow(clippy::result_large_err)]

use super::{
    CheckedNodeId, CheckedNodeKind, CheckedNodeOwner, CheckedSemanticNodeV2, CheckedTerm,
    ModelForm, RelationForm,
};
use crate::checked_package::shared::{CheckedPackageRefusalLocation, JsonPointer};
use ix_trace_rs::implements;

/// Whether `node` of `kind` is a source-declared object type: a
/// `model`/`object_type` node that carries a `declaration` and a `SourceOwner`
/// (FR-362). Only such a node is subject to the source-object rules.
pub(super) fn is_source_declared_object_type<Body>(
    node: &CheckedSemanticNodeV2<Body>,
    kind: CheckedNodeKind,
) -> bool {
    kind == CheckedNodeKind::Model(ModelForm::ObjectType)
        && node.declaration.is_some()
        && matches!(node.owner, Some(CheckedNodeOwner::Source { .. }))
}

/// Whether `node` of `kind` is a source-declared population reference: a
/// `relation`/`population` node that carries a `declaration` and a
/// `SourceOwner` (FR-364).
pub(super) fn is_source_population<Body>(
    node: &CheckedSemanticNodeV2<Body>,
    kind: CheckedNodeKind,
) -> bool {
    kind == CheckedNodeKind::Relation(RelationForm::Population)
        && node.declaration.is_some()
        && matches!(node.owner, Some(CheckedNodeOwner::Source { .. }))
}

/// The type node a record-style field binding names: the reference target of
/// `name -> reference` or of `name -> aggregate{optional -> reference}`.
// The one string comparison is the closed `optional` group name of a record binding, not an open key.
#[ix_trace_rs::string_edge]
pub(super) fn bound_type(value: &CheckedTerm) -> Option<&CheckedNodeId> {
    match value {
        CheckedTerm::Reference { target } => Some(target),
        CheckedTerm::Aggregate { members, .. } => match members.as_slice() {
            [CheckedTerm::Binding { name, value, .. }] if name.as_ref() == "optional" => {
                match value.as_ref() {
                    CheckedTerm::Reference { target } => Some(target),
                    _ => None,
                }
            }
            _ => None,
        },
        _ => None,
    }
}

/// The native clock type's rendering, the terminal of a clock entry's
/// `member_type` (FSpec FR-789 "Rendering").
pub(super) const NATIVE_CLOCK: &str = "ix://filament/native/Clock";

/// One collection layer of a clock entry's type, outermost first (FSpec
/// FR-789 "Rendering"): the collection's kind and its slot bounds, each bound
/// a canonical decimal or the text `unbounded`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedClockCollectionLayer {
    /// The collection kind as FR-789 spells it.
    pub kind: Box<str>,
    /// The minimum, a canonical decimal.
    pub minimum: Box<str>,
    /// The maximum, a canonical decimal or `unbounded`.
    pub maximum: Box<str>,
}

/// One member entry of a source-declared object type's identity row: a field
/// of the effective view or a parameter of an operation (FR-367 "Member
/// entries", "Operation parameters"). A **data entry** has a `type_node` and
/// no `member_type`; a **clock entry** has no `type_node`, a FSpec FR-789
/// `member_type` and one `collections` layer per collection of its type.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedSourceObjectMember {
    /// Field or parameter name.
    pub name: Box<str>,
    /// Whether the binding carries the `optional` group.
    pub optional: bool,
    /// The type node a data entry references; `None` for a clock entry.
    pub type_node: Option<CheckedNodeId>,
    /// The FR-789 rendering of a clock entry's type; `None` for a data entry.
    pub member_type: Option<Box<str>>,
    /// The collection layers of a clock entry, outermost first; empty for a
    /// data entry.
    pub collections: Vec<SelectedClockCollectionLayer>,
}

impl SelectedSourceObjectMember {
    /// A data entry over the type node `type_node`.
    #[must_use]
    pub fn data(name: impl Into<Box<str>>, type_node: CheckedNodeId, optional: bool) -> Self {
        Self {
            name: name.into(),
            optional,
            type_node: Some(type_node),
            member_type: None,
            collections: Vec::new(),
        }
    }

    /// A clock entry whose type renders as `member_type`.
    #[must_use]
    pub fn clock(name: impl Into<Box<str>>, member_type: impl Into<Box<str>>) -> Self {
        Self {
            name: name.into(),
            optional: false,
            type_node: None,
            member_type: Some(member_type.into()),
            collections: Vec::new(),
        }
    }
}

/// One population a source-declared object type declares itself.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedSourcePopulation {
    /// Population name.
    pub name: Box<str>,
    /// Whether the population is symmetric.
    pub symmetric: bool,
}

/// One operation a source-declared object type declares itself, in the
/// producer's identity row (`identities.json` `source_objects[].operations`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedSourceObjectOperation {
    /// The operation's source identity, `<type>::<operation>`.
    pub identity: Box<str>,
    /// Whether the operation is a query: it has a result and an empty effect
    /// frame.
    pub query: bool,
    /// The names of the operation's parameters whose declared type is `Clock`
    /// or an alias of it, in declaration order; empty when it has none.
    pub clock_parameters: Vec<Box<str>>,
    /// One member entry per parameter, in declaration order (FSpec FR-610
    /// "Identity rows"): a data entry for a parameter whose type has a node,
    /// a clock entry for one whose type has none. The probabilistic join of
    /// FR-369 reads a source operation's parameter names and types from here.
    pub parameters: Vec<SelectedSourceObjectMember>,
    /// The declared result member. The outer absence is a legacy row that
    /// omitted the fact. The inner absence is an explicit declaration with
    /// no result.
    pub result: Option<Option<SelectedSourceObjectMember>>,
}

/// One FSL-stage source-object identity row for an admitted source-declared
/// object type. The row is a producer fact; admission checks its join to the
/// package, and `identity_fields` and `populations` are read only from a
/// joined row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedSourceObjectRow {
    /// The admitted `model`/`object_type` node.
    pub structural_node: CheckedNodeId,
    /// Authority of the node's `SourceOwner`.
    pub source_authority: Box<str>,
    /// The type's qualified source name.
    pub source_identity: Box<str>,
    /// Whether the type is abstract.
    pub is_abstract: bool,
    /// The direct supertype nodes, in source order.
    pub supertypes: Vec<CheckedNodeId>,
    /// The effective identity field names.
    pub identity_fields: Vec<Box<str>>,
    /// One entry per field of the effective view, in body binding order.
    pub members: Vec<SelectedSourceObjectMember>,
    /// The populations the type itself declares, in source order.
    pub populations: Vec<SelectedSourcePopulation>,
    /// The operations the type itself declares, in source order; an operation
    /// the type only inherits has no entry. An explicit result is checked
    /// against the declaring operation's available checked signature.
    pub operations: Vec<SelectedSourceObjectOperation>,
}

/// Why a supply of source-object identity rows was refused, in the order the
/// refusals take precedence.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum SelectedSourceObjectErrorCode {
    /// A row's authority is the authority of no `SourceOwner` of the package.
    #[error("source-object row names an authority the package does not own")]
    ForeignIdentityWitness,
    /// A row names no source-declared object type, disagrees with its node, or
    /// carries members or supertypes the package does not support.
    #[error("source-object row does not match an admitted source-declared type")]
    UnknownIdentityWitness,
    /// Two rows carry one (authority, identity) key.
    #[error("competing source-object rows")]
    ConflictingIdentityWitness,
    /// A source-declared object type has no row.
    #[error("source-declared object type has no identity row")]
    MissingIdentityWitness,
    /// A dispatch candidate of a source context names a type that is neither
    /// the context nor a transitive subtype of it (FR-366-AC-6).
    #[error("dispatch candidate is outside the source context's type family")]
    MismatchedIdentityWitness,
    /// A clock place's row disagrees with the identity rows (FR-374); maps to
    /// `invalid_package`/`malformed-clock-place` at the row.
    #[error("clock place row disagrees with the source-object identity rows")]
    MalformedClockPlace,
    /// A parameter constraint or reset of a source timed model names no clock
    /// parameter or writes no clock (FR-374); maps to
    /// `invalid_package`/`timed-node-reference`.
    #[error("timed-model clause disagrees with the source-object identity rows")]
    TimedNodeReference,
    /// A value read against the source-object identity rows is refused at its
    /// locus (FR-369-AC-26 for the probabilistic join; later joins reuse it).
    /// Maps to `invalid_package`/`invalid-value`.
    #[error("value disagrees with the source-object identity rows")]
    InvalidValue,
    /// The caller's budget denied a charge of the probabilistic join
    /// (FR-369): the read stopped at the first uncharged member.
    #[error("probabilistic join stopped at the first uncharged member")]
    Incomplete,
    /// Exact execution stopped before the join decided validity.
    #[error("bounded source-object join stopped")]
    Stopped,
}

/// A refused supply, with no partial view: at the `Package` locus, or at the
/// `locus` of the member the strict read would name.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("{code}")]
pub struct SelectedSourceObjectError {
    /// The first reason in precedence order.
    pub code: SelectedSourceObjectErrorCode,
    /// The member of the package the refusal names; `None` for a refusal at
    /// the `Package` locus.
    pub locus: Option<crate::checked_package::shared::CheckedPackageRefusalLocation>,
    /// The original typed stop when bounded execution was interrupted.
    pub stop: Option<filament_exact::Stop>,
}

/// The complete joined source-object rows of one admitted package instance.
#[derive(Clone, Debug)]
pub struct SelectedSourceObjects<'a> {
    package: &'a super::CheckedPackageV2,
    rows: std::sync::Arc<std::collections::BTreeMap<usize, SelectedSourceObjectRow>>,
    _storage: Option<std::sync::Arc<filament_exact::StorageLease>>,
}

fn retain_bounded_storage(
    storage: &filament_exact::StorageBudget,
    retained: &mut Option<filament_exact::StorageLease>,
    bytes: u64,
) -> Result<(), filament_exact::Stop> {
    let lease = storage.reserve(bytes)?;
    if let Some(retained) = retained {
        retained.merge(lease).expect("one storage owner");
    } else {
        *retained = Some(lease);
    }
    Ok(())
}

impl<'a> SelectedSourceObjects<'a> {
    /// Classify every row, then join the complete supply to the package. Nothing
    /// is charged to a work or storage read context.
    pub fn from_stage_rows(
        package: &'a super::CheckedPackageV2,
        rows: impl IntoIterator<Item = SelectedSourceObjectRow>,
        clock_rows: super::source_clock_join::SelectedSourceClockRows<'_>,
    ) -> Result<Self, SelectedSourceObjectError> {
        let rows: Vec<SelectedSourceObjectRow> = rows.into_iter().collect();
        let fail = |code| {
            Err(SelectedSourceObjectError {
                code,
                locus: None,
                stop: None,
            })
        };
        let graph = package.resolved_graph();
        let is_type = |position: usize| {
            graph
                .nodes
                .get(position)
                .zip(package.kinds.get(position))
                .is_some_and(|(node, kind)| is_source_declared_object_type(node, *kind))
        };
        let authorities: std::collections::BTreeSet<&str> = graph
            .nodes
            .iter()
            .filter_map(|node| match &node.owner {
                Some(CheckedNodeOwner::Source { authority, .. }) => Some(authority.as_ref()),
                _ => None,
            })
            .collect();
        if rows
            .iter()
            .any(|row| !authorities.contains(row.source_authority.as_ref()))
        {
            return fail(SelectedSourceObjectErrorCode::ForeignIdentityWitness);
        }
        let mut positions = Vec::with_capacity(rows.len());
        for (row_index, row) in rows.iter().enumerate() {
            let Some(position) = package
                .position_of(&row.structural_node)
                .filter(|&p| is_type(p))
            else {
                return fail(SelectedSourceObjectErrorCode::UnknownIdentityWitness);
            };
            if !row_matches_node(package, row, position, &is_type) {
                return fail(SelectedSourceObjectErrorCode::UnknownIdentityWitness);
            }
            check_operation_results(package, row, row_index, position, None)?;
            positions.push(position);
        }
        if supertypes_cycle(package, &rows, &positions) {
            return fail(SelectedSourceObjectErrorCode::UnknownIdentityWitness);
        }
        let mut keys: Vec<(&str, &str)> = rows
            .iter()
            .map(|row| (row.source_authority.as_ref(), row.source_identity.as_ref()))
            .collect();
        keys.sort_unstable();
        if keys.windows(2).any(|pair| pair[0] == pair[1]) {
            return fail(SelectedSourceObjectErrorCode::ConflictingIdentityWitness);
        }
        let mut joined = std::collections::BTreeMap::new();
        for (row, position) in rows.into_iter().zip(positions) {
            joined.insert(position, row);
        }
        if (0..graph.nodes.len())
            .any(|position| is_type(position) && !joined.contains_key(&position))
        {
            return fail(SelectedSourceObjectErrorCode::MissingIdentityWitness);
        }
        if !dispatch_families_hold(package, &joined) {
            return fail(SelectedSourceObjectErrorCode::MismatchedIdentityWitness);
        }
        super::source_clock_join::join(package, &joined, clock_rows)?;
        Ok(Self {
            package,
            rows: std::sync::Arc::new(joined),
            _storage: None,
        })
    }

    /// Classify and join source-object rows under caller value and live
    /// storage bounds. Validation refusals and kernel stops remain distinct.
    #[implements("FR-367-AC-3", "FR-038-AC-669")]
    pub fn from_stage_rows_bounded(
        package: &'a super::CheckedPackageV2,
        rows: impl IntoIterator<Item = SelectedSourceObjectRow>,
        clock_rows: super::source_clock_join::SelectedSourceClockRows<'_>,
        bounds: &filament_exact::Bounds,
        storage: &filament_exact::StorageBudget,
    ) -> Result<Self, SelectedSourceObjectError> {
        let stopped = |stop| SelectedSourceObjectError {
            code: SelectedSourceObjectErrorCode::Stopped,
            locus: None,
            stop: Some(stop),
        };
        let input_rows = rows;
        let mut rows = Vec::new();
        let mut retained = None;
        bounds.poll().map_err(stopped)?;
        for row in input_rows {
            bounds.poll().map_err(stopped)?;
            let mut bytes = (std::mem::size_of::<SelectedSourceObjectRow>() * 2) as u64;
            if rows.len() == rows.capacity() {
                let new_capacity = rows.capacity().saturating_mul(2).max(4);
                bytes = bytes.saturating_add(
                    ((new_capacity - rows.capacity())
                        .saturating_mul(std::mem::size_of::<SelectedSourceObjectRow>()))
                        as u64,
                );
            }
            bytes = bytes
                .saturating_add(std::mem::size_of::<SelectedSourceObjectRow>() as u64)
                .saturating_add(super::native_join_storage::node_owned_bytes(
                    &row.structural_node,
                ))
                .saturating_add(row.source_authority.len() as u64)
                .saturating_add(row.source_identity.len() as u64)
                .saturating_add(
                    (row.supertypes.capacity() * std::mem::size_of::<CheckedNodeId>()) as u64,
                )
                .saturating_add(
                    (row.identity_fields.capacity() * std::mem::size_of::<Box<str>>()) as u64,
                )
                .saturating_add(
                    (row.members.capacity() * std::mem::size_of::<SelectedSourceObjectMember>())
                        as u64,
                )
                .saturating_add(
                    (row.populations.capacity() * std::mem::size_of::<SelectedSourcePopulation>())
                        as u64,
                )
                .saturating_add(
                    (row.operations.capacity()
                        * std::mem::size_of::<SelectedSourceObjectOperation>())
                        as u64,
                );
            for node in &row.supertypes {
                bounds.poll().map_err(stopped)?;
                bytes = bytes.saturating_add(super::native_join_storage::node_owned_bytes(node));
            }
            for name in &row.identity_fields {
                bounds.poll().map_err(stopped)?;
                bytes = bytes.saturating_add(name.len() as u64);
            }
            for member in &row.members {
                bounds.poll().map_err(stopped)?;
                bytes = bytes
                    .saturating_add(std::mem::size_of::<SelectedSourceObjectMember>() as u64)
                    .saturating_add(member.name.len() as u64)
                    .saturating_add(
                        member
                            .type_node
                            .as_ref()
                            .map_or(0, super::native_join_storage::node_owned_bytes),
                    )
                    .saturating_add(
                        member
                            .member_type
                            .as_ref()
                            .map_or(0, |text| text.len() as u64),
                    )
                    .saturating_add(
                        (member.collections.capacity()
                            * std::mem::size_of::<SelectedClockCollectionLayer>())
                            as u64,
                    );
                for layer in &member.collections {
                    bounds.poll().map_err(stopped)?;
                    bytes = bytes
                        .saturating_add(std::mem::size_of::<SelectedClockCollectionLayer>() as u64)
                        .saturating_add(layer.kind.len() as u64)
                        .saturating_add(layer.minimum.len() as u64)
                        .saturating_add(layer.maximum.len() as u64);
                }
            }
            for population in &row.populations {
                bounds.poll().map_err(stopped)?;
                bytes = bytes
                    .saturating_add(std::mem::size_of::<SelectedSourcePopulation>() as u64)
                    .saturating_add(population.name.len() as u64);
            }
            for operation in &row.operations {
                bounds.poll().map_err(stopped)?;
                bytes = bytes
                    .saturating_add(std::mem::size_of::<SelectedSourceObjectOperation>() as u64)
                    .saturating_add(operation.identity.len() as u64);
                bytes = bytes
                    .saturating_add(
                        (operation.clock_parameters.capacity() * std::mem::size_of::<Box<str>>())
                            as u64,
                    )
                    .saturating_add(
                        (operation.parameters.capacity()
                            * std::mem::size_of::<SelectedSourceObjectMember>())
                            as u64,
                    );
                for name in &operation.clock_parameters {
                    bounds.poll().map_err(stopped)?;
                    bytes = bytes.saturating_add(name.len() as u64);
                }
                for member in operation
                    .parameters
                    .iter()
                    .chain(operation.result.iter().flatten())
                {
                    bounds.poll().map_err(stopped)?;
                    bytes = bytes
                        .saturating_add(std::mem::size_of::<SelectedSourceObjectMember>() as u64)
                        .saturating_add(member.name.len() as u64)
                        .saturating_add(
                            member
                                .type_node
                                .as_ref()
                                .map_or(0, super::native_join_storage::node_owned_bytes),
                        )
                        .saturating_add(
                            member
                                .member_type
                                .as_ref()
                                .map_or(0, |text| text.len() as u64),
                        )
                        .saturating_add(
                            (member.collections.capacity()
                                * std::mem::size_of::<SelectedClockCollectionLayer>())
                                as u64,
                        );
                    for layer in &member.collections {
                        bounds.poll().map_err(stopped)?;
                        bytes = bytes
                            .saturating_add(
                                std::mem::size_of::<SelectedClockCollectionLayer>() as u64
                            )
                            .saturating_add(layer.kind.len() as u64)
                            .saturating_add(layer.minimum.len() as u64)
                            .saturating_add(layer.maximum.len() as u64);
                    }
                }
            }
            retain_bounded_storage(storage, &mut retained, bytes).map_err(stopped)?;
            if rows.len() == rows.capacity() {
                let next = rows.capacity().saturating_mul(2).max(4);
                rows.reserve_exact(next - rows.len());
            }
            rows.push(row);
        }
        let graph = package.resolved_graph();
        let is_type = |position: usize| {
            graph
                .nodes
                .get(position)
                .zip(package.kinds.get(position))
                .is_some_and(|(node, kind)| is_source_declared_object_type(node, *kind))
        };
        bounds.poll().map_err(stopped)?;
        for row in &rows {
            bounds.poll().map_err(stopped)?;
            let mut owned = false;
            for node in &graph.nodes {
                bounds.poll().map_err(stopped)?;
                if matches!(&node.owner, Some(CheckedNodeOwner::Source { authority, .. }) if authority == &row.source_authority)
                {
                    owned = true;
                    break;
                }
            }
            if !owned {
                return Err(SelectedSourceObjectError {
                    code: SelectedSourceObjectErrorCode::ForeignIdentityWitness,
                    locus: None,
                    stop: None,
                });
            }
        }
        let mut positions = Vec::new();
        for (row_index, row) in rows.iter().enumerate() {
            bounds.poll().map_err(stopped)?;
            let Some(position) = package
                .position_of(&row.structural_node)
                .filter(|&p| is_type(p))
            else {
                return Err(SelectedSourceObjectError {
                    code: SelectedSourceObjectErrorCode::UnknownIdentityWitness,
                    locus: None,
                    stop: None,
                });
            };
            let body_count = match package.term_at(position) {
                Some(CheckedTerm::Aggregate { members, .. }) => members.len(),
                _ => 0,
            };
            let _scratch = storage
                .reserve(
                    (body_count
                        .saturating_mul(std::mem::size_of::<(&str, &CheckedNodeId, bool)>())
                        .saturating_add(
                            row.members
                                .len()
                                .saturating_mul(std::mem::size_of::<&SelectedSourceObjectMember>()),
                        )) as u64,
                )
                .map_err(stopped)?;
            if let Some(CheckedTerm::Aggregate { members, .. }) = package.term_at(position) {
                for _ in members {
                    bounds.poll().map_err(stopped)?;
                }
            }
            for _ in &row.members {
                bounds.poll().map_err(stopped)?;
            }
            if !row_matches_node(package, row, position, &is_type) {
                return Err(SelectedSourceObjectError {
                    code: SelectedSourceObjectErrorCode::UnknownIdentityWitness,
                    locus: None,
                    stop: None,
                });
            }
            check_operation_results(package, row, row_index, position, Some((bounds, storage)))?;
            if positions.len() == positions.capacity() {
                let next = positions.capacity().saturating_mul(2).max(4);
                retain_bounded_storage(
                    storage,
                    &mut retained,
                    ((next - positions.capacity()) * std::mem::size_of::<usize>()) as u64,
                )
                .map_err(stopped)?;
                positions.reserve_exact(next - positions.len());
            }
            positions.push(position);
        }
        for _ in &rows {
            bounds.poll().map_err(stopped)?;
        }
        let _cycle_scratch = storage
            .reserve(
                (rows.len().saturating_mul(
                    std::mem::size_of::<(usize, Vec<usize>)>() + std::mem::size_of::<(usize, u8)>(),
                )) as u64,
            )
            .map_err(stopped)?;
        let has_cycle = supertypes_cycle_bounded(package, &rows, &positions, bounds, storage)?;
        drop(_cycle_scratch);
        if has_cycle {
            return Err(SelectedSourceObjectError {
                code: SelectedSourceObjectErrorCode::UnknownIdentityWitness,
                locus: None,
                stop: None,
            });
        }
        for i in 0..rows.len() {
            bounds.poll().map_err(stopped)?;
            for j in 0..i {
                bounds.poll().map_err(stopped)?;
                if rows[i].source_authority == rows[j].source_authority
                    && rows[i].source_identity == rows[j].source_identity
                {
                    return Err(SelectedSourceObjectError {
                        code: SelectedSourceObjectErrorCode::ConflictingIdentityWitness,
                        locus: None,
                        stop: None,
                    });
                }
            }
        }
        let mut joined = std::collections::BTreeMap::new();
        for (row, position) in rows.into_iter().zip(positions) {
            bounds.poll().map_err(stopped)?;
            retain_bounded_storage(
                storage,
                &mut retained,
                (std::mem::size_of::<usize>() + std::mem::size_of::<SelectedSourceObjectRow>())
                    as u64,
            )
            .map_err(stopped)?;
            joined.insert(position, row);
        }
        for position in 0..graph.nodes.len() {
            bounds.poll().map_err(stopped)?;
            if is_type(position) && !joined.contains_key(&position) {
                return Err(SelectedSourceObjectError {
                    code: SelectedSourceObjectErrorCode::MissingIdentityWitness,
                    locus: None,
                    stop: None,
                });
            }
        }
        bounds.poll().map_err(stopped)?;
        let _dispatch_scratch = storage
            .reserve(
                (graph
                    .nodes
                    .len()
                    .saturating_mul(std::mem::size_of::<usize>() * 2)) as u64,
            )
            .map_err(stopped)?;
        let dispatch_holds = dispatch_families_hold_bounded(package, &joined, bounds, storage)?;
        drop(_dispatch_scratch);
        if !dispatch_holds {
            return Err(SelectedSourceObjectError {
                code: SelectedSourceObjectErrorCode::MismatchedIdentityWitness,
                locus: None,
                stop: None,
            });
        }
        bounds.poll().map_err(stopped)?;
        join_clock_rows_bounded(package, &joined, clock_rows, bounds, storage)?;
        bounds.poll().map_err(stopped)?;
        Ok(Self {
            package,
            rows: std::sync::Arc::new(joined),
            _storage: retained.map(std::sync::Arc::new),
        })
    }

    pub(super) fn package(&self) -> &'a super::CheckedPackageV2 {
        self.package
    }

    pub(super) fn row_at(&self, position: usize) -> Option<&SelectedSourceObjectRow> {
        self.rows.get(&position)
    }

    /// The joined row of a source-declared object type, `None` for another
    /// node, another package, or a type this read holds no row for.
    pub fn read(
        &self,
        package: &super::CheckedPackageV2,
        node: &CheckedNodeId,
    ) -> Option<&SelectedSourceObjectRow> {
        if !std::ptr::eq(self.package, package) {
            return None;
        }
        self.rows.get(&package.position_of(node)?)
    }

    /// Every joined row, in graph order.
    pub fn rows(&self) -> impl ExactSizeIterator<Item = &SelectedSourceObjectRow> {
        self.rows.values()
    }
}

#[cfg(test)]
mod bounded_tests {
    use super::*;
    use filament_exact::{CancelCause, Stop};

    fn row() -> SelectedSourceObjectRow {
        SelectedSourceObjectRow {
            structural_node: CheckedNodeId {
                package: "missing".into(),
                path: Vec::new(),
                ordinal: 0,
            },
            source_authority: "foreign".into(),
            source_identity: "Missing.Type".into(),
            is_abstract: false,
            supertypes: Vec::new(),
            identity_fields: Vec::new(),
            members: Vec::new(),
            populations: Vec::new(),
            operations: Vec::new(),
        }
    }

    #[test]
    #[ix_trace_rs::trace("TC-475", "FR-367-AC-3", "FR-038-AC-669")]
    fn bounded_source_object_builder_distinguishes_refusal_from_stop() {
        let package = super::super::relationship_end::tests::admitted().0;
        let storage = crate::exact_fixture::storage();
        let refusal = SelectedSourceObjects::from_stage_rows_bounded(
            &package,
            [row()],
            super::super::source_clock_join::SelectedSourceClockRows::EMPTY,
            &crate::exact_fixture::bounds(),
            &storage,
        )
        .expect_err("foreign source identity is refused");
        assert_eq!(
            refusal.code,
            SelectedSourceObjectErrorCode::ForeignIdentityWitness
        );
        assert_eq!(refusal.stop, None);

        let cancelled = crate::exact_fixture::bounds();
        cancelled.cancel().cancel(CancelCause::Requested);
        let stop = SelectedSourceObjects::from_stage_rows_bounded(
            &package,
            [],
            super::super::source_clock_join::SelectedSourceClockRows::EMPTY,
            &cancelled,
            &storage,
        )
        .expect_err("pre-cancelled builder stops");
        assert_eq!(stop.code, SelectedSourceObjectErrorCode::Stopped);
        assert!(matches!(
            stop.stop,
            Some(Stop::Cancelled {
                cause: CancelCause::Requested
            })
        ));
    }

    #[test]
    #[ix_trace_rs::trace("TC-499", "FR-367-AC-3", "FR-038-AC-669")]
    fn bounded_source_object_builder_retains_nonempty_output() {
        let mut package = super::super::relationship_end::tests::admitted().0;
        let position = package
            .kinds
            .iter()
            .position(|kind| *kind == CheckedNodeKind::Model(ModelForm::ObjectType))
            .expect("admitted object type");
        let node = &mut std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[position];
        node.declaration = Some(super::super::CheckedDeclaration {
            qualified_name: vec!["BoundedObject".into()],
        });
        let identity = "BoundedObject".into();
        node.owner = Some(CheckedNodeOwner::Source {
            authority: "bounded-test".into(),
            identity: "bounded-test".into(),
        });
        let structural_node = node.node_id.clone();
        let row = SelectedSourceObjectRow {
            structural_node: structural_node.clone(),
            source_authority: "bounded-test".into(),
            source_identity: identity,
            is_abstract: false,
            supertypes: Vec::new(),
            identity_fields: Vec::new(),
            members: Vec::new(),
            populations: Vec::new(),
            operations: Vec::new(),
        };
        let storage = crate::exact_fixture::storage();
        let selected = SelectedSourceObjects::from_stage_rows_bounded(
            &package,
            [row],
            super::super::source_clock_join::SelectedSourceClockRows::EMPTY,
            &crate::exact_fixture::bounds(),
            &storage,
        )
        .expect("empty object row joins");
        assert!(selected.read(&package, &structural_node).is_some());
        assert!(storage.live() > 0);
        drop(selected);
        assert_eq!(storage.live(), 0);
    }
}

/// Whether every candidate of every source-context dispatch table names the
/// context's type or a transitive subtype of it by its `selection_key`
/// (`original.node` is the owner-qualified source identity, whose final name
/// selects the row), and its clause functions are declared under the
/// candidate's type or one of its supertypes (FR-366).
fn dispatch_families_hold(
    package: &super::CheckedPackageV2,
    joined: &std::collections::BTreeMap<usize, SelectedSourceObjectRow>,
) -> bool {
    let Some(data) = package.wire.checked_term_data.as_ref() else {
        return true;
    };
    let named = |authority: &str, identity: &str| {
        joined
            .iter()
            .find(|(_, row)| {
                *row.source_authority == *authority && *row.source_identity == *identity
            })
            .map(|(&position, _)| position)
    };
    // The type segment of a clause function's `declaration`.
    let declared_under = |clause: &CheckedNodeId| {
        package
            .position_of(clause)
            .and_then(|position| {
                package.resolved_graph().nodes[position]
                    .declaration
                    .as_ref()
            })
            .and_then(|declaration| declaration.qualified_name.first())
    };
    data.dispatch_tables.iter().all(|table| {
        let Some(context) = package.position_of(&table.context) else {
            return true;
        };
        let Some(context_row) = joined.get(&context) else {
            return true;
        };
        let authority = context_row.source_authority.as_ref();
        table.candidates.iter().all(|candidate| {
            let original = &candidate.selection_key.original;
            let Some((owner, source_identity)) = source_type_identity(&original.node) else {
                return false;
            };
            if owner != original.package.as_ref() {
                return false;
            }
            let Some(own) = named(authority, source_identity) else {
                return false;
            };
            reaches(package, joined, own, context)
                && std::iter::once(&candidate.operation_body)
                    .chain(candidate.effective_precondition.as_ref())
                    .all(|clause| {
                        declared_under(clause)
                            .and_then(|type_name| named(authority, type_name))
                            .is_some_and(|under| reaches(package, joined, own, under))
                    })
        })
    })
}

/// The checked-package source selection-key spelling: `ix://<owner>/<name>`.
#[ix_trace_rs::string_edge]
pub(super) fn source_type_identity(node: &str) -> Option<(&str, &str)> {
    node.strip_prefix("ix://")?.rsplit_once('/')
}

/// Whether `from` is `target` or reaches it through `supertypes`.
fn reaches(
    package: &super::CheckedPackageV2,
    joined: &std::collections::BTreeMap<usize, SelectedSourceObjectRow>,
    from: usize,
    target: usize,
) -> bool {
    let mut seen = std::collections::BTreeSet::new();
    let mut pending = vec![from];
    while let Some(position) = pending.pop() {
        if position == target {
            return true;
        }
        if seen.insert(position) {
            if let Some(row) = joined.get(&position) {
                pending.extend(
                    row.supertypes
                        .iter()
                        .filter_map(|id| package.position_of(id)),
                );
            }
        }
    }
    false
}

/// The field bindings of a source-declared type's body, in order.
fn body_bindings(
    package: &super::CheckedPackageV2,
    position: usize,
) -> Option<Vec<(&str, &CheckedNodeId, bool)>> {
    let CheckedTerm::Aggregate { members, .. } = package.term_at(position)? else {
        return None;
    };
    members
        .iter()
        .map(|member| match member {
            CheckedTerm::Binding { name, value, .. } => Some((
                name.as_ref(),
                bound_type(value)?,
                matches!(value.as_ref(), CheckedTerm::Aggregate { .. }),
            )),
            _ => None,
        })
        .collect()
}

/// Whether `row` agrees with the source-declared type at `position`: its
/// authority, `source_identity`, members and supertypes.
fn row_matches_node(
    package: &super::CheckedPackageV2,
    row: &SelectedSourceObjectRow,
    position: usize,
    is_type: &dyn Fn(usize) -> bool,
) -> bool {
    let node = &package.resolved_graph().nodes[position];
    let Some(CheckedNodeOwner::Source { authority, .. }) = node.owner.as_ref() else {
        return false;
    };
    let named = node
        .declaration
        .as_ref()
        .and_then(|declaration| declaration.qualified_name.last());
    if *authority != row.source_authority || named != Some(&row.source_identity) {
        return false;
    }
    let Some(bindings) = body_bindings(package, position) else {
        return false;
    };
    // The data entries, in order, equal the bindings; a clock entry shares no
    // name with a binding and is not compared with them (FR-367 "Member
    // entries").
    let data: Vec<&SelectedSourceObjectMember> = row
        .members
        .iter()
        .filter(|member| member.type_node.is_some())
        .collect();
    if bindings.len() != data.len()
        || !bindings
            .iter()
            .zip(&data)
            .all(|((name, target, optional), member)| {
                *name == member.name.as_ref()
                    && *optional == member.optional
                    && package.position_of(target).is_some()
                    && member.type_node.as_ref().is_some_and(|node| {
                        package.position_of(target) == package.position_of(node)
                    })
            })
        || !row.members.iter().all(|member| {
            entry_shape_holds(package, member)
                && (member.type_node.is_some()
                    || (member.member_type.as_deref().is_some_and(clock_terminal)
                        && !bindings
                            .iter()
                            .any(|(name, ..)| *name == member.name.as_ref())))
        })
        || !row
            .operations
            .iter()
            .all(|operation| operation_holds(package, operation))
    {
        return false;
    }
    row.supertypes.iter().all(|supertype| {
        package
            .position_of(supertype)
            .is_some_and(|at| at != position && is_type(at))
    })
}

/// Whether the rendering `member_type` ends in the native clock type, under
/// any `Option`, collection or map wrappers (FSpec FR-789 "Rendering").
#[ix_trace_rs::string_edge]
pub(super) fn clock_terminal(member_type: &str) -> bool {
    let inner = member_type.trim_end_matches('>');
    let terminal = inner.rsplit(['<', ',']).next().unwrap_or(inner).trim();
    terminal == NATIVE_CLOCK
}

/// Whether `entry` has exactly one of `type_node` and `member_type`, a data
/// entry's `type_node` names a type node of the package and carries no clock
/// collection layers.
fn entry_shape_holds(
    package: &super::CheckedPackageV2,
    entry: &SelectedSourceObjectMember,
) -> bool {
    match (&entry.type_node, &entry.member_type) {
        (Some(node), None) => {
            entry.collections.is_empty()
                && package.position_of(node).is_some_and(|at| {
                    matches!(
                        package.kinds.get(at),
                        Some(
                            CheckedNodeKind::ScalarType(_)
                                | CheckedNodeKind::CompositeType(_)
                                | CheckedNodeKind::BoundedDomain(_)
                                | CheckedNodeKind::Model(_)
                        )
                    )
                })
        }
        (None, Some(_)) => true,
        _ => false,
    }
}

/// Whether an operation entry's `parameters` are well-formed entries of
/// distinct names and its `clock_parameters` are exactly the names, in order,
/// of the clock entries whose `member_type` is the native clock type
/// (FR-367 "Operation parameters").
fn operation_holds(
    package: &super::CheckedPackageV2,
    operation: &SelectedSourceObjectOperation,
) -> bool {
    let mut names = std::collections::BTreeSet::new();
    operation
        .parameters
        .iter()
        .all(|entry| entry_shape_holds(package, entry) && names.insert(entry.name.as_ref()))
        && operation
            .clock_parameters
            .iter()
            .map(AsRef::as_ref)
            .eq(operation
                .parameters
                .iter()
                .filter(|entry| entry.member_type.as_deref() == Some(NATIVE_CLOCK))
                .map(|entry| entry.name.as_ref()))
}

/// Join an explicit result to its own declaring operation. The authored body
/// is checked against the declared result type.
#[implements("FSpec-FR-322-AC-687")]
#[ix_trace_rs::string_edge]
fn check_operation_results(
    package: &super::CheckedPackageV2,
    row: &SelectedSourceObjectRow,
    row_index: usize,
    declaring: usize,
    context: Option<(&filament_exact::Bounds, &filament_exact::StorageBudget)>,
) -> Result<(), SelectedSourceObjectError> {
    let declaring = &package.resolved_graph().nodes[declaring].node_id;
    let bounds = context.map(|(bounds, _)| bounds);
    let poll = || bounds.map_or(Ok(()), |bounds| bounds.poll().map_err(bounded_stop));
    let refused = |operation_index, member| SelectedSourceObjectError {
        code: SelectedSourceObjectErrorCode::InvalidValue,
        locus: Some(CheckedPackageRefusalLocation {
            path: Some(
                JsonPointer::root()
                    .key("source_objects")
                    .index(row_index)
                    .key("operations")
                    .index(operation_index)
                    .key(member),
            ),
            source_region: None,
        }),
        stop: None,
    };
    poll()?;
    {
        let _scratch = context
            .map(|(_, storage)| {
                let bytes = row
                    .operations
                    .len()
                    .saturating_mul(4 * std::mem::size_of::<usize>());
                storage.reserve(filament_exact::length_amount(bytes))
            })
            .transpose()
            .map_err(bounded_stop)?;
        let mut identities = std::collections::BTreeSet::new();
        for (index, operation) in row.operations.iter().enumerate() {
            poll()?;
            if !identities.insert(operation.identity.as_ref()) {
                return Err(refused(index, "identity"));
            }
        }
    }
    for (operation_index, operation) in row.operations.iter().enumerate() {
        poll()?;
        let Some(result) = &operation.result else {
            continue;
        };
        let refuse = || refused(operation_index, "result");
        let name = operation
            .identity
            .strip_prefix(row.source_identity.as_ref())
            .and_then(|rest| rest.strip_prefix("::"))
            .filter(|name| super::identity::is_identifier(name))
            .ok_or_else(refuse)?;
        if result.as_ref().is_some_and(|entry| {
            entry.name.as_ref() != "result"
                || !entry_shape_holds(package, entry)
                || entry.type_node.as_ref().is_some_and(|node| {
                    !package
                        .node_kind(node)
                        .is_some_and(super::abstraction::is_value_type)
                })
        }) {
            return Err(refuse());
        }
        if let Some(entry) = result.as_ref() {
            if let Some(rendering) = entry.member_type.as_deref() {
                if !clock_result_shape_holds(rendering, entry, &poll)? {
                    return Err(refuse());
                }
            }
        }
        let body = super::source_operation::checked_source_operation_body(
            package, declaring, name, bounds,
        )
        .map_err(bounded_stop)?;
        if let Some(body) = body {
            let expected = package.position_of(&body.semantic_type);
            let agrees = result.as_ref().is_some_and(|entry| {
                !entry.optional
                    && entry.type_node.as_ref().is_some_and(|actual| {
                        expected.is_some() && package.position_of(actual) == expected
                    })
            });
            if !agrees {
                return Err(refuse());
            }
        }
    }
    Ok(())
}

#[ix_trace_rs::string_edge]
fn clock_result_shape_holds(
    mut rendering: &str,
    result: &SelectedSourceObjectMember,
    poll: &impl Fn() -> Result<(), SelectedSourceObjectError>,
) -> Result<bool, SelectedSourceObjectError> {
    use super::protocol_body::canonical_natural;
    if result.optional && !rendering.starts_with("Option<") {
        return Ok(false);
    }
    let mut layers = result.collections.iter();
    while let Some((inner, kind)) = super::source_rendering::peel_wrapper(rendering) {
        poll()?;
        rendering = inner;
        let Some(kind) = kind else { continue };
        let Some(layer) = layers.next().filter(|layer| layer.kind.as_ref() == kind) else {
            return Ok(false);
        };
        let Some(minimum) = canonical_natural(&layer.minimum) else {
            return Ok(false);
        };
        if layer.maximum.as_ref() != "unbounded"
            && !canonical_natural(&layer.maximum).is_some_and(|maximum| minimum <= maximum)
        {
            return Ok(false);
        }
    }
    Ok(rendering == NATIVE_CLOCK && layers.next().is_none())
}

/// Whether the supertype relation of the supplied rows has a cycle.
fn supertypes_cycle(
    package: &super::CheckedPackageV2,
    rows: &[SelectedSourceObjectRow],
    positions: &[usize],
) -> bool {
    let edges: std::collections::BTreeMap<usize, Vec<usize>> = rows
        .iter()
        .zip(positions)
        .map(|(row, &position)| {
            (
                position,
                row.supertypes
                    .iter()
                    .filter_map(|supertype| package.position_of(supertype))
                    .collect(),
            )
        })
        .collect();
    // 0: unvisited, 1: on the path, 2: done.
    let mut state: std::collections::BTreeMap<usize, u8> = std::collections::BTreeMap::new();
    for &start in edges.keys() {
        if state.contains_key(&start) {
            continue;
        }
        let mut path = vec![(start, 0_usize)];
        state.insert(start, 1);
        while let Some((node, next)) = path.last().copied() {
            let successors = edges.get(&node).map_or(&[][..], Vec::as_slice);
            if let Some(&successor) = successors.get(next) {
                if let Some(top) = path.last_mut() {
                    top.1 += 1;
                }
                match state.get(&successor).copied() {
                    Some(1) => return true,
                    Some(_) => {}
                    None => {
                        state.insert(successor, 1);
                        path.push((successor, 0));
                    }
                }
            } else {
                state.insert(node, 2);
                path.pop();
            }
        }
    }
    false
}

fn bounded_stop(stop: filament_exact::Stop) -> SelectedSourceObjectError {
    SelectedSourceObjectError {
        code: SelectedSourceObjectErrorCode::Stopped,
        locus: None,
        stop: Some(stop),
    }
}

fn supertypes_cycle_bounded(
    package: &super::CheckedPackageV2,
    rows: &[SelectedSourceObjectRow],
    positions: &[usize],
    bounds: &filament_exact::Bounds,
    storage: &filament_exact::StorageBudget,
) -> Result<bool, SelectedSourceObjectError> {
    let mut edges = 0usize;
    for row in rows {
        bounds.poll().map_err(bounded_stop)?;
        edges = edges.saturating_add(row.supertypes.len());
    }
    let _scratch = storage
        .reserve(
            (rows
                .len()
                .saturating_mul(std::mem::size_of::<(usize, Vec<usize>)>() + 2)
                .saturating_add(edges.saturating_mul(std::mem::size_of::<usize>())))
                as u64,
        )
        .map_err(bounded_stop)?;
    let mut edges_by_position = std::collections::BTreeMap::new();
    for (row, &position) in rows.iter().zip(positions) {
        bounds.poll().map_err(bounded_stop)?;
        let mut successors = Vec::new();
        for id in &row.supertypes {
            bounds.poll().map_err(bounded_stop)?;
            if let Some(next) = package.position_of(id) {
                successors.push(next);
            }
        }
        edges_by_position.insert(position, successors);
    }
    let mut state: std::collections::BTreeMap<usize, u8> = std::collections::BTreeMap::new();
    for &start in edges_by_position.keys() {
        bounds.poll().map_err(bounded_stop)?;
        if state.contains_key(&start) {
            continue;
        }
        let mut path = vec![(start, 0usize)];
        state.insert(start, 1);
        while let Some((node, next)) = path.last().copied() {
            bounds.poll().map_err(bounded_stop)?;
            let successors = edges_by_position.get(&node).map_or(&[][..], Vec::as_slice);
            if let Some(&successor) = successors.get(next) {
                if let Some(top) = path.last_mut() {
                    top.1 += 1;
                }
                match state.get(&successor).copied() {
                    Some(1) => return Ok(true),
                    Some(_) => {}
                    None => {
                        state.insert(successor, 1);
                        path.push((successor, 0));
                    }
                }
            } else {
                state.insert(node, 2);
                path.pop();
            }
        }
    }
    Ok(false)
}

fn dispatch_families_hold_bounded(
    package: &super::CheckedPackageV2,
    joined: &std::collections::BTreeMap<usize, SelectedSourceObjectRow>,
    bounds: &filament_exact::Bounds,
    storage: &filament_exact::StorageBudget,
) -> Result<bool, SelectedSourceObjectError> {
    let mut candidates = 0usize;
    if let Some(data) = package.wire.checked_term_data.as_ref() {
        for table in &data.dispatch_tables {
            bounds.poll().map_err(bounded_stop)?;
            for _ in &table.candidates {
                bounds.poll().map_err(bounded_stop)?;
                candidates = candidates.saturating_add(1);
            }
        }
    }
    let _scratch = storage
        .reserve(
            package
                .resolved_graph()
                .nodes
                .len()
                .saturating_mul(std::mem::size_of::<usize>() * 4)
                .saturating_add(candidates.saturating_mul(std::mem::size_of::<usize>() * 2))
                .saturating_add(joined.len().saturating_mul(std::mem::size_of::<usize>()))
                as u64,
        )
        .map_err(bounded_stop)?;
    let Some(data) = package.wire.checked_term_data.as_ref() else {
        return Ok(true);
    };
    let named =
        |authority: &str, identity: &str| -> Result<Option<usize>, SelectedSourceObjectError> {
            for (&position, row) in joined {
                bounds.poll().map_err(bounded_stop)?;
                if row.source_authority.as_ref() == authority
                    && row.source_identity.as_ref() == identity
                {
                    return Ok(Some(position));
                }
            }
            Ok(None)
        };
    let declared_under = |clause: &CheckedNodeId| {
        package
            .position_of(clause)
            .and_then(|position| {
                package.resolved_graph().nodes[position]
                    .declaration
                    .as_ref()
            })
            .and_then(|declaration| declaration.qualified_name.first())
    };
    for table in &data.dispatch_tables {
        bounds.poll().map_err(bounded_stop)?;
        let Some(context) = package.position_of(&table.context) else {
            continue;
        };
        let Some(context_row) = joined.get(&context) else {
            continue;
        };
        let authority = context_row.source_authority.as_ref();
        for candidate in &table.candidates {
            bounds.poll().map_err(bounded_stop)?;
            let original = &candidate.selection_key.original;
            let Some((owner, source_identity)) = source_type_identity(&original.node) else {
                return Ok(false);
            };
            if owner != original.package.as_ref() {
                return Ok(false);
            }
            bounds.poll().map_err(bounded_stop)?;
            let Some(own) = named(authority, source_identity)? else {
                return Ok(false);
            };
            if !reaches_bounded(package, joined, own, context, bounds, storage)? {
                return Ok(false);
            }
            for clause in std::iter::once(&candidate.operation_body)
                .chain(candidate.effective_precondition.as_ref())
            {
                bounds.poll().map_err(bounded_stop)?;
                let Some(type_name) = declared_under(clause) else {
                    return Ok(false);
                };
                let Some(under) = named(authority, type_name)? else {
                    return Ok(false);
                };
                if !reaches_bounded(package, joined, own, under, bounds, storage)? {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

fn reaches_bounded(
    package: &super::CheckedPackageV2,
    joined: &std::collections::BTreeMap<usize, SelectedSourceObjectRow>,
    from: usize,
    target: usize,
    bounds: &filament_exact::Bounds,
    storage: &filament_exact::StorageBudget,
) -> Result<bool, SelectedSourceObjectError> {
    // Each joined node is expanded at most once. Every supertype edge can
    // therefore add at most one pending position, including duplicate edges.
    let mut edge_count = 0usize;
    for row in joined.values() {
        bounds.poll().map_err(bounded_stop)?;
        for _ in &row.supertypes {
            bounds.poll().map_err(bounded_stop)?;
            edge_count = edge_count.saturating_add(1);
        }
    }
    let graph_nodes = package.resolved_graph().nodes.len();
    let pending_capacity = edge_count.saturating_add(1);
    let scratch_bytes = graph_nodes
        .saturating_mul(std::mem::size_of::<bool>())
        .saturating_add(pending_capacity.saturating_mul(std::mem::size_of::<usize>()));
    let _scratch = storage
        .reserve(scratch_bytes as u64)
        .map_err(bounded_stop)?;
    let mut seen = vec![false; graph_nodes];
    let mut pending = Vec::with_capacity(pending_capacity);
    pending.push(from);
    while let Some(position) = pending.pop() {
        bounds.poll().map_err(bounded_stop)?;
        if position == target {
            return Ok(true);
        }
        if !seen[position] {
            seen[position] = true;
            if let Some(row) = joined.get(&position) {
                for id in &row.supertypes {
                    bounds.poll().map_err(bounded_stop)?;
                    if let Some(next) = package.position_of(id) {
                        pending.push(next);
                    }
                }
            }
        }
    }
    Ok(false)
}

fn join_clock_rows_bounded(
    package: &super::CheckedPackageV2,
    joined: &std::collections::BTreeMap<usize, SelectedSourceObjectRow>,
    clock: super::source_clock_join::SelectedSourceClockRows<'_>,
    bounds: &filament_exact::Bounds,
    storage: &filament_exact::StorageBudget,
) -> Result<(), SelectedSourceObjectError> {
    match super::source_clock_join::join_bounded(package, joined, clock, bounds, storage) {
        Ok(()) => Ok(()),
        Err(super::source_clock_join::BoundedJoinError::Stopped(stop)) => Err(bounded_stop(stop)),
        Err(super::source_clock_join::BoundedJoinError::Refused(error)) => Err(error),
    }
}
