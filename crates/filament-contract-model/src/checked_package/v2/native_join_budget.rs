// SPDX-License-Identifier: AGPL-3.0-or-later
//! The caller context shared by native selected-identity joins and the strict
//! read: value bounds with their cancellation handle, one live storage owner,
//! and a discrete visit limit owned by the join stage.

use filament_exact::{Bounds, Cancel, StorageBudget, StorageClass, ValueLimits};
/// Value admission and live storage for the original caller's execution.
#[derive(Clone, Debug)]
pub(super) struct JoinExecution {
    pub(super) bounds: Bounds,
    pub(super) storage: StorageBudget,
}

impl JoinExecution {
    pub(super) fn for_reader(limits: super::CheckedPackageReadLimits) -> Self {
        let values = ValueLimits {
            integer_bits: limits.bytes.saturating_mul(4),
            decimal_digits: limits.bytes,
            scale_expansion: limits.bytes,
            text_input_bytes: limits.bytes,
            text_scalars: limits.bytes,
            normalized_scalars: limits.bytes,
            unit_edges: limits.edges,
            value_occurrences: limits.occurrences,
        };
        Self {
            bounds: Bounds::new(values, Cancel::new()),
            storage: StorageBudget::new(StorageClass::Workspace, limits.storage_bound()),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::checked_package::shared::{CheckedPackageReadLimits, JsonPointer};

    #[test]
    fn reader_edge_limit_does_not_debit_validation_visits() {
        let limits = CheckedPackageReadLimits {
            edges: 0,
            ..CheckedPackageReadLimits::bounded()
        };
        let mut context = super::super::ReadContext::for_reader(limits);
        context
            .charge(1, JsonPointer::root)
            .expect("validation work is not a graph dependency edge");
    }
}

/// Stable caller context identifying a native runtime step without owning a node.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeJoinLocusSource {
    /// The package-wide projection itself.
    Package,
    /// Flattened selected monitor seed in the caller plan.
    MonitorSeed(usize),
    /// Reached reader input row before graph identity resolution.
    ReachedRow(usize),
    /// Index into the admitted package's semantic graph.
    GraphNode(usize),
    /// Index into the admitted model declaration iterator.
    SelectedDeclaration(usize),
    /// Index into the caller's selected Exact declaration rows.
    IdentityDeclaration(usize),
    /// Index into the runtime caller's tuple rows.
    TupleRow(usize),
    /// Row `i` of the model-tuple sidecar channel, by its original sidecar index.
    ModelTupleRow(usize),
    /// Row `i` of the model-union sidecar channel, by its original sidecar index.
    ModelUnionRow(usize),
    /// Index into the runtime caller's source-unit rows.
    SourceUnitRow(usize),
    /// Row `i` of an external adapter's channel being converted into an IR-owned row.
    AdapterRow(usize),
    /// An external preparer building the same-emission authority row.
    AuthorityRow,
    /// Selection comparison `k`, by position in the external preparer's comparison order.
    PreparationSelection(usize),
    /// Owned output item `k` an external preparer allocates after a native read.
    PreparationOutput(usize),
    /// Contract IR's own authority-row inspections before the occurrence is resolved.
    MonitorAuthority,
    /// A step of the strict V2 checked-package read: its stage and the index
    /// FR-038's stage table names for it.
    PackageRead(PackageReadStage, usize),
}

/// The stages of the strict V2 checked-package read, in their order.
///
/// The stage table of FR-038 names each stage's index and static form.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum PackageReadStage {
    /// The shared reader's reservations while reading the package bytes.
    Envelope,
    /// The shared writer's reservations while encoding the comparison.
    Canonical,
    /// The typed decode of the closed wire.
    WireDecode,
    /// The header, owner-schema, flat-wire and interval-bound checks.
    WireChecks,
    /// The shared structural node keys and the node-index checks.
    NodeIndex,
    /// The lock checks and the dependency and model admission.
    Lock,
    /// One selected model document's read and declarations.
    ModelDocument,
    /// The semantic graph validators and sidecar row checks.
    Graph,
    /// The source-map checks.
    SourceMap,
    /// The equivalence-occurrence checks.
    Equivalence,
    /// The extension source-region checks.
    Extension,
    /// The capability-report checks.
    Capabilities,
    /// The diagnostic checks.
    Diagnostics,
    /// The operation-effect checks.
    OperationEffects,
    /// The operation-body checks.
    OperationBodies,
    /// The checked-term-data checks.
    CheckedTermData,
    /// Checked type-invariant row joins and coverage.
    TypeInvariantForms,
    /// The retained structures of the admitted package.
    Retained,
}

/// Fixed-size first-denial metadata, resolved using the original caller context.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeJoinLocus {
    /// Stable input location; no node or key is cloned.
    pub source: NativeJoinLocusSource,
    /// Static native operation or form whose step was refused.
    pub form: &'static str,
}
