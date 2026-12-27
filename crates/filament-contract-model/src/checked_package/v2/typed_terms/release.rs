// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

use std::mem;

use ix_trace_rs::implements;

use super::{CheckedTerm, RefinementStepArgument, RefinementStepTarget, StepIdentityKind};

impl Drop for CheckedTerm {
    #[implements("FR-349-AC-5")]
    fn drop(&mut self) {
        filament_walk::drop_children(self, take_children);
    }
}

/// Take a child out of a fixed slot without making a new allocation. The
/// inert replacement has no owned payload and is left in place on reentry.
fn take_child(child: &mut CheckedTerm, pending: &mut Vec<CheckedTerm>) {
    if !matches!(child, CheckedTerm::StepIdentityType { .. }) {
        pending.push(mem::replace(
            child,
            CheckedTerm::StepIdentityType {
                kind: StepIdentityKind::Message,
            },
        ));
    }
}

fn take_children(term: &mut CheckedTerm, pending: &mut Vec<CheckedTerm>) {
    match term {
        CheckedTerm::Application { arguments, .. }
        | CheckedTerm::Aggregate {
            members: arguments, ..
        }
        | CheckedTerm::ExtensionForm {
            clauses: arguments, ..
        } => pending.append(arguments),
        CheckedTerm::Binding { value, .. } => take_child(value, pending),
        CheckedTerm::OperationAnchorBody(body) => {
            for member in &mut body.members {
                take_child(member, pending);
            }
        }
        CheckedTerm::Refinement {
            objects,
            steps,
            histories,
            ..
        } => {
            for object in mem::take(objects) {
                pending.extend(object.fields.into_iter().map(|field| field.expression));
            }
            for step in mem::take(steps) {
                let arguments = match step.target {
                    RefinementStepTarget::Operation {
                        receiver,
                        arguments,
                        ..
                    } => {
                        pending.push(*receiver);
                        arguments
                    }
                    RefinementStepTarget::ProtocolStep { arguments, .. } => arguments,
                    RefinementStepTarget::Stutter | RefinementStepTarget::Any => continue,
                };
                pending.extend(arguments.into_iter().filter_map(|argument| match argument {
                    RefinementStepArgument::Term(term) => Some(*term),
                    RefinementStepArgument::Open(_) => None,
                }));
            }
            for history in mem::take(histories) {
                pending.push(history.initial);
                pending.extend(history.updates.into_iter().map(|update| update.expression));
            }
        }
        CheckedTerm::Literal { .. }
        | CheckedTerm::Reference { .. }
        | CheckedTerm::DependencyReference { .. }
        | CheckedTerm::Frame { .. }
        | CheckedTerm::AbstractionRelation { .. }
        | CheckedTerm::ModelCorrespondence { .. }
        | CheckedTerm::StepRead { .. }
        | CheckedTerm::StepIdentityType { .. }
        | CheckedTerm::ImplementationGuarantee { .. }
        | CheckedTerm::ComponentComposition { .. }
        | CheckedTerm::NominalBody(_) => {}
    }
}
