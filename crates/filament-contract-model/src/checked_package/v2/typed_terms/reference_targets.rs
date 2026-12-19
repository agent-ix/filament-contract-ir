// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Original iterative term traversal with selected and reference-only policies.

use super::super::identity::NominalBody;
use super::super::refinement::{
    RefinementField, RefinementHistory, RefinementHistoryUpdate, RefinementObject, RefinementStep,
    RefinementStepArgument, RefinementStepTarget,
};
use super::super::traversal_budget::{self, CheckedTraversalBudget};
use super::super::{CheckedNodeId, NativeJoinLocus};
use super::{
    CheckedFairnessTarget, CheckedOperationMember, CheckedTerm, SelectedTermEdge,
    SelectedTermTraversal, SelectedTermVisit,
};
use ix_trace_rs::implements;
use filament_exact::{Bounds, Needed, PhysicalStop, Stop, StorageBudget, StorageLease};
use std::convert::Infallible;
use std::mem::size_of;
use std::slice::Iter;

/// Stable funded reference-traversal failure category.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedReferenceTraversalErrorCode {
    /// Original caller or callback admission/cancellation failure.
    Budget,
    /// The stack owner could not allocate its admitted block.
    Allocation,
}

/// Reference traversal preserves the original caller's error separately from allocation failure.
#[derive(Debug, thiserror::Error)]
pub enum CheckedReferenceTraversalError<E> {
    /// The unchanged original caller or visitor error.
    #[error("reference traversal caller admission failed")]
    Budget(E),
    /// Physical stack allocation failed after original admission.
    #[error("reference traversal stack allocation of {requested} bytes failed")]
    Allocation {
        /// Original requested bytes, or `usize::MAX` for overflow.
        requested: usize,
    },
}
impl<E> CheckedReferenceTraversalError<E> {
    /// Stable category independent of diagnostic wording.
    pub const fn code(&self) -> CheckedReferenceTraversalErrorCode {
        match self {
            Self::Budget(_) => CheckedReferenceTraversalErrorCode::Budget,
            Self::Allocation { .. } => CheckedReferenceTraversalErrorCode::Allocation,
        }
    }
}

#[derive(Clone, Copy)]
enum Mode<'a> {
    Selected(&'a CheckedNodeId),
    References,
}
impl<'a> Mode<'a> {
    fn is_references(self) -> bool {
        matches!(self, Self::References)
    }
    fn at(self) -> Option<&'a CheckedNodeId> {
        match self {
            Self::Selected(at) => Some(at),
            Self::References => None,
        }
    }
}

enum Pending<'a> {
    Term(&'a CheckedTerm),
    Children(Iter<'a, CheckedTerm>),
    Objects(Iter<'a, RefinementObject>),
    Fields(Iter<'a, RefinementField>),
    Steps(Iter<'a, RefinementStep>),
    Arguments(Iter<'a, RefinementStepArgument>),
    Histories(Iter<'a, RefinementHistory>),
    Updates(Iter<'a, RefinementHistoryUpdate>),
}

trait Cost<'a> {
    type Error;
    fn event(&mut self, event: SelectedTermTraversal<'a>) -> Result<(), Self::Error>;
    fn inspect(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
    fn stack(&mut self) -> Result<Vec<Pending<'a>>, Self::Error> {
        Ok(Vec::new())
    }
    fn push(&mut self, stack: &mut Vec<Pending<'a>>, next: Pending<'a>) -> Result<(), Self::Error> {
        stack.push(next);
        Ok(())
    }
    fn nominal(&mut self, body: &'a NominalBody) -> Result<(), Self::Error> {
        body.try_visit_reference_targets_charged(&mut |target| {
            if let Some(target) = target {
                self.event(SelectedTermTraversal::Visit(SelectedTermVisit::Edge(
                    SelectedTermEdge::Reference,
                    target,
                )))?;
            } else {
                self.inspect()?;
            }
            Ok(())
        })
    }
}

struct Selected<C>(C);
impl<'a, E, C: FnMut(SelectedTermTraversal<'a>) -> Result<(), E>> Cost<'a> for Selected<C> {
    type Error = E;
    fn event(&mut self, event: SelectedTermTraversal<'a>) -> Result<(), E> {
        (self.0)(event)
    }
}

struct Legacy<'v, V>(&'v mut V);
impl<'a, V: FnMut(&'a CheckedNodeId)> Cost<'a> for Legacy<'_, V> {
    type Error = Infallible;
    fn event(&mut self, event: SelectedTermTraversal<'a>) -> Result<(), Infallible> {
        if let SelectedTermTraversal::Visit(SelectedTermVisit::Edge(
            SelectedTermEdge::Reference,
            target,
        )) = event
        {
            (self.0)(target);
        }
        Ok(())
    }
    fn nominal(&mut self, body: &'a NominalBody) -> Result<(), Infallible> {
        body.visit_reference_targets(self.0);
        Ok(())
    }
}

/// The strict reader funds physical worklist blocks without SDK traversal fees.
struct ReadOwned<'m, 'b, V> {
    meter: &'m mut super::super::WorkMeter<'b>,
    visitor: V,
}
impl<'a, 'b, V> Cost<'a> for ReadOwned<'_, 'b, V>
where
    V: FnMut(
        &'a CheckedNodeId,
        &mut super::super::WorkMeter<'b>,
    ) -> Result<(), crate::checked_package::common::ValidationFailure>,
{
    type Error = crate::checked_package::common::ValidationFailure;

    #[implements("FR-038-AC-508", "FR-038-AC-667")]
    fn event(&mut self, event: SelectedTermTraversal<'a>) -> Result<(), Self::Error> {
        if let SelectedTermTraversal::Visit(SelectedTermVisit::Edge(
            SelectedTermEdge::Reference,
            target,
        )) = event
        {
            (self.visitor)(target, self.meter)?;
        }
        Ok(())
    }

    #[implements("FR-038-AC-511", "FR-358-AC-12", "FR-358-AC-13")]
    fn push(&mut self, stack: &mut Vec<Pending<'a>>, next: Pending<'a>) -> Result<(), Self::Error> {
        self.meter.push(stack, next)
    }
}

#[implements("FR-038-AC-511", "FR-038-AC-667", "FR-358-AC-13")]
pub(super) fn read_owned<'a, 'b>(
    term: &'a CheckedTerm,
    meter: &mut super::super::WorkMeter<'b>,
    visitor: impl FnMut(
        &'a CheckedNodeId,
        &mut super::super::WorkMeter<'b>,
    ) -> Result<(), crate::checked_package::common::ValidationFailure>,
) -> Result<(), crate::checked_package::common::ValidationFailure> {
    walk(term, Mode::References, &mut ReadOwned { meter, visitor })
}

struct Funded<'b, B: CheckedTraversalBudget + ?Sized, V> {
    budget: &'b mut B,
    locus: NativeJoinLocus,
    visitor: V,
}
impl<'a, B, V> Cost<'a> for Funded<'_, B, V>
where
    B: CheckedTraversalBudget + ?Sized,
    V: FnMut(&'a CheckedNodeId, &mut B) -> Result<(), B::Error>,
{
    type Error = CheckedReferenceTraversalError<B::Error>;
    #[implements("FR-038-AC-667", "FR-038-AC-669")]
    fn event(&mut self, event: SelectedTermTraversal<'a>) -> Result<(), Self::Error> {
        match event {
            SelectedTermTraversal::Step | SelectedTermTraversal::Visit(SelectedTermVisit::Term) => {
                self.inspect()
            }
            SelectedTermTraversal::StackStorage(_) => Ok(()),
            SelectedTermTraversal::Visit(SelectedTermVisit::Edge(
                SelectedTermEdge::Reference,
                target,
            )) => {
                self.inspect()?;
                (self.visitor)(target, self.budget).map_err(CheckedReferenceTraversalError::Budget)
            }
            SelectedTermTraversal::Visit(SelectedTermVisit::Edge(_, _)) => Ok(()),
        }
    }
    #[implements("FR-038-AC-667", "FR-038-AC-669")]
    fn inspect(&mut self) -> Result<(), Self::Error> {
        traversal_budget::work(self.budget, 1, self.locus)
            .map_err(CheckedReferenceTraversalError::Budget)
    }
    #[implements("FR-038-AC-667", "FR-038-AC-669")]
    fn stack(&mut self) -> Result<Vec<Pending<'a>>, Self::Error> {
        traversal_budget::own(
            self.budget,
            1,
            size_of::<Vec<Pending<'a>>>() as u128,
            self.locus,
        )
        .map_err(CheckedReferenceTraversalError::Budget)?;
        Ok(Vec::new())
    }
    #[implements("FR-038-AC-667", "FR-038-AC-669")]
    fn push(&mut self, stack: &mut Vec<Pending<'a>>, next: Pending<'a>) -> Result<(), Self::Error> {
        self.inspect()?;
        traversal_budget::own(self.budget, 1, size_of::<Pending<'a>>() as u128, self.locus)
            .map_err(CheckedReferenceTraversalError::Budget)?;
        if stack.len() == stack.capacity() {
            let target = stack
                .capacity()
                .checked_mul(2)
                .and_then(|twice| twice.checked_add(1))
                .ok_or(CheckedReferenceTraversalError::Allocation {
                    requested: usize::MAX,
                })?;
            let bytes = target.checked_mul(size_of::<Pending<'a>>()).ok_or(
                CheckedReferenceTraversalError::Allocation {
                    requested: usize::MAX,
                },
            )?;
            // These initialized entries move during growth. Spare capacity is
            // only an original reservation, never retained-length ownership.
            traversal_budget::work(self.budget, stack.len() as u128, self.locus)
                .map_err(CheckedReferenceTraversalError::Budget)?;
            traversal_budget::reserve(self.budget, bytes, self.locus)
                .map_err(CheckedReferenceTraversalError::Budget)?;
            stack
                .try_reserve_exact(target - stack.len())
                .map_err(|_| CheckedReferenceTraversalError::Allocation { requested: bytes })?;
        }
        stack.push(next);
        Ok(())
    }
}

#[implements("FR-038-AC-667")]
pub(super) fn selected<'a, E>(
    term: &'a CheckedTerm,
    at: &'a CheckedNodeId,
    visit: impl FnMut(SelectedTermTraversal<'a>) -> Result<(), E>,
) -> Result<(), E> {
    walk(term, Mode::Selected(at), &mut Selected(visit))
}

struct SelectedBounded<'b, C> {
    bounds: &'b Bounds,
    owner: &'b StorageBudget,
    stack_storage: StorageLease,
    visit: C,
}

impl<'a, E: From<Stop>, C: FnMut(SelectedTermVisit<'a>) -> Result<(), E>> Cost<'a> for SelectedBounded<'_, C> {
    type Error = E;

    fn inspect(&mut self) -> Result<(), E> {
        self.bounds.poll().map_err(Into::into)
    }

    fn event(&mut self, event: SelectedTermTraversal<'a>) -> Result<(), E> {
        match event {
            SelectedTermTraversal::Visit(event) => (self.visit)(event),
            SelectedTermTraversal::Step | SelectedTermTraversal::StackStorage(_) => Ok(()),
        }
    }

    fn push(&mut self, stack: &mut Vec<Pending<'a>>, next: Pending<'a>) -> Result<(), E> {
        self.inspect()?;
        if stack.len() == stack.capacity() {
            let target = stack.capacity().checked_mul(2).map(|size| size.max(4)).ok_or(Stop::Physical(PhysicalStop::Capacity { requested: Needed::Unrepresentable }))?;
            let bytes = target.checked_mul(size_of::<Pending<'a>>()).ok_or(Stop::Physical(PhysicalStop::Capacity { requested: Needed::Unrepresentable }))?;
            let incoming = self.owner.reserve(bytes as u64)?;
            stack.try_reserve_exact(target - stack.len()).map_err(|_| Stop::Physical(PhysicalStop::Allocation { requested_bytes: bytes }))?;
            self.stack_storage = incoming;
        }
        stack.push(next);
        Ok(())
    }
}

pub(super) fn selected_bounded<'a, E: From<Stop>>(
    term: &'a CheckedTerm,
    at: &'a CheckedNodeId,
    bounds: &Bounds,
    owner: &StorageBudget,
    visit: impl FnMut(SelectedTermVisit<'a>) -> Result<(), E>,
) -> Result<(), E> {
    let stack_storage = owner.reserve(0)?;
    walk(term, Mode::Selected(at), &mut SelectedBounded { bounds, owner, stack_storage, visit })
}

#[implements("FR-038-AC-667")]
pub(super) fn legacy<'a>(term: &'a CheckedTerm, visitor: &mut impl FnMut(&'a CheckedNodeId)) {
    match walk(term, Mode::References, &mut Legacy(visitor)) {
        Ok(()) => {}
        Err(never) => match never {},
    }
}

impl CheckedTerm {
    /// Visit reference-only targets in original term order under the caller's
    /// original work, initialized-entry ownership and allocation reservations.
    /// The callback receives that same budget; its error returns unchanged and
    /// only the successfully admitted callback prefix is exposed on failure.
    #[implements("FR-038-AC-667", "FR-038-AC-669")]
    pub fn visit_reference_targets_with_budget<'a, B: CheckedTraversalBudget + ?Sized>(
        &'a self,
        budget: &mut B,
        locus: NativeJoinLocus,
        visitor: impl FnMut(&'a CheckedNodeId, &mut B) -> Result<(), B::Error>,
    ) -> Result<(), CheckedReferenceTraversalError<B::Error>> {
        walk(
            self,
            Mode::References,
            &mut Funded {
                budget,
                locus,
                visitor,
            },
        )
    }
}

#[implements("FR-038-AC-667")]
fn walk<'a, C: Cost<'a>>(
    term: &'a CheckedTerm,
    mode: Mode<'a>,
    cost: &mut C,
) -> Result<(), C::Error> {
    cost.event(SelectedTermTraversal::StackStorage(2))?;
    let mut pending = cost.stack()?;
    cost.push(&mut pending, Pending::Term(term))?;
    loop {
        cost.inspect()?;
        if pending.is_empty() {
            break;
        }
        cost.event(SelectedTermTraversal::Step)?;
        let next = pending.pop().expect("nonempty term worklist");
        let current = match next {
            Pending::Objects(mut objects) => {
                cost.inspect()?;
                if let Some(object) = objects.next() {
                    cost.push(&mut pending, Pending::Objects(objects))?;
                    cost.push(&mut pending, Pending::Fields(object.fields.iter()))?;
                }
                continue;
            }
            Pending::Fields(mut fields) => {
                cost.inspect()?;
                if let Some(field) = fields.next() {
                    cost.push(&mut pending, Pending::Fields(fields))?;
                    cost.push(&mut pending, Pending::Term(&field.expression))?;
                }
                continue;
            }
            Pending::Steps(mut steps) => {
                cost.inspect()?;
                if let Some(step) = steps.next() {
                    cost.push(&mut pending, Pending::Steps(steps))?;
                    match &step.target {
                        RefinementStepTarget::Operation {
                            receiver,
                            arguments,
                            ..
                        } => {
                            cost.push(&mut pending, Pending::Arguments(arguments.iter()))?;
                            cost.push(&mut pending, Pending::Term(receiver))?;
                        }
                        RefinementStepTarget::ProtocolStep { arguments, .. } => {
                            cost.push(&mut pending, Pending::Arguments(arguments.iter()))?;
                        }
                        RefinementStepTarget::Stutter | RefinementStepTarget::Any => {}
                    }
                }
                continue;
            }
            Pending::Arguments(mut arguments) => {
                cost.inspect()?;
                if let Some(argument) = arguments.next() {
                    cost.push(&mut pending, Pending::Arguments(arguments))?;
                    if let RefinementStepArgument::Term(term) = argument {
                        cost.push(&mut pending, Pending::Term(term))?;
                    }
                }
                continue;
            }
            Pending::Histories(mut histories) => {
                cost.inspect()?;
                if let Some(history) = histories.next() {
                    cost.push(&mut pending, Pending::Histories(histories))?;
                    cost.push(&mut pending, Pending::Updates(history.updates.iter()))?;
                    cost.push(&mut pending, Pending::Term(&history.initial))?;
                }
                continue;
            }
            Pending::Updates(mut updates) => {
                cost.inspect()?;
                if let Some(update) = updates.next() {
                    cost.push(&mut pending, Pending::Updates(updates))?;
                    cost.push(&mut pending, Pending::Term(&update.expression))?;
                }
                continue;
            }
            Pending::Term(term) => term,
            Pending::Children(mut children) => {
                cost.inspect()?;
                if let Some(child) = children.next() {
                    cost.event(SelectedTermTraversal::StackStorage(2))?;
                    cost.push(&mut pending, Pending::Children(children))?;
                    cost.push(&mut pending, Pending::Term(child))?;
                }
                continue;
            }
        };
        cost.event(SelectedTermTraversal::Visit(SelectedTermVisit::Term))?;
        match current {
            CheckedTerm::Literal { .. } if mode.is_references() => {}
            CheckedTerm::Literal { type_id, .. } => cost.event(SelectedTermTraversal::Visit(
                SelectedTermVisit::Edge(SelectedTermEdge::Type, type_id),
            ))?,
            CheckedTerm::Reference { target } | CheckedTerm::StepRead { target, .. } => cost
                .event(SelectedTermTraversal::Visit(SelectedTermVisit::Edge(
                    SelectedTermEdge::Reference,
                    target,
                )))?,
            CheckedTerm::StepIdentityType { .. } => {}
            CheckedTerm::Application {
                operation,
                result_type,
                arguments,
                ..
            } => {
                if mode.is_references() {
                    cost.push(&mut pending, Pending::Children(arguments.iter()))?;
                    continue;
                }
                let at = mode
                    .at()
                    .expect("selected traversal has its original locus");
                cost.event(SelectedTermTraversal::Visit(SelectedTermVisit::Edge(
                    SelectedTermEdge::Type,
                    result_type,
                )))?;
                let Ok(read) = operation.read() else {
                    cost.event(SelectedTermTraversal::Visit(SelectedTermVisit::Edge(
                        SelectedTermEdge::Unsupported,
                        at,
                    )))?;
                    continue;
                };
                if let Some(member) = read.member {
                    let mut member_id = |id| {
                        cost.event(SelectedTermTraversal::Visit(SelectedTermVisit::Edge(
                            SelectedTermEdge::OperationMember,
                            id,
                        )))
                    };
                    match member {
                        CheckedOperationMember::Field { declaration, .. }
                        | CheckedOperationMember::Position { declaration, .. }
                        | CheckedOperationMember::Element { declaration }
                        | CheckedOperationMember::Operation { declaration, .. }
                        | CheckedOperationMember::TypeArgument { declaration, .. }
                        | CheckedOperationMember::History { declaration, .. } => {
                            member_id(declaration)?;
                        }
                        CheckedOperationMember::RelationshipEnd {
                            declaration,
                            destination_type,
                            population,
                            ..
                        } => {
                            member_id(declaration)?;
                            member_id(destination_type)?;
                            if let Some(population) = population {
                                member_id(population)?;
                            }
                        }
                        CheckedOperationMember::Fairness { target, .. } => {
                            let id = match target {
                                CheckedFairnessTarget::Operation { declaration, .. }
                                | CheckedFairnessTarget::HybridTransition { declaration, .. } => {
                                    declaration
                                }
                                CheckedFairnessTarget::ProtocolRoot { node }
                                | CheckedFairnessTarget::AttemptNode { node }
                                | CheckedFairnessTarget::CompensationTemplate { node } => node,
                                CheckedFairnessTarget::ParallelBranch { parallel, .. } => parallel,
                            };
                            member_id(id)?;
                        }
                        CheckedOperationMember::ProfileOperator { .. }
                        | CheckedOperationMember::StateClause { .. }
                        | CheckedOperationMember::StepIdentityComponent { .. }
                        | CheckedOperationMember::TemporalInterval { .. } => {}
                    }
                }
                cost.event(SelectedTermTraversal::StackStorage(1))?;
                cost.push(&mut pending, Pending::Children(arguments.iter()))?;
            }
            CheckedTerm::Aggregate { members, .. } => {
                cost.event(SelectedTermTraversal::StackStorage(1))?;
                cost.push(&mut pending, Pending::Children(members.iter()))?;
            }
            CheckedTerm::Binding { binder, value, .. } => {
                if let Some(binder) = binder {
                    cost.event(SelectedTermTraversal::Visit(SelectedTermVisit::Edge(
                        SelectedTermEdge::Reference,
                        binder,
                    )))?;
                }
                cost.event(SelectedTermTraversal::StackStorage(1))?;
                cost.push(&mut pending, Pending::Term(value))?;
            }
            CheckedTerm::DependencyReference { .. } if mode.is_references() => {}
            CheckedTerm::DependencyReference { package, node } => {
                cost.event(SelectedTermTraversal::Visit(SelectedTermVisit::Edge(
                    SelectedTermEdge::Dependency(package),
                    node,
                )))?;
            }
            CheckedTerm::ModelCorrespondence { .. } if mode.is_references() => {}
            CheckedTerm::ModelCorrespondence { literal_types, .. } => {
                for type_id in literal_types {
                    cost.event(SelectedTermTraversal::Visit(SelectedTermVisit::Edge(
                        SelectedTermEdge::Type,
                        type_id,
                    )))?;
                }
            }
            CheckedTerm::OperationAnchorBody(body) if mode.is_references() => {
                cost.push(&mut pending, Pending::Children(body.members.iter()))?;
            }
            CheckedTerm::ExtensionForm { clauses, .. } if mode.is_references() => {
                cost.push(&mut pending, Pending::Children(clauses.iter()))?;
            }
            CheckedTerm::Refinement {
                objects,
                steps,
                histories,
                ..
            } if mode.is_references() => {
                cost.push(&mut pending, Pending::Histories(histories.iter()))?;
                cost.push(&mut pending, Pending::Steps(steps.iter()))?;
                cost.push(&mut pending, Pending::Objects(objects.iter()))?;
            }
            CheckedTerm::Frame { .. }
            | CheckedTerm::AbstractionRelation { .. }
            | CheckedTerm::ImplementationGuarantee { .. }
            | CheckedTerm::ComponentComposition { .. }
            | CheckedTerm::ExtensionForm { .. }
            | CheckedTerm::OperationAnchorBody(_)
            | CheckedTerm::Refinement { .. } => {
                if let Some(at) = mode.at() {
                    cost.event(SelectedTermTraversal::Visit(SelectedTermVisit::Edge(
                        SelectedTermEdge::Unsupported,
                        at,
                    )))?;
                }
            }
            CheckedTerm::NominalBody(body) => {
                if mode.is_references() {
                    cost.nominal(body)?;
                } else {
                    body.try_visit_reference_targets(&mut |id| {
                        cost.event(SelectedTermTraversal::Visit(SelectedTermVisit::Edge(
                            SelectedTermEdge::Reference,
                            id,
                        )))
                    })?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ix_trace_rs::trace;
    use serde_json::json;

    #[trace(
        "FR-038-AC-508",
        "FR-038-AC-511",
        "FR-038-AC-667",
        "FR-358-AC-12",
        "FR-358-AC-13"
    )]
    #[test]
    fn strict_reference_worklist_reserves_actual_growth_and_stops_before_unpaid_callbacks() {
        use super::super::super::{NativeJoinBudget, WorkMeter};
        let id = CheckedNodeId {
            package: "read".into(),
            path: vec![],
            ordinal: 0,
        };
        let mut nested = CheckedTerm::reference(id.clone());
        for _ in 0..12 {
            nested = CheckedTerm::aggregate(vec![nested]);
        }
        let term = CheckedTerm::aggregate(vec![CheckedTerm::reference(id), nested]);
        let run = |limit| {
            let mut budget = NativeJoinBudget::new(0, 0).with_read_storage_limit(limit);
            let mut calls = 0;
            let mut result = Ok(());
            let allocations = allocation_counter::measure(|| {
                let mut meter = WorkMeter::over(&mut budget);
                meter.at_node(17, "refinement");
                result = term.visit_reference_targets_in(&mut meter, |_, _| {
                    calls += 1;
                    Ok(())
                });
            })
            .bytes_total;
            assert_eq!(budget.consumed().work, 0);
            assert_eq!(budget.consumed().storage, 0);
            assert!(allocations <= budget.read_storage_consumed());
            (result, budget, calls, allocations)
        };
        let (result, full, calls, allocations) = run(u64::MAX);
        result.unwrap();
        assert_eq!(calls, 2);
        let total = full.read_storage_consumed();
        assert_eq!(
            allocations, total,
            "every scratch allocation is paid exactly"
        );
        run(total).0.unwrap();
        let mut bound = 0;
        let mut saw_paid_callback = false;
        while bound < total {
            let (result, budget, calls, _) = run(bound);
            assert!(result.is_err());
            let request = budget.first_unpaid_read_storage().unwrap();
            assert!(request > 0);
            assert_eq!(budget.first_unpaid_locus().unwrap().form, "refinement");
            assert_eq!(budget.read_storage_consumed(), bound);
            assert!(calls < 2, "unpaid growth cannot expose the final reference");
            saw_paid_callback |= calls == 1;
            let next = bound + u64::try_from(request).unwrap();
            let (short, budget, short_calls, _) = run(next - 1);
            assert!(short.is_err());
            assert_eq!(budget.first_unpaid_read_storage(), Some(request));
            assert_eq!(short_calls, calls);
            bound = next;
        }
        assert_eq!(bound, total);
        assert!(saw_paid_callback);
    }

    #[trace("FR-038-AC-511", "FR-038-AC-667", "FR-358-AC-13")]
    #[test]
    fn strict_reference_callback_denial_preserves_original_failure_and_paid_prefix() {
        use super::super::super::{NativeJoinBudget, WorkMeter};
        let id = CheckedNodeId {
            package: "read".into(),
            path: vec![],
            ordinal: 0,
        };
        let term = CheckedTerm::aggregate(vec![
            CheckedTerm::reference(id.clone()),
            CheckedTerm::reference(id),
        ]);
        let mut budget = NativeJoinBudget::new(0, 0).with_read_storage_limit(u64::MAX);
        let mut meter = WorkMeter::over(&mut budget);
        meter.at_node(19, "protocol");
        let mut calls = 0;
        let result = term.visit_reference_targets_in(&mut meter, |_, meter| {
            calls += 1;
            meter.charge(1, || {
                crate::checked_package::shared::JsonPointer::root().key("callback")
            })
        });
        assert_eq!(calls, 1);
        assert!(
            matches!(result, Err(crate::checked_package::common::ValidationFailure::Budget(
            super::super::super::BudgetStop { path: Some(ref path), amount: 1, .. }
        )) if path.as_str() == "/callback")
        );
        assert_eq!(budget.first_unpaid().unwrap().amount, 1);
        assert_eq!(budget.consumed().storage, 0);
    }

    #[trace("FR-038-AC-667", "FR-360-AC-2", "FR-360-AC-3")]
    #[test]
    fn selected_mode_keeps_original_tariff_and_unsupported_precedence() {
        let at = CheckedNodeId {
            package: "selected".into(),
            path: vec![],
            ordinal: 0,
        };
        let operation = serde_json::from_value(json!({
            "identity":"unadmitted", "laws":[], "mode":null, "member":null,"leaves":[],
        }))
        .unwrap();
        let term = CheckedTerm::Application {
            operator: super::super::ApplicationOperator::Call,
            operation,
            result_type: at.clone(),
            arguments: vec![CheckedTerm::reference(at.clone())],
            temporal_profile: None,
        };
        let mut events = Vec::new();
        selected(&term, &at, |event| {
            events.push(match event {
                SelectedTermTraversal::StackStorage(2) => "initial-storage",
                SelectedTermTraversal::Step => "step",
                SelectedTermTraversal::Visit(SelectedTermVisit::Term) => "term",
                SelectedTermTraversal::Visit(SelectedTermVisit::Edge(
                    SelectedTermEdge::Type,
                    _,
                )) => "type",
                SelectedTermTraversal::Visit(SelectedTermVisit::Edge(
                    SelectedTermEdge::Unsupported,
                    id,
                )) => {
                    assert!(std::ptr::eq(id, &at));
                    "unsupported"
                }
                _ => panic!("the unsupported operation must precede argument traversal"),
            });
            Ok::<_, Infallible>(())
        })
        .unwrap();
        assert_eq!(
            events,
            ["initial-storage", "step", "term", "type", "unsupported"]
        );
    }
}
