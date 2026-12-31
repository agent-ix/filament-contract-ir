// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Fallible typed row sources for the canonical checked-package writer (FR-051).

use super::{
    encode, node_index, CheckedCapability, CheckedDiagnosticsV2, CheckedOperationEffectRow,
    CheckedPackageEnvelope, CheckedPackageLockV2, CheckedRefinementStepRowRegion,
    CheckedSchedulabilityClaimRow, CheckedSemanticNodeV2, CheckedSourceMapEntry, CheckedTermDataV2,
    ClaimNameRow, OperationBodyRow, PathConditionFrame, ProtocolCorrelationRow,
    ProtocolRequirementOccurrenceRow, RequirementItemRow, TemporalBinding, TemporalClauseName,
    TypeInvariantFormRow, CHECKED_PACKAGE_V2,
};
use crate::checked_package::shared::{CheckedNodePathSegment, CheckedOperandEntry};
use filament_canonical::{Encode, Error, Limits, Sink, Writer};
use ix_trace_rs::implements;

/// An ordered source of typed rows that can produce each row on demand.
///
/// A visit may lend a row temporarily. Each visit yields the same rows in the
/// same order, and stops and returns the first producer or visitor error
/// unchanged. The writer visits graph nodes once for path preflight and once
/// for encoding.
pub trait CheckedRows<T, E> {
    /// The exact number of rows a successful visit will yield.
    fn len(&self) -> usize;

    /// Whether a successful visit will yield zero rows.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Passes each row in order to the visitor, propagating a failure unchanged.
    fn visit(&self, visitor: &mut dyn FnMut(&T) -> Result<(), E>) -> Result<(), E>;
}

impl<T, E> CheckedRows<T, E> for &[T] {
    fn len(&self) -> usize {
        <[T]>::len(self)
    }

    fn visit(&self, visitor: &mut dyn FnMut(&T) -> Result<(), E>) -> Result<(), E> {
        for row in *self {
            visitor(row)?;
        }
        Ok(())
    }
}

pub(super) fn optional_slice<'a, T, E>(
    rows: &'a Option<&[T]>,
) -> Option<&'a dyn CheckedRows<T, E>> {
    rows.as_ref().map(|rows| rows as _)
}

/// Borrowed typed inputs to the canonical checked-package V2 writer.
///
/// Optional row sources are omitted when absent. A present source with zero
/// rows writes an empty array.
pub struct CheckedPackageRowsV2<'a, Body, E> {
    /// The package identity.
    pub name: &'a str,
    /// The lock selections and sources.
    pub lock: &'a CheckedPackageLockV2,
    /// The semantic graph schema version.
    pub graph_version: &'a str,
    /// The semantic nodes in graph order.
    pub nodes: &'a dyn CheckedRows<CheckedSemanticNodeV2<Body>, E>,
    /// The graph-local and dependency operands in graph order.
    pub operand_rows: &'a dyn CheckedRows<Vec<CheckedOperandEntry>, E>,
    /// The source occurrence rows in wire order.
    pub source_map: &'a dyn CheckedRows<CheckedSourceMapEntry, E>,
    /// The optional source regions of refinement steps.
    pub refinement_step_rows: Option<&'a dyn CheckedRows<CheckedRefinementStepRowRegion, E>>,
    /// The optional groups of typed term data.
    pub checked_term_data: Option<&'a CheckedTermDataV2>,
    /// The optional temporal declaration clock rows.
    pub temporal_bindings: Option<&'a dyn CheckedRows<TemporalBinding, E>>,
    /// The optional temporal-clause occurrence names.
    pub temporal_clause_names: Option<&'a dyn CheckedRows<TemporalClauseName, E>>,
    /// The optional claim-bearing declaration names.
    pub claim_names: Option<&'a dyn CheckedRows<ClaimNameRow, E>>,
    /// The optional authored protocol correlation occurrences.
    pub protocol_correlation_occurrences: Option<&'a dyn CheckedRows<ProtocolCorrelationRow, E>>,
    /// The optional authored protocol requirement occurrences.
    pub protocol_requirement_occurrences:
        Option<&'a dyn CheckedRows<ProtocolRequirementOccurrenceRow, E>>,
    /// The optional schedulability claim identity rows.
    pub schedulability_claims: Option<&'a dyn CheckedRows<CheckedSchedulabilityClaimRow, E>>,
    /// The optional requirement records.
    pub requirement_items: Option<&'a dyn CheckedRows<RequirementItemRow, E>>,
    /// The optional shared value-validity path frames.
    pub path_condition_frames: Option<&'a dyn CheckedRows<PathConditionFrame, E>>,
    /// The optional selected operation effect rows.
    pub operation_effects: Option<&'a dyn CheckedRows<CheckedOperationEffectRow, E>>,
    /// The optional selected operation body rows.
    pub operation_bodies: Option<&'a dyn CheckedRows<OperationBodyRow, E>>,
    /// The optional checked type-invariant rows.
    pub type_invariant_forms: Option<&'a dyn CheckedRows<TypeInvariantFormRow, E>>,
    /// The package's capability report.
    pub capability_report: &'a [CheckedCapability],
    /// The package's diagnostic catalog and entries.
    pub diagnostics: &'a CheckedDiagnosticsV2,
}

/// Encodes typed row sources as a complete canonical checked-package V2.
///
/// Returns a producer error unchanged or converts a canonical error to `E`.
/// A row count mismatch or inline structural node path yields a canonical
/// error. The byte ceiling applies to the complete envelope, and every error
/// discards the output. Admission remains the responsibility of the reader.
#[implements("FR-051-AC-9", "FR-379-AC-1", "FSpec-FR-464-AC-28")]
pub fn encode_checked_package_rows_v2<Body: Encode, E: From<Error>>(
    package: CheckedPackageRowsV2<'_, Body, E>,
    limits: Limits,
) -> Result<Vec<u8>, E> {
    visit_exact(package.nodes, |node| {
        let has_inline_path = [&node.node_id, &node.semantic_type]
            .into_iter()
            .chain(node.dependencies.iter())
            .any(|id| {
                id.path
                    .iter()
                    .any(|segment| matches!(segment, CheckedNodePathSegment::Node(_)))
            });
        if has_inline_path {
            return Err(Error::Internal {
                invariant: "checked-package V2 paths require graph-local operand indices",
            }
            .into());
        }
        Ok(())
    })?;

    let envelope = CheckedPackageEnvelope {
        contract_version: CHECKED_PACKAGE_V2,
        name: package.name,
        lock: package.lock,
        semantic_graph: encode::CheckedSemanticGraphRows {
            graph_version: package.graph_version,
            nodes: package.nodes,
            operand_rows: package.operand_rows,
        },
        source_map: package.source_map,
        refinement_step_rows: package.refinement_step_rows,
        checked_term_data: package.checked_term_data,
        temporal_bindings: package.temporal_bindings,
        temporal_clause_names: package.temporal_clause_names,
        claim_names: package.claim_names,
        protocol_correlation_occurrences: package.protocol_correlation_occurrences,
        protocol_requirement_occurrences: package.protocol_requirement_occurrences,
        schedulability_claims: package.schedulability_claims,
        requirement_items: package.requirement_items,
        path_condition_frames: package.path_condition_frames,
        operation_effects: package.operation_effects,
        operation_bodies: package.operation_bodies,
        type_invariant_forms: package.type_invariant_forms,
        capability_report: package.capability_report,
        diagnostics: package.diagnostics,
    };
    let mut bytes = Vec::new();
    let mut writer = Writer::new(&mut bytes, limits);
    envelope.encode_rows_into(&mut writer)?;
    writer.finish()?;
    if node_index::contains_inline_node_path(&bytes) {
        return Err(Error::Internal {
            invariant: "checked-package V2 paths cannot embed node IDs",
        }
        .into());
    }
    Ok(bytes)
}

#[implements("FR-051-AC-9")]
fn visit_exact<T, E: From<Error>>(
    rows: &dyn CheckedRows<T, E>,
    mut visitor: impl FnMut(&T) -> Result<(), E>,
) -> Result<(), E> {
    let count_error = || {
        Error::Internal {
            invariant: "checked-package V2 row source must yield its declared length",
        }
        .into()
    };
    let mut remaining = rows.len();
    let mut exceeded = false;
    rows.visit(&mut |row| {
        let Some(after) = remaining.checked_sub(1) else {
            exceeded = true;
            return Err(count_error());
        };
        visitor(row)?;
        remaining = after;
        Ok(())
    })?;
    if remaining != 0 || exceeded {
        return Err(count_error());
    }
    Ok(())
}

pub(super) fn encode_member<S: Sink + ?Sized, T, E: From<Error>>(
    writer: &mut Writer<'_, S>,
    name: &str,
    rows: &dyn CheckedRows<T, E>,
    mut encode_row: impl FnMut(&T, &mut Writer<'_, S>) -> Result<(), Error>,
) -> Result<(), E> {
    writer.name(name)?;
    writer.begin_array()?;
    visit_exact(rows, |row| Ok(encode_row(row, writer)?))?;
    writer.end_array()?;
    Ok(())
}
