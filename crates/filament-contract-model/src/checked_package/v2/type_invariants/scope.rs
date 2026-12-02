// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Lexical receiver and local-binder reads of an invariant's original body.

use super::super::graph_storage::GraphIndex;
use super::super::operation_catalog::{FamilyClass, OperationCatalog};
use super::super::stage_storage::{self, Path};
use super::super::structural::typed_aggregate;
use super::super::ApplicationOperator;
use super::super::{
    CheckedNodeId, CheckedNodeKind, CheckedPackageWireV2, CheckedTerm, ValueForm, WorkMeter,
};
use super::{
    at, id_work, malformed, parameter_binding, position, site, work, TypeInvariantFormRow,
};
use crate::checked_package::common::ValidationFailure;
use ix_trace_rs::implements;

/// Original admission views; no expression graph is rebuilt for scope checks.
pub(super) struct Graph<'a, 'g, Body> {
    pub(super) wire: &'a CheckedPackageWireV2<Body>,
    pub(super) index: &'a GraphIndex<'g>,
    pub(super) kinds: &'a [CheckedNodeKind],
    pub(super) terms: &'a [CheckedTerm],
    pub(super) catalog: &'a OperationCatalog,
}

struct Cost<'m, 'b> {
    meter: &'m mut WorkMeter<'b>,
    row: usize,
    path: Path<'static>,
}

impl Cost<'_, '_> {
    #[implements("FR-379-AC-4")]
    fn work(&mut self, amount: usize) -> Result<(), ValidationFailure> {
        work(self.meter, self.row, self.path, amount)
    }

    /// Fund the owner's whole growth request, then retain the original handle.
    #[implements("FR-379-AC-4")]
    fn push<T>(&mut self, values: &mut Vec<T>, value: T) -> Result<(), ValidationFailure> {
        if values.len() == values.capacity() {
            let capacity = values.capacity().saturating_mul(2).max(1);
            stage_storage::reserve_items::<T>(self.meter, &site(self.row, self.path), capacity)?;
            values
                .try_reserve_exact(capacity - values.len())
                .map_err(|_| {
                    stage_storage::unavailable(capacity.saturating_mul(std::mem::size_of::<T>()))
                })?;
        }
        self.work(1)?;
        values.push(value);
        Ok(())
    }

    #[implements("FR-379-AC-3")]
    fn invalid(&mut self) -> ValidationFailure {
        malformed(self.meter, self.row, self.path)
    }
}

/// Persistent lexical context: exact links where the wire supplies them, else
/// the catalogued binder's name and level under the ordinary binder rules.
struct Frame<'a> {
    parent: Option<usize>,
    level: usize,
    name: &'a str,
    exact: Option<&'a CheckedNodeId>,
}

enum Pending<'a> {
    Node(usize, usize),
    Term(&'a CheckedTerm, usize),
}

impl<'a, Body> Graph<'a, '_, Body> {
    #[implements("FR-379-AC-3", "FR-379-AC-4")]
    fn position(
        &self,
        id: &CheckedNodeId,
        cost: &mut Cost<'_, '_>,
    ) -> Result<usize, ValidationFailure> {
        position(self.index, id, &mut |amount| cost.work(amount))?.ok_or_else(|| cost.invalid())
    }

    #[implements("FR-379-AC-3", "FR-379-AC-4")]
    fn bind(
        &self,
        frames: &mut Vec<Frame<'a>>,
        parent: usize,
        name: &'a str,
        exact: Option<&'a CheckedNodeId>,
        cost: &mut Cost<'_, '_>,
    ) -> Result<usize, ValidationFailure> {
        let level = frames[parent]
            .level
            .checked_add(1)
            .ok_or_else(|| cost.invalid())?;
        if let Some(id) = exact {
            let position = self.position(id, cost)?;
            let Some((held_name, held_level)) = parameter_binding(&self.terms[position]) else {
                return Err(cost.invalid());
            };
            cost.work(
                name.len()
                    .saturating_add(held_name.len())
                    .saturating_add(held_level.len()),
            )?;
            if self.kinds[position] != CheckedNodeKind::Value(ValueForm::Parameter)
                || held_name != name
                || held_level.parse::<usize>().ok() != Some(level)
            {
                return Err(cost.invalid());
            }
        }
        let position = frames.len();
        cost.push(
            frames,
            Frame {
                parent: Some(parent),
                level,
                name,
                exact,
            },
        )?;
        Ok(position)
    }

    #[implements("FR-379-AC-3", "FR-379-AC-4")]
    fn parameter(
        &self,
        position: usize,
        mut scope: usize,
        frames: &[Frame<'a>],
        cost: &mut Cost<'_, '_>,
    ) -> Result<(), ValidationFailure> {
        let Some((name, level)) = parameter_binding(&self.terms[position]) else {
            return Err(cost.invalid());
        };
        cost.work(name.len().saturating_add(level.len()))?;
        let level = level.parse::<usize>().map_err(|_| cost.invalid())?;
        if level == 0 {
            scope = 0;
        }
        loop {
            cost.work(1)?;
            let frame = &frames[scope];
            if frame.level == level {
                cost.work(name.len().saturating_add(frame.name.len()))?;
                if frame.name != name {
                    return Err(cost.invalid());
                }
                if let Some(id) = frame.exact {
                    id_work(id, &mut |amount| cost.work(amount))?;
                    id_work(
                        &self.wire.semantic_graph.nodes[position].node_id,
                        &mut |amount| cost.work(amount),
                    )?;
                    if *id != self.wire.semantic_graph.nodes[position].node_id {
                        return Err(cost.invalid());
                    }
                }
                return Ok(());
            }
            if frame.level < level {
                return Err(cost.invalid());
            }
            scope = frame.parent.ok_or_else(|| cost.invalid())?;
        }
    }

    /// The catalog identifies binder operands; record fields and other named
    /// data arguments do not open lexical scopes.
    #[implements("FR-379-AC-3", "FR-379-AC-4")]
    #[ix_trace_rs::string_edge]
    fn application(
        &self,
        term: &'a CheckedTerm,
        scope: usize,
        frames: &mut Vec<Frame<'a>>,
        pending: &mut Vec<Pending<'a>>,
        cost: &mut Cost<'_, '_>,
    ) -> Result<(), ValidationFailure> {
        let CheckedTerm::Application {
            arguments,
            operation,
            operator,
            ..
        } = term
        else {
            return Ok(());
        };
        let identity = operation.identity().unwrap_or("");
        cost.work(1_usize.saturating_add(identity.len()))?;
        let entry = self.catalog.entry(identity);
        let is_let = *operator == ApplicationOperator::Let;
        let is_fold = matches!(
            identity,
            "filament.op.collection.fold" | "filament.op.collection.reduce"
        );
        let mut body_scope = scope;
        for (position, argument) in arguments.iter().enumerate() {
            cost.work(1)?;
            if is_let && position == 0 {
                let CheckedTerm::Binding {
                    name,
                    binder: Some(binder),
                    value,
                } = argument
                else {
                    return Err(cost.invalid());
                };
                cost.push(pending, Pending::Term(value, scope))?;
                body_scope = self.bind(frames, scope, name.as_ref(), Some(binder), cost)?;
                continue;
            }
            if is_let {
                cost.push(pending, Pending::Term(argument, body_scope))?;
                continue;
            }
            let is_binder = entry
                .and_then(|entry| entry.operands.get(position).or(entry.rest.as_ref()))
                .is_some_and(|operand| operand.class == FamilyClass::Binder);
            if !is_binder {
                cost.push(pending, Pending::Term(argument, scope))?;
                continue;
            }
            let CheckedTerm::Binding { name, value, .. } = argument else {
                return Err(cost.invalid());
            };
            if *operator == ApplicationOperator::Case {
                let Some([binders, body]) = typed_aggregate(value) else {
                    return Err(cost.invalid());
                };
                let Some(binders) = typed_aggregate(binders) else {
                    return Err(cost.invalid());
                };
                let mut arm_scope = scope;
                for binder in binders {
                    let CheckedTerm::Reference { target } = binder else {
                        return Err(cost.invalid());
                    };
                    let position = self.position(target, cost)?;
                    let Some((name, _)) = parameter_binding(&self.terms[position]) else {
                        return Err(cost.invalid());
                    };
                    arm_scope = self.bind(frames, arm_scope, name, Some(target), cost)?;
                }
                cost.push(pending, Pending::Term(body, arm_scope))?;
            } else if is_fold {
                let Some(
                    [CheckedTerm::Binding {
                        name: element,
                        value: body,
                        ..
                    }],
                ) = typed_aggregate(value)
                else {
                    return Err(cost.invalid());
                };
                let accumulator = self.bind(frames, scope, name.as_ref(), None, cost)?;
                let element = self.bind(frames, accumulator, element.as_ref(), None, cost)?;
                cost.push(pending, Pending::Term(body, element))?;
            } else {
                let bound = self.bind(frames, scope, name.as_ref(), None, cost)?;
                cost.push(pending, Pending::Term(value, bound))?;
            }
        }
        Ok(())
    }
}

#[implements("FR-379-AC-3", "FR-379-AC-4")]
pub(super) fn validate<'a, Body>(
    graph: Graph<'a, '_, Body>,
    form: &'a TypeInvariantFormRow,
    root: usize,
    meter: &mut WorkMeter,
    row: usize,
) -> Result<(), ValidationFailure> {
    let mut cost = Cost {
        meter,
        row,
        path: at().index(row).key("self_parameter"),
    };
    let mut frames = Vec::new();
    cost.push(
        &mut frames,
        Frame {
            parent: None,
            level: 0,
            name: "self",
            exact: Some(&form.self_parameter),
        },
    )?;
    let mut pending = Vec::new();
    cost.push(&mut pending, Pending::Node(root, 0))?;
    let mut seen: Vec<usize> =
        stage_storage::vec(cost.meter, &site(row, cost.path), graph.terms.len())?;
    cost.work(graph.terms.len())?;
    seen.resize(graph.terms.len(), usize::MAX);
    while let Some(next) = pending.pop() {
        cost.work(1)?;
        match next {
            Pending::Node(position, scope) => {
                if seen[position] == scope {
                    continue;
                }
                seen[position] = scope;
                if graph.kinds[position] == CheckedNodeKind::Value(ValueForm::Parameter) {
                    graph.parameter(position, scope, &frames, &mut cost)?;
                } else if matches!(
                    graph.kinds[position],
                    CheckedNodeKind::Value(_) | CheckedNodeKind::Expression(_)
                ) {
                    cost.push(&mut pending, Pending::Term(&graph.terms[position], scope))?;
                }
            }
            Pending::Term(term, scope) => match term {
                CheckedTerm::Reference { target } => {
                    let position = graph.position(target, &mut cost)?;
                    cost.push(&mut pending, Pending::Node(position, scope))?;
                }
                CheckedTerm::Application { .. } => {
                    graph.application(term, scope, &mut frames, &mut pending, &mut cost)?
                }
                CheckedTerm::Aggregate { members, .. } => {
                    for member in members {
                        cost.push(&mut pending, Pending::Term(member, scope))?;
                    }
                }
                CheckedTerm::Binding { value, .. } => {
                    cost.push(&mut pending, Pending::Term(value, scope))?
                }
                _ => {}
            },
        }
    }
    Ok(())
}
