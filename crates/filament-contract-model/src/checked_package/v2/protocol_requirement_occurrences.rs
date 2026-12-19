// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Authored temporal bindings of protocol declarations (FSpec FR-464).

use super::graph_storage::GraphIndex;
use super::protocol_body::{binding_value, listed_targets};
use super::source_map::ValidatedSources;
use super::stage_storage::{self, Path, Refusal, Site};
use super::{
    CheckedNodeKind, CheckedPackageV2, CheckedTerm, PackageReadStage, ProtocolForm,
    RawCheckedPackageWireV2, TemporalClauseName, TemporalForm, WorkMeter,
};
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::{
    CheckedNodeId, CheckedOccurrence, CheckedOccurrenceRole, CheckedPackageRefusalCause as Cause,
    CheckedPackageRefusalCode as Code, CheckedProtocolRefusalDetail, CheckedSourceMapEntry,
    NodeComparisonEvent,
};
use filament_canonical::{Encode, Error, Sink, Writer};
use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::sync::Arc;

pub(super) const MEMBER: &str = "protocol_requirement_occurrences";

/// A checked producer's binding from one protocol occurrence to one authored
/// temporal claim occurrence. The strict reader validates its structural joins.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProtocolRequirementOccurrenceRow {
    /// Local protocol node reference.
    pub protocol: CheckedNodeId,
    /// Declaration occurrence that owns the requirement.
    pub protocol_occurrence: CheckedOccurrence,
    /// Local temporal clause node reference.
    pub required_temporal: CheckedNodeId,
    /// Exact claim occurrence selected by the requirement.
    pub temporal_occurrence: CheckedOccurrence,
    /// First authored mention of this occurrence in its protocol.
    pub requirement_position: u64,
    /// Original checker position among the package's temporal declarations.
    pub temporal_declaration_position: u64,
}

impl Encode for ProtocolRequirementOccurrenceRow {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        super::encode::encoded(writer, "protocol", &self.protocol)?;
        super::encode::member(writer, "protocol_occurrence", &self.protocol_occurrence)?;
        super::encode::encoded(writer, "required_temporal", &self.required_temporal)?;
        super::encode::member(writer, "temporal_occurrence", &self.temporal_occurrence)?;
        super::encode::member(writer, "requirement_position", &self.requirement_position)?;
        super::encode::member(
            writer,
            "temporal_declaration_position",
            &self.temporal_declaration_position,
        )?;
        writer.end_object()
    }
}

/// A package omitted the carrier needed to read exact authored bindings.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("unavailable_protocol_requirement_provenance")]
pub struct UnavailableProtocolRequirementProvenance;

/// One admitted authored binding and its exact package source records.
#[derive(Clone, Copy, Debug)]
pub struct CheckedProtocolRequirementOccurrence<'a> {
    /// Both occurrence keys and their recorded checker positions.
    pub row: &'a ProtocolRequirementOccurrenceRow,
    /// The source-map entry for the owning protocol declaration occurrence.
    pub protocol_source: &'a CheckedSourceMapEntry,
    /// The target claim occurrence's own source-map entry.
    pub temporal_source: &'a CheckedSourceMapEntry,
    /// The target's admitted checker name and declaration region.
    pub temporal_name: &'a TemporalClauseName,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct RowJoins {
    protocol_source: usize,
    temporal_source: usize,
    temporal_name: usize,
}

impl CheckedPackageV2 {
    /// Borrows the validated authored bindings in carrier order.
    ///
    /// If a legacy package omits the carrier, this returns typed provenance
    /// unavailability. Its structural activation relation remains readable.
    #[implements("FSpec-FR-464-AC-29", "FSpec-FR-464-AC-30")]
    pub fn protocol_requirement_occurrences(
        &self,
    ) -> Result<
        impl ExactSizeIterator<Item = CheckedProtocolRequirementOccurrence<'_>>,
        UnavailableProtocolRequirementProvenance,
    > {
        let rows = self
            .wire
            .protocol_requirement_occurrences
            .as_deref()
            .ok_or(UnavailableProtocolRequirementProvenance)?;
        let names = self.temporal_clause_names().unwrap_or_default();
        Ok(rows
            .iter()
            .zip(self.protocol_requirement_joins.iter())
            .map(|(row, joined)| CheckedProtocolRequirementOccurrence {
                row,
                protocol_source: &self.wire.source_map[joined.protocol_source],
                temporal_source: &self.wire.source_map[joined.temporal_source],
                temporal_name: &names[joined.temporal_name],
            }))
    }
}

// All keys record already-resolved local graph positions. The same target
// key is shared across protocols even if they have different source regions.
type Owner = (usize, u64);
type Target = (usize, u64);

struct Admission<'a, 'w> {
    wire: &'a RawCheckedPackageWireV2,
    kinds: &'a [CheckedNodeKind],
    terms: &'a [CheckedTerm],
    graph: &'a GraphIndex<'w>,
    structural: &'a [Arc<CheckedNodeId>],
    sources: &'a ValidatedSources<'w>,
}

fn root() -> Path<'static> {
    Path::root().key(MEMBER)
}

fn site(position: usize, at: Path<'static>) -> Site<'static> {
    Site::new(PackageReadStage::Retained, position, MEMBER, at)
}

fn fail(
    meter: &mut WorkMeter<'_>,
    site: &Site<'_>,
    at: Path<'_>,
    code: Code,
    cause: Cause,
) -> ValidationFailure {
    stage_storage::refuse(meter, site, Refusal::new(code, at).because(cause))
}

fn invalid(meter: &mut WorkMeter<'_>, site: &Site<'_>, at: Path<'_>) -> ValidationFailure {
    fail(meter, site, at, Code::InvalidPackage, Cause::InvalidValue)
}

fn conflict(meter: &mut WorkMeter<'_>, site: &Site<'_>, at: Path<'_>) -> ValidationFailure {
    fail(
        meter,
        site,
        at,
        Code::InvalidPackage,
        Cause::ConflictingDefinition,
    )
}

fn lookup(
    meter: &mut WorkMeter<'_>,
    graph: &GraphIndex<'_>,
    site: &Site<'_>,
    key: &CheckedNodeId,
) -> Result<Option<usize>, ValidationFailure> {
    stage_storage::work(meter, site, 1)?;
    graph.find_using(key, |_, left, right| compare_ids(left, right, site, meter))
}

fn compare_ids(
    left: &CheckedNodeId,
    right: &CheckedNodeId,
    site: &Site<'_>,
    meter: &mut WorkMeter<'_>,
) -> Result<Ordering, ValidationFailure> {
    stage_storage::work(meter, site, 1)?;
    left.cmp_metered(right, &mut |event| match event {
        NodeComparisonEvent::Reserve(bytes) => stage_storage::reserve(meter, site, bytes),
        NodeComparisonEvent::Step => {
            meter.budget_mut().bounds().poll().map_err(ValidationFailure::Stopped)
        }
    })
}

impl Admission<'_, '_> {
    fn form(
        &self,
        key: &CheckedNodeId,
        kind: CheckedNodeKind,
        member: &'static str,
        index: usize,
        meter: &mut WorkMeter<'_>,
    ) -> Result<usize, ValidationFailure> {
        let at = root().index(index).key(member);
        let site = site(index, at);
        let Some(position) = lookup(meter, self.graph, &site, key)? else {
            return Err(invalid(meter, &site, at));
        };
        if self.wire.semantic_graph.nodes[position]
            .node_id
            .package
            .as_ref()
            != self.wire.name.as_ref()
        {
            return Err(invalid(meter, &site, at));
        }
        if self.kinds[position] != kind {
            return Err(fail(
                meter,
                &site,
                at,
                Code::IllTyped,
                Cause::OperatorIneligible,
            ));
        }
        Ok(position)
    }

    fn requirements(&self, owner: usize) -> impl Iterator<Item = &CheckedNodeId> {
        let CheckedTerm::Application { arguments, .. } = &self.terms[owner] else {
            unreachable!("admitted protocol node has an application body");
        };
        let requirements = binding_value(arguments, "requirements")
            .expect("admitted protocol node has a requirements set");
        listed_targets(requirements)
    }

    fn source_entry(
        &self,
        position: usize,
        occurrence: &CheckedOccurrence,
        role: CheckedOccurrenceRole,
        site: &Site<'_>,
        meter: &mut WorkMeter<'_>,
    ) -> Result<Option<usize>, ValidationFailure> {
        stage_storage::work(meter, site, 1)?;
        if occurrence.role != role {
            return Ok(None);
        }
        let key = &self.wire.semantic_graph.nodes[position].node_id;
        // The source-map admission already proved the occurrence census and
        // joined each entry's regions to the locked source set.
        self.sources.find_using(|(id, held_role, ordinal), _| {
            Ok(compare_ids(id, key, site, meter)?
                .then_with(|| held_role.cmp(&role))
                .then_with(|| ordinal.cmp(&occurrence.ordinal)))
        })
    }

    fn temporal_name(
        &self,
        target: Target,
        site: &Site<'_>,
        meter: &mut WorkMeter<'_>,
    ) -> Result<Option<usize>, ValidationFailure> {
        let names = self
            .wire
            .temporal_clause_names
            .as_deref()
            .unwrap_or_default();
        let mut low = 0;
        let mut high = names.len();
        while low < high {
            let mid = low + (high - low) / 2;
            stage_storage::work(meter, site, 1)?;
            let name = &names[mid];
            let position = lookup(meter, self.graph, site, &name.declaration)?
                .expect("admitted local temporal name");
            match self
                .node_order(position, target.0, site, meter)?
                .then(name.occurrence.cmp(&target.1))
            {
                Ordering::Less => low = mid + 1,
                Ordering::Greater => high = mid,
                // Temporal-name admission already joined this declaration
                // region to the same exact claim occurrence's source entry.
                Ordering::Equal => return Ok(Some(mid)),
            }
        }
        Ok(None)
    }

    fn join(
        &self,
        row: &ProtocolRequirementOccurrenceRow,
        index: usize,
        meter: &mut WorkMeter<'_>,
    ) -> Result<(Owner, Target, RowJoins), ValidationFailure> {
        let at = root().index(index);
        let owner = self.form(
            &row.protocol,
            CheckedNodeKind::Protocol(ProtocolForm::ProtocolClause),
            "protocol",
            index,
            meter,
        )?;
        let owner_at = at.key("protocol_occurrence");
        let owner_site = site(index, owner_at);
        let Some(protocol_source) = self.source_entry(
            owner,
            &row.protocol_occurrence,
            CheckedOccurrenceRole::Declaration,
            &owner_site,
            meter,
        )?
        else {
            return Err(invalid(meter, &owner_site, owner_at));
        };
        let target = self.form(
            &row.required_temporal,
            CheckedNodeKind::Temporal(TemporalForm::TemporalClause),
            "required_temporal",
            index,
            meter,
        )?;
        let target_at = at.key("required_temporal");
        let target_site = site(index, target_at);
        let mut member = false;
        for key in self.requirements(owner) {
            if lookup(meter, self.graph, &target_site, key)? == Some(target) {
                member = true;
                break;
            }
        }
        if !member {
            return Err(invalid(meter, &target_site, target_at));
        }
        let occurrence_at = at.key("temporal_occurrence");
        let occurrence_site = site(index, occurrence_at);
        let Some(temporal_source) = self.source_entry(
            target,
            &row.temporal_occurrence,
            CheckedOccurrenceRole::Claim,
            &occurrence_site,
            meter,
        )?
        else {
            return Err(invalid(meter, &occurrence_site, occurrence_at));
        };
        let target = (target, row.temporal_occurrence.ordinal);
        let Some(temporal_name) = self.temporal_name(target, &occurrence_site, meter)? else {
            return Err(invalid(meter, &occurrence_site, occurrence_at));
        };
        Ok((
            (owner, row.protocol_occurrence.ordinal),
            target,
            RowJoins {
                protocol_source,
                temporal_source,
                temporal_name,
            },
        ))
    }

    fn owner_order(
        &self,
        left: Owner,
        right: Owner,
        site: &Site<'_>,
        meter: &mut WorkMeter<'_>,
    ) -> Result<Ordering, ValidationFailure> {
        Ok(self
            .node_order(left.0, right.0, site, meter)?
            .then(left.1.cmp(&right.1)))
    }

    fn node_order(
        &self,
        left: usize,
        right: usize,
        site: &Site<'_>,
        meter: &mut WorkMeter<'_>,
    ) -> Result<Ordering, ValidationFailure> {
        match (self.graph.rank_at(left), self.graph.rank_at(right)) {
            (Some(left), Some(right)) => {
                stage_storage::work(meter, site, 1)?;
                Ok(left.cmp(&right))
            }
            _ => compare_ids(&self.structural[left], &self.structural[right], site, meter),
        }
    }

    fn coverage(
        &self,
        covered: &[((Owner, Target), ())],
        meter: &mut WorkMeter<'_>,
    ) -> Result<(), ValidationFailure> {
        let storage = site(0, root());
        let mut owners = stage_storage::vec(meter, &storage, self.kinds.len())?;
        for (position, kind) in self.kinds.iter().enumerate() {
            stage_storage::work(meter, &storage, 1)?;
            if *kind == CheckedNodeKind::Protocol(ProtocolForm::ProtocolClause)
                && self.wire.semantic_graph.nodes[position]
                    .node_id
                    .package
                    .as_ref()
                    == self.wire.name.as_ref()
            {
                let mut low = 0;
                let mut high = owners.len();
                while low < high {
                    let mid = low + (high - low) / 2;
                    if self.node_order(owners[mid], position, &storage, meter)? == Ordering::Less {
                        low = mid + 1;
                    } else {
                        high = mid;
                    }
                }
                stage_storage::work(meter, &storage, super::count(owners.len() - low))?;
                owners.insert(low, position);
            }
        }
        for position in owners {
            let site = site(position, root());
            let node = &self.wire.semantic_graph.nodes[position];
            let occurrences = self.sources.at_or_after_using(|(id, role, _), _| {
                Ok(compare_ids(id, &node.node_id, &site, meter)?
                    .then_with(|| role.cmp(&CheckedOccurrenceRole::Declaration)))
            })?;
            for &((id, role, ordinal), _) in occurrences {
                stage_storage::work(meter, &site, 1)?;
                if *role != CheckedOccurrenceRole::Declaration
                    || compare_ids(id, &node.node_id, &site, meter)? != Ordering::Equal
                {
                    break;
                }
                let owner = (position, ordinal);
                for target in self.requirements(position) {
                    // Protocol admission proved that every requirement is local.
                    let target_position = lookup(meter, self.graph, &site, target)?
                        .expect("admitted local protocol requirement");
                    let prefix = (owner, target_position);
                    stage_storage::work(meter, &site, comparison_work(covered.len()))?;
                    let bound =
                        covered.partition_point(|&((held, (node, _)), ())| (held, node) < prefix);
                    if covered
                        .get(bound)
                        .is_none_or(|&((held, (node, _)), ())| (held, node) != prefix)
                    {
                        return Err(uncovered(meter, position, &node.node_id, ordinal, target));
                    }
                }
            }
        }
        Ok(())
    }
}

// A sorted vector of integer keys reserves its storage once under the caller's
// budget. Charge comparisons and any shifted records before their use.
fn comparison_work(len: usize) -> u64 {
    u64::from(usize::BITS - len.leading_zeros()).saturating_add(1)
}

fn find<K: Ord, V>(
    entries: &[(K, V)],
    key: &K,
    site: &Site<'_>,
    meter: &mut WorkMeter<'_>,
) -> Result<Result<usize, usize>, ValidationFailure> {
    stage_storage::work(meter, site, comparison_work(entries.len()))?;
    Ok(entries.binary_search_by(|(held, _)| held.cmp(key)))
}

fn insert<K, V>(
    entries: &mut Vec<(K, V)>,
    position: usize,
    entry: (K, V),
    site: &Site<'_>,
    meter: &mut WorkMeter<'_>,
) -> Result<(), ValidationFailure> {
    stage_storage::work(meter, site, super::count(entries.len() - position))?;
    entries.insert(position, entry);
    Ok(())
}

/// Validates the carrier between type invariants and correlation admission.
#[implements("FSpec-FR-464-AC-29", "FSpec-FR-464-AC-30")]
pub(super) fn admit(
    wire: &RawCheckedPackageWireV2,
    kinds: &[CheckedNodeKind],
    terms: &[CheckedTerm],
    graph: &GraphIndex<'_>,
    structural: &[Arc<CheckedNodeId>],
    sources: &ValidatedSources<'_>,
    meter: &mut WorkMeter<'_>,
) -> Result<Vec<RowJoins>, ValidationFailure> {
    let Some(rows) = wire.protocol_requirement_occurrences.as_deref() else {
        return Ok(Vec::new());
    };
    let admission = Admission {
        wire,
        kinds,
        terms,
        graph,
        structural,
        sources,
    };
    let storage = site(0, root());
    let mut seen_rows = stage_storage::vec(meter, &storage, rows.len())?;
    let mut seen_targets = stage_storage::vec(meter, &storage, rows.len())?;
    let mut by_target: Vec<(Target, u64)> = stage_storage::vec(meter, &storage, rows.len())?;
    let mut by_position: Vec<(u64, Target)> = stage_storage::vec(meter, &storage, rows.len())?;
    let mut joins = stage_storage::vec(meter, &storage, rows.len())?;
    let mut previous: Option<(Owner, u64)> = None;
    for (index, row) in rows.iter().enumerate() {
        let at = root().index(index);
        let row_site = site(index, at);
        stage_storage::work(meter, &row_site, 1)?;
        let (owner, target, joined) = admission.join(row, index, meter)?;
        let key = (owner, row.requirement_position);
        let target_key = (owner, target);
        let Err(next_row) = find(&seen_rows, &key, &row_site, meter)? else {
            return Err(conflict(meter, &row_site, at));
        };
        let Err(next_target) = find(&seen_targets, &target_key, &row_site, meter)? else {
            return Err(conflict(meter, &row_site, at));
        };
        let position = row.temporal_declaration_position;
        let position_at = at.key("temporal_declaration_position");
        let position_site = site(index, position_at);
        let target_slot = find(&by_target, &target, &position_site, meter)?;
        if let Ok(slot) = target_slot {
            if by_target[slot].1 != position {
                return Err(conflict(meter, &position_site, position_at));
            }
        }
        let position_slot = find(&by_position, &position, &position_site, meter)?;
        if let Ok(slot) = position_slot {
            if by_position[slot].1 != target {
                return Err(conflict(meter, &position_site, position_at));
            }
        }
        if let Some((prior, prior_position)) = previous {
            if admission
                .owner_order(prior, owner, &row_site, meter)?
                .then(prior_position.cmp(&key.1))
                == Ordering::Greater
            {
                return Err(invalid(meter, &row_site, at));
            }
        }
        insert(&mut seen_rows, next_row, (key, ()), &row_site, meter)?;
        insert(
            &mut seen_targets,
            next_target,
            (target_key, ()),
            &row_site,
            meter,
        )?;
        if let Err(slot) = target_slot {
            insert(
                &mut by_target,
                slot,
                (target, position),
                &position_site,
                meter,
            )?;
        }
        if let Err(slot) = position_slot {
            insert(
                &mut by_position,
                slot,
                (position, target),
                &position_site,
                meter,
            )?;
        }
        previous = Some(key);
        joins.push(joined);
    }
    admission.coverage(&seen_targets, meter)?;
    Ok(joins)
}

fn uncovered(
    meter: &mut WorkMeter<'_>,
    position: usize,
    protocol: &CheckedNodeId,
    ordinal: u64,
    target: &CheckedNodeId,
) -> ValidationFailure {
    let bytes = std::mem::size_of::<CheckedProtocolRefusalDetail>()
        .saturating_add(stage_storage::node_id_clone_bytes(protocol))
        .saturating_add(stage_storage::node_id_clone_bytes(target));
    let mut failure = stage_storage::refuse(
        meter,
        &site(position, root()),
        Refusal::new(Code::InvalidPackage, root())
            .because(Cause::InvalidValue)
            .at_node(protocol)
            .with_extra(bytes),
    );
    if let ValidationFailure::Refused(ref mut refusal) = failure {
        refusal.building_mut().protocol_detail = Some(Box::new(
            CheckedProtocolRefusalDetail::RequirementCoverage {
                protocol: protocol.clone(),
                occurrence: CheckedOccurrence {
                    role: CheckedOccurrenceRole::Declaration,
                    ordinal,
                },
                required_temporal: target.clone(),
            },
        ));
    }
    failure
}
