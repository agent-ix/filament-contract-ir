// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! FR-049: read-only result context for one FSL-checked application occurrence.

use super::{
    ContractFeatureRecordV1, ContractNodeSourcesV1, ContractPackageV1, ContractProvenanceV1,
    ContractReachedClosureV1, ContractRootViewError, ContractRootViewV1, ContractSourceKeyV1,
};
use crate::checked_package::shared::{CheckedNodeId, CheckedOccurrenceRole, CheckedSourceMapEntry};
use crate::checked_package::v2::{
    ApplicationOperator, BoundedDomainForm, CheckedNodeKind, CheckedNodeTag, CheckedTerm,
    RawSemanticNodeV2 as CheckedSemanticNodeV2,
};
use std::collections::BTreeMap;

#[cfg(test)]
mod source_probe {
    use std::cell::Cell;

    thread_local! {
        static CANDIDATES: Cell<u64> = const { Cell::new(0) };
        static BUILDS: Cell<u64> = const { Cell::new(0) };
        static BUILD_ENTRIES: Cell<u64> = const { Cell::new(0) };
    }

    pub(super) fn visited() {
        CANDIDATES.with(|count| count.set(count.get().saturating_add(1)));
    }

    pub(super) fn reset() {
        CANDIDATES.with(|count| count.set(0));
        BUILDS.with(|count| count.set(0));
        BUILD_ENTRIES.with(|count| count.set(0));
    }

    pub(super) fn reset_candidates() {
        CANDIDATES.with(|count| count.set(0));
    }

    pub(super) fn count() -> u64 {
        CANDIDATES.with(Cell::get)
    }

    pub(super) fn built() {
        BUILDS.with(|count| count.set(count.get() + 1));
    }

    pub(super) fn build_entry() {
        BUILD_ENTRIES.with(|count| count.set(count.get() + 1));
    }

    pub(super) fn builds() -> u64 {
        BUILDS.with(Cell::get)
    }

    pub(super) fn build_entries() -> u64 {
        BUILD_ENTRIES.with(Cell::get)
    }
}

pub(super) fn source_index(entries: &[ContractNodeSourcesV1]) -> BTreeMap<CheckedNodeId, usize> {
    #[cfg(test)]
    source_probe::built();
    let mut positions = BTreeMap::new();
    for (position, entry) in entries.iter().enumerate() {
        #[cfg(test)]
        source_probe::build_entry();
        positions.entry(entry.node_id.clone()).or_insert(position);
    }
    positions
}

fn source_occurrences<'a>(
    entries: &'a [ContractNodeSourcesV1],
    positions: &BTreeMap<CheckedNodeId, usize>,
    key: &CheckedNodeId,
) -> Option<&'a [CheckedSourceMapEntry]> {
    let position = *positions.get(key)?;
    entries
        .get(position)
        .inspect(|_| {
            #[cfg(test)]
            source_probe::visited();
        })
        .filter(|entry| &entry.node_id == key)
        .map(|entry| entry.occurrences.as_slice())
}

/// A node key with the role and ordinal of one admitted source occurrence.
///
/// FSL's checked `OccurrenceKey` is mapped to this type at the IR boundary;
/// source regions remain owned by the admitted package's source map.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContractOccurrenceKeyV1 {
    /// The semantic node named by this occurrence.
    pub node_id: CheckedNodeId,
    /// The source-map occurrence role.
    pub role: CheckedOccurrenceRole,
    /// The source-map occurrence ordinal.
    pub ordinal: u64,
}

impl ContractOccurrenceKeyV1 {
    pub(super) fn matches(&self, entry: &CheckedSourceMapEntry) -> bool {
        self.node_id == entry.node_id && self.role == entry.role && self.ordinal == entry.ordinal
    }
}

/// One represented result-bound node and all its admitted source occurrences.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContractResultBoundV1<'a> {
    /// The exact bounded-domain node, never an operand or substitute key.
    pub node: &'a CheckedSemanticNodeV2,
    /// Source occurrences from the admitted FR-330 source map.
    pub sources: &'a [CheckedSourceMapEntry],
}

/// The typed result of applying one FSL-checked conversion choice.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ContractResultContextV1<'a> {
    /// FSL supplied no conversion and the expression owns a readable bound.
    DirectBounded { bound: ContractResultBoundV1<'a> },
    /// FSL supplied no conversion and the expression owns an unbounded scalar.
    Unnarrowed,
    /// The selected direct narrow has this represented target bound.
    Narrowed {
        /// The exact selected conversion node and its source occurrences.
        conversion: &'a CheckedSemanticNodeV2,
        /// Exact selected conversion source occurrences.
        conversion_sources: &'a [CheckedSourceMapEntry],
        /// Its result-bound node and source occurrences.
        bound: ContractResultBoundV1<'a>,
    },
    /// The selected own type or narrow target has no readable bound of the
    /// requested form over the expression's scalar type.
    MissingBound { type_key: CheckedNodeId },
    /// The application occurrence or selected conversion is not represented
    /// as the required direct narrow in this admitted package.
    IncompleteContext,
}

/// One lowered expression and its occurrence-scoped result context.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContractLoweredResultV1<'a> {
    /// Exact source package identity and selected lowering profile.
    pub provenance: &'a ContractProvenanceV1,
    /// The FSL-checked application occurrence supplied by the caller.
    pub application: ContractOccurrenceKeyV1,
    /// The FSL-checked optional conversion occurrence supplied by the caller.
    pub conversion: Option<ContractOccurrenceKeyV1>,
    /// The expression's unchanged forward reached closure.
    pub reached: ContractReachedClosureV1<'a>,
    /// Result context selected only by that FSL occurrence pair.
    pub context: ContractResultContextV1<'a>,
}

/// Exact requested-key disposition with occurrence-scoped result context.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ContractResultViewV1<'a> {
    /// A lowered request with a typed result-context outcome.
    Lowered(Box<ContractLoweredResultV1<'a>>),
    /// The exact non-lowered feature-accounting record.
    NonLowered(&'a ContractFeatureRecordV1),
    /// No feature-accounting record names this requested expression key.
    Absent,
}

impl ContractPackageV1 {
    /// Queries one lowered expression for the result bound selected by a
    /// FSL-checked requirement occurrence. Derive `expression` from the V2
    /// request with [`ContractSourceKeyV1::from_v2_request`]; map the checked
    /// application and optional conversion to admitted V1 source occurrences
    /// through each reached output root's [`Self::source_occurrences`]. The
    /// direct conversion argument is checked in the output frame. This method
    /// never discovers a conversion by a reverse graph walk, and leaves the
    /// admitted six-field wire unchanged.
    pub fn result_context(
        &self,
        expression: &ContractSourceKeyV1,
        application: &ContractOccurrenceKeyV1,
        conversion: Option<&ContractOccurrenceKeyV1>,
        expected: BoundedDomainForm,
    ) -> Result<ContractResultViewV1<'_>, ContractRootViewError> {
        let reached = match self.reached_closure(expression)? {
            ContractRootViewV1::Absent => return Ok(ContractResultViewV1::Absent),
            ContractRootViewV1::NonLowered(record) => {
                return Ok(ContractResultViewV1::NonLowered(record));
            }
            ContractRootViewV1::Lowered(reached) => reached,
        };

        let context = self.context_for(&reached, expression, application, conversion, expected)?;
        Ok(ContractResultViewV1::Lowered(Box::new(
            ContractLoweredResultV1 {
                provenance: &self.wire.package,
                application: application.clone(),
                conversion: conversion.cloned(),
                reached,
                context,
            },
        )))
    }

    fn context_for<'a>(
        &'a self,
        reached: &ContractReachedClosureV1<'a>,
        expression: &ContractSourceKeyV1,
        application: &ContractOccurrenceKeyV1,
        conversion: Option<&ContractOccurrenceKeyV1>,
        expected: BoundedDomainForm,
    ) -> Result<ContractResultContextV1<'a>, ContractRootViewError> {
        let Some(expression_sources) = self.source_occurrences(&reached.root.node_id) else {
            return Err(ContractRootViewError::Inconsistent);
        };
        if self.frames.source(&application.node_id) != Some(expression.structural_key())
            || application.role != CheckedOccurrenceRole::Expression
            || !expression_sources
                .iter()
                .any(|entry| application.matches(entry))
        {
            return Ok(ContractResultContextV1::IncompleteContext);
        }

        let expression_type = &reached.root.semantic_type;
        let scalar_type = self
            .node(expression_type)
            .and_then(|node| match node_kind(node) {
                Some(CheckedNodeKind::BoundedDomain(_)) => Some(&node.semantic_type),
                Some(CheckedNodeKind::ScalarType(_)) => Some(expression_type),
                _ => None,
            });

        let converted = if let Some(selected) = conversion {
            if selected.role != CheckedOccurrenceRole::Expression {
                return Ok(ContractResultContextV1::IncompleteContext);
            }
            let Some(conversion_key) = self.source_key_for_wire(&selected.node_id) else {
                return Ok(ContractResultContextV1::IncompleteContext);
            };
            // A context root is separately lowered. This validates its
            // admitted body and source edges before selecting its result type.
            let converted = match self.reached_closure(&conversion_key)? {
                ContractRootViewV1::Lowered(converted) => converted,
                ContractRootViewV1::Absent | ContractRootViewV1::NonLowered(_) => {
                    return Ok(ContractResultContextV1::IncompleteContext);
                }
            };
            let Some(conversion_sources) = self.source_occurrences(&converted.root.node_id) else {
                return Err(ContractRootViewError::Inconsistent);
            };
            if !conversion_sources
                .iter()
                .any(|entry| selected.matches(entry))
                || !self
                    .term(&converted.root.node_id)
                    .is_some_and(|term| direct_narrow_of(term, &reached.root.node_id))
            {
                return Ok(ContractResultContextV1::IncompleteContext);
            }
            Some(converted)
        } else {
            None
        };
        let selected_type = converted
            .as_ref()
            .map_or(expression_type, |view| &view.root.semantic_type);

        let Some(selected_node) = self.node(selected_type) else {
            return Ok(ContractResultContextV1::MissingBound {
                type_key: selected_type.clone(),
            });
        };
        if conversion.is_none()
            && matches!(
                node_kind(selected_node),
                Some(CheckedNodeKind::ScalarType(_))
            )
        {
            return Ok(ContractResultContextV1::Unnarrowed);
        }
        if node_kind(selected_node) != Some(CheckedNodeKind::BoundedDomain(expected))
            || scalar_type != Some(&selected_node.semantic_type)
        {
            return Ok(ContractResultContextV1::MissingBound {
                type_key: selected_type.clone(),
            });
        }
        let Some(sources) = self.source_occurrences(selected_type) else {
            return Err(ContractRootViewError::Inconsistent);
        };
        let bound = ContractResultBoundV1 {
            node: selected_node,
            sources,
        };
        match converted {
            None => Ok(ContractResultContextV1::DirectBounded { bound }),
            Some(converted) => {
                let conversion_node = converted.root;
                let Some(conversion_sources) = self.source_occurrences(&conversion_node.node_id)
                else {
                    return Err(ContractRootViewError::Inconsistent);
                };
                Ok(ContractResultContextV1::Narrowed {
                    conversion: conversion_node,
                    conversion_sources,
                    bound,
                })
            }
        }
    }

    /// Source-frame occurrences attached to an admitted output-frame node.
    /// The key is the represented output id; returned entries carry admitted
    /// source ids whose rebuilt structural identity matches that output id.
    pub fn source_occurrences(&self, key: &CheckedNodeId) -> Option<&[CheckedSourceMapEntry]> {
        source_occurrences(&self.wire.source_map.nodes, &self.source_index, key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checked_package::shared::CheckedNodePathSegment;
    use ix_trace_rs::trace;

    fn id(number: usize) -> CheckedNodeId {
        CheckedNodeId {
            package: "example".into(),
            path: vec![CheckedNodePathSegment::Name(format!("n{number}").into())],
            ordinal: 0,
        }
    }

    #[trace("TC-447", "FR-049-AC-5")]
    #[test]
    fn repeated_result_source_reads_use_one_local_lookup() {
        let mut measured = Vec::new();
        for entries in [4, 8, 16] {
            let sources: Vec<_> = (0..entries)
                .map(|number| ContractNodeSourcesV1 {
                    node_id: id(number),
                    occurrences: Vec::new(),
                })
                .collect();
            source_probe::reset();
            let positions = source_index(&sources);
            assert_eq!(source_probe::builds(), 1);
            assert_eq!(source_probe::build_entries(), entries as u64);
            let selected = id(entries - 1);
            for requests in [2, 4, 8] {
                source_probe::reset_candidates();
                crate::checked_package::shared::checked_node_comparisons::reset();
                for _ in 0..requests {
                    assert_eq!(
                        source_occurrences(&sources, &positions, &selected),
                        Some([].as_slice())
                    );
                }
                let visits = source_probe::count();
                let comparisons = crate::checked_package::shared::checked_node_comparisons::count();
                assert_eq!(source_probe::builds(), 1);
                assert_eq!(source_probe::build_entries(), entries as u64);
                println!(
                    "result_sources K={requests} R={entries} candidates={visits} id_comparisons={comparisons}"
                );
                if entries == 16 {
                    assert!(comparisons < requests * 16, "a full source scan must fail");
                }
                measured.push((entries, requests, visits));
            }
        }
        for (entries, requests, visits) in measured {
            assert_eq!(visits, requests, "entries={entries}, requests={requests}");
        }
    }
}

fn node_kind(node: &CheckedSemanticNodeV2) -> Option<CheckedNodeKind> {
    CheckedNodeKind::decode(
        CheckedNodeTag::from_wire(&node.node_tag)?,
        &node.semantic_form,
    )
}

fn direct_narrow_of(term: &CheckedTerm, expression: &CheckedNodeId) -> bool {
    let CheckedTerm::Application {
        operator: ApplicationOperator::Convert,
        operation,
        arguments,
        ..
    } = term
    else {
        return false;
    };
    let limit = u64::MAX;
    let bounds = filament_exact::Bounds::new(
        filament_exact::ValueLimits {
            integer_bits: limit,
            decimal_digits: limit,
            scale_expansion: limit,
            text_input_bytes: limit,
            text_scalars: limit,
            normalized_scalars: limit,
            unit_edges: limit,
            value_occurrences: limit,
        },
        filament_exact::Cancel::new(),
    );
    let storage = filament_exact::StorageBudget::new(
        filament_exact::StorageClass::Workspace,
        u64::MAX,
    );
    let Ok(Some(operation)) = super::super::operations::OperationWire::from_record(
        operation.record(),
        &mut super::super::ReadContext::bounded(&bounds, &storage),
    ) else {
        return false;
    };
    if super::super::KnownOperation::from_wire(&operation.identity)
        != Some(super::super::KnownOperation::NumericNarrow)
    {
        return false;
    }
    matches!(
        arguments.as_slice(),
        [CheckedTerm::Reference { target }] if target == expression
    )
}
