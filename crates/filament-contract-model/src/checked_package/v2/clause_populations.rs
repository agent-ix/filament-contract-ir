// SPDX-License-Identifier: AGPL-3.0-or-later
//! Admission and ordered reads of clause population bounds (FSpec FR-322).

use std::sync::Arc;

use ix_trace_rs::implements;

use super::dispatch_projection::{data_site, fail, invalid};
use super::graph_storage::GraphIndex;
use super::model_fields::{RetainedModels, Selected};
use super::model_members::{Budget, DeclarationForm, DomainModel};
use super::requirement_records::{operation_record_populations, CapabilityKind};
use super::stage_storage::{self, Path, Refusal};
use super::structural::{
    reference_type_target_ref, typed_binding, typed_clause_body, typed_reference,
};
use super::{
    CheckedNodeKind, CheckedPackageV2, CheckedPackageWireV2, CheckedTerm, ClaimForm,
    StateClauseKind, StateForm, TemporalForm, WorkMeter,
};
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::selected_population::{
    is_model_population, population_maximum, population_object_type_typed,
};
use crate::checked_package::shared::{
    CheckedNodeId, CheckedOccurrence, CheckedOccurrenceRole, CheckedPackageRefusalCause,
    CheckedPackageRefusalCode,
};

type Population<'a> = (&'a str, &'a str);
type Authority<'a> = Vec<(Population<'a>, Option<u64>)>;

const BOUNDS: &str = "clause_population_bounds";
const DOMAINS: &str = "clause_population_domains";

fn root() -> Path<'static> {
    Path::root().key("checked_term_data")
}

fn charge(meter: &mut WorkMeter, at: Path<'static>) -> Result<(), ValidationFailure> {
    stage_storage::work(meter, &data_site(0, at), 1)
}

fn search_work(len: usize) -> u64 {
    u64::from(len.checked_ilog2().unwrap_or(0)) + 2
}

fn order_domains(
    meter: &mut WorkMeter,
    at: Path<'static>,
    size: usize,
) -> Result<(), ValidationFailure> {
    stage_storage::work(
        meter,
        &data_site(0, at),
        super::count(size).saturating_mul(search_work(size)),
    )
}

/// One maximum per original population, including an explicit unbounded observation.
struct PopulationMaxima {
    model_offsets: Vec<(usize, usize)>,
    maxima: Vec<Option<Option<u64>>>,
}

impl PopulationMaxima {
    fn new(models: &RetainedModels, meter: &mut WorkMeter) -> Result<Self, ValidationFailure> {
        let models = models.selected_models();
        let at = root().key(DOMAINS);
        let mut model_offsets = meter.vec(models.len())?;
        let mut population_count = 0_usize;
        for model in models {
            charge(meter, at)?;
            model_offsets.push((model.root, population_count));
            population_count = population_count.saturating_add(model.populations.len());
        }
        order_domains(meter, at, model_offsets.len())?;
        model_offsets.sort_unstable_by_key(|&(root, _)| root);
        stage_storage::work(meter, &data_site(0, at), super::count(population_count))?;
        Ok(Self {
            model_offsets,
            maxima: meter.filled(population_count, None)?,
        })
    }

    fn observe(
        &mut self,
        model: &DomainModel,
        population: usize,
        maximum: Option<u64>,
        row: usize,
        at: Path<'static>,
        meter: &mut WorkMeter,
    ) -> Result<(), ValidationFailure> {
        stage_storage::work(
            meter,
            &data_site(row, at),
            search_work(self.model_offsets.len()),
        )?;
        let offset = self
            .model_offsets
            .binary_search_by_key(&model.root, |&(root, _)| root)
            .ok()
            .and_then(|position| self.model_offsets[position].1.checked_add(population));
        let Some(held) = offset.and_then(|offset| self.maxima.get_mut(offset)) else {
            return Err(invalid(meter, row, at));
        };
        match held {
            Some(first) if *first != maximum => Err(invalid(meter, row, at)),
            Some(_) => Ok(()),
            None => {
                *held = Some(maximum);
                Ok(())
            }
        }
    }
}

fn malformed(meter: &mut WorkMeter, at: Path<'static>) -> ValidationFailure {
    fail(
        meter,
        0,
        CheckedPackageRefusalCode::MalformedWire,
        Some(CheckedPackageRefusalCause::InvalidValue),
        at,
    )
}

#[implements("FSpec-FR-322-AC-676", "FSpec-FR-322-AC-677")]
pub(super) fn shape(
    data: &super::CheckedTermDataV2,
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    for (i, group) in data.clause_population_bounds.iter().enumerate() {
        let at = root().key(BOUNDS).index(i);
        charge(meter, at)?;
        if group.occurrence.role != CheckedOccurrenceRole::Claim {
            return Err(malformed(meter, at.key("occurrence").key("role")));
        }
        for (j, row) in group.bounds.iter().enumerate() {
            let at = at.key("bounds").index(j);
            check_identity(&row.model, &row.population, at, meter)?;
        }
    }
    for (i, group) in data.clause_population_domains.iter().enumerate() {
        let at = root().key(DOMAINS).index(i);
        charge(meter, at)?;
        if group.occurrence.role != CheckedOccurrenceRole::Claim {
            return Err(malformed(meter, at.key("occurrence").key("role")));
        }
        for (j, row) in group.domains.iter().enumerate() {
            let at = at.key("domains").index(j);
            check_identity(&row.model, &row.population, at, meter)?;
            if let Some(maximum) = row.maximum.as_deref() {
                stage_storage::work(
                    meter,
                    &data_site(j, at.key("maximum")),
                    super::count(maximum.len()),
                )?;
                if !maximum.bytes().all(|byte| byte.is_ascii_digit())
                    || (maximum.starts_with('0') && maximum.len() > 1)
                    || maximum.is_empty()
                {
                    return Err(malformed(meter, at.key("maximum")));
                }
            }
        }
    }
    Ok(())
}

fn check_identity(
    model: &str,
    population: &str,
    at: Path<'static>,
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    charge(meter, at)?;
    if model.is_empty() {
        return Err(malformed(meter, at.key("model")));
    }
    if population.is_empty() {
        return Err(malformed(meter, at.key("population")));
    }
    Ok(())
}

fn occurrence_refusal(
    meter: &mut WorkMeter,
    at: Path<'static>,
    clause: &CheckedNodeId,
    occurrence: &CheckedOccurrence,
) -> ValidationFailure {
    let mut failure = stage_storage::refuse(
        meter,
        &data_site(0, at),
        Refusal::new(CheckedPackageRefusalCode::InvalidPackage, at)
            .because(CheckedPackageRefusalCause::InvalidValue)
            .at_node(clause),
    );
    if let ValidationFailure::Refused(ref mut refusal) = failure {
        refusal.building_mut().clause_occurrence = Some(occurrence.clone());
    }
    failure
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Clause {
    Temporal,
    Constraint,
    State,
    OperationCondition,
}

impl Clause {
    fn uses_census(self) -> bool {
        matches!(self, Self::Temporal | Self::Constraint)
    }
}

struct Graph<'a, 'g, Body> {
    wire: &'a CheckedPackageWireV2<Body>,
    kinds: &'a [CheckedNodeKind],
    terms: &'a [CheckedTerm],
    index: &'a GraphIndex<'g>,
    structural: &'a [Arc<CheckedNodeId>],
    models: &'a RetainedModels,
}

impl<Body> Graph<'_, '_, Body> {
    fn term(&self, id: &CheckedNodeId) -> Option<&CheckedTerm> {
        self.terms.get(*self.index.get(id)?)
    }

    fn target(&self, term: &CheckedTerm) -> Option<usize> {
        self.index.get(typed_reference(term)?).copied()
    }

    fn declaration(&self, id: &CheckedNodeId) -> Option<(&str, &str, DeclarationForm)> {
        self.models.selected_declaration(id).or_else(|| {
            let position = *self.index.get(id)?;
            self.models
                .selected_declaration(self.structural.get(position)?.as_ref())
        })
    }

    fn bound(&self, bound: &CheckedNodeId) -> Option<(&str, &str, u64)> {
        let position = *self.index.get(bound)?;
        if !is_model_population(*self.kinds.get(position)?) {
            return None;
        }
        let node = &self.wire.semantic_graph.nodes[position];
        let maximum = population_maximum(&self.terms[position])?
            .as_str()
            .parse()
            .ok()?;
        let member = population_object_type_typed(node, |id| self.term(id))?;
        let (model, original, _) = self.declaration(&member)?;
        Some((model, original, maximum))
    }

    fn clause_kind(&self, position: usize, wrappers: &[bool]) -> Option<Clause> {
        let node = &self.wire.semantic_graph.nodes[position];
        if node.node_id.package.as_ref() != self.wire.name.as_ref() {
            return None;
        }
        match self.kinds[position] {
            CheckedNodeKind::Temporal(TemporalForm::TemporalClause) if !wrappers[position] => {
                Some(Clause::Temporal)
            }
            CheckedNodeKind::State(StateForm::StateClause) => {
                let body = typed_clause_body(&self.terms[position])?;
                if body.imported_position.is_some() {
                    return None;
                }
                Some(match body.clause {
                    StateClauseKind::Constraint => Clause::Constraint,
                    StateClauseKind::Precondition | StateClauseKind::Postcondition => {
                        Clause::OperationCondition
                    }
                    _ => Clause::State,
                })
            }
            _ => None,
        }
    }

    /// Use the checked claim-name order and its own-node flags. Comparing the
    /// exact node and occurrence leaves authored rows on shared nodes eligible.
    #[implements("FR-038-AC-685")]
    fn is_contributing(
        &self,
        position: usize,
        occurrence: &CheckedOccurrence,
        own_claim_rows: &[bool],
        meter: &mut WorkMeter,
    ) -> Result<bool, ValidationFailure> {
        use std::cmp::Ordering;

        let rows = self.wire.claim_names.as_deref().unwrap_or_default();
        let key = self.index.resolved_at(position, self.structural);
        let mut lower = 0;
        let mut upper = rows.len();
        while lower < upper {
            let middle = lower + (upper - lower) / 2;
            let at = Path::root().key("claim_names").index(middle);
            charge(meter, at)?;
            let row = &rows[middle];
            let previous = meter.site();
            meter.at_row("claim_names", middle);
            let order = self
                .index
                .get_charged(&row.declaration, meter)
                .and_then(|position| {
                    let position =
                        position.ok_or_else(|| invalid(meter, middle, at.key("declaration")))?;
                    self.index
                        .resolved_at(position, self.structural)
                        .order(&key, meter)
                });
            meter.restore_site(previous);
            match order?.then(row.occurrence.cmp(occurrence)) {
                Ordering::Less => lower = middle + 1,
                Ordering::Greater => upper = middle,
                Ordering::Equal => return Ok(own_claim_rows.get(middle) == Some(&false)),
            }
        }
        Ok(false)
    }

    fn temporal_context(&self, position: usize) -> Option<&CheckedNodeId> {
        let CheckedTerm::Application { arguments, .. } = &self.terms[position] else {
            return None;
        };
        let parameter = self.target(arguments.first()?)?;
        let parameter_type = &self.wire.semantic_graph.nodes[parameter].semantic_type;
        reference_type_target_ref(self.term(parameter_type)?)
    }

    fn state_context(&self, position: usize) -> Option<&CheckedNodeId> {
        Some(typed_clause_body(&self.terms[position])?.anchor)
    }

    fn normalize_member<'a>(
        model: &'a DomainModel,
        original: &'a str,
        budget: &mut Budget<'_, '_>,
    ) -> Result<Option<&'a str>, ValidationFailure> {
        let mut current = original;
        for _ in 0..=model.population_alias_count() {
            budget.charge(1)?;
            let Some(target) = model.population_alias_target(current) else {
                return Ok(model.object_types.contains_key(current).then_some(current));
            };
            current = target;
        }
        Ok(None)
    }

    fn covered_populations<'a>(
        &'a self,
        model: &'a DomainModel,
        original: &str,
        overlap: bool,
        at: Path<'static>,
        meter: &mut WorkMeter,
        census: &mut Vec<Population<'a>>,
    ) -> Result<(), ValidationFailure> {
        let mut budget = Budget::new(meter, model.root, model.bytes);
        let mut covering = None;
        for population in model.populations.iter() {
            budget.charge(1)?;
            let Some(members) = model.population_members.get(population.as_ref()) else {
                continue;
            };
            for member in members.iter() {
                let Some(member) = Self::normalize_member(model, member, &mut budget)? else {
                    continue;
                };
                let admitted = if overlap {
                    model.conforms(original, member, &mut budget)?
                } else {
                    model.conforms_to(original, member, &mut budget)?
                };
                if admitted {
                    let key = (model.identity.as_ref(), population.as_ref());
                    if overlap {
                        budget.push(census, key, "clause_population_domains")?;
                    } else if covering.replace(key).is_some() {
                        return Err(invalid(meter, 0, at));
                    }
                    break;
                }
            }
        }
        if let Some(key) = covering {
            meter.push(census, key)?;
        }
        Ok(())
    }

    #[implements("FSpec-FR-322-AC-682")]
    fn overlapping_context_populations<'a>(
        model: &'a DomainModel,
        anchor: &str,
        meter: &mut WorkMeter,
        census: &mut Vec<Population<'a>>,
    ) -> Result<(), ValidationFailure> {
        if model.populations.as_slice().is_empty() {
            return Ok(());
        }
        let mut budget = Budget::new(meter, model.root, model.bytes);
        // A population member covers an anchor object if the member is the object's
        // most-specific type or any of its supertypes.
        let types = model.object_types.as_slice();
        let type_count = types.len();
        let search_work = search_work(type_count);
        let member_position = |member: &str, budget: &mut Budget<'_, '_>| {
            budget.charge_form(search_work, DOMAINS)?;
            Ok::<_, ValidationFailure>(
                types
                    .binary_search_by(|(candidate, _)| candidate.as_ref().cmp(member))
                    .ok(),
            )
        };
        let Some(anchor_position) = member_position(anchor, &mut budget)? else {
            return Ok(());
        };
        let mut eligible_members = budget.vec(type_count, DOMAINS)?;
        let mut visited = budget.vec(type_count, DOMAINS)?;
        let mut reached = budget.vec(type_count, DOMAINS)?;
        budget.charge_form(super::count(type_count).saturating_mul(2), DOMAINS)?;
        eligible_members.resize(type_count, false);
        visited.resize(type_count, false);
        for (position, (_, declaration)) in types.iter().enumerate() {
            budget.charge_form(1, DOMAINS)?;
            if declaration.is_abstract {
                continue;
            }
            // Each walk queues a type at most once, so the paid capacity suffices.
            visited[position] = true;
            reached.push(position);
            let mut next = 0;
            while let Some(&at) = reached.get(next) {
                budget.charge_form(1, DOMAINS)?;
                for supertype in &types[at].1.supertypes {
                    let Some(parent) = member_position(supertype, &mut budget)? else {
                        continue;
                    };
                    if !std::mem::replace(&mut visited[parent], true) {
                        reached.push(parent);
                    }
                }
                next += 1;
            }
            let overlaps_anchor = visited[anchor_position];
            budget.charge_form(super::count(reached.len()), DOMAINS)?;
            for at in reached.drain(..) {
                visited[at] = false;
                eligible_members[at] |= overlaps_anchor;
            }
        }
        for population in &model.populations {
            budget.charge(1)?;
            let Some(members) = model.population_members.get(population.as_ref()) else {
                continue;
            };
            for member in members {
                let Some(member) = Self::normalize_member(model, member, &mut budget)? else {
                    continue;
                };
                if member_position(member, &mut budget)?
                    .is_some_and(|position| eligible_members[position])
                {
                    budget.push(
                        census,
                        (model.identity.as_ref(), population.as_ref()),
                        DOMAINS,
                    )?;
                    break;
                }
            }
        }
        Ok(())
    }

    fn constraint_domains<'a>(
        &'a self,
        position: usize,
        at: Path<'static>,
        meter: &mut WorkMeter,
        census: &mut Vec<Population<'a>>,
    ) -> Result<(), ValidationFailure> {
        let CheckedTerm::Application { arguments, .. } = &self.terms[position] else {
            return Ok(());
        };
        let Some(condition) = arguments.get(2) else {
            return Ok(());
        };
        let mut seen = meter.filled(self.terms.len(), false)?;
        let mut pending = meter.vec(1)?;
        pending.push(condition);
        while let Some(term) = pending.pop() {
            if let CheckedTerm::Application { operation, .. } = term {
                if let Some((model, original)) = operation
                    .member_declaration()
                    .ok()
                    .flatten()
                    .and_then(|declaration| self.declaration(declaration))
                    .and_then(|(model, original, _)| {
                        Some((self.models.selected_model(model)?, original))
                    })
                {
                    match operation.identity() {
                        Some("filament.op.model.reaches_field") => {
                            if let Some((table, name)) = model.fields.of(original).zip(
                                operation
                                    .member_node()
                                    .and_then(|member| member.get("name")?.as_str()),
                            ) {
                                let mut budget = Budget::new(meter, model.root, model.bytes);
                                budget.charge(super::count(table.entries()))?;
                                if let Selected::One(field) = table.select(name) {
                                    if let Some((owner, _)) = field.identity.rsplit_once('/') {
                                        self.covered_populations(
                                            model, owner, false, at, meter, census,
                                        )?;
                                    }
                                }
                            }
                        }
                        Some("filament.op.model.reaches") => {
                            let near = model
                                .relationships
                                .get(original)
                                .zip(
                                    operation
                                        .member_node()
                                        .and_then(|member| member.get("name")?.as_str()),
                                )
                                .and_then(|(relationship, name)| {
                                    relationship.select_ends(name).ok()
                                });
                            if let Some(near) = near {
                                self.covered_populations(
                                    model,
                                    &near.receiver.type_ref,
                                    false,
                                    at,
                                    meter,
                                    census,
                                )?;
                            }
                        }
                        _ => {}
                    }
                }
            }
            term.visit_reference_targets_in(meter, |target, meter| {
                charge(meter, at)?;
                if let Some((model, original, DeclarationForm::Population)) =
                    self.declaration(target)
                {
                    meter.push(census, (model, original))?;
                } else if let Some(position) = self.index.get_charged(target, meter)? {
                    if self.kinds[position].is_body_walk_node()
                        && !std::mem::replace(&mut seen[position], true)
                    {
                        meter.push(&mut pending, &self.terms[position])?;
                    }
                }
                Ok(())
            })?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Occurrence<'a> {
    clause: &'a CheckedNodeId,
    occurrence: &'a CheckedOccurrence,
    position: usize,
    kind: Clause,
}

fn groups<'a, R, Body>(
    rows: &'a [R],
    expected: &[Occurrence<'_>],
    graph: &Graph<'_, '_, Body>,
    at: Path<'static>,
    key: impl Fn(&'a R) -> (&'a CheckedNodeId, &'a CheckedOccurrence),
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    let mut seen = meter.filled(expected.len(), false)?;
    let mut prior = None;
    for (row, value) in rows.iter().enumerate() {
        let here = at.index(row);
        charge(meter, here)?;
        let (clause, occurrence) = key(value);
        let Some(position) = graph.index.get_charged(clause, meter)? else {
            return Err(invalid(meter, row, here.key("clause")));
        };
        let structural = graph.index.resolved_at(position, graph.structural);
        let first = expected.partition_point(|held| {
            graph.index.resolved_at(held.position, graph.structural) < structural
        });
        if expected
            .get(first)
            .is_none_or(|held| held.position != position)
        {
            return Err(invalid(meter, row, here.key("clause")));
        }
        let rank = first
            + expected[first..].partition_point(|held| {
                held.position == position && held.occurrence.ordinal < occurrence.ordinal
            });
        let Some(held) = expected
            .get(rank)
            .filter(|held| held.position == position && held.occurrence == occurrence)
        else {
            return Err(invalid(meter, row, here.key("occurrence")));
        };
        if std::mem::replace(&mut seen[rank], true) {
            return Err(invalid(meter, row, here.key("occurrence")));
        }
        if prior.is_some_and(|prior| prior > rank) {
            return Err(occurrence_refusal(meter, at, held.clause, held.occurrence));
        }
        prior = Some(rank);
    }
    if let Some(missing) = seen.iter().position(|present| !present) {
        let held = &expected[missing];
        return Err(occurrence_refusal(meter, at, held.clause, held.occurrence));
    }
    Ok(())
}

#[implements("FSpec-FR-322-AC-677", "FSpec-FR-341-AC-30", "FSpec-FR-370-AC-23")]
fn census<'a, Body>(
    graph: &'a Graph<'_, '_, Body>,
    clause: Occurrence<'_>,
    row: &super::CheckedClausePopulationDomains,
    at: Path<'static>,
    maxima: &mut PopulationMaxima,
    meter: &mut WorkMeter,
) -> Result<Authority<'a>, ValidationFailure> {
    let mut expected = meter.vec(0)?;
    let context = match clause.kind {
        Clause::Temporal => graph.temporal_context(clause.position),
        Clause::Constraint => graph.state_context(clause.position),
        Clause::State | Clause::OperationCondition => None,
    };
    if let Some((model, original)) = context
        .and_then(|context| graph.declaration(context))
        .and_then(|(model, original, _)| Some((graph.models.selected_model(model)?, original)))
    {
        if clause.kind == Clause::Constraint {
            Graph::<Body>::overlapping_context_populations(model, original, meter, &mut expected)?;
        } else {
            graph.covered_populations(model, original, true, at, meter, &mut expected)?;
        }
    }
    let mut walked = meter.vec(0)?;
    if clause.kind == Clause::Constraint {
        graph.constraint_domains(clause.position, at, meter, &mut walked)?;
        order_domains(meter, at, walked.len())?;
        walked.sort_unstable();
        walked.dedup();
        for key in &walked {
            charge(meter, at)?;
            meter.push(&mut expected, *key)?;
        }
    }
    order_domains(meter, at, expected.len())?;
    expected.sort_unstable();
    expected.dedup();
    let mut held = meter.vec(row.domains.len())?;
    let mut prior = None;
    for (index, domain) in row.domains.iter().enumerate() {
        let here = at.index(index);
        charge(meter, here)?;
        let Some(model) = graph.models.selected_model(&domain.model) else {
            return Err(invalid(meter, index, here.key("model")));
        };
        let Ok(population) = model
            .populations
            .as_slice()
            .binary_search_by(|id| id.as_ref().cmp(&domain.population))
        else {
            return Err(invalid(meter, index, here.key("population")));
        };
        let key = (
            model.identity.as_ref(),
            model.populations.as_slice()[population].as_ref(),
        );
        stage_storage::work(meter, &data_site(index, here), search_work(expected.len()))?;
        if expected.binary_search(&key).is_err() || prior.is_some_and(|prior| prior >= key) {
            return Err(invalid(meter, index, here.key("population")));
        }
        prior = Some(key);
        let maximum = match domain.maximum.as_deref() {
            None => None,
            Some(value) => Some(
                value
                    .parse::<u64>()
                    .map_err(|_| invalid(meter, index, here.key("maximum")))?,
            ),
        };
        maxima.observe(
            model,
            population,
            maximum,
            index,
            here.key("maximum"),
            meter,
        )?;
        // The complete census is proof metadata. Only a constraint's actual
        // population reads participate in the evaluator's preflight bounds.
        let link_allowed = if clause.kind == Clause::Constraint {
            stage_storage::work(meter, &data_site(index, here), search_work(walked.len()))?;
            walked.binary_search(&key).is_ok()
        } else {
            true
        };
        if link_allowed {
            held.push((key, maximum));
        }
    }
    if row.domains.len() != expected.len() {
        return Err(occurrence_refusal(
            meter,
            at,
            clause.clause,
            clause.occurrence,
        ));
    }
    Ok(held)
}

#[implements("FSpec-FR-322-AC-676")]
fn state_authority<'a, Body>(
    graph: &'a Graph<'_, '_, Body>,
    records: &[(usize, u64, &CheckedNodeId)],
    clause: Occurrence<'_>,
    meter: &mut WorkMeter,
) -> Result<Authority<'a>, ValidationFailure> {
    let at = Path::root().key("requirement_items");
    let key = (clause.position, clause.occurrence.ordinal);
    let first = records.partition_point(|entry| (entry.0, entry.1) < key);
    charge(meter, at)?;
    let absent =
        |meter: &mut WorkMeter| occurrence_refusal(meter, at, clause.clause, clause.occurrence);
    let Some(record) = records
        .get(first)
        .filter(|entry| (entry.0, entry.1) == key)
        .and_then(|entry| graph.term(entry.2))
        .and_then(operation_record_populations)
    else {
        return Err(absent(meter));
    };
    if records
        .get(first + 1)
        .is_some_and(|entry| (entry.0, entry.1) == key)
    {
        return Err(absent(meter));
    }
    let mut finite = meter.vec(0)?;
    for (member_type, ordinal, maximum) in record {
        charge(meter, at)?;
        let Some(maximum) = maximum else {
            continue;
        };
        let Some((model, member, _)) = graph.declaration(member_type) else {
            return Err(absent(meter));
        };
        let Some(model) = graph.models.selected_model(model) else {
            return Err(absent(meter));
        };
        let Some(population) = usize::try_from(ordinal)
            .ok()
            .and_then(|ordinal| model.populations.as_slice().get(ordinal))
        else {
            return Err(absent(meter));
        };
        let Some(canonical) = model
            .population_members
            .get(population.as_ref())
            .and_then(|members| members.as_slice().first())
        else {
            return Err(absent(meter));
        };
        let mut budget = Budget::new(meter, model.root, model.bytes);
        if Graph::<Body>::normalize_member(model, canonical, &mut budget)? != Some(member) {
            return Err(absent(meter));
        }
        meter.push(
            &mut finite,
            (
                (model.identity.as_ref(), population.as_ref()),
                Some(maximum),
            ),
        )?;
    }
    finite.sort_unstable();
    Ok(finite)
}

#[allow(clippy::too_many_arguments)]
#[implements("FR-038-AC-685", "FSpec-FR-322-AC-676", "FSpec-FR-322-AC-677")]
pub(super) fn validate<Body>(
    wire: &CheckedPackageWireV2<Body>,
    kinds: &[CheckedNodeKind],
    terms: &[CheckedTerm],
    index: &GraphIndex<'_>,
    structural: &[Arc<CheckedNodeId>],
    models: &RetainedModels,
    own_claim_rows: &[bool],
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    let graph = Graph {
        wire,
        kinds,
        terms,
        index,
        structural,
        models,
    };
    if !kinds.iter().any(|kind| {
        matches!(
            kind,
            CheckedNodeKind::Temporal(TemporalForm::TemporalClause)
                | CheckedNodeKind::State(StateForm::StateClause)
        )
    }) && wire.checked_term_data.as_ref().is_none_or(|data| {
        data.clause_population_bounds.is_empty() && data.clause_population_domains.is_empty()
    }) {
        return Ok(());
    }
    let mut wrappers = meter.filled(terms.len(), false)?;
    let mut clauses = meter.vec(0)?;
    for (position, term) in terms.iter().enumerate() {
        charge(meter, root())?;
        if kinds[position] == CheckedNodeKind::Claim(ClaimForm::Hyperproperty) {
            if let CheckedTerm::Aggregate { members, .. } = term {
                if let Some(wrapper) = members
                    .iter()
                    .find_map(|member| typed_binding(member, "body"))
                    .and_then(|body| graph.target(body))
                {
                    wrappers[wrapper] = true;
                }
            }
        }
    }
    for (position, node) in wire.semantic_graph.nodes.iter().enumerate() {
        charge(meter, root())?;
        let Some(kind) = graph.clause_kind(position, &wrappers) else {
            continue;
        };
        for occurrence in &node.occurrences {
            charge(meter, root())?;
            if occurrence.role == CheckedOccurrenceRole::Claim
                && !(kind == Clause::OperationCondition
                    && graph.is_contributing(position, occurrence, own_claim_rows, meter)?)
            {
                meter.push(
                    &mut clauses,
                    Occurrence {
                        clause: &node.node_id,
                        occurrence,
                        position,
                        kind,
                    },
                )?;
            }
        }
    }
    clauses.sort_unstable_by(|a, b| {
        index
            .resolved_at(a.position, structural)
            .cmp(&index.resolved_at(b.position, structural))
            .then(a.occurrence.ordinal.cmp(&b.occurrence.ordinal))
    });
    let Some(data) = wire.checked_term_data.as_ref() else {
        return match clauses.first() {
            None => Ok(()),
            Some(clause) => Err(occurrence_refusal(
                meter,
                root(),
                clause.clause,
                clause.occurrence,
            )),
        };
    };

    let mut census_clauses = meter.vec(clauses.len())?;
    census_clauses.extend(
        clauses
            .iter()
            .filter(|clause| clause.kind.uses_census())
            .copied(),
    );
    let domains = root().key(DOMAINS);
    let bounds = root().key(BOUNDS);
    groups(
        &data.clause_population_domains,
        &census_clauses,
        &graph,
        domains,
        |row| (&row.clause, &row.occurrence),
        meter,
    )?;
    let mut authorities = meter.vec(census_clauses.len())?;
    let mut maxima = PopulationMaxima::new(models, meter)?;
    for (index, (row, clause)) in data
        .clause_population_domains
        .iter()
        .zip(census_clauses)
        .enumerate()
    {
        authorities.push(census(
            &graph,
            clause,
            row,
            domains.index(index).key("domains"),
            &mut maxima,
            meter,
        )?);
    }
    groups(
        &data.clause_population_bounds,
        &clauses,
        &graph,
        bounds,
        |row| (&row.clause, &row.occurrence),
        meter,
    )?;

    let mut records = meter.vec(0)?;
    for row in wire.requirement_items.iter().flatten() {
        charge(meter, bounds)?;
        if row.kind == CapabilityKind::OperationContract {
            if let (Some(record), Some(position)) =
                (&row.record, index.get_charged(&row.claim.node, meter)?)
            {
                meter.push(
                    &mut records,
                    (position, row.claim.occurrence.ordinal, record),
                )?;
            }
        }
    }
    records.sort_unstable_by_key(|entry| (entry.0, entry.1));
    let mut authorities = authorities.into_iter();
    for (i, (row, clause)) in data
        .clause_population_bounds
        .iter()
        .zip(clauses)
        .enumerate()
    {
        let at = bounds.index(i).key("bounds");
        let authority = if clause.kind.uses_census() {
            authorities
                .next()
                .ok_or_else(|| occurrence_refusal(meter, at, clause.clause, clause.occurrence))?
        } else {
            state_authority(&graph, &records, clause, meter)?
        };
        let mut seen = meter.filled(authority.len(), false)?;
        for (j, link) in row.bounds.iter().enumerate() {
            let here = at.index(j);
            charge(meter, here)?;
            let Some(model) = models.selected_model(&link.model) else {
                return Err(invalid(meter, j, here.key("model")));
            };
            let Ok(selected) = authority
                .binary_search_by_key(&(link.model.as_ref(), link.population.as_ref()), |entry| {
                    entry.0
                })
            else {
                return Err(invalid(meter, j, here.key("population")));
            };
            let Some(maximum) = authority[selected].1 else {
                return Err(invalid(meter, j, here.key("population")));
            };
            if std::mem::replace(&mut seen[selected], true) {
                return Err(invalid(meter, j, here.key("population")));
            }
            stage_storage::work(
                meter,
                &data_site(j, here),
                search_work(model.populations.len()),
            )?;
            let Ok(population) = model
                .populations
                .as_slice()
                .binary_search_by(|candidate| candidate.as_ref().cmp(&link.population))
            else {
                return Err(invalid(meter, j, here.key("population")));
            };
            let canonical = model
                .population_members
                .get(link.population.as_ref())
                .and_then(|members| members.as_slice().first());
            let canonical = match canonical {
                Some(member) => Graph::<Body>::normalize_member(
                    model,
                    member,
                    &mut Budget::new(meter, model.root, model.bytes),
                )?,
                None => None,
            };
            let expected = canonical.map(|member| (link.model.as_ref(), member, maximum));
            if expected.is_none() || graph.bound(&link.bound) != expected {
                return Err(invalid(meter, j, here.key("bound")));
            }
            maxima.observe(
                model,
                population,
                Some(maximum),
                j,
                here.key("bound"),
                meter,
            )?;
        }
        if authority
            .iter()
            .zip(seen)
            .any(|((_, maximum), present)| maximum.is_some() && !present)
        {
            return Err(occurrence_refusal(
                meter,
                at,
                clause.clause,
                clause.occurrence,
            ));
        }
    }
    Ok(())
}

/// An admitted population and its inclusive runtime maximum.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CheckedClausePopulation<'a> {
    /// The original selected model document identity.
    pub model: &'a str,
    /// The original model's population declaration identity.
    pub population: &'a str,
    /// The admitted bounded population node.
    pub bound: &'a CheckedNodeId,
    /// The inclusive maximum used by the evaluator.
    pub maximum: u64,
}

impl CheckedPackageV2 {
    /// Returns the selected claim's population bounds in checker order.
    /// A covered clause with no finite bounds returns an empty iterator.
    #[implements("FSpec-FR-322-AC-676", "FSpec-FR-322-AC-677")]
    pub fn clause_population_bounds<'a>(
        &'a self,
        clause: &CheckedNodeId,
        occurrence: &CheckedOccurrence,
    ) -> Option<impl Iterator<Item = CheckedClausePopulation<'a>> + 'a> {
        let data = self.checked_term_data()?;
        let clause = self.node_position(clause)?;
        let group = data.clause_population_bounds.iter().find(|row| {
            self.node_position(&row.clause) == Some(clause) && &row.occurrence == occurrence
        })?;
        Some(group.bounds.iter().filter_map(|row| {
            let position = self.node_position(&row.bound)?;
            let maximum = population_maximum(&self.resolved_graph().nodes.get(position)?.body)?
                .as_str()
                .parse()
                .ok()?;
            Some(CheckedClausePopulation {
                model: &row.model,
                population: &row.population,
                bound: &row.bound,
                maximum,
            })
        }))
    }
}
