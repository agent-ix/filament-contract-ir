// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Checks the projected record identity against its retained path without constructing a copy.

use super::{
    binding, domain_kind_wire, named_value, occurrence_role_wire, operand_slot_for_id,
    operand_slot_for_term, read_operation_contract_join, record_views, CheckedNodePathSegment,
    CheckedOperandEntry, CheckedTerm, DomainKey, GraphIndex, RawSemanticNodeV2,
    RequirementExtentWire,
};
use ix_trace_rs::implements;

pub(super) struct PathCheck<'a> {
    path: &'a [CheckedNodePathSegment],
    pub position: usize,
    pub matches: bool,
}

impl<'a> PathCheck<'a> {
    pub(super) fn new(path: &'a [CheckedNodePathSegment]) -> Self {
        Self {
            path,
            position: 0,
            matches: true,
        }
    }

    fn next(&mut self) -> Option<&'a CheckedNodePathSegment> {
        let segment = self.path.get(self.position);
        self.position = self.position.saturating_add(1);
        segment
    }

    pub(super) fn name(&mut self, expected: &str) {
        self.matches &= matches!(self.next(), Some(CheckedNodePathSegment::Name(name)) if name.as_ref() == expected);
    }

    pub(super) fn number(&mut self, expected: u64) {
        self.matches &= matches!(self.next(), Some(CheckedNodePathSegment::Name(name)) if decimal_matches(name, expected));
    }

    pub(super) fn operand(&mut self, slot: u64, row: &[CheckedOperandEntry]) -> Option<()> {
        let expected = row.get(usize::try_from(slot).ok()?)?;
        let matches = match (self.next(), expected) {
            (Some(CheckedNodePathSegment::Index(actual)), CheckedOperandEntry::Node(expected)) => {
                actual == expected
            }
            (
                Some(CheckedNodePathSegment::Dependency { package, node }),
                CheckedOperandEntry::Dependency(expected),
            ) => package == &expected.package && node == &expected.node,
            _ => false,
        };
        self.matches &= matches;
        Some(())
    }

    pub(super) fn complete(&self) -> bool {
        self.matches && self.position == self.path.len()
    }
}

pub(super) fn decimal_matches(text: &str, expected: u64) -> bool {
    !text.is_empty()
        && (text.len() == 1 || !text.starts_with('0'))
        && text.bytes().all(|byte| byte.is_ascii_digit())
        && text.parse::<u64>() == Ok(expected)
}

#[implements("FR-358-AC-12", "FR-358-AC-13")]
#[allow(clippy::too_many_arguments)] // separate admitted graph tables and the retained path
pub(super) fn prefix<'a>(
    holder: usize,
    term: &CheckedTerm,
    record: &record_views::OperationRecord<'_>,
    nodes: &[RawSemanticNodeV2],
    operand_rows: &[Vec<CheckedOperandEntry>],
    index: &GraphIndex<'_>,
    evidence: &super::super::CheckedPackageEvidence,
    actual: &'a [CheckedNodePathSegment],
) -> Option<PathCheck<'a>> {
    let row = operand_rows.get(holder)?;
    let mut path = PathCheck::new(actual);
    path.name("claim");
    path.name("operation_contract");
    path.operand(
        operand_slot_for_term(binding(term, 0)?, row, nodes, index, evidence)?,
        row,
    )?;
    let (_, occurrence) = read_operation_contract_join(term)?;
    path.name(occurrence_role_wire(&occurrence.role));
    path.number(occurrence.ordinal);
    path.name("bound");
    path.operand(
        operand_slot_for_term(binding(term, 2)?, row, nodes, index, evidence)?,
        row,
    )?;
    path.name("invariant");
    path.name(if record.invariant { "true" } else { "false" });
    path.name("operation");
    if record.operation.is_some() {
        path.operand(
            operand_slot_for_term(binding(term, 4)?, row, nodes, index, evidence)?,
            row,
        )?;
    } else {
        path.name("none");
    }
    path.name("objects");
    path.number(u64::try_from(record.model_objects.len()).ok()?);
    let CheckedTerm::Aggregate { members, .. } = binding(term, 5)? else {
        return None;
    };
    if members.len() != record.model_objects.len() {
        return None;
    }
    for object in members {
        path.operand(
            operand_slot_for_term(object, row, nodes, index, evidence)?,
            row,
        )?;
    }
    path.name("populations");
    path.number(u64::try_from(record.populations.len()).ok()?);
    let CheckedTerm::Aggregate { members, .. } = binding(term, 6)? else {
        return None;
    };
    if members.len() != record.populations.len() {
        return None;
    }
    for (term, population) in members.iter().zip(record.populations.iter()) {
        let CheckedTerm::Aggregate { members, .. } = term else {
            return None;
        };
        path.name("population");
        path.operand(
            operand_slot_for_term(
                named_value(members.first()?, "member_type")?,
                row,
                nodes,
                index,
                evidence,
            )?,
            row,
        )?;
        path.number(population.ordinal);
        match population.maximum {
            Some(maximum) => path.number(maximum),
            None => path.name("none"),
        }
    }
    Some(path)
}

#[implements("FR-358-AC-12", "FR-358-AC-13")]
pub(super) fn identity_matches(
    holder: usize,
    term: &CheckedTerm,
    extent: &RequirementExtentWire,
    nodes: &[RawSemanticNodeV2],
    operand_rows: &[Vec<CheckedOperandEntry>],
    index: &GraphIndex<'_>,
    evidence: &super::super::CheckedPackageEvidence,
) -> Option<bool> {
    let record = record_views::operation_record(term)?;
    let mut path = prefix(
        holder,
        term,
        &record,
        nodes,
        operand_rows,
        index,
        evidence,
        &nodes.get(holder)?.node_id.path,
    )?;
    path.name("extent");
    match extent {
        RequirementExtentWire::Bounded => path.name("bounded"),
        RequirementExtentWire::Unbounded { domains } => {
            path.name("unbounded");
            path.number(u64::try_from(domains.len()).ok()?);
            let row = operand_rows.get(holder)?;
            for entry in domains {
                match &entry.domain {
                    DomainKey::Node {
                        node,
                        path: indices,
                    } => {
                        path.name("node");
                        path.operand(operand_slot_for_id(node, row, nodes, index, evidence)?, row)?;
                        path.number(u64::try_from(indices.len()).ok()?);
                        for &value in indices {
                            path.number(u64::from(value));
                        }
                    }
                    DomainKey::Population {
                        member_type,
                        ordinal,
                    } => {
                        path.name("population");
                        path.operand(
                            operand_slot_for_id(member_type, row, nodes, index, evidence)?,
                            row,
                        )?;
                        path.number(u64::from(*ordinal));
                    }
                }
                path.name(domain_kind_wire(entry.kind));
            }
        }
    }
    Some(path.complete())
}
