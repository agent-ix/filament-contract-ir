// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Borrowed validation projections; owned public records are built only by the view accessor.

use super::{
    binding, boolean, integer, named_value, path_condition_members, record_terminal_frame,
    CheckedNodeId, CheckedTerm, PathConditionFrameId,
};
use ix_trace_rs::implements;

#[derive(Clone, Copy)]
pub(super) struct References<'a>(&'a [CheckedTerm]);

impl<'a> References<'a> {
    fn read(term: &'a CheckedTerm) -> Option<Self> {
        let CheckedTerm::Aggregate { members, .. } = term else {
            return None;
        };
        members
            .iter()
            .all(|term| reference_ref(term).is_some())
            .then_some(Self(members))
    }

    pub(super) fn len(self) -> usize {
        self.0.len()
    }

    pub(super) fn iter(self) -> impl Iterator<Item = &'a CheckedNodeId> {
        self.0.iter().filter_map(reference_ref)
    }

    pub(super) fn contains(self, id: &CheckedNodeId) -> bool {
        self.iter().any(|candidate| candidate == id)
    }
}

pub(super) struct ValueRecord<'a> {
    pub owner: &'a CheckedNodeId,
    pub application: &'a CheckedNodeId,
    pub occurrence: u64,
    pub result_bound: &'a CheckedNodeId,
    pub conversion: Option<(&'a CheckedNodeId, u64)>,
    pub path_condition_frame: Option<PathConditionFrameId>,
    pub extent_roots: References<'a>,
    pub objects: References<'a>,
}

#[implements("FR-358-AC-12", "FR-358-AC-13")]
pub(super) fn value_record(term: &CheckedTerm) -> Option<ValueRecord<'_>> {
    let owner = reference_ref(binding(term, 0)?)?;
    let application = reference_ref(binding(term, 1)?)?;
    let occurrence = integer(binding(term, 2)?)?;
    let result_bound = reference_ref(binding(term, 3)?)?;
    let conversion = match binding(term, 4)? {
        CheckedTerm::Aggregate { members, .. } if members.is_empty() => None,
        CheckedTerm::Aggregate { members, .. } if members.len() == 2 => Some((
            reference_ref(named_value(&members[0], "narrow")?)?,
            integer(named_value(&members[1], "occurrence")?)?,
        )),
        _ => return None,
    };
    let path_condition_frame = match path_condition_members(term)? {
        [] => None,
        [_] => Some(record_terminal_frame(term)?),
        _ => return None,
    };
    Some(ValueRecord {
        owner,
        application,
        occurrence,
        result_bound,
        conversion,
        path_condition_frame,
        extent_roots: References::read(binding(term, 6)?)?,
        objects: References::read(binding(term, 7)?)?,
    })
}

pub(super) struct Population<'a> {
    pub member_type: &'a CheckedNodeId,
    pub ordinal: u64,
    pub maximum: Option<u64>,
}

fn population(term: &CheckedTerm) -> Option<Population<'_>> {
    let CheckedTerm::Aggregate { members, .. } = term else {
        return None;
    };
    const NAMES: [&str; 3] = ["member_type", "ordinal", "maximum"];
    if members.len() != NAMES.len() || !members.iter().zip(NAMES).all(|(member, expected)| {
        matches!(member, CheckedTerm::Binding { name, .. }
            if matches!(name.kind(), super::super::CheckedBindingNameKind::Other(actual) if actual == expected))
    }) { return None; }
    let member_type = reference_ref(named_value(members.first()?, "member_type")?)?;
    let ordinal = integer(named_value(members.get(1)?, "ordinal")?)?;
    let maximum = match named_value(members.get(2)?, "maximum")? {
        CheckedTerm::Aggregate { members, .. } if members.is_empty() => None,
        term => Some(integer(term)?),
    };
    Some(Population {
        member_type,
        ordinal,
        maximum,
    })
}

#[derive(Clone, Copy)]
pub(super) struct Populations<'a>(&'a [CheckedTerm]);

impl<'a> Populations<'a> {
    fn read(term: &'a CheckedTerm) -> Option<Self> {
        let CheckedTerm::Aggregate { members, .. } = term else {
            return None;
        };
        members
            .iter()
            .all(|term| population(term).is_some())
            .then_some(Self(members))
    }

    pub(super) fn len(self) -> usize {
        self.0.len()
    }

    pub(super) fn iter(self) -> impl Iterator<Item = Population<'a>> {
        self.0.iter().filter_map(population)
    }
}

pub(super) struct OperationRecord<'a> {
    pub result_bound: &'a CheckedNodeId,
    pub invariant: bool,
    pub operation: Option<&'a CheckedNodeId>,
    pub model_objects: References<'a>,
    pub populations: Populations<'a>,
}

#[implements("FR-358-AC-12", "FR-358-AC-13")]
pub(super) fn operation_record(term: &CheckedTerm) -> Option<OperationRecord<'_>> {
    let result_bound = reference_ref(binding(term, 2)?)?;
    let invariant = boolean(binding(term, 3)?)?;
    let operation = match binding(term, 4)? {
        CheckedTerm::Aggregate { members, .. } if members.is_empty() => None,
        term => Some(reference_ref(term)?),
    };
    Some(OperationRecord {
        result_bound,
        invariant,
        operation,
        model_objects: References::read(binding(term, 5)?)?,
        populations: Populations::read(binding(term, 6)?)?,
    })
}

#[implements("FR-358-AC-12", "FR-358-AC-13")]
pub(super) fn reference_ref(term: &CheckedTerm) -> Option<&CheckedNodeId> {
    match term {
        CheckedTerm::Reference { target } => Some(target),
        CheckedTerm::DependencyReference { node, .. } => Some(node),
        _ => None,
    }
}
