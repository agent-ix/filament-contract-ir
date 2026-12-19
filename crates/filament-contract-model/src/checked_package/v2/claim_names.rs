// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Declared names of state-clause, refinement and non-temporal claim
//! declarations.

use super::declaration_region::SourceEntries;
use super::graph_storage::GraphIndex;
use super::stage_storage::{self, Path, Refusal, Site};
use super::temporal_clause_names::TemporalClauseName;
use super::{
    identity::is_identifier, structural::typed_admitted_reference, CheckedNodeId, CheckedNodeKind,
    CheckedOccurrence, CheckedOccurrenceRole, CheckedTerm, ClaimForm, CorrespondenceForm,
    RawSemanticNodeV2, RelationForm, StateForm, TemporalForm, WorkMeter,
};
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::{
    CheckedPackageRefusalCause as Cause, CheckedPackageRefusalCode as Code, CheckedSourceRef,
};
use filament_canonical::{Encode, Error, Sink, Writer};
use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};

/// One declared name of a state-clause, refinement or claim declaration.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimNameRow {
    /// Local structural identity of the claim-bearing node.
    pub declaration: CheckedNodeId,
    /// The `declaration` or `claim` occurrence this row names.
    pub occurrence: CheckedOccurrence,
    /// Exact source identifier, independent of the node identity.
    pub name: Box<str>,
    /// Alias-free package-local path whose last segment is `name`.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub qualified_name: Vec<Box<str>>,
    /// The whole source declaration that introduced the occurrence, under the
    /// source of the occurrence's `source_map` region and containing it.
    pub declaration_region: crate::checked_package::shared::CheckedSourceRegion,
    /// For a `claim`/`hyperproperty` node's row, the `lock.sources` entry of
    /// the source unit that declares the hyper clause (FR-322 "Hyper clause
    /// source unit"); absent on every other row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_unit: Option<CheckedSourceRef>,
}

impl Encode for ClaimNameRow {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        super::encode::encoded(writer, "declaration", &self.declaration)?;
        super::encode::member(writer, "occurrence", &self.occurrence)?;
        super::encode::member(writer, "name", self.name.as_ref())?;
        writer.name("qualified_name")?;
        writer.begin_array()?;
        for segment in &self.qualified_name {
            writer.string(segment)?;
        }
        writer.end_array()?;
        super::encode::member(writer, "declaration_region", &self.declaration_region)?;
        if let Some(source_unit) = &self.source_unit {
            super::encode::member(writer, "source_unit", source_unit)?;
        }
        writer.end_object()
    }
}

fn root() -> Path<'static> {
    Path::root().key("claim_names")
}

fn site(index: usize, path: Path<'_>) -> Site<'_> {
    Site::new(super::PackageReadStage::Graph, index, "claim_names", path)
}

fn is_claim_bearing(kind: CheckedNodeKind) -> bool {
    matches!(
        kind,
        CheckedNodeKind::State(StateForm::StateClause)
            | CheckedNodeKind::Relation(RelationForm::Refinement)
            | CheckedNodeKind::Correspondence(CorrespondenceForm::ComponentComposition)
            | CheckedNodeKind::Claim(
                ClaimForm::VerificationClaim
                    | ClaimForm::AnalysisClaim
                    | ClaimForm::Hyperproperty
                    | ClaimForm::SynthesisRequest
                    | ClaimForm::ProbabilisticClaim
                    | ClaimForm::StateGraph
                    | ClaimForm::StepRelation
                    | ClaimForm::Schedulability
            )
    )
}

#[implements("FSpec-FR-341-AC-25")]
fn is_imported_clause(term: Option<&CheckedTerm>) -> bool {
    term.and_then(super::structural::typed_clause_body)
        .is_some_and(|body| body.imported_position.is_some())
}

fn is_named_role(role: &CheckedOccurrenceRole) -> bool {
    matches!(
        role,
        CheckedOccurrenceRole::Declaration | CheckedOccurrenceRole::Claim
    )
}

fn refuse_row(
    code: Code,
    cause: Cause,
    at: Path<'_>,
    declaration: &CheckedNodeId,
    index: usize,
    meter: &mut WorkMeter,
) -> ValidationFailure {
    stage_storage::refuse(
        meter,
        &site(index, at),
        Refusal::new(code, at).because(cause).at_node(declaration),
    )
}

fn invalid(
    at: Path<'_>,
    declaration: &CheckedNodeId,
    index: usize,
    meter: &mut WorkMeter,
) -> ValidationFailure {
    refuse_row(
        Code::InvalidPackage,
        Cause::InvalidValue,
        at,
        declaration,
        index,
        meter,
    )
}

fn malformed(index: usize, at: Path<'_>, meter: &mut WorkMeter) -> ValidationFailure {
    stage_storage::refuse(
        meter,
        &site(index, at),
        Refusal::new(Code::MalformedWire, at),
    )
}

#[allow(clippy::too_many_arguments)]
#[implements("FR-038-AC-662")]
#[implements("FSpec-FR-341-AC-25")]
pub(super) fn validate(
    rows: Option<&[ClaimNameRow]>,
    temporal: Option<&[TemporalClauseName]>,
    nodes: &[RawSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    terms: &[Option<CheckedTerm>],
    sources: &SourceEntries<'_>,
    lock: &super::CheckedPackageLockV2,
    index: &GraphIndex<'_>,
    structural_keys: &[std::sync::Arc<CheckedNodeId>],
    meter: &mut WorkMeter,
) -> Result<stage_storage::ScratchVec<bool>, ValidationFailure> {
    let all = rows.unwrap_or_default();
    let capacity = all.len();
    let mut seen: stage_storage::ScratchVec<(&CheckedNodeId, &CheckedOccurrence)> = stage_storage::ScratchVec::default();
    let mut names: stage_storage::ScratchVec<(&[Box<str>], usize)> = stage_storage::ScratchVec::default();
    // A declaration is told by its `declaration_region`; `declarations` holds
    // the first row of each one, and `row_declaration` and `row_name` the first
    // row of the declaration and of the qualified name each visited row carries.
    let mut declarations: stage_storage::ScratchVec<(DeclarationKey<'_>, usize)> = stage_storage::ScratchVec::default();
    let mut row_declaration: stage_storage::ScratchVec<usize> = stage_storage::ScratchVec::default();
    let mut row_name: stage_storage::ScratchVec<usize> = stage_storage::ScratchVec::default();
    let mut row_node: stage_storage::ScratchVec<usize> = stage_storage::ScratchVec::default();
    let mut previous: Option<(super::graph_storage::ResolvedKey<'_>, &CheckedOccurrence)> = None;
    // The closed schema is checked across every row before the reader visits
    // any row, so a malformed later row wins over a dangling earlier one.
    // Each row costs one validation visit here.
    for (row_index, row) in rows.unwrap_or_default().iter().enumerate() {
        let at = root().index(row_index);
        stage_storage::work(meter, &site(row_index, at), 1)?;
        if !is_identifier(&row.name) {
            return Err(malformed(row_index, at.key("name"), meter));
        }
        if row.qualified_name.is_empty() || !row.qualified_name.iter().all(|s| is_identifier(s)) {
            return Err(malformed(row_index, at.key("qualified_name"), meter));
        }
        if !is_named_role(&row.occurrence.role) {
            return Err(malformed(
                row_index,
                at.key("occurrence").key("role"),
                meter,
            ));
        }
    }
    for (row_index, row) in all.iter().enumerate() {
        let at = root().index(row_index);
        let Some(&position) = index.get(&row.declaration).filter(|&&position| {
            is_claim_bearing(kinds[position])
                && !is_imported_clause(terms.get(position).and_then(Option::as_ref))
        }) else {
            return Err(invalid(
                at.key("declaration"),
                &row.declaration,
                row_index,
                meter,
            ));
        };
        let mut owned = false;
        for occurrence in &nodes[position].occurrences {
            stage_storage::work(meter, &site(row_index, at.key("occurrence")), 1)?;
            if occurrence == &row.occurrence {
                owned = true;
                break;
            }
        }
        if !owned {
            return Err(invalid(
                at.key("occurrence"),
                &row.declaration,
                row_index,
                meter,
            ));
        }
        // FSpec FR-322 "Composition declaration names": a composition is
        // named by its one `declaration` occurrence at ordinal 0, whose single
        // region is the whole declaration, so the row's region equals it.
        let composition = kinds[position]
            == CheckedNodeKind::Correspondence(CorrespondenceForm::ComponentComposition);
        if composition
            && (row.occurrence.role != CheckedOccurrenceRole::Declaration
                || row.occurrence.ordinal != 0)
        {
            return Err(invalid(
                at.key("occurrence"),
                &row.declaration,
                row_index,
                meter,
            ));
        }
        let region_site = site(row_index, at.key("declaration_region"));
        let region_agrees = if composition {
            sources.is_exactly(
                &row.declaration_region,
                &row.declaration,
                &row.occurrence.role,
                row.occurrence.ordinal,
                &region_site,
                meter,
            )?
        } else {
            sources.covers(
                &row.declaration_region,
                &row.declaration,
                &row.occurrence.role,
                row.occurrence.ordinal,
                &region_site,
                meter,
            )?
        };
        if !region_agrees {
            return Err(invalid(
                at.key("declaration_region"),
                &row.declaration,
                row_index,
                meter,
            ));
        }
        if row.qualified_name.last() != Some(&row.name) {
            return Err(invalid(
                at.key("qualified_name"),
                &row.declaration,
                row_index,
                meter,
            ));
        }
        if composition {
            // The row repeats the node's declared path, which is also the
            // path of its structural identity.
            let declared = nodes[position]
                .declaration
                .as_ref()
                .map(|declaration| declaration.qualified_name.as_slice());
            stage_storage::work(meter, &site(row_index, at.key("qualified_name")), 1)?;
            if declared != Some(row.qualified_name.as_slice()) {
                return Err(invalid(
                    at.key("qualified_name"),
                    &row.declaration,
                    row_index,
                    meter,
                ));
            }
        }
        if kinds[position] == CheckedNodeKind::Relation(RelationForm::Refinement) {
            // A body the typed decode refused is reported by the refinement
            // step that owns it, not by this row.
            if let Some(CheckedTerm::Refinement { name, .. }) = terms[position].as_ref() {
                if name != &row.name {
                    return Err(invalid(at.key("name"), &row.declaration, row_index, meter));
                }
            }
        }
        // FR-322 "Hyper clause source unit": a hyper row names a locked source
        // unit, no other row names one, and every row of one node names the
        // same unit. These run after the occurrence join and before the
        // repeated-key check.
        let hyper = kinds[position] == CheckedNodeKind::Claim(ClaimForm::Hyperproperty);
        match (&row.source_unit, hyper) {
            (Some(unit), true) => {
                let mut locked = false;
                for source in &lock.sources {
                    stage_storage::work(meter, &site(row_index, at.key("source_unit")), 1)?;
                    if source == unit {
                        locked = true;
                        break;
                    }
                }
                if !locked {
                    return Err(invalid(
                        at.key("source_unit"),
                        &row.declaration,
                        row_index,
                        meter,
                    ));
                }
            }
            (None, false) => {}
            _ => {
                return Err(refuse_row(
                    Code::InvalidPackage,
                    Cause::TimedNodeReference,
                    at,
                    &row.declaration,
                    row_index,
                    meter,
                ));
            }
        }
        if hyper {
            // Rows of one node are adjacent in the node's order, so the node's
            // first row is the last earlier row of the node.
            let mut first = None;
            for earlier in (0..row_index).rev() {
                stage_storage::work(meter, &site(row_index, at), 1)?;
                if all[earlier].declaration != row.declaration {
                    break;
                }
                first = Some(&all[earlier].source_unit);
            }
            if first.is_some_and(|unit| unit != &row.source_unit) {
                return Err(refuse_row(
                    Code::InvalidPackage,
                    Cause::TimedNodeReference,
                    at,
                    &row.declaration,
                    row_index,
                    meter,
                ));
            }
        }
        let key = (&row.declaration, &row.occurrence);
        match seen.binary_search(&key) {
            Ok(_) => {
                return Err(refuse_row(
                    Code::InvalidPackage,
                    Cause::ConflictingDefinition,
                    at,
                    &row.declaration,
                    row_index,
                    meter,
                ));
            }
            Err(position) => {
                if seen.is_empty() {
                    seen = stage_storage::scratch_vec(meter, &site(row_index, at), capacity)?;
                }
                seen.insert(position, key);
            }
        }
        let ordered = (
            index.resolved_at(position, structural_keys),
            &row.occurrence,
        );
        if previous
            .as_ref()
            .is_some_and(|previous| previous > &ordered)
        {
            return Err(invalid(at, &row.declaration, row_index, meter));
        }
        previous = Some(ordered);
        // One declaration has one name: a row of a declaration already seen
        // repeats its name and path.
        let key = declaration_key(row);
        let first_of_declaration = match declarations.binary_search_by(|(held, _)| held.cmp(&key)) {
            Ok(found) => {
                let first = declarations[found].1;
                if all[first].name != row.name || all[first].qualified_name != row.qualified_name {
                    return Err(invalid(at.key("name"), &row.declaration, row_index, meter));
                }
                first
            }
            Err(slot) => {
                if declarations.is_empty() {
                    declarations = stage_storage::scratch_vec(meter, &site(row_index, at), capacity)?;
                    row_declaration = stage_storage::scratch_vec(meter, &site(row_index, at), capacity)?;
                    row_name = stage_storage::scratch_vec(meter, &site(row_index, at), capacity)?;
                    row_node = stage_storage::scratch_vec(meter, &site(row_index, at), capacity)?;
                }
                declarations.insert(slot, (key, row_index));
                row_index
            }
        };
        let path: &[Box<str>] = &row.qualified_name;
        let first_of_name = match names.binary_search_by(|(earlier, _)| (*earlier).cmp(path)) {
            Ok(found) => {
                let earlier = names[found].1;
                // Rows of one declaration are not duplicates of each other.
                if row_declaration[earlier] != first_of_declaration {
                    // The refusal names both rows: the later one is its locus
                    // and the earlier one the package-document position.
                    return Err(stage_storage::refuse(
                        meter,
                        &site(row_index, at),
                        Refusal::new(Code::AmbiguousDeclaration, at.key("qualified_name"))
                            .because(Cause::AmbiguousName)
                            .at_node(&row.declaration)
                            .in_document(root().index(earlier).key("qualified_name")),
                    ));
                }
                earlier
            }
            Err(slot) => {
                if names.is_empty() {
                    names = stage_storage::scratch_vec(meter, &site(row_index, at), capacity)?;
                }
                names.insert(slot, (path, row_index));
                row_index
            }
        };
        row_declaration.push(first_of_declaration);
        row_name.push(first_of_name);
        row_node.push(position);
    }
    for (position, node) in nodes.iter().enumerate() {
        if !is_claim_bearing(kinds[position])
            || is_imported_clause(terms.get(position).and_then(Option::as_ref))
        {
            continue;
        }
        for occurrence in &node.occurrences {
            stage_storage::work(meter, &site(position, root()), 1)?;
            if is_named_role(&occurrence.role)
                && seen.binary_search(&(&node.node_id, occurrence)).is_err()
            {
                return Err(stage_storage::refuse(
                    meter,
                    &site(position, root()),
                    Refusal::new(Code::InvalidPackage, root()).because(Cause::InvalidValue),
                ));
            }
        }
    }
    let own = own_nodes(all, &row_node, &row_declaration, &row_name, meter)?;
    one_namespace(all, temporal.unwrap_or_default(), meter)?;
    Ok(own)
}

/// The graph positions of the body wrappers (FR-402): the `temporal_clause`
/// nodes that a `claim`/`hyperproperty` node's `body` binding references. A
/// wrapper has no `temporal_clause_names` row; the hyper clause's name rows are
/// the `claim_names` rows of its `hyperproperty` node. A node whose body is not
/// the hyperproperty aggregate is left to the hyperproperty step that owns it.
/// The nodes were charged by the graph stage; the sorted table is charged.
// The one string comparison is the closed `body` binding name FSpec FR-402
// fixes for the hyperproperty aggregate, not an open key.
#[ix_trace_rs::string_edge]
pub(super) fn body_wrappers(
    kinds: &[CheckedNodeKind],
    terms: &[Option<CheckedTerm>],
    index: &GraphIndex<'_>,
    meter: &mut WorkMeter,
) -> Result<stage_storage::ScratchVec<usize>, ValidationFailure> {
    let hyper = CheckedNodeKind::Claim(ClaimForm::Hyperproperty);
    let count = kinds.iter().filter(|kind| **kind == hyper).count();
    if count == 0 {
        return Ok(stage_storage::ScratchVec::default());
    }
    let mut wrappers: stage_storage::ScratchVec<usize> = stage_storage::scratch_vec(meter, &site(0, root()), count)?;
    for (position, kind) in kinds.iter().enumerate() {
        if *kind != hyper {
            continue;
        }
        let Some(CheckedTerm::Aggregate { members, .. }) = terms[position].as_ref() else {
            continue;
        };
        let target = members
            .iter()
            .filter_map(|member| match member {
                CheckedTerm::Binding { name, value, .. } if name.as_ref() == "body" => {
                    typed_admitted_reference(value)
                }
                _ => None,
            })
            .next();
        if let Some(&wrapper) = target.and_then(|target| index.get(target)) {
            if kinds[wrapper] == CheckedNodeKind::Temporal(TemporalForm::TemporalClause) {
                wrappers.push(wrapper);
            }
        }
    }
    wrappers.sort_unstable();
    wrappers.dedup();
    Ok(wrappers)
}

/// The identity of a declaration: its `declaration_region`, compared as
/// (`source`, `start`, `end`).
type DeclarationKey<'a> = (&'a CheckedSourceRef, u64, u64);

fn declaration_key(row: &ClaimNameRow) -> DeclarationKey<'_> {
    (
        &row.declaration_region.source,
        row.declaration_region.start,
        row.declaration_region.end,
    )
}

/// A name whose rows name two or more nodes needs an own node: the node whose
/// declaration set (the declaration keys of its rows) is strictly contained in
/// that of every other node the name's rows name (FR-322 "Rows of one
/// declaration"). A name without one is ambiguous at its last row, naming its
/// first and last rows. The rows are paid for once to build the node sets, once
/// to group them by name, and each set element compared is one visit.
#[implements("FR-038-AC-662")]
#[implements("FR-371-AC-6")]
fn own_nodes(
    rows: &[ClaimNameRow],
    row_node: &[usize],
    row_declaration: &[usize],
    row_name: &[usize],
    meter: &mut WorkMeter,
) -> Result<stage_storage::ScratchVec<bool>, ValidationFailure> {
    if rows.is_empty() {
        return Ok(stage_storage::ScratchVec::default());
    }
    let count = rows.len();
    // (node, declaration) pairs, sorted: each node's set is a contiguous run.
    let mut sets: stage_storage::ScratchVec<(usize, usize)> = stage_storage::scratch_vec(meter, &site(0, root()), count)?;
    for (row_index, (node, declaration)) in row_node.iter().zip(row_declaration).enumerate() {
        super::observe_allocation_class("claim_own_extract", || {
            stage_storage::work(meter, &site(row_index, root().index(row_index)), 1)
        })?;
        sets.push((*node, *declaration));
    }
    sets.sort_unstable();
    sets.dedup();
    // Rows by the first row of their name, in row order within a name.
    let mut grouped: stage_storage::ScratchVec<(usize, usize)> = stage_storage::scratch_vec(meter, &site(0, root()), count)?;
    for (row_index, name) in row_name.iter().enumerate() {
        super::observe_allocation_class("claim_own_extract", || {
            stage_storage::work(meter, &site(row_index, root().index(row_index)), 1)
        })?;
        grouped.push((*name, row_index));
    }
    grouped.sort_unstable();
    let set_of = |node: usize| -> &[(usize, usize)] {
        let start = sets.partition_point(|(held, _)| *held < node);
        let end = sets.partition_point(|(held, _)| *held <= node);
        &sets[start..end]
    };
    let mut nodes: stage_storage::ScratchVec<usize> = stage_storage::scratch_vec(meter, &site(0, root()), count)?;
    let mut own_rows = stage_storage::scratch_vec(meter, &site(0, root()), count)?;
    super::observe_allocation_class("claim_use_eligibility", || {
        stage_storage::work(meter, &site(0, root()), count as u64)
    })?;
    own_rows.resize(count, false);
    let mut at = 0;
    while at < grouped.len() {
        let name = grouped[at].0;
        let end = at + grouped[at..].partition_point(|(held, _)| *held == name);
        nodes.clear();
        nodes.extend(grouped[at..end].iter().map(|(_, row)| row_node[*row]));
        nodes.sort_unstable();
        nodes.dedup();
        let mut selected = nodes.first().copied();
        if nodes.len() > 1 {
            // The own node, if any, has the strictly smallest set.
            let smallest = nodes.iter().map(|node| set_of(*node).len()).min();
            let mut candidates = nodes
                .iter()
                .filter(|node| Some(set_of(**node).len()) == smallest);
            let own = match (candidates.next(), candidates.next()) {
                (Some(own), None) => Some(*own),
                _ => None,
            };
            selected = own;
            let nested = match own {
                Some(own) => {
                    let inner = set_of(own);
                    let mut nested = true;
                    for node in nodes.iter().filter(|node| **node != own) {
                        let outer = set_of(*node);
                        super::observe_allocation_class("claim_own_subset", || {
                            stage_storage::work(
                                meter,
                                &site(name, root().index(name)),
                                (inner.len() + outer.len()) as u64,
                            )
                        })?;
                        if !inner.iter().all(|(_, key)| {
                            outer.binary_search_by(|(_, held)| held.cmp(key)).is_ok()
                        }) {
                            nested = false;
                            break;
                        }
                    }
                    nested
                }
                None => false,
            };
            if !nested {
                let last = grouped[end - 1].1;
                let at_last = root().index(last);
                return Err(stage_storage::refuse(
                    meter,
                    &site(last, at_last.key("qualified_name")),
                    Refusal::new(Code::AmbiguousDeclaration, at_last.key("qualified_name"))
                        .because(Cause::AmbiguousName)
                        .at_node(&rows[last].declaration)
                        .in_document(root().index(name).key("qualified_name")),
                ));
            }
        }
        for (_, row) in &grouped[at..end] {
            super::observe_allocation_class("claim_use_eligibility", || {
                stage_storage::work(meter, &site(*row, root().index(*row)), 1)
            })?;
            own_rows[*row] = Some(row_node[*row]) == selected;
        }
        at = end;
    }
    Ok(own_rows)
}

/// Two refinement nodes of one package may not share a `name`
/// (FR-322-AC-200): the later node, in graph order, refuses
/// `ambiguous_declaration`/`ambiguous-name` at its `body/name`, and the refusal
/// names the earlier node's `body/name` as well. The pass walks nodes the
/// graph stage already charged, and charges the storage it keeps.
pub(super) fn validate_refinement_names(
    kinds: &[CheckedNodeKind],
    terms: &[Option<CheckedTerm>],
    nodes: &[RawSemanticNodeV2],
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    let mut taken: stage_storage::ScratchVec<(&str, usize)> = stage_storage::ScratchVec::default();
    for (position, kind) in kinds.iter().enumerate() {
        if *kind != CheckedNodeKind::Relation(RelationForm::Refinement) {
            continue;
        }
        let at = Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(position)
            .key("body")
            .key("name");
        let refinement_site = || {
            Site::new(
                super::PackageReadStage::Graph,
                position,
                "refinement_names",
                at,
            )
        };
        let Some(CheckedTerm::Refinement { name, .. }) = terms[position].as_ref() else {
            continue;
        };
        let name: &str = name;
        match taken.binary_search_by(|(earlier, _)| (*earlier).cmp(name)) {
            Ok(found) => {
                let earlier = taken[found].1;
                return Err(stage_storage::refuse(
                    meter,
                    &refinement_site(),
                    Refusal::new(Code::AmbiguousDeclaration, at)
                        .because(Cause::AmbiguousName)
                        .at_node(&nodes[position].node_id)
                        .in_document(
                            Path::root()
                                .key("semantic_graph")
                                .key("nodes")
                                .index(earlier)
                                .key("body")
                                .key("name"),
                        ),
                ));
            }
            Err(slot) => {
                if taken.is_empty() {
                    taken = stage_storage::scratch_vec(meter, &refinement_site(), kinds.len())?;
                }
                taken.insert(slot, (name, position));
            }
        }
    }
    Ok(())
}

/// `claim_names` and `temporal_clause_names` are two tables of one namespace
/// (FR-322-AC-459): once both have passed their own row checks, the first
/// `claim_names` row whose `name` equals a `temporal_clause_names` row's `name`
/// is ambiguous, and the refusal names both rows. Each visited row costs one
/// validation visit.
fn one_namespace(
    rows: &[ClaimNameRow],
    temporal: &[TemporalClauseName],
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    if rows.is_empty() || temporal.is_empty() {
        return Ok(());
    }
    let mut taken: stage_storage::ScratchVec<(&str, usize)> =
        stage_storage::scratch_vec(meter, &site(0, root()), temporal.len())?;
    for (temporal_index, row) in temporal.iter().enumerate() {
        let name: &str = &row.name;
        if let Err(position) = taken.binary_search_by(|(earlier, _)| (*earlier).cmp(name)) {
            taken.insert(position, (name, temporal_index));
        }
    }
    for (row_index, row) in rows.iter().enumerate() {
        let at = root().index(row_index);
        stage_storage::work(meter, &site(row_index, at.key("name")), 1)?;
        let name: &str = &row.name;
        if let Ok(found) = taken.binary_search_by(|(earlier, _)| (*earlier).cmp(name)) {
            let first = taken[found].1;
            return Err(stage_storage::refuse(
                meter,
                &site(row_index, at.key("name")),
                Refusal::new(Code::AmbiguousDeclaration, at.key("name"))
                    .because(Cause::AmbiguousName)
                    .at_node(&row.declaration)
                    .in_document(
                        Path::root()
                            .key("temporal_clause_names")
                            .index(first)
                            .key("name"),
                    ),
            ));
        }
    }
    Ok(())
}
