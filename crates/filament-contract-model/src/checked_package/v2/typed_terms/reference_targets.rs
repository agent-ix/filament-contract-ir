// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Original iterative term traversal with selected and reference-only policies.

use super::super::identity::NominalBody;
use super::super::refinement::{
    RefinementField, RefinementHistory, RefinementHistoryUpdate, RefinementObject, RefinementStep,
    RefinementStepArgument, RefinementStepTarget,
};
use super::super::traversal_budget::{self, CheckedTraversalBudget};
use super::super::CheckedNodeId;
use super::{
    CheckedFairnessTarget, CheckedOperationMember, CheckedTerm, SelectedTermEdge, SelectedTermVisit,
};
use filament_exact::{Bounds, Needed, PhysicalStop, Stop, StorageBudget, StorageLease};
use ix_trace_rs::implements;
use std::convert::Infallible;
use std::mem::size_of;
use std::slice::Iter;

/// Stable bounded reference-traversal failure category.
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
    fn event(&mut self, event: SelectedTermVisit<'a>) -> Result<(), Self::Error>;
    /// Polls the caller's cancellation at a visit boundary.
    fn poll(&mut self) -> Result<(), Self::Error> {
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
                self.event(SelectedTermVisit::Edge(SelectedTermEdge::Reference, target))?;
            } else {
                self.poll()?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
struct Selected<C>(C);
#[cfg(test)]
impl<'a, E, C: FnMut(SelectedTermVisit<'a>) -> Result<(), E>> Cost<'a> for Selected<C> {
    type Error = E;
    fn event(&mut self, event: SelectedTermVisit<'a>) -> Result<(), E> {
        (self.0)(event)
    }
}

struct Legacy<'v, V>(&'v mut V);
impl<'a, V: FnMut(&'a CheckedNodeId)> Cost<'a> for Legacy<'_, V> {
    type Error = Infallible;
    fn event(&mut self, event: SelectedTermVisit<'a>) -> Result<(), Infallible> {
        if let SelectedTermVisit::Edge(SelectedTermEdge::Reference, target) = event {
            (self.0)(target);
        }
        Ok(())
    }
    fn nominal(&mut self, body: &'a NominalBody) -> Result<(), Infallible> {
        body.visit_reference_targets(self.0);
        Ok(())
    }
}

/// The strict reader leases physical worklist blocks through its own read context.
struct ReadOwned<'m, 'b, V> {
    cx: &'m mut super::super::ReadContext<'b>,
    visitor: V,
    stack_storage: Option<StorageLease>,
}
impl<'a, 'b, V> Cost<'a> for ReadOwned<'_, 'b, V>
where
    V: FnMut(
        &'a CheckedNodeId,
        &mut super::super::ReadContext<'b>,
    ) -> Result<(), crate::checked_package::common::ValidationFailure>,
{
    type Error = crate::checked_package::common::ValidationFailure;

    #[implements("FR-038-AC-508", "FR-038-AC-667")]
    fn event(&mut self, event: SelectedTermVisit<'a>) -> Result<(), Self::Error> {
        if let SelectedTermVisit::Edge(SelectedTermEdge::Reference, target) = event {
            (self.visitor)(target, self.cx)?;
        }
        Ok(())
    }

    #[implements("FR-038-AC-511", "FR-358-AC-12", "FR-358-AC-13")]
    fn push(&mut self, stack: &mut Vec<Pending<'a>>, next: Pending<'a>) -> Result<(), Self::Error> {
        self.cx.room_leased(stack, &mut self.stack_storage, 1)?;
        stack.push(next);
        Ok(())
    }
}

#[implements("FR-038-AC-511", "FR-038-AC-667", "FR-358-AC-13")]
pub(super) fn read_owned<'a, 'b>(
    term: &'a CheckedTerm,
    cx: &mut super::super::ReadContext<'b>,
    visitor: impl FnMut(
        &'a CheckedNodeId,
        &mut super::super::ReadContext<'b>,
    ) -> Result<(), crate::checked_package::common::ValidationFailure>,
) -> Result<(), crate::checked_package::common::ValidationFailure> {
    walk(
        term,
        Mode::References,
        &mut ReadOwned {
            cx,
            visitor,
            stack_storage: None,
        },
    )
}

struct Bounded<'b, B: CheckedTraversalBudget + ?Sized, V> {
    budget: &'b mut B,
    visitor: V,
    stack_storage: StorageLease,
}
impl<'a, B, V> Cost<'a> for Bounded<'_, B, V>
where
    B: CheckedTraversalBudget + ?Sized,
    V: FnMut(&'a CheckedNodeId, &mut B) -> Result<(), B::Error>,
{
    type Error = CheckedReferenceTraversalError<B::Error>;
    #[implements("FR-038-AC-667", "FR-038-AC-669")]
    fn event(&mut self, event: SelectedTermVisit<'a>) -> Result<(), Self::Error> {
        match event {
            SelectedTermVisit::Term => self.poll(),
            SelectedTermVisit::Edge(SelectedTermEdge::Reference, target) => {
                self.poll()?;
                (self.visitor)(target, self.budget).map_err(CheckedReferenceTraversalError::Budget)
            }
            SelectedTermVisit::Edge(_, _) => Ok(()),
        }
    }
    #[implements("FR-038-AC-667", "FR-038-AC-669")]
    fn poll(&mut self) -> Result<(), Self::Error> {
        traversal_budget::poll(&*self.budget).map_err(CheckedReferenceTraversalError::Budget)
    }
    #[implements("FR-038-AC-667", "FR-038-AC-669")]
    fn push(&mut self, stack: &mut Vec<Pending<'a>>, next: Pending<'a>) -> Result<(), Self::Error> {
        self.poll()?;
        if stack.len() == stack.capacity() {
            let target = stack
                .capacity()
                .checked_mul(2)
                .and_then(|twice| twice.checked_add(1))
                .ok_or_else(|| {
                    CheckedReferenceTraversalError::Budget(
                        Stop::Physical(PhysicalStop::Capacity {
                            requested: Needed::Unrepresentable,
                        })
                        .into(),
                    )
                })?;
            let bytes = target.checked_mul(size_of::<Pending<'a>>()).ok_or(
                CheckedReferenceTraversalError::Budget(
                    Stop::Physical(PhysicalStop::Capacity {
                        requested: Needed::Unrepresentable,
                    })
                    .into(),
                ),
            )?;
            self.budget
                .bounds()
                .poll()
                .map_err(CheckedReferenceTraversalError::Budget)?;
            let incoming = self
                .budget
                .storage()
                .reserve(bytes as u64)
                .map_err(CheckedReferenceTraversalError::Budget)?;
            stack.try_reserve_exact(target - stack.len()).map_err(|_| {
                CheckedReferenceTraversalError::Budget(
                    Stop::Physical(PhysicalStop::Allocation {
                        requested_bytes: bytes,
                    })
                    .into(),
                )
            })?;
            self.stack_storage = incoming;
        }
        stack.push(next);
        Ok(())
    }
}

#[cfg(test)]
#[implements("FR-038-AC-667")]
pub(super) fn selected<'a, E>(
    term: &'a CheckedTerm,
    at: &'a CheckedNodeId,
    visit: impl FnMut(SelectedTermVisit<'a>) -> Result<(), E>,
) -> Result<(), E> {
    walk(term, Mode::Selected(at), &mut Selected(visit))
}

struct SelectedBounded<'b, C> {
    bounds: &'b Bounds,
    owner: &'b StorageBudget,
    stack_storage: StorageLease,
    visit: C,
}

impl<'a, E: From<Stop>, C: FnMut(SelectedTermVisit<'a>) -> Result<(), E>> Cost<'a>
    for SelectedBounded<'_, C>
{
    type Error = E;

    fn poll(&mut self) -> Result<(), E> {
        self.bounds.poll().map_err(Into::into)
    }

    fn event(&mut self, event: SelectedTermVisit<'a>) -> Result<(), E> {
        (self.visit)(event)
    }

    fn push(&mut self, stack: &mut Vec<Pending<'a>>, next: Pending<'a>) -> Result<(), E> {
        self.poll()?;
        if stack.len() == stack.capacity() {
            let target = stack
                .capacity()
                .checked_mul(2)
                .map(|size| size.max(4))
                .ok_or(Stop::Physical(PhysicalStop::Capacity {
                    requested: Needed::Unrepresentable,
                }))?;
            let bytes = target
                .checked_mul(size_of::<Pending<'a>>())
                .ok_or(Stop::Physical(PhysicalStop::Capacity {
                    requested: Needed::Unrepresentable,
                }))?;
            let incoming = self.owner.reserve(bytes as u64)?;
            stack.try_reserve_exact(target - stack.len()).map_err(|_| {
                Stop::Physical(PhysicalStop::Allocation {
                    requested_bytes: bytes,
                })
            })?;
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
    walk(
        term,
        Mode::Selected(at),
        &mut SelectedBounded {
            bounds,
            owner,
            stack_storage,
            visit,
        },
    )
}

#[implements("FR-038-AC-667")]
pub(super) fn legacy<'a>(term: &'a CheckedTerm, visitor: &mut impl FnMut(&'a CheckedNodeId)) {
    match walk(term, Mode::References, &mut Legacy(visitor)) {
        Ok(()) => {}
        Err(never) => match never {},
    }
}

impl CheckedTerm {
    /// Visit reference-only targets in original term order under kernel bounds
    /// and the caller's live storage owner. Visitor stops remain distinct from
    /// semantic validation outcomes. Private traversal allocations release on
    /// success, error or cancellation.
    #[implements("FR-038-AC-667", "FR-038-AC-669")]
    pub fn visit_reference_targets_bounded<'a>(
        &'a self,
        bounds: &Bounds,
        storage: &StorageBudget,
        mut visitor: impl FnMut(&'a CheckedNodeId) -> Result<(), Stop>,
    ) -> Result<(), CheckedReferenceTraversalError<Stop>> {
        let mut budget = super::super::traversal_budget::CheckedNativeTraversalBudget::new(
            bounds, storage,
        );
        self.visit_reference_targets_core(&mut budget, |target, _| visitor(target))
    }

    fn visit_reference_targets_core<'a, B: CheckedTraversalBudget + ?Sized>(
        &'a self,
        budget: &mut B,
        visitor: impl FnMut(&'a CheckedNodeId, &mut B) -> Result<(), B::Error>,
    ) -> Result<(), CheckedReferenceTraversalError<B::Error>> {
        let stack_storage = budget
            .storage()
            .reserve(0)
            .map_err(|stop| CheckedReferenceTraversalError::Budget(stop.into()))?;
        walk(
            self,
            Mode::References,
            &mut Bounded {
                budget,
                visitor,
                stack_storage,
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
    let mut pending = cost.stack()?;
    cost.push(&mut pending, Pending::Term(term))?;
    loop {
        cost.poll()?;
        if pending.is_empty() {
            break;
        }
        let next = pending.pop().expect("nonempty term worklist");
        let current = match next {
            Pending::Objects(mut objects) => {
                cost.poll()?;
                if let Some(object) = objects.next() {
                    cost.push(&mut pending, Pending::Objects(objects))?;
                    cost.push(&mut pending, Pending::Fields(object.fields.iter()))?;
                }
                continue;
            }
            Pending::Fields(mut fields) => {
                cost.poll()?;
                if let Some(field) = fields.next() {
                    cost.push(&mut pending, Pending::Fields(fields))?;
                    cost.push(&mut pending, Pending::Term(&field.expression))?;
                }
                continue;
            }
            Pending::Steps(mut steps) => {
                cost.poll()?;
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
                cost.poll()?;
                if let Some(argument) = arguments.next() {
                    cost.push(&mut pending, Pending::Arguments(arguments))?;
                    if let RefinementStepArgument::Term(term) = argument {
                        cost.push(&mut pending, Pending::Term(term))?;
                    }
                }
                continue;
            }
            Pending::Histories(mut histories) => {
                cost.poll()?;
                if let Some(history) = histories.next() {
                    cost.push(&mut pending, Pending::Histories(histories))?;
                    cost.push(&mut pending, Pending::Updates(history.updates.iter()))?;
                    cost.push(&mut pending, Pending::Term(&history.initial))?;
                }
                continue;
            }
            Pending::Updates(mut updates) => {
                cost.poll()?;
                if let Some(update) = updates.next() {
                    cost.push(&mut pending, Pending::Updates(updates))?;
                    cost.push(&mut pending, Pending::Term(&update.expression))?;
                }
                continue;
            }
            Pending::Term(term) => term,
            Pending::Children(mut children) => {
                cost.poll()?;
                if let Some(child) = children.next() {
                    cost.push(&mut pending, Pending::Children(children))?;
                    cost.push(&mut pending, Pending::Term(child))?;
                }
                continue;
            }
        };
        cost.event(SelectedTermVisit::Term)?;
        match current {
            CheckedTerm::Literal { .. } if mode.is_references() => {}
            CheckedTerm::Literal { type_id, .. } => {
                cost.event(SelectedTermVisit::Edge(SelectedTermEdge::Type, type_id))?
            }
            CheckedTerm::Reference { target } | CheckedTerm::StepRead { target, .. } => {
                cost.event(SelectedTermVisit::Edge(SelectedTermEdge::Reference, target))?
            }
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
                cost.event(SelectedTermVisit::Edge(SelectedTermEdge::Type, result_type))?;
                let Ok(read) = operation.read() else {
                    cost.event(SelectedTermVisit::Edge(SelectedTermEdge::Unsupported, at))?;
                    continue;
                };
                if let Some(member) = read.member {
                    let mut member_id = |id| {
                        cost.event(SelectedTermVisit::Edge(
                            SelectedTermEdge::OperationMember,
                            id,
                        ))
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
                cost.push(&mut pending, Pending::Children(arguments.iter()))?;
            }
            CheckedTerm::Aggregate { members, .. } => {
                cost.push(&mut pending, Pending::Children(members.iter()))?;
            }
            CheckedTerm::Binding { binder, value, .. } => {
                if let Some(binder) = binder {
                    cost.event(SelectedTermVisit::Edge(SelectedTermEdge::Reference, binder))?;
                }
                cost.push(&mut pending, Pending::Term(value))?;
            }
            CheckedTerm::DependencyReference { .. } if mode.is_references() => {}
            CheckedTerm::DependencyReference { package, node } => {
                cost.event(SelectedTermVisit::Edge(
                    SelectedTermEdge::Dependency(package),
                    node,
                ))?;
            }
            CheckedTerm::ModelCorrespondence { .. } if mode.is_references() => {}
            CheckedTerm::ModelCorrespondence { literal_types, .. } => {
                for type_id in literal_types {
                    cost.event(SelectedTermVisit::Edge(SelectedTermEdge::Type, type_id))?;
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
                    cost.event(SelectedTermVisit::Edge(SelectedTermEdge::Unsupported, at))?;
                }
            }
            CheckedTerm::NominalBody(body) => {
                if mode.is_references() {
                    cost.nominal(body)?;
                } else {
                    body.try_visit_reference_targets(&mut |id| {
                        cost.event(SelectedTermVisit::Edge(SelectedTermEdge::Reference, id))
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
    fn strict_reference_worklist_reserves_growth_and_stops_before_unreserved_callbacks() {
        use super::super::super::{NativeJoinBudget, ReadContext};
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
            let mut budget = NativeJoinBudget::new(0, limit);
            let mut calls = 0;
            let result = {
                let mut cx = ReadContext::over(&mut budget);
                cx.at_node(17, "refinement");
                term.visit_reference_targets_in(&mut cx, |_, _| {
                    calls += 1;
                    Ok(())
                })
            };
            assert_eq!(budget.visits(), 0);
            (result, budget, calls)
        };
        let (result, _, calls) = run(u64::MAX);
        result.unwrap();
        assert_eq!(calls, 2);
        let needed = (0..)
            .find(|&bound| run(bound).0.is_ok())
            .expect("some bound admits the walk");
        assert!(needed > 0, "the worklist holds live storage");
        let mut saw_callback = false;
        for bound in 0..needed {
            let (result, budget, calls) = run(bound);
            assert!(
                matches!(
                    result,
                    Err(crate::checked_package::common::ValidationFailure::Stopped(
                        filament_exact::Stop::Physical(
                            filament_exact::PhysicalStop::WorkspaceLimit { .. }
                        )
                    ))
                ),
                "bound {bound}"
            );
            assert_eq!(budget.denial_locus().unwrap().form, "refinement");
            assert!(budget.read_allocation_mark() <= bound);
            assert!(
                calls < 2,
                "unreserved growth cannot expose the final reference"
            );
            saw_callback |= calls == 1;
            let storage = budget.storage().clone();
            drop(budget);
            assert_eq!(storage.live(), 0);
        }
        assert!(saw_callback);
    }

    #[trace("FR-038-AC-511", "FR-038-AC-667", "FR-358-AC-13")]
    #[test]
    fn strict_reference_callback_denial_preserves_original_failure_and_reserved_prefix() {
        use super::super::super::{NativeJoinBudget, ReadContext};
        let id = CheckedNodeId {
            package: "read".into(),
            path: vec![],
            ordinal: 0,
        };
        let term = CheckedTerm::aggregate(vec![
            CheckedTerm::reference(id.clone()),
            CheckedTerm::reference(id),
        ]);
        let mut budget = NativeJoinBudget::new(0, u64::MAX);
        let mut cx = ReadContext::over(&mut budget);
        cx.at_node(19, "protocol");
        let mut calls = 0;
        let result = term.visit_reference_targets_in(&mut cx, |_, cx| {
            calls += 1;
            cx.charge(1, || {
                crate::checked_package::shared::JsonPointer::root().key("callback")
            })
        });
        assert_eq!(calls, 1);
        assert!(matches!(
            result,
            Err(crate::checked_package::common::ValidationFailure::Incomplete(ref incomplete))
                if incomplete.path.as_ref().is_some_and(|path| path.as_str() == "/callback")
        ));
        assert_eq!(budget.visit_denial().unwrap().visits, 1);
    }

    #[trace("FR-038-AC-667", "FR-360-AC-2", "FR-360-AC-3")]
    #[test]
    fn selected_mode_keeps_original_order_and_unsupported_precedence() {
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
                SelectedTermVisit::Term => "term",
                SelectedTermVisit::Edge(SelectedTermEdge::Type, _) => "type",
                SelectedTermVisit::Edge(SelectedTermEdge::Unsupported, id) => {
                    assert!(std::ptr::eq(id, &at));
                    "unsupported"
                }
                _ => panic!("the unsupported operation must precede argument traversal"),
            });
            Ok::<_, Infallible>(())
        })
        .unwrap();
        assert_eq!(events, ["term", "type", "unsupported"]);
    }
}
