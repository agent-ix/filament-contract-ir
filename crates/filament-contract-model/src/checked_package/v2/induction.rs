// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! The shared induction body and its strict signature check.

use super::graph_storage::GraphIndex;
use super::stage_storage::{self, Path};
use super::{
    BoundedDomainForm, CheckedNodeId, CheckedNodeKind, CheckedNodePathSegment,
    CheckedOccurrenceRole, CheckedPackageRefusalCode, CheckedPackageV2, CheckedTerm, FunctionForm,
    RawSemanticNodeV2, RelationForm, ScalarTypeForm, ValueForm, WorkMeter,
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
    pub fn property(self) -> &'a CheckedNodeId {
        self.targets[0]
    }
    /// The unary base predicate.
    pub fn base(self) -> &'a CheckedNodeId {
        self.targets[1]
    }
    /// The binary step predicate.
    pub fn step(self) -> &'a CheckedNodeId {
        self.targets[2]
    }
    /// The unary integer-valued order function.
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

fn failure(
    meter: &mut WorkMeter<'_>,
    owner: &RawSemanticNodeV2,
    position: usize,
) -> ValidationFailure {
    stage_storage::refuse_at(
        meter,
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
    meter: &mut WorkMeter<'_>,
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
        return Err(failure(meter, owner, owner_position));
    };
    let mut domains = [None; 2];
    let mut found = false;
    for member in members {
        stage_storage::charge_at(meter, at)?;
        let CheckedTerm::Binding {
            name,
            binder: None,
            value,
        } = member
        else {
            return Err(failure(meter, owner, owner_position));
        };
        if name.as_ref() != "parameters" {
            continue;
        }
        if found {
            return Err(failure(meter, owner, owner_position));
        }
        found = true;
        let CheckedTerm::Aggregate {
            members,
            temporal_profile: None,
        } = value.as_ref()
        else {
            return Err(failure(meter, owner, owner_position));
        };
        if members.len() != arity {
            return Err(failure(meter, owner, owner_position));
        }
        for (parameter, domain) in members.iter().zip(&mut domains) {
            stage_storage::charge_at(meter, at)?;
            let CheckedTerm::Reference { target } = parameter else {
                return Err(failure(meter, owner, owner_position));
            };
            let Some(position) = index.get_charged(target, meter)? else {
                return Err(failure(meter, owner, owner_position));
            };
            if kinds.get(position) != Some(&CheckedNodeKind::Value(ValueForm::Parameter)) {
                return Err(failure(meter, owner, owner_position));
            }
            *domain = index.get_charged(&nodes[position].semantic_type, meter)?;
            if domain.is_none() {
                return Err(failure(meter, owner, owner_position));
            }
        }
    }
    if !found {
        return Err(failure(meter, owner, owner_position));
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
    meter: &mut WorkMeter<'_>,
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
        meter.at_node(position, "relation");
        let at = Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(position)
            .key("body");
        stage_storage::charge_at(meter, at)?;
        let Some(body) = terms
            .get(position)
            .and_then(Option::as_ref)
            .and_then(CheckedTerm::induction_body)
        else {
            return Err(failure(meter, owner, position));
        };
        let Some(key) = keys.get(position) else {
            return Err(failure(meter, owner, position));
        };
        let [CheckedNodePathSegment::Name(family), CheckedNodePathSegment::Name(form), CheckedNodePathSegment::Name(name), CheckedNodePathSegment::Node(property), CheckedNodePathSegment::Node(base), CheckedNodePathSegment::Node(step), CheckedNodePathSegment::Node(order)] =
            key.path.as_slice()
        else {
            return Err(failure(meter, owner, position));
        };
        if family.as_ref() != "relation"
            || form.as_ref() != "induction"
            || key.ordinal != 0
            || index.get_charged(&owner.semantic_type, meter)? != Some(position)
            || !owner.declaration.as_ref().is_some_and(|declaration| {
                declaration.qualified_name.len() == 1
                    && declaration.qualified_name[0].as_ref() == name.as_ref()
            })
            || owner.occurrences.len() != 1
            || owner.occurrences[0].role != CheckedOccurrenceRole::Declaration
            || owner.occurrences[0].ordinal != 0
        {
            return Err(failure(meter, owner, position));
        }
        let mut domain = None;
        for (role, (target, identity)) in body
            .targets
            .into_iter()
            .zip([property, base, step, order])
            .enumerate()
        {
            stage_storage::charge_at(meter, at)?;
            let Some(function) = index.get_charged(target, meter)? else {
                return Err(failure(meter, owner, position));
            };
            let Some(target_key) = keys.get(function) else {
                return Err(failure(meter, owner, position));
            };
            if !meter.compare_ids(identity, target_key)?.is_eq() {
                return Err(failure(meter, owner, position));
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
            let Some(result_type) = index.get_charged(&nodes[function].semantic_type, meter)?
            else {
                return Err(failure(meter, owner, position));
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
                return Err(failure(meter, owner, position));
            }
            let parameters = signature(
                signatures,
                owner,
                position,
                function,
                if role == 2 { 2 } else { 1 },
                meter,
            )?;
            if role == 0 {
                domain = parameters[0];
            }
            if parameters[0] != domain || (role == 2 && parameters[1] != domain) {
                return Err(failure(meter, owner, position));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::RelationForm;
    use ix_trace_rs::trace;

    #[test]
    #[trace("FR-038-AC-683", "FR-322-AC-667")]
    fn the_induction_relation_form_is_part_of_public_v2() {
        assert_eq!(
            RelationForm::from_wire("induction").map(RelationForm::as_wire),
            Some("induction")
        );
    }
}
