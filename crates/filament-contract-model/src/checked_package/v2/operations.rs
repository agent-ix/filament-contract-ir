//! FR-038/FSpec #76 operation-law validation: an `application` term's
//! `operation` member is admitted opaquely nowhere past this module — its
//! identity, laws, mode, member and leading operand shape are checked
//! against the upstream `filament.checked-operation-catalog/v1`
//! ([`operation_catalog`]) and the package's own lock selections.
//!
//! Application bodies are checked against the selected operation catalog after graph
//! shape, owner, and reference validation. Node IDs are structural labels; this
//! module does not derive an identity from an application body.

use super::dependency_references::{DependencyReferences, Referrer, SuppliedDependencies};
use super::graph_storage::{GraphIndex, SortedTable};
use super::model_members::{
    units, Budget, CollectionKind, DeclarationForm, EndSelectionError, MemberKind, MemberType,
    ModelFailure, ModelOwners, ModelRefusal, Resolved, SelectedEnds,
};
use super::operation_catalog::{
    CatalogLeafSource, CatalogResult, FamilyClass, OperationCatalog, OperationCatalogEntry,
};
use super::stage_storage;
use super::structural::{
    typed_aggregate, typed_reference, typed_union_type_body, typed_union_value_body, UnionMember,
};
use super::temporal::member_is_well_formed_node;
use super::typed_terms::{
    CheckedApplicationOperationRecord, CheckedFieldReadForm, CheckedOperationConstraint,
    CheckedOperationLaw, CheckedOperationLawWire as OperationLawWire, CheckedOperationLeaf,
    CheckedOperationLeafWire as OperationLeafWire, CheckedOperationMember,
    CheckedOperationMemberIds, CheckedOperationMode, CheckedOperationModeWire as OperationModeWire,
    CheckedOperationRecord, CheckedOperationViews,
};
use super::{
    ApplicationOperator, BoundedDomainForm, CheckedArtifactRef, CheckedNodeId, CheckedNodeKind,
    CheckedNodeOwner, CheckedNodeTag, CheckedPackageLockV2, CheckedTerm, ClaimForm,
    CompositeTypeForm, CorrespondenceForm, ExpressionForm, FunctionForm, LawRole, LiteralKind,
    ModelForm, OperationConstraintKind, OperationMemberKind, OperationModeKind, ProtocolForm,
    RawSemanticNodeV2 as CheckedSemanticNodeV2, RelationForm, ScalarTypeForm, StateForm,
    TemporalForm, ValueForm, WorkMeter,
};
use crate::checked_package::common::node_pointer;
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::selected_population::{
    is_model_population, least_type_occurrence, population_maximum, population_object_type_typed,
};
use crate::checked_package::shared::CheckedTypeArgumentRefusalDetail;
use crate::checked_package::shared::{
    CheckedNodePathSegment, CheckedPackageRefusalCause, CheckedPackageRefusalCode, JsonPointer,
};
use filament_exact::{Integer, TextProfile};
use ix_trace_rs::implements;
use serde::Deserialize;
use std::rc::Rc;

mod let_binders;
use let_binders::BinderReads;

/// One application node under validation, and pointers into its body.
#[derive(Clone, Copy)]
struct Application<'a> {
    node: &'a CheckedSemanticNodeV2,
    position: usize,
}

impl Application<'_> {
    /// `/semantic_graph/nodes/{n}/body` extended by `members`.
    fn body(self, members: &[&str]) -> JsonPointer {
        members.iter().fold(
            node_pointer(self.position).key("body"),
            |pointer, member| pointer.key(member),
        )
    }

    fn read_node(self) -> super::stage_storage::Path<'static> {
        super::stage_storage::Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(self.position)
    }

    fn refuse_read(
        self,
        code: CheckedPackageRefusalCode,
        path: super::stage_storage::Path<'_>,
        cause: CheckedPackageRefusalCause,
        meter: &mut WorkMeter,
    ) -> ValidationFailure {
        super::stage_storage::refuse(
            meter,
            &super::stage_storage::Site::new(
                super::PackageReadStage::Graph,
                self.position,
                super::graph_storage::node_form(&self.node.node_tag),
                path,
            ),
            super::stage_storage::Refusal::new(code, path)
                .because(cause)
                .at_node(&self.node.node_id),
        )
    }

    fn refuse(
        self,
        code: CheckedPackageRefusalCode,
        path: JsonPointer,
        cause: CheckedPackageRefusalCause,
    ) -> ValidationFailure {
        ValidationFailure::refused_at(code, path, Some(cause), self.node.node_id.clone())
    }
}

pub(super) struct OperationWire {
    pub(super) identity: Box<str>,
    pub(super) laws: Vec<OperationLawWire>,
    mode: Option<OperationModeWire>,
    pub(super) member: Option<super::CheckedJson>,
    leaves: Vec<OperationLeafWire>,
    member_ids: CheckedOperationMemberIds,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum FieldProjectionIdentity {
    RecordProject,
    Other,
}

impl OperationWire {
    fn member_node(&self) -> Option<super::TermNode<'_>> {
        self.member.as_ref().map(super::TermNode::of)
    }
    #[ix_trace_rs::string_edge]
    fn member_key(&self, field: &str) -> Option<&CheckedNodeId> {
        match field {
            "declaration" => self.member_ids.declaration.as_ref(),
            "context" => self.member_ids.context.as_ref(),
            "destination_type" => self.member_ids.destination_type.as_ref(),
            "population" => self.member_ids.population.as_ref(),
            _ => None,
        }
    }

    fn copy_laws(
        laws: &[OperationLawWire],
        meter: &mut WorkMeter,
    ) -> Result<Vec<OperationLawWire>, ValidationFailure> {
        let mut copied = meter.vec(laws.len())?;
        for law in laws {
            copied.push(OperationLawWire {
                role: meter.boxed_str(&law.role)?,
                definition: CheckedArtifactRef {
                    authority: meter.boxed_str(&law.definition.authority)?,
                    identity: meter.boxed_str(&law.definition.identity)?,
                },
            });
        }
        Ok(copied)
    }
    fn copy_mode(
        mode: Option<&OperationModeWire>,
        meter: &mut WorkMeter,
    ) -> Result<Option<OperationModeWire>, ValidationFailure> {
        mode.map(|mode| {
            Ok(OperationModeWire {
                kind: meter.boxed_str(&mode.kind)?,
                value: meter.boxed_str(&mode.value)?,
            })
        })
        .transpose()
    }

    pub(super) fn from_record(
        record: &CheckedApplicationOperationRecord,
        meter: &mut WorkMeter,
    ) -> Result<Option<Self>, ValidationFailure> {
        let Some(identity) = record.identity.as_deref() else {
            return Ok(None);
        };
        let identity = meter.boxed_str(identity)?;
        let laws = Self::copy_laws(&record.laws, meter)?;
        let mode = Self::copy_mode(record.mode.as_ref(), meter)?;
        let mut leaves = meter.vec(record.leaves.len())?;
        for leaf in &record.leaves {
            let mut path = meter.vec(leaf.path.len())?;
            for segment in &leaf.path {
                path.push(meter.boxed_str(segment)?);
            }
            leaves.push(OperationLeafWire {
                path,
                laws: Self::copy_laws(&leaf.laws, meter)?,
                mode: Self::copy_mode(leaf.mode.as_ref(), meter)?,
            });
        }
        let declaration = record.copy_member_declaration(meter)?;
        let context = record.copy_member_context(meter)?;
        let mut copy_id = |id: Option<&CheckedNodeId>| id.map(|id| meter.clone_id(id)).transpose();
        let member_ids = CheckedOperationMemberIds {
            declaration,
            context,
            destination_type: copy_id(record.member_ids.destination_type.as_ref())?,
            population: copy_id(record.member_ids.population.as_ref())?,
            target_declaration: copy_id(record.member_ids.target_declaration.as_ref())?,
            target_node: copy_id(record.member_ids.target_node.as_ref())?,
            target_parallel: copy_id(record.member_ids.target_parallel.as_ref())?,
        };
        Ok(Some(Self {
            identity,
            laws,
            mode,
            member: record.member.clone(),
            leaves,
            member_ids,
        }))
    }
    /// The wire member's decoded `kind`: `None` when the operation carries no
    /// member (or one without a string `kind`), `Some(None)` when the `kind`
    /// is outside the catalog's vocabulary.
    // Decodes the wire member kind.
    fn member_kind_class(&self) -> Option<Option<OperationMemberKind>> {
        let kind = self.member_node()?.get("kind")?.as_str()?;
        Some(OperationMemberKind::from_wire(kind))
    }

    /// Classify the catalogued wire identity for field-read admission.
    #[ix_trace_rs::string_edge]
    fn field_projection_identity(&self) -> FieldProjectionIdentity {
        match self.identity.as_ref() {
            "filament.op.record.project" => FieldProjectionIdentity::RecordProject,
            _ => FieldProjectionIdentity::Other,
        }
    }

    #[implements("FSpec-FR-341-AC-21")]
    fn admitted_views(
        &self,
        entry: &OperationCatalogEntry,
        meter: &mut WorkMeter,
    ) -> Result<Option<CheckedOperationViews>, ValidationFailure> {
        macro_rules! need {
            ($value:expr) => {
                match $value {
                    Some(value) => value,
                    None => return Ok(None),
                }
            };
        }
        fn definition(
            value: &CheckedArtifactRef,
            meter: &mut WorkMeter,
        ) -> Result<CheckedArtifactRef, ValidationFailure> {
            Ok(CheckedArtifactRef {
                authority: meter.boxed_str(&value.authority)?,
                identity: meter.boxed_str(&value.identity)?,
            })
        }
        fn mode(
            value: &OperationModeWire,
            meter: &mut WorkMeter,
        ) -> Result<Option<CheckedOperationMode>, ValidationFailure> {
            Ok(Some(CheckedOperationMode {
                kind: need!(value.kind_class()),
                value: meter.boxed_str(&value.value)?,
            }))
        }
        fn laws(
            values: &[OperationLawWire],
            meter: &mut WorkMeter,
        ) -> Result<Option<Vec<CheckedOperationLaw>>, ValidationFailure> {
            let mut laws = meter.vec(values.len())?;
            for law in values {
                laws.push(CheckedOperationLaw {
                    role: need!(law.role_class()),
                    definition: definition(&law.definition, meter)?,
                });
            }
            Ok(Some(laws))
        }
        let member = match self.member_node() {
            Some(member) => Some(need!(CheckedOperationMember::from_validated_node(
                member,
                &self.member_ids,
                meter
            )?)),
            None => None,
        };
        let member_declaration = member_declaration(self)
            .map(|id| meter.clone_id(id))
            .transpose()?;
        let projection_field = match member.as_ref() {
            Some(CheckedOperationMember::Field {
                declaration, name, ..
            }) => Some((meter.clone_id(declaration)?, meter.boxed_str(name)?)),
            _ => None,
        };
        let state_clause_kind = match member.as_ref() {
            Some(CheckedOperationMember::StateClause { clause, .. }) => Some(*clause),
            _ => None,
        };
        let mode_view = match self.mode.as_ref() {
            Some(value) => Some((need!(value.kind_class()), meter.boxed_str(&value.value)?)),
            None => None,
        };
        let mut constraints = meter.vec(entry.constraints.len())?;
        for constraint in &entry.constraints {
            constraints.push(CheckedOperationConstraint {
                kind: constraint.kind,
                operands: meter.copy_slice(&constraint.operands)?,
                family: constraint
                    .family
                    .as_deref()
                    .map(|family| meter.boxed_str(family))
                    .transpose()?,
            });
        }
        let mut leaves = meter.vec(self.leaves.len())?;
        for leaf in &self.leaves {
            let mut path = meter.vec(leaf.path.len())?;
            for segment in &leaf.path {
                path.push(meter.boxed_str(segment)?);
            }
            leaves.push(CheckedOperationLeaf {
                path,
                laws: need!(laws(&leaf.laws, meter)?),
                mode: match leaf.mode.as_ref() {
                    Some(value) => Some(need!(mode(value, meter)?)),
                    None => None,
                },
            });
        }
        let mut law_definitions = meter.vec(self.laws.len())?;
        for law in &self.laws {
            law_definitions.push(definition(&law.definition, meter)?);
        }
        let record = CheckedOperationRecord {
            identity: meter.boxed_str(&self.identity)?,
            mode: match self.mode.as_ref() {
                Some(value) => Some(need!(mode(value, meter)?)),
                None => None,
            },
            laws: need!(laws(&self.laws, meter)?),
            member,
            constraints,
            leaves,
        };
        meter.reserve(std::mem::size_of::<CheckedOperationRecord>())?;
        Ok(Some(CheckedOperationViews {
            record: Some(Box::new(record)),
            state_clause_kind,
            projection_field,
            member_declaration,
            mode: mode_view,
            law_definitions,
        }))
    }
}

impl OperationLawWire {
    pub(super) fn role_class(&self) -> Option<LawRole> {
        LawRole::from_wire(&self.role)
    }
}
impl OperationModeWire {
    fn kind_class(&self) -> Option<OperationModeKind> {
        OperationModeKind::from_wire(&self.kind)
    }
}

impl<'de> Deserialize<'de> for OperationWire {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let operation = super::typed_terms::CheckedApplicationOperation::deserialize(deserializer)?;
        Self::from_record(operation.record(), &mut WorkMeter::new(u64::MAX))
            .map_err(|_| serde::de::Error::custom("operation record could not be copied"))?
            .ok_or_else(|| serde::de::Error::custom("missing operation identity"))
    }
}

/// Every application node's `operation`, in ascending structural node-id order,
/// checked against [`operation_catalog`] and `lock`. Reports the first node
/// that fails, at the first check it fails, in this order: `unknown-operation`,
/// `operation-class-mismatch`, `operation-law-missing`,
/// `operation-law-mismatch`, `operation-law-unselected`,
/// `operation-mode-mismatch`, `operation-member-mismatch` — these seven match
/// the upstream contract description's own order — then
/// `operator-ineligible` (arity,
/// operand family, named-member existence), then `operation-mode-type-mismatch`
/// (an operand or leaf whose own type pins a value the wire's mode disagrees
/// with). The upstream description instead orders
/// `operation-mode-type-mismatch` before
/// `operator-ineligible`; this implementation runs the reverse, and no
/// upstream vector distinguishes the two orders, so this one adjacent pair's
/// relative order is not pinned by any vector — do not read it as validated
/// against the upstream description.
pub(super) struct OperationNodeOrder<'a> {
    pub(super) catalog: &'a OperationCatalog,
    pub(super) wire_index: &'a GraphIndex<'a>,
    pub(super) structural_keys: &'a [std::sync::Arc<CheckedNodeId>],
    pub(super) opaque_law_definitions: bool,
    pub(super) allow_unselected_law_definitions: bool,
}

#[implements("FSpec-FR-772-AC-3", "FR-038-AC-508")]
#[implements("FR-358-AC-12", "FR-038-AC-511")]
pub(super) fn validate_operations(
    nodes: &[CheckedSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    order: OperationNodeOrder<'_>,
    terms: &[Option<CheckedTerm>],
    lock: &CheckedPackageLockV2,
    owners: &ModelOwners<'_>,
    dependencies: &SuppliedDependencies<'_>,
    meter: &mut WorkMeter,
) -> Result<Vec<(usize, CheckedOperationViews)>, ValidationFailure> {
    let catalog = order.catalog;
    meter.restore_site(None);
    let flat_index = FlatWireIndex::new(order.wire_index, meter)?;
    let graph = Graph {
        nodes,
        kinds,
        index: order.wire_index,
        structural_keys: order.structural_keys,
        terms,
    };
    let references = DependencyReferences::new(dependencies);
    let scoped_domains =
        super::timed_model::scoped_guard_domain_index(terms, kinds, order.wire_index, meter)?;
    let mut admitted_views = Vec::new();
    // Temporal placement precedes every operation refusal, including one at
    // a structurally earlier node (FR-038-AC-67).
    for &position in order.wire_index.values() {
        if let Some(failure) = case_placement_defect(position, &graph, meter) {
            return Err(failure);
        }
    }
    let binder_reads = BinderReads::new(&graph, meter)?;
    let mut events = EventReach::new(&graph, owners);
    // Select the first defect of this whole step by rebuilt structural key.
    // Comparing only defective entries keeps a valid deep chain linear in
    // its shared-key depth. An incomplete read cannot establish a first
    // refusal and is returned as incomplete.
    let mut first_refusal = None;
    for &position in order.wire_index.values() {
        let node = &nodes[position];
        meter.at_node(position, super::graph_storage::node_form(&node.node_tag));
        let checked = (|| -> Result<(), ValidationFailure> {
            if let Some(failure) = binder_reads.stray_defect(position, &graph, meter)? {
                return Err(failure);
            }
            if !matches!(
                graph.terms.get(position).and_then(Option::as_ref),
                Some(CheckedTerm::Application { .. })
            ) {
                // Union, literal and dependency-reference joins share this
                // structural-order step (FSpec FR-322, step 7; FR-440).
                if let Some(failure) = union_defect(position, &graph, owners, meter)? {
                    return Err(failure);
                }
                if let Some(failure) = tuple_value_defect(position, &graph, owners, meter)? {
                    return Err(failure);
                }
                if let Some(term) = graph.terms.get(position).and_then(Option::as_ref) {
                    references.walk_admitted(Referrer { node, position }, term, meter)?;
                }
                if let Some(failure) = literal_defect(node, position, &graph, owners, meter)? {
                    return Err(failure);
                }
                if let Some(failure) = body_root_defect(position, &graph, owners, meter)? {
                    return Err(failure);
                }
                return Ok(());
            }
            let application = Application { node, position };
            if let Some(failure) = operation_defect(
                application,
                &graph,
                lock,
                owners,
                references,
                OperationResolution {
                    scoped_domain: scoped_domains.nodes.get(position).copied().unwrap_or(false),
                    catalog,
                    fast_index: Some(&flat_index),
                    binder_reads: Some(&binder_reads),
                    opaque_law_definitions: order.opaque_law_definitions,
                    allow_unselected_law_definitions: order.allow_unselected_law_definitions,
                },
                &mut events,
                meter,
                &mut admitted_views,
            )? {
                return Err(failure);
            }
            if let Some(failure) = body_root_defect(position, &graph, owners, meter)? {
                return Err(failure);
            }
            Ok(())
        })();
        if let Err(failure) = checked {
            if !matches!(failure, ValidationFailure::Refused(_)) {
                return Err(failure);
            }
            // Every built diagnostic keeps its charge. Move only the payment
            // marker with its candidate, so a later defect cannot pay for or
            // erase payment of the structurally first refusal.
            let paid = meter
                .budget_mut()
                .and_then(super::NativeJoinBudget::take_paid);
            if first_refusal.as_ref().is_none_or(|(first, _, _)| {
                order
                    .wire_index
                    .resolved_at(position, order.structural_keys)
                    < order.wire_index.resolved_at(*first, order.structural_keys)
            }) {
                first_refusal = Some((position, failure, paid));
            }
        }
    }
    if let Some((_, failure, paid)) = first_refusal {
        if let (Some(budget), Some(outcome)) = (meter.budget_mut(), paid) {
            budget.set_paid(outcome);
        }
        return Err(failure);
    }
    validate_slot_uses(&graph, &scoped_domains.edges, meter)?;
    one_alias_one_type(nodes, terms, meter)?;
    Ok(admitted_views)
}

const SLOTS: &str = "filament.op.option.slots";
const COLLECTION_SIZE: &str = "filament.op.collection.size";

fn executable_size(kind: CheckedNodeKind, identity: &str, arity: usize) -> bool {
    matches!(kind, CheckedNodeKind::Expression(_)) && identity == COLLECTION_SIZE && arity == 1
}

#[implements("FSpec-FR-772-AC-5")]
fn validate_slot_uses(
    graph: &Graph<'_>,
    scoped_edges: &[*const CheckedNodeId],
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    let is_slots = |position: usize| {
        matches!(
            graph.terms.get(position).and_then(Option::as_ref),
            Some(CheckedTerm::Application { operation, .. }) if operation.identity() == Some(SLOTS)
        )
    };
    if !graph.index.values().any(|&position| is_slots(position)) {
        return Ok(());
    }
    let mut used = meter.filled(graph.nodes.len(), false)?;
    for &position in graph.index.values() {
        let Some(root) = graph.terms.get(position).and_then(Option::as_ref) else {
            continue;
        };
        let allow_operand = match root {
            CheckedTerm::Application {
                operation,
                arguments,
                ..
            } => operation.identity().is_some_and(|identity| {
                matches!(
                    identity,
                    "filament.op.collection.forall" | "filament.op.collection.exists"
                ) || executable_size(graph.kinds[position], identity, arguments.len())
            }),
            _ => false,
        };
        super::dependency_references::walk_slot_uses(
            Referrer {
                node: &graph.nodes[position],
                position,
            },
            root,
            allow_operand,
            |target, legal_argument| {
                let slot = graph
                    .index
                    .get(target)
                    .copied()
                    .filter(|&slot| is_slots(slot))?;
                let legal = legal_argument
                    || scoped_edges
                        .binary_search(&std::ptr::from_ref(target))
                        .is_ok();
                used[slot] |= legal;
                Some(legal)
            },
            meter,
        )?;
    }
    for &position in graph.index.values() {
        if is_slots(position) && !used[position] {
            let application = Application {
                node: &graph.nodes[position],
                position,
            };
            return Err(application.refuse_read(
                CheckedPackageRefusalCode::IllTyped,
                application.read_node().key("body"),
                CheckedPackageRefusalCause::OperatorIneligible,
                meter,
            ));
        }
    }
    Ok(())
}

/// FR-322 "Named type arguments" rule 5 over `(alias, declaration, position)`
/// rows of the `type_argument` members carrying an alias: the later and the
/// earlier position of the conflict whose later member comes first in graph
/// order, where a conflict is a member whose alias equals an earlier member's
/// while its declaration differs.
fn first_alias_conflict<D: PartialEq>(
    rows: &mut [((&str, &str), &D, usize)],
) -> Option<(usize, usize)> {
    // Rows of one alias keep graph order; the first of a group is the
    // earliest member carrying it.
    rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.cmp(&b.2)));
    let mut first: Option<(usize, usize)> = None;
    for group in rows.chunk_by(|a, b| a.0 == b.0) {
        let earliest = &group[0];
        let Some(later) = group.iter().find(|row| row.1 != earliest.1) else {
            continue;
        };
        if first.is_none_or(|(held, _)| later.2 < held) {
            first = Some((later.2, earliest.2));
        }
    }
    first
}

/// FSpec FR-322 "Named type arguments", rule 5, run once every application
/// has passed: in graph order, a `type_argument` member whose `alias` equals
/// an earlier member's while its `declaration` names a different node is
/// `ill_typed`/`type-mismatch` at the later member's `alias`, naming both
/// applications.
fn one_alias_one_type(
    nodes: &[CheckedSemanticNodeV2],
    terms: &[Option<CheckedTerm>],
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    let mut labelled: Vec<((&str, &str), &CheckedNodeId, usize)> = Vec::new();
    for (position, term) in terms.iter().enumerate() {
        let Some(CheckedTerm::Application { operation, .. }) = term else {
            continue;
        };
        let record = operation.record();
        let (Some(member), Some(declaration)) = (
            record.member.as_ref(),
            record.member_ids.declaration.as_ref(),
        ) else {
            continue;
        };
        let member = super::TermNode::of(member);
        if member.get("kind").and_then(super::TermNode::as_str) != Some("type_argument") {
            continue;
        }
        if let Some(alias) = alias_of(member) {
            meter.room(&mut labelled, 1)?;
            labelled.push((alias, declaration, position));
        }
    }
    let Some((later, earlier)) = first_alias_conflict(&mut labelled) else {
        return Ok(());
    };
    let alias_at = |position: usize| {
        node_pointer(position)
            .key("body")
            .key("operation")
            .key("member")
            .key("alias")
    };
    let mut failure = ValidationFailure::refused_at(
        CheckedPackageRefusalCode::IllTyped,
        alias_at(later),
        Some(CheckedPackageRefusalCause::TypeMismatch),
        nodes[later].node_id.clone(),
    );
    if let ValidationFailure::Refused(refusal) = &mut failure {
        refusal.push_path(alias_at(earlier));
    }
    Err(failure)
}

/// A sorted lookup of flat IDs for repeated operand-family reads. Deep
/// probes outside a wholly flat graph are rejected before structural comparison.
struct FlatWireIndex<'a> {
    flat: SortedTable<FlatNodeKey<'a>, usize>,
    has_nested: bool,
}

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
struct FlatNodeKey<'a>(&'a CheckedNodeId);

impl<'a> FlatNodeKey<'a> {
    fn new(id: &'a CheckedNodeId) -> Option<Self> {
        id.path
            .iter()
            .all(|segment| !matches!(segment, CheckedNodePathSegment::Node(_)))
            .then_some(Self(id))
    }
}

impl<'a> FlatWireIndex<'a> {
    fn new(index: &GraphIndex<'a>, meter: &mut WorkMeter) -> Result<Self, ValidationFailure> {
        let mut flat = meter.vec(index.len())?;
        let mut has_nested = false;
        for (&id, &position) in index {
            if let Some(key) = FlatNodeKey::new(id) {
                flat.push((key, position));
            } else {
                has_nested = true;
            }
        }
        // Flat keys contain no nested IDs, so comparing them needs no spill.
        Ok(Self {
            flat: SortedTable::from_vec(flat, usize::cmp),
            has_nested,
        })
    }

    fn get(&self, id: &CheckedNodeId, ordered: &GraphIndex<'_>) -> Option<usize> {
        if let Some(key) = FlatNodeKey::new(id) {
            self.flat.get(&key).copied()
        } else if self.has_nested {
            ordered.get(id).copied()
        } else {
            None
        }
    }
}

fn operand_position(
    id: &CheckedNodeId,
    index: &GraphIndex<'_>,
    fast: Option<&FlatWireIndex<'_>>,
) -> Option<usize> {
    fast.map_or_else(|| index.get(id).copied(), |fast| fast.get(id, index))
}

#[implements("FSpec-FR-322-AC-553")]
fn literal_kind_for_type(
    type_id: &CheckedNodeId,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
) -> Option<LiteralKind> {
    graph.index.begin_walk();
    let mut current = type_id;
    loop {
        let position = *graph.index.get(current)?;
        let node = graph.nodes.get(position)?;
        let kind = *graph.kinds.get(position)?;
        if !graph.index.first_visit(&node.node_id) {
            return None;
        }
        if kind == CheckedNodeKind::Model(ModelForm::VariantType)
            && matches!(node.owner.as_ref(), Some(CheckedNodeOwner::Model { .. }))
        {
            return owners
                .variant_is_enum(&node.node_id)
                .then_some(LiteralKind::Enum);
        }
        return match kind {
            CheckedNodeKind::ScalarType(form) => Some(match form {
                ScalarTypeForm::Boolean => LiteralKind::Boolean,
                ScalarTypeForm::Integer => LiteralKind::Integer,
                ScalarTypeForm::Rational => LiteralKind::Rational,
                ScalarTypeForm::Decimal => LiteralKind::Decimal,
                ScalarTypeForm::Float32 => LiteralKind::Float32Bits,
                ScalarTypeForm::Float64 => LiteralKind::Float64Bits,
                ScalarTypeForm::Text => LiteralKind::Text,
                ScalarTypeForm::String => LiteralKind::String,
                ScalarTypeForm::Bytes => LiteralKind::Bytes,
                ScalarTypeForm::JsonObject => LiteralKind::JsonObject,
                ScalarTypeForm::Uuid => LiteralKind::Uuid,
                ScalarTypeForm::Timestamp => LiteralKind::Timestamp,
                ScalarTypeForm::Enum => LiteralKind::Enum,
                ScalarTypeForm::Unit
                | ScalarTypeForm::CarriedQuantity
                | ScalarTypeForm::BoundedQuantity => LiteralKind::Quantity,
                ScalarTypeForm::Dimension
                | ScalarTypeForm::DimensionEquivalence
                | ScalarTypeForm::CompoundUnit
                | ScalarTypeForm::ClockReference => return None,
            }),
            CheckedNodeKind::CompositeType(CompositeTypeForm::Option) => Some(LiteralKind::None),
            CheckedNodeKind::CompositeType(CompositeTypeForm::Reference) => {
                Some(LiteralKind::Reference)
            }
            CheckedNodeKind::BoundedDomain(_) => {
                current = &node.semantic_type;
                continue;
            }
            _ => None,
        };
    }
}

#[implements("FSpec-FR-322-AC-553")]
#[implements("FR-038-AC-508", "FR-038-AC-511")]
fn model_correspondence_literal_defect(
    node: &CheckedSemanticNodeV2,
    position: usize,
    term: &CheckedTerm,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let CheckedTerm::ModelCorrespondence {
        literal_types,
        members,
    } = term
    else {
        return Ok(None);
    };
    // Keep the member path on the stack. Only a denied work charge or a
    // malformed literal needs an owned pointer, paid before construction.
    let members_at = stage_storage::node_path(position)
        .key("body")
        .key("members");
    for (member_index, member) in members.iter().enumerate() {
        let member_at = members_at.index(member_index);
        stage_storage::charge_at(meter, member_at)?;
        let Some(type_id) = usize::try_from(member.type_ref)
            .ok()
            .and_then(|index| literal_types.get(index))
        else {
            // The closed-body reader has already range-checked this index.
            return Ok(Some(stage_storage::refuse_unlocated(
                meter,
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                member_at.key("type_ref"),
            )));
        };
        let mismatch = |meter: &mut WorkMeter| {
            stage_storage::refuse_at(
                meter,
                CheckedPackageRefusalCode::IllTyped,
                Some(CheckedPackageRefusalCause::TypeMismatch),
                member_at.key("value"),
                &node.node_id,
            )
        };
        let Some(value_kind) = literal_kind_for_type(type_id, graph, owners) else {
            return Ok(Some(mismatch(meter)));
        };
        if (value_kind == LiteralKind::Reference
            && !reference_literal_target_is_object(type_id, graph))
            || super::typed_terms::decode_literal(
                value_kind,
                &member.value,
                &meter.execution.bounds,
                &meter.execution.storage,
            )
            .map_err(ValidationFailure::Stopped)?
            .is_none()
        {
            return Ok(Some(mismatch(meter)));
        }
        if value_kind == LiteralKind::Text
            && text_literal_membership(type_id, &member.value, graph, meter)? == Some(false)
        {
            return Ok(Some(mismatch(meter)));
        }
    }
    Ok(None)
}

/// Check each literal type before native payload syntax, including body roots
/// and arguments in `any_value` positions. The heap stack retains authored
/// paths and the second pass over native literals preserves type precedence.
fn literal_defect<'t>(
    node: &CheckedSemanticNodeV2,
    position: usize,
    graph: &Graph<'t>,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let Some(root) = graph.terms.get(position).and_then(Option::as_ref) else {
        return Ok(None);
    };
    if let Some(failure) =
        model_correspondence_literal_defect(node, position, root, graph, owners, meter)?
    {
        return Ok(Some(failure));
    }
    if matches!(root, CheckedTerm::ModelCorrespondence { .. }) {
        return Ok(None);
    }
    // Each term waits with the step that reached it, so a path is built only
    // for the one refusal that names it.
    let mut steps: Vec<Step> = meter.vec(1)?;
    steps.push(Step::BODY);
    let mut pending: Vec<(&'t CheckedTerm, usize)> = meter.vec(1)?;
    pending.push((root, 0));
    let mut native: Vec<(bool, usize)> = Vec::new();
    while let Some((term, path)) = pending.pop() {
        if let CheckedTerm::Literal {
            type_id,
            value_kind: kind,
            value,
        } = term
        {
            // Every literal is admitted under the reader's original value
            // bounds, including nodes without a resolved operand family.
            let decoded = super::typed_terms::decode_literal(
                *kind,
                value,
                &meter.execution.bounds,
                &meter.execution.storage,
            )
            .map_err(ValidationFailure::Stopped)?;
            let family = resolve_selected_family(type_id, graph, owners);
            // IEEE bits require their own width and quantities require a unit
            // even when the declared node has no operand family. Other literal
            // kinds keep their existing familyless-type behavior.
            if family.is_none()
                && !matches!(
                    kind,
                    LiteralKind::Float32Bits | LiteralKind::Float64Bits | LiteralKind::Quantity
                )
            {
                continue;
            }
            let fits = match kind {
                LiteralKind::Boolean => family == Some("boolean"),
                LiteralKind::Integer => family == Some("integer"),
                LiteralKind::Rational => family == Some("rational"),
                LiteralKind::Quantity => family == Some("quantity"),
                LiteralKind::Decimal => family == Some("decimal"),
                LiteralKind::Float32Bits => family == Some("float32"),
                LiteralKind::Float64Bits => family == Some("float64"),
                LiteralKind::Text => family == Some("text"),
                LiteralKind::String => family == Some("string"),
                LiteralKind::Bytes => family == Some("bytes"),
                LiteralKind::JsonObject => family == Some("json_object"),
                LiteralKind::Uuid => family == Some("uuid"),
                LiteralKind::Timestamp => family == Some("timestamp"),
                LiteralKind::Enum => matches!(family, Some("enum" | "ordered_enum")),
                LiteralKind::None => family == Some("option"),
                LiteralKind::Reference => {
                    family == Some("reference")
                        && reference_literal_target_is_object(type_id, graph)
                }
            };
            if !fits {
                return Ok(Some(ValidationFailure::refused_at(
                    CheckedPackageRefusalCode::IllTyped,
                    step_pointer(&steps, position, path).key("type"),
                    Some(CheckedPackageRefusalCause::OperatorIneligible),
                    node.node_id.clone(),
                )));
            }
            if *kind == LiteralKind::Text {
                match text_literal_membership(type_id, value, graph, meter) {
                    Ok(Some(false)) => {
                        return Ok(Some(ValidationFailure::refused_at(
                            CheckedPackageRefusalCode::IllTyped,
                            step_pointer(&steps, position, path).key("value"),
                            Some(CheckedPackageRefusalCause::TypeMismatch),
                            node.node_id.clone(),
                        )));
                    }
                    Err(failure) => return Ok(Some(failure)),
                    Ok(Some(true) | None) => {}
                }
            }
            let valid_native =
                match kind {
                    LiteralKind::String => Some(value.is_string()),
                    LiteralKind::Bytes | LiteralKind::JsonObject => Some(decoded.is_some()),
                    LiteralKind::Uuid => Some(value.as_str().is_some_and(canonical_uuid)),
                    LiteralKind::Timestamp => Some(value.as_str().is_some_and(|text| {
                        text.parse::<i128>().is_ok_and(|n| displays_as(n, text))
                    })),
                    LiteralKind::Reference => {
                        Some(value.as_str().is_some_and(canonical_reference_identity))
                    }
                    LiteralKind::Quantity => {
                        // Closed timed and schedulability body passes already
                        // validate exact reduced rationals, including an explicit
                        // denominator of one.
                        let exact_body_quantity = graph
                            .index
                            .get(&node.node_id)
                            .and_then(|&position| graph.kinds.get(position))
                            .is_some_and(|kind| {
                                matches!(
                                    kind,
                                    CheckedNodeKind::Claim(ClaimForm::Schedulability)
                                        | CheckedNodeKind::TimedModel(
                                            super::TimedModelForm::Reset
                                                | super::TimedModelForm::Constraint
                                        )
                                )
                            });
                        if exact_body_quantity {
                            None
                        } else {
                            Some(match value.as_str() {
                                Some(text) => meter.canonical_rational(text)?.is_some(),
                                None => false,
                            })
                        }
                    }
                    LiteralKind::Boolean
                    | LiteralKind::Integer
                    | LiteralKind::Rational
                    | LiteralKind::Decimal
                    | LiteralKind::Float32Bits
                    | LiteralKind::Float64Bits
                    | LiteralKind::Text
                    | LiteralKind::Enum
                    | LiteralKind::None => None,
                };
            if let Some(valid) = valid_native {
                meter.push(&mut native, (valid, path))?;
            }
        }
        let child = |meter: &mut WorkMeter,
                     steps: &mut Vec<Step>,
                     pending: &mut Vec<(&'t CheckedTerm, usize)>,
                     term: &'t CheckedTerm,
                     key: &'static str,
                     index: Option<usize>|
         -> Result<(), ValidationFailure> {
            meter.push(
                steps,
                Step {
                    parent: path,
                    key,
                    index,
                },
            )?;
            meter.push(pending, (term, steps.len() - 1))
        };
        match term {
            CheckedTerm::Application { arguments, .. } => {
                for (index, term) in arguments.iter().enumerate().rev() {
                    child(
                        meter,
                        &mut steps,
                        &mut pending,
                        term,
                        "arguments",
                        Some(index),
                    )?;
                }
            }
            CheckedTerm::Aggregate { members, .. } => {
                for (index, term) in members.iter().enumerate().rev() {
                    child(
                        meter,
                        &mut steps,
                        &mut pending,
                        term,
                        "members",
                        Some(index),
                    )?;
                }
            }
            CheckedTerm::OperationAnchorBody(body) => {
                for (index, term) in body.members.iter().enumerate().rev() {
                    child(
                        meter,
                        &mut steps,
                        &mut pending,
                        term,
                        "members",
                        Some(index),
                    )?;
                }
            }
            CheckedTerm::Binding { value, .. } => {
                child(meter, &mut steps, &mut pending, value, "value", None)?;
            }
            CheckedTerm::Literal { .. }
            | CheckedTerm::Reference { .. }
            | CheckedTerm::DependencyReference { .. }
            | CheckedTerm::Frame { .. }
            | CheckedTerm::AbstractionRelation { .. }
            | CheckedTerm::ModelCorrespondence { .. }
            | CheckedTerm::ImplementationGuarantee { .. }
            | CheckedTerm::ComponentComposition { .. }
            | CheckedTerm::StepRead { .. }
            | CheckedTerm::StepIdentityType { .. }
            | CheckedTerm::Refinement { .. }
            | CheckedTerm::ExtensionForm { .. }
            | CheckedTerm::NominalBody(_) => {}
        }
    }
    for (valid, path) in native {
        if !valid {
            return Ok(Some(ValidationFailure::refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                step_pointer(&steps, position, path).key("value"),
                Some(CheckedPackageRefusalCause::InvalidValue),
                node.node_id.clone(),
            )));
        }
    }
    Ok(None)
}

/// One step from a term to its child in a body: the key, and the index
/// within it when the key holds a list.
#[derive(Clone, Copy)]
struct Step {
    parent: usize,
    key: &'static str,
    index: Option<usize>,
}

impl Step {
    const BODY: Self = Self {
        parent: usize::MAX,
        key: "body",
        index: None,
    };
}

/// The pointer of the term reached by step `at`, built only when a refusal
/// names it.
fn step_pointer(steps: &[Step], position: usize, at: usize) -> JsonPointer {
    let mut chain = Vec::new();
    let mut current = at;
    while let Some(step) = steps.get(current) {
        chain.push(*step);
        current = step.parent;
    }
    chain
        .iter()
        .rev()
        .fold(node_pointer(position), |pointer, step| {
            let pointer = pointer.key(step.key);
            match step.index {
                Some(index) => pointer.index(index),
                None => pointer,
            }
        })
}

/// Whether `value` prints exactly as `text`, without printing it anywhere.
fn displays_as(value: impl std::fmt::Display, text: &str) -> bool {
    struct Remaining<'a>(&'a str);
    impl std::fmt::Write for Remaining<'_> {
        fn write_str(&mut self, part: &str) -> std::fmt::Result {
            self.0 = self.0.strip_prefix(part).ok_or(std::fmt::Error)?;
            Ok(())
        }
    }
    let mut remaining = Remaining(text);
    std::fmt::write(&mut remaining, format_args!("{value}")).is_ok() && remaining.0.is_empty()
}

/// `None` keeps scalar Text literals outside the bounded-membership rule.
fn text_literal_membership(
    type_id: &CheckedNodeId,
    value: &super::CheckedJson,
    graph: &Graph<'_>,
    meter: &WorkMeter,
) -> Result<Option<bool>, ValidationFailure> {
    let Some(&position) = graph.index.get(type_id) else {
        return Ok(None);
    };
    if graph.kinds.get(position)
        != Some(&CheckedNodeKind::BoundedDomain(
            BoundedDomainForm::TextBounds,
        ))
    {
        return Ok(None);
    }
    let malformed = || {
        ValidationFailure::refused_at(
            CheckedPackageRefusalCode::InvalidPackage,
            node_pointer(position),
            Some(super::CheckedPackageRefusalCause::InvalidDerivedShape),
            graph.nodes[position].node_id.clone(),
        )
    };
    let Some((min, max, profile)) = graph
        .terms
        .get(position)
        .and_then(Option::as_ref)
        .and_then(super::equality_projection::text_bounds)
    else {
        return Err(malformed());
    };
    let profile = TextProfile::from_code(profile).ok_or_else(malformed)?;
    let Some(retained) = value.as_str() else {
        return Ok(Some(false));
    };
    let text_type =
        filament_exact::TextType::new(0, u64::MAX, profile).expect("unrestricted text domain");
    let normalized = match filament_exact::text_from_str(
        retained,
        &text_type,
        &meter.execution.bounds,
        &meter.execution.storage,
    ) {
        filament_exact::Outcome::Completed(text) => text.retained() == retained,
        filament_exact::Outcome::Stopped(stop) => return Err(ValidationFailure::Stopped(stop)),
    };
    // u64::MAX has twenty digits; the length is printed on the stack.
    let mut digits = [0_u8; 20];
    let mut at = digits.len();
    let mut rest = 0_u64;
    if profile == TextProfile::BinaryUtf8 {
        rest = u64::try_from(retained.len()).unwrap_or(u64::MAX);
    } else {
        for _ in retained.chars() {
            meter
                .execution
                .bounds
                .poll()
                .map_err(ValidationFailure::Stopped)?;
            rest += 1;
        }
    }
    loop {
        at -= 1;
        digits[at] = b'0' + (rest % 10) as u8;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    let length = std::str::from_utf8(&digits[at..]).unwrap_or("0");
    let in_bounds = super::structural::canonical_non_negative_cmp(min, length)
        != std::cmp::Ordering::Greater
        && super::structural::canonical_non_negative_cmp(length, max)
            != std::cmp::Ordering::Greater;
    Ok(Some(normalized && in_bounds))
}

fn canonical_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                *byte == b'-'
            } else {
                byte.is_ascii_digit() || (b'a'..=b'f').contains(byte)
            }
        })
}

fn canonical_reference_identity(value: &str) -> bool {
    !value.is_empty()
        && value.len().is_multiple_of(2)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn reference_literal_target_is_object(type_id: &CheckedNodeId, graph: &Graph<'_>) -> bool {
    let Some(&position) = graph.index.get(type_id) else {
        return false;
    };
    if graph.kinds.get(position)
        != Some(&CheckedNodeKind::CompositeType(
            CompositeTypeForm::Reference,
        ))
    {
        return false;
    }
    let Some(target) = graph
        .terms
        .get(position)
        .and_then(Option::as_ref)
        .and_then(super::structural::reference_type_target_ref)
    else {
        return false;
    };
    graph.index.get(target).is_some_and(|&target_position| {
        graph.kinds.get(target_position) == Some(&CheckedNodeKind::Model(ModelForm::ObjectType))
    })
}

/// The admitted graph an application's checks read.
#[derive(Clone, Copy)]
struct Graph<'g> {
    nodes: &'g [CheckedSemanticNodeV2],
    kinds: &'g [CheckedNodeKind],
    index: &'g GraphIndex<'g>,
    structural_keys: &'g [std::sync::Arc<CheckedNodeId>],
    terms: &'g [Option<CheckedTerm>],
}

impl Graph<'_> {
    fn structural_id<'a>(&'a self, wire: &'a CheckedNodeId) -> Option<&'a CheckedNodeId> {
        let position = *self.index.get(wire)?;
        self.structural_keys
            .get(position)
            .map(std::sync::Arc::as_ref)
    }
}

fn admitted_arguments<'g>(
    application: Application<'_>,
    graph: &Graph<'g>,
) -> Option<&'g [CheckedTerm]> {
    match graph.terms.get(application.position)?.as_ref()? {
        CheckedTerm::Application { arguments, .. } => Some(arguments),
        _ => None,
    }
}

fn carried_unit_and_mode<'g>(
    type_id: &CheckedNodeId,
    graph: &'g Graph<'_>,
) -> Option<(&'g CheckedNodeId, &'g str)> {
    let position = *graph.index.get(type_id)?;
    if graph.kinds.get(position)
        != Some(&CheckedNodeKind::ScalarType(
            ScalarTypeForm::CarriedQuantity,
        ))
    {
        return None;
    }
    let members = super::structural::typed_aggregate(graph.terms.get(position)?.as_ref()?)?;
    let unit = super::structural::typed_binding(members.first()?, "unit")
        .and_then(super::structural::typed_reference)?;
    let CheckedTerm::Literal { value, .. } =
        super::structural::typed_binding(members.get(2)?, "rounding")?
    else {
        return None;
    };
    Some((unit, value.as_str()?))
}

fn carried_result<'g>(
    application: Application<'_>,
    graph: &'g Graph<'_>,
) -> Option<(&'g CheckedNodeId, &'g str)> {
    let CheckedTerm::Application { result_type, .. } =
        graph.terms.get(application.position)?.as_ref()?
    else {
        return None;
    };
    carried_unit_and_mode(result_type, graph)
}

fn bounded_unit<'g>(type_id: &CheckedNodeId, graph: &'g Graph<'_>) -> Option<&'g CheckedNodeId> {
    let position = *graph.index.get(type_id)?;
    if graph.kinds.get(position)
        != Some(&CheckedNodeKind::ScalarType(
            ScalarTypeForm::BoundedQuantity,
        ))
    {
        return None;
    }
    let members = super::structural::typed_aggregate(graph.terms.get(position)?.as_ref()?)?;
    super::structural::typed_binding(members.first()?, "unit")
        .and_then(super::structural::typed_reference)
}

fn bounded_result<'g>(
    application: Application<'_>,
    graph: &'g Graph<'_>,
) -> Option<&'g CheckedNodeId> {
    let CheckedTerm::Application { result_type, .. } =
        graph.terms.get(application.position)?.as_ref()?
    else {
        return None;
    };
    bounded_unit(result_type, graph)
}

fn quantity_unit<'g>(type_id: &CheckedNodeId, graph: &'g Graph<'_>) -> Option<&'g CheckedNodeId> {
    bounded_unit(type_id, graph)
        .or_else(|| carried_unit_and_mode(type_id, graph).map(|(unit, _)| unit))
        .or_else(|| {
            let position = *graph.index.get(type_id)?;
            (graph.kinds.get(position) == Some(&CheckedNodeKind::ScalarType(ScalarTypeForm::Unit)))
                .then(|| &graph.nodes[position].node_id)
        })
}

#[ix_trace_rs::string_edge]
fn check_bounded_dimensions(
    application: Application<'_>,
    operation: &OperationWire,
    graph: &Graph<'_>,
    meter: &mut WorkMeter,
) -> Option<ValidationFailure> {
    if !matches!(
        operation.identity.as_ref(),
        "filament.op.quantity.add" | "filament.op.quantity.convert" | "filament.op.quantity.lt"
    ) {
        return None;
    }
    let CheckedTerm::Application { result_type, .. } =
        graph.terms.get(application.position)?.as_ref()?
    else {
        return None;
    };
    let arguments = admitted_arguments(application, graph)?;
    let types = || {
        arguments.iter().map(|argument| {
            operand_type_node_typed(argument, graph.nodes, graph.kinds, graph.index)
        })
    };
    // As before, an unresolved operand leaves this check inapplicable before
    // any dimension comparison. Borrow resolved IDs without a temporary Vec.
    if types().any(|type_id| type_id.is_none()) {
        return None;
    }
    if !types()
        .flatten()
        .any(|type_id| bounded_unit(type_id, graph).is_some())
        && bounded_unit(result_type, graph).is_none()
    {
        return None;
    }
    let first = types()
        .next()
        .flatten()
        .and_then(|type_id| quantity_unit(type_id, graph))?;
    let first_dimension = &graph.nodes[*graph.index.get(first)?].semantic_type;
    let operand_mismatch = types()
        .flatten()
        .skip(1)
        .filter_map(|type_id| quantity_unit(type_id, graph))
        .filter_map(|unit| graph.index.get(unit))
        .any(|position| &graph.nodes[*position].semantic_type != first_dimension);
    let result_mismatch = match operation.identity.as_ref() {
        "filament.op.quantity.lt" => false,
        "filament.op.quantity.add" => {
            graph
                .index
                .get(result_type)
                .and_then(|position| graph.kinds.get(*position))
                != Some(&CheckedNodeKind::ScalarType(ScalarTypeForm::Unit))
                || quantity_unit(result_type, graph)
                    .and_then(|unit| graph.index.get(unit))
                    .is_some_and(|position| {
                        &graph.nodes[*position].semantic_type != first_dimension
                    })
        }
        "filament.op.quantity.convert" => quantity_unit(result_type, graph)
            .and_then(|unit| graph.index.get(unit))
            .is_some_and(|position| &graph.nodes[*position].semantic_type != first_dimension),
        _ => return None,
    };
    (operand_mismatch || result_mismatch).then(|| {
        application.refuse_read(
            CheckedPackageRefusalCode::IllTyped,
            application.read_node(),
            CheckedPackageRefusalCause::OperatorIneligible,
            meter,
        )
    })
}

#[ix_trace_rs::string_edge]
fn check_quantity_conversion(
    application: Application<'_>,
    operation: &OperationWire,
    graph: &Graph<'_>,
) -> Option<ValidationFailure> {
    if operation.identity.as_ref() != "filament.op.quantity.convert" {
        return None;
    }
    let (result_unit, rounding) = carried_result(application, graph)
        .or_else(|| bounded_result(application, graph).map(|unit| (unit, "exact")))?;
    if operation.mode.as_ref().map(|mode| mode.value.as_ref()) != Some(rounding) {
        return Some(application.refuse(
            CheckedPackageRefusalCode::InvalidPackage,
            node_pointer(application.position),
            CheckedPackageRefusalCause::OperationModeTypeMismatch,
        ));
    }
    let ineligible = || {
        application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            node_pointer(application.position),
            CheckedPackageRefusalCause::OperatorIneligible,
        )
    };
    let source_type = admitted_arguments(application, graph)
        .and_then(|arguments| arguments.first())
        .and_then(|source| operand_type_node_typed(source, graph.nodes, graph.kinds, graph.index));
    let Some(source_type) = source_type else {
        return Some(ineligible());
    };
    let source_unit = carried_unit_and_mode(source_type, graph)
        .map(|(unit, _)| unit)
        .or_else(|| bounded_unit(source_type, graph))
        .or_else(|| {
            let position = *graph.index.get(source_type)?;
            (graph.kinds.get(position) == Some(&CheckedNodeKind::ScalarType(ScalarTypeForm::Unit)))
                .then(|| &graph.nodes[position].node_id)
        });
    let Some(source_unit) = source_unit else {
        return Some(ineligible());
    };
    let source_dimension = graph
        .index
        .get(source_unit)
        .map(|&position| &graph.nodes[position].semantic_type);
    let result_dimension = graph
        .index
        .get(result_unit)
        .map(|&position| &graph.nodes[position].semantic_type);
    match (source_dimension, result_dimension) {
        (Some(source), Some(result)) if source == result => None,
        _ => Some(ineligible()),
    }
}

fn is_model_deref_argument(argument: &CheckedTerm, graph: &Graph<'_>) -> bool {
    let deref = match argument {
        CheckedTerm::Reference { target } => graph
            .index
            .get(target)
            .and_then(|position| graph.terms.get(*position))
            .and_then(Option::as_ref),
        other => Some(other),
    };
    matches!(deref, Some(CheckedTerm::Application { operation, .. })
        if operation.identity() == Some("filament.op.model.deref"))
}

/// Structural forwarding already paid for by one application's operation check.
#[derive(Default)]
struct StructuralTypes {
    resolved: Vec<(usize, (usize, CheckedNodeKind))>,
}

/// Shared accounting state while one application checks operands and leaves.
struct OperationWork<'a, 'b> {
    meter: &'a mut WorkMeter<'b>,
    structural: &'a mut StructuralTypes,
}

/// A stored test pointer or a borrowed strict-reader position. Healthy reads
/// carry fixed steps; diagnostic strings are constructed only after denial.
// The stack path is the point of the variant; boxing it would be a heap
// request of its own.
#[allow(clippy::large_enum_variant)]
#[derive(Clone)]
enum OperationPath {
    Held(JsonPointer),
    Read(super::stage_storage::Path<'static>),
}
impl From<JsonPointer> for OperationPath {
    fn from(pointer: JsonPointer) -> Self {
        Self::Held(pointer)
    }
}
trait DiagnosticPath {
    fn position(&self) -> super::stage_storage::Position<'_>;
    fn pointer(&self) -> JsonPointer {
        self.position().build()
    }
}
impl DiagnosticPath for JsonPointer {
    fn position(&self) -> super::stage_storage::Position<'_> {
        super::stage_storage::Position::Recorded(self)
    }
}
impl DiagnosticPath for super::stage_storage::Path<'_> {
    fn position(&self) -> super::stage_storage::Position<'_> {
        (*self).into()
    }
}
impl DiagnosticPath for OperationPath {
    fn position(&self) -> super::stage_storage::Position<'_> {
        match self {
            Self::Held(pointer) => super::stage_storage::Position::Recorded(pointer),
            Self::Read(path) => (*path).into(),
        }
    }
}
impl OperationPath {
    fn index(&self, index: usize) -> JsonPointer {
        self.pointer().index(index)
    }
}
fn work_at_path(
    meter: &mut WorkMeter,
    at: &impl DiagnosticPath,
    amount: u64,
) -> Result<(), ValidationFailure> {
    let locus = meter.budget_mut().and_then(|budget| budget.active_locus());
    let (stage, index, form) = match locus {
        Some(super::NativeJoinLocus {
            source: super::NativeJoinLocusSource::PackageRead(stage, index),
            form,
        }) => (stage, index, form),
        _ => (super::PackageReadStage::Graph, 0, "leaves"),
    };
    super::stage_storage::work(
        meter,
        &super::stage_storage::Site::new(stage, index, form, at.position()),
        amount,
    )
}

impl StructuralTypes {
    /// Resolve aliases and non-population domains, charging each forwarding node
    /// before reading its successor. Successful suffixes share their answer.
    fn resolve(
        &mut self,
        type_id: &CheckedNodeId,
        graph: &Graph<'_>,
        meter: &mut WorkMeter,
        at: &impl DiagnosticPath,
    ) -> Result<Option<(usize, CheckedNodeKind)>, ValidationFailure> {
        let Some(mut position) = graph.index.get(type_id).copied() else {
            return Ok(None);
        };
        let mut walked = Vec::new();
        let mut seen = Vec::new();
        let resolved = loop {
            if let Ok(at) = self
                .resolved
                .binary_search_by_key(&position, |entry| entry.0)
            {
                break Some(self.resolved[at].1);
            }
            if !meter.insert_sorted(&mut seen, position)? {
                break None;
            }
            let Some(kind) = graph.kinds.get(position).copied() else {
                break None;
            };
            let Some(node) = graph.nodes.get(position) else {
                break None;
            };
            let forwards = kind == CheckedNodeKind::CompositeType(CompositeTypeForm::Alias)
                || matches!(kind, CheckedNodeKind::BoundedDomain(form)
                    if !matches!(form,
                        BoundedDomainForm::ModelPopulation
                            | BoundedDomainForm::FiniteTracePopulation));
            if !forwards {
                break Some((position, kind));
            }
            work_at_path(meter, at, 1)?;
            meter.push(&mut walked, position)?;
            if node.semantic_type == node.node_id {
                break Some((position, kind));
            }
            let Some(next) = graph.index.get(&node.semantic_type).copied() else {
                break None;
            };
            position = next;
        };
        if let Some(found) = resolved {
            for position in walked {
                match self
                    .resolved
                    .binary_search_by_key(&position, |entry| entry.0)
                {
                    Ok(at) => self.resolved[at].1 = found,
                    Err(at) => {
                        meter.room(&mut self.resolved, 1)?;
                        self.resolved.insert(at, (position, found));
                    }
                }
            }
        }
        Ok(resolved)
    }
}

/// Check a catalogued type-argument member result after operand admission.
#[ix_trace_rs::string_edge]
fn check_type_argument_member_result(
    application: Application<'_>,
    operation: &OperationWire,
    entry: &OperationCatalogEntry,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    catalog: &OperationCatalog,
) -> Option<ValidationFailure> {
    if entry.result != CatalogResult::Member
        || entry.member != Some(OperationMemberKind::TypeArgument)
    {
        return None;
    }
    let refuse = || {
        application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            if matches!(
                operation.identity.as_ref(),
                "filament.op.collection.sum.carried_quantity"
                    | "filament.op.collection.only"
                    | "filament.op.collection.seq"
            ) {
                node_pointer(application.position)
            } else {
                application.body(&["result_type"])
            },
            CheckedPackageRefusalCause::OperatorIneligible,
        )
    };
    let expected_family = entry
        .constraints
        .iter()
        .find(|constraint| constraint.kind == OperationConstraintKind::MemberFamily)
        .and_then(|constraint| constraint.family.as_deref());
    let Some(member) = member_declaration(operation) else {
        return Some(refuse());
    };
    let result = graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
        .and_then(|term| match term {
            CheckedTerm::Application { result_type, .. } => Some(result_type),
            _ => None,
        });
    let Some(result) = result else {
        return Some(refuse());
    };
    if result != member {
        return Some(refuse());
    }
    // A model population can be the exact member result even when a
    // catalog family constraint describes the operation's ordinary result.
    let population_result = graph
        .index
        .get(member)
        .and_then(|position| graph.kinds.get(*position))
        == Some(&CheckedNodeKind::BoundedDomain(
            BoundedDomainForm::ModelPopulation,
        ));
    if let Some(expected_family) = expected_family {
        if !population_result
            && resolve_selected_family(member, graph, owners)
                .is_some_and(|family| !catalog.family_fits(family, expected_family))
        {
            return Some(refuse());
        }
    }
    None
}

#[ix_trace_rs::string_edge]
fn expression_scope_depth(
    root: &CheckedTerm,
    target: &CheckedNodeId,
    graph: &Graph<'_>,
    application: Application<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<usize>, ValidationFailure> {
    let mut pending = meter.vec(graph.nodes.len())?;
    let mut visited = meter.vec(graph.nodes.len())?;
    meter.push(&mut pending, (root, 0_usize))?;
    while let Some((term, depth)) = pending.pop() {
        work_at_path(meter, &application.read_node().key("node_id"), 1)?;
        match term {
            CheckedTerm::Reference { target: reference } => {
                if reference == target {
                    return Ok(Some(depth));
                }
                let Some(position) = graph.index.get(reference).copied() else {
                    continue;
                };
                if !matches!(
                    graph.kinds.get(position),
                    Some(CheckedNodeKind::Expression(_))
                ) {
                    continue;
                }
                let mut already_visited = false;
                for &(seen, seen_depth) in &visited {
                    work_at_path(meter, &application.read_node().key("node_id"), 1)?;
                    if (seen, seen_depth) == (position, depth) {
                        already_visited = true;
                        break;
                    }
                }
                if already_visited {
                    continue;
                }
                meter.push(&mut visited, (position, depth))?;
                if let Some(node_term) = graph.terms.get(position).and_then(Option::as_ref) {
                    meter.push(&mut pending, (node_term, depth))?;
                }
            }
            CheckedTerm::Application {
                arguments,
                operation,
                ..
            } => {
                // A `let` binds its name for its body only: the bound value
                // is outside the binder and the arguments after it inside. A
                // `fold` or `reduce` step sits under its accumulator and its
                // element binder. Any other binding argument opens one binder.
                let identity = operation.identity();
                let is_let = identity == Some("filament.op.control.let");
                let is_fold = matches!(
                    identity,
                    Some("filament.op.collection.fold" | "filament.op.collection.reduce")
                );
                let mut inside = 0_usize;
                for argument in arguments {
                    let at = |extra: usize| depth.checked_add(extra);
                    if let CheckedTerm::Binding { value, .. } = argument {
                        if is_let {
                            meter.push(&mut pending, (value, depth))?;
                            inside = 1;
                        } else if let (true, CheckedTerm::Aggregate { members, .. }) =
                            (is_fold, value.as_ref())
                        {
                            for member in members {
                                let (CheckedTerm::Binding { value, .. }, Some(next)) =
                                    (member, at(2))
                                else {
                                    return Ok(None);
                                };
                                meter.push(&mut pending, (value, next))?;
                            }
                        } else {
                            let Some(next) = at(1) else {
                                return Ok(None);
                            };
                            meter.push(&mut pending, (value, next))?;
                        }
                    } else {
                        let Some(next) = at(inside) else {
                            return Ok(None);
                        };
                        meter.push(&mut pending, (argument, next))?;
                    }
                }
            }
            CheckedTerm::Aggregate { members, .. } => {
                for member in members {
                    meter.push(&mut pending, (member, depth))?;
                }
            }
            CheckedTerm::Binding { value, .. } => {
                meter.push(&mut pending, (value, depth))?;
            }
            _ => {}
        }
    }
    Ok(None)
}

fn sequence_function_level(
    target: &CheckedNodeId,
    graph: &Graph<'_>,
    application: Application<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<usize>, ValidationFailure> {
    let mut found = None;
    for (position, kind) in graph.kinds.iter().enumerate() {
        work_at_path(meter, &application.read_node().key("node_id"), 1)?;
        if !matches!(kind, CheckedNodeKind::Function(_)) {
            continue;
        }
        let Some(CheckedTerm::Aggregate { members, .. }) =
            graph.terms.get(position).and_then(Option::as_ref)
        else {
            continue;
        };
        let mut parameter_count = None;
        let mut body = None;
        for member in members {
            work_at_path(meter, &application.read_node().key("node_id"), 1)?;
            let CheckedTerm::Binding { name, value, .. } = member else {
                continue;
            };
            match name.internal_kind() {
                super::TermBindingName::Parameters => {
                    if let CheckedTerm::Aggregate { members, .. } = value.as_ref() {
                        parameter_count = Some(members.len());
                    }
                }
                super::TermBindingName::Body => body = Some(value.as_ref()),
                _ => {}
            }
        }
        let (Some(parameter_count), Some(body)) = (parameter_count, body) else {
            continue;
        };
        if let Some(depth) = expression_scope_depth(body, target, graph, application, meter)? {
            let Some(level) = parameter_count.checked_add(depth) else {
                return Ok(None);
            };
            if found.is_some_and(|previous| previous != level) {
                return Ok(None);
            }
            found = Some(level);
        }
    }
    for (position, kind) in graph.kinds.iter().enumerate() {
        work_at_path(meter, &application.read_node().key("node_id"), 1)?;
        if *kind != CheckedNodeKind::State(StateForm::StateClause) {
            continue;
        }
        let Some(term) = graph.terms.get(position).and_then(Option::as_ref) else {
            continue;
        };
        let Some(clause) = super::structural::typed_clause_body(term) else {
            continue;
        };
        let CheckedTerm::Application { arguments, .. } = term else {
            continue;
        };
        let [_, _, CheckedTerm::Reference { target: condition }] = arguments.as_slice() else {
            continue;
        };
        let Some(condition_position) = graph.index.get(condition).copied() else {
            continue;
        };
        let Some(condition) = graph.terms.get(condition_position).and_then(Option::as_ref) else {
            continue;
        };
        if let Some(depth) = expression_scope_depth(condition, target, graph, application, meter)? {
            let Some(level) = clause.parameter_count().checked_add(depth) else {
                return Ok(None);
            };
            if found.is_some_and(|previous| previous != level) {
                return Ok(None);
            }
            found = Some(level);
        }
    }
    for term in graph.terms {
        work_at_path(meter, &application.read_node().key("node_id"), 1)?;
        let Some(CheckedTerm::Refinement { objects, .. }) = term.as_ref() else {
            continue;
        };
        for object in objects {
            work_at_path(meter, &application.read_node().key("node_id"), 1)?;
            for field in &object.fields {
                work_at_path(meter, &application.read_node().key("node_id"), 1)?;
                if let Some(depth) =
                    expression_scope_depth(&field.expression, target, graph, application, meter)?
                {
                    let Some(level) = depth.checked_add(1) else {
                        return Ok(None);
                    };
                    if found.is_some_and(|previous| previous != level) {
                        return Ok(None);
                    }
                    found = Some(level);
                }
            }
        }
    }
    let mut leaves: Option<ClauseLeaves<'_>> = None;
    for (position, kind) in graph.kinds.iter().enumerate() {
        work_at_path(meter, &application.read_node().key("node_id"), 1)?;
        if *kind != CheckedNodeKind::Temporal(TemporalForm::TemporalClause) {
            continue;
        }
        if leaves.is_none() {
            leaves = Some(ClauseLeaves::new(graph, application, meter)?);
        }
        let Some(leaves) = leaves.as_mut() else {
            continue;
        };
        if !leaves.levels(position, target, graph, application, meter, &mut found)? {
            return Ok(None);
        }
    }
    Ok(found)
}

/// The scratch the temporal clause pass of [`sequence_function_level`] reuses
/// across clauses, reserved once and charged to the work meter, and the nodes
/// that are hyper body wrappers.
struct ClauseLeaves<'g> {
    roots: Vec<(&'g CheckedTerm, usize)>,
    pending: Vec<&'g CheckedNodeId>,
    /// The clause (plus one) that last visited each formula position.
    stamp: Vec<usize>,
    /// The `body` wrapper node of every `claim`/`hyperproperty` node.
    wrappers: Vec<&'g CheckedNodeId>,
    reach: super::graph_storage::Stamps,
}

impl<'g> ClauseLeaves<'g> {
    fn new(
        graph: &Graph<'g>,
        application: Application<'_>,
        meter: &mut WorkMeter,
    ) -> Result<Self, ValidationFailure> {
        let mut wrappers = meter.vec(graph.nodes.len())?;
        for (position, kind) in graph.kinds.iter().enumerate() {
            work_at_path(meter, &application.read_node().key("node_id"), 1)?;
            if *kind != CheckedNodeKind::Claim(ClaimForm::Hyperproperty) {
                continue;
            }
            let Some(CheckedTerm::Aggregate { members, .. }) =
                graph.terms.get(position).and_then(Option::as_ref)
            else {
                continue;
            };
            for member in members {
                if let CheckedTerm::Binding { name, value, .. } = member {
                    if let (super::TermBindingName::Body, CheckedTerm::Reference { target }) =
                        (name.internal_kind(), value.as_ref())
                    {
                        meter.push(&mut wrappers, target)?;
                    }
                }
            }
        }
        Ok(Self {
            roots: meter.vec(graph.nodes.len())?,
            pending: meter.vec(graph.nodes.len())?,
            stamp: meter.filled(graph.nodes.len(), 0_usize)?,
            wrappers,
            reach: super::graph_storage::Stamps::new(graph.nodes.len(), meter)?,
        })
    }

    /// The number of distinct slot names the wrapper formula at `formula`
    /// reads: the `n` of its slot scope.
    fn slot_count(
        &mut self,
        formula: &CheckedNodeId,
        graph: &Graph<'g>,
        meter: &mut WorkMeter,
    ) -> Result<usize, ValidationFailure> {
        let Some(start) = graph.index.get(formula).copied() else {
            return Ok(0);
        };
        let scope = super::temporal::wrapper_slot_scope(
            start,
            graph.nodes,
            graph.kinds,
            graph.index,
            graph.terms,
            &mut self.reach,
            meter,
        )?;
        let mut count = 0;
        let mut previous: Option<&str> = None;
        for slot in scope {
            let name = super::temporal::slot_name(graph.kinds.get(slot), graph.terms.get(slot));
            if name != previous {
                count += 1;
            }
            previous = name;
        }
        Ok(count)
    }

    /// The levels a `seq` binder takes at the leaves of one temporal clause
    /// (FSpec FR-322 "Parameter": a binder's level is its position among the
    /// binders in scope where it is bound; FSL FR-337 for the scopes of a
    /// clause). Numbering (ruled by arch): the `over` parameter is the first
    /// binder, an `each` trigger is one more, each capture is one more in
    /// declaration order, and a binder inside a leaf (`let` body, quantifier
    /// or fold binder) adds its depth. The leaves and their bases:
    ///
    /// - every expression a formula node of the clause names: over `over`,
    ///   the trigger and all the captures;
    /// - the activation `guard`: over `over` and the trigger only (a capture
    ///   is not in the guard's scope);
    /// - the initializer of capture `k`: over `over`, the trigger and the
    ///   captures declared before `k`.
    ///
    /// A hyper body wrapper (FSpec FR-402 "Wrapper slot scope") has no `over`
    /// parameter, trigger or captures: its binders in scope are the `n` slot
    /// parameters its formula reads, so a binder in a leaf of it starts at
    /// level `n`. Returns false when two places give the target different
    /// levels.
    #[ix_trace_rs::string_edge]
    fn levels(
        &mut self,
        clause: usize,
        target: &CheckedNodeId,
        graph: &Graph<'g>,
        application: Application<'_>,
        meter: &mut WorkMeter,
        found: &mut Option<usize>,
    ) -> Result<bool, ValidationFailure> {
        let Some(CheckedTerm::Application { arguments, .. }) =
            graph.terms.get(clause).and_then(Option::as_ref)
        else {
            return Ok(true);
        };
        let [CheckedTerm::Reference { .. }, _, activation, captures, _, CheckedTerm::Reference { target: formula }] =
            arguments.as_slice()
        else {
            return Ok(true);
        };
        self.roots.clear();
        self.pending.clear();
        let mut scope = 1_usize;
        let mut guard = None;
        if let CheckedTerm::Aggregate { members, .. } = activation {
            for member in members {
                work_at_path(meter, &application.read_node().key("node_id"), 1)?;
                if let CheckedTerm::Binding { name, value, .. } = member {
                    match name.as_ref() {
                        "trigger" => scope = scope.saturating_add(1),
                        "guard" => guard = Some(value.as_ref()),
                        _ => {}
                    }
                }
            }
        }
        let guard_scope = scope;
        if let CheckedTerm::Aggregate { members, .. } = captures {
            for member in members {
                work_at_path(meter, &application.read_node().key("node_id"), 1)?;
                if let CheckedTerm::Binding { value, .. } = member {
                    meter.push(&mut self.roots, (value.as_ref(), scope))?;
                }
                scope = scope.saturating_add(1);
            }
        }
        if let Some(guard) = guard {
            meter.push(&mut self.roots, (guard, guard_scope))?;
        }
        let mark = clause.saturating_add(1);
        meter.push(&mut self.pending, formula)?;
        while let Some(node) = self.pending.pop() {
            work_at_path(meter, &application.read_node().key("node_id"), 1)?;
            let Some(position) = graph.index.get(node).copied() else {
                continue;
            };
            if graph.kinds.get(position) != Some(&CheckedNodeKind::Temporal(TemporalForm::Formula))
                || self.stamp.get(position) == Some(&mark)
            {
                continue;
            }
            if let Some(stamp) = self.stamp.get_mut(position) {
                *stamp = mark;
            }
            let Some(term) = graph.terms.get(position).and_then(Option::as_ref) else {
                continue;
            };
            meter.push(&mut self.roots, (term, scope))?;
            if let CheckedTerm::Application { arguments, .. } = term {
                for argument in arguments {
                    if let CheckedTerm::Reference { target } = argument {
                        meter.push(&mut self.pending, target)?;
                    }
                }
            }
        }
        let mut wrapper = false;
        for held in &self.wrappers {
            work_at_path(meter, &application.read_node().key("node_id"), 1)?;
            wrapper |= graph.index.get(held).copied() == Some(clause);
        }
        let mut slots: Option<usize> = None;
        for index in 0..self.roots.len() {
            let (root, root_scope) = self.roots[index];
            if let Some(depth) = expression_scope_depth(root, target, graph, application, meter)? {
                let Some(level) = root_scope.checked_add(depth) else {
                    return Ok(false);
                };
                let level = if wrapper {
                    let slots = match slots {
                        Some(slots) => slots,
                        None => {
                            let counted = self.slot_count(formula, graph, meter)?;
                            slots = Some(counted);
                            counted
                        }
                    };
                    let Some(level) = slots.checked_add(depth) else {
                        return Ok(false);
                    };
                    level
                } else {
                    level
                };
                if found.is_some_and(|previous| previous != level) {
                    return Ok(false);
                }
                *found = Some(level);
            }
        }
        Ok(true)
    }
}

#[ix_trace_rs::string_edge]
fn check_sequence_bounds(
    application: Application<'_>,
    operation: &OperationWire,
    graph: &Graph<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    if operation.identity.as_ref() != "filament.op.collection.seq" {
        return Ok(None);
    }
    let refuse = || {
        application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            node_pointer(application.position),
            CheckedPackageRefusalCause::OperatorIneligible,
        )
    };
    let Some(CheckedTerm::Application {
        arguments,
        result_type,
        ..
    }) = graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
    else {
        return Ok(Some(refuse()));
    };
    let range_text = |argument: &CheckedTerm| {
        let type_id = operand_type_node_typed(argument, graph.nodes, graph.kinds, graph.index)?;
        let position = *graph.index.get(type_id)?;
        if graph.kinds.get(position)
            != Some(&CheckedNodeKind::BoundedDomain(
                BoundedDomainForm::IntegerRange,
            ))
        {
            return None;
        }
        let (lower, upper) =
            super::extension::integer_range_bounds(graph.terms.get(position)?.as_ref()?)?;
        Some((lower, upper))
    };
    let [lower @ CheckedTerm::Reference { .. }, upper @ CheckedTerm::Reference { .. }, CheckedTerm::Binding { name, value, .. }] =
        arguments.as_slice()
    else {
        return Ok(Some(refuse()));
    };
    let Some((lo_min, _)) = range_text(lower) else {
        return Ok(Some(refuse()));
    };
    let Some((_, hi_max)) = range_text(upper) else {
        return Ok(Some(refuse()));
    };
    let (Some(lo_min), Some(hi_max)) = (meter.exact_integer(lo_min)?, meter.exact_integer(hi_max)?)
    else {
        return Ok(Some(refuse()));
    };
    let Some(member) = member_declaration(operation) else {
        return Ok(Some(refuse()));
    };
    let Some(element_type) = operand_type_node_typed(value, graph.nodes, graph.kinds, graph.index)
    else {
        return Ok(Some(refuse()));
    };
    if element_type != member {
        return Ok(Some(refuse()));
    }
    let CheckedTerm::Reference { target: body_root } = value.as_ref() else {
        return Ok(Some(refuse()));
    };
    if graph.index.get(body_root).is_none() {
        return Ok(Some(refuse()));
    }
    let Some(binder_level) =
        sequence_function_level(&application.node.node_id, graph, application, meter)?
    else {
        return Ok(Some(refuse()));
    };
    let mut index_type = None;
    for (position, kind) in graph.kinds.iter().enumerate() {
        work_at_path(meter, &application.read_node().key("node_id"), 1)?;
        if *kind != CheckedNodeKind::Value(ValueForm::Parameter) {
            continue;
        }
        let Some(CheckedTerm::Aggregate { members, .. }) =
            graph.terms.get(position).and_then(Option::as_ref)
        else {
            continue;
        };
        let mut parameter_name = None;
        let mut parameter_level = None;
        for member in members {
            work_at_path(meter, &application.read_node().key("node_id"), 1)?;
            if let CheckedTerm::Binding {
                name: field, value, ..
            } = member
            {
                if let CheckedTerm::Literal { value, .. } = value.as_ref() {
                    match field.as_ref() {
                        "name" => parameter_name = value.as_str(),
                        "level" => {
                            parameter_level = value.as_str().and_then(|text| text.parse().ok())
                        }
                        _ => {}
                    }
                }
            }
        }
        if parameter_name == Some(name.as_ref()) && parameter_level == Some(binder_level) {
            if index_type.is_some() {
                return Ok(Some(refuse()));
            }
            index_type = graph.nodes.get(position).map(|node| &node.semantic_type);
        }
    }
    let Some(index_type) = index_type else {
        return Ok(Some(refuse()));
    };
    let Some(index_type_position) = graph.index.get(index_type).copied() else {
        return Ok(Some(refuse()));
    };
    if graph.kinds.get(index_type_position)
        != Some(&CheckedNodeKind::BoundedDomain(
            BoundedDomainForm::IntegerRange,
        ))
    {
        return Ok(Some(refuse()));
    }
    let Some((index_lower, index_upper)) = graph
        .terms
        .get(index_type_position)
        .and_then(Option::as_ref)
        .and_then(super::extension::integer_range_bounds)
    else {
        return Ok(Some(refuse()));
    };
    let Some(index_lower) = meter.exact_integer(index_lower)? else {
        return Ok(Some(refuse()));
    };
    let Some(index_upper) = meter.exact_integer(index_upper)? else {
        return Ok(Some(refuse()));
    };
    if index_lower != lo_min || index_upper != hi_max {
        return Ok(Some(refuse()));
    }
    let expected_max = if hi_max < lo_min {
        Integer::from(0_i64)
    } else {
        let span = meter.exact_sub(&hi_max, &lo_min)?;
        meter.exact_add(&span, &Integer::from(1_i64))?
    };
    let Some(result_position) = graph.index.get(result_type).copied() else {
        return Ok(Some(refuse()));
    };
    if graph.kinds.get(result_position)
        != Some(&CheckedNodeKind::BoundedDomain(
            BoundedDomainForm::CollectionBounds,
        ))
    {
        return Ok(Some(refuse()));
    }
    let sequence_type = &graph.nodes[result_position].semantic_type;
    let Some(sequence_position) = graph.index.get(sequence_type).copied() else {
        return Ok(Some(refuse()));
    };
    if graph.kinds.get(sequence_position)
        != Some(&CheckedNodeKind::CompositeType(CompositeTypeForm::Sequence))
    {
        return Ok(Some(refuse()));
    }
    let Some(CheckedTerm::Aggregate { members, .. }) =
        graph.terms.get(sequence_position).and_then(Option::as_ref)
    else {
        return Ok(Some(refuse()));
    };
    if !matches!(members.as_slice(), [CheckedTerm::Reference { target }] if target == member) {
        return Ok(Some(refuse()));
    }
    let Some((minimum, maximum)) = graph
        .terms
        .get(result_position)
        .and_then(Option::as_ref)
        .and_then(super::extension::integer_range_bounds)
    else {
        return Ok(Some(refuse()));
    };
    if minimum != "0" || meter.exact_integer(maximum)?.as_ref() != Some(&expected_max) {
        return Ok(Some(refuse()));
    }
    Ok(None)
}

#[derive(Clone, Copy)]
struct OperationResolution<'a> {
    scoped_domain: bool,
    catalog: &'a OperationCatalog,
    fast_index: Option<&'a FlatWireIndex<'a>>,
    binder_reads: Option<&'a BinderReads<'a>>,
    opaque_law_definitions: bool,
    allow_unselected_law_definitions: bool,
}

/// The text of the `alias` label `member` carries, as `(package, node)`; the
/// wire-validation stage has already shaped it (FSpec FR-322 "Named type
/// arguments", rule 1).
pub(super) fn alias_of<'d>(member: super::TermNode<'d>) -> Option<(&'d str, &'d str)> {
    let alias = member.get("alias")?;
    Some((
        alias.get("package")?.as_str()?,
        alias.get("node")?.as_str()?,
    ))
}

/// Whether `node` is `ix://` + `package` + `/` + one or more
/// identifier-grammar segments joined by `/` (FSpec FR-610 "Declaration
/// keys").
#[ix_trace_rs::string_edge]
fn is_declaration_key_of(package: &str, node: &str) -> bool {
    node.strip_prefix("ix://")
        .and_then(|rest| rest.strip_prefix(package))
        .and_then(|rest| rest.strip_prefix('/'))
        .is_some_and(|path| path.split('/').all(super::identity::is_identifier))
}

/// FSpec FR-322 "Named type arguments", rules 2 to 4, for one application:
/// the `alias` label of its `type_argument` member joins an owner, is
/// spelled as a declaration key, and for a selected domain package names an
/// alias that resolves to the member's `declaration`. Nothing here changes
/// how the application is otherwise checked.
fn check_type_argument_alias(
    application: Application<'_>,
    operation: &OperationWire,
    lock: &CheckedPackageLockV2,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let Some((package, node)) = operation.member_node().and_then(alias_of) else {
        return Ok(None);
    };
    let alias_at = |member: &[&str]| {
        let mut path = vec!["operation", "member", "alias"];
        path.extend_from_slice(member);
        application.body(&path)
    };
    let model = owners.model(package);
    let source = lock
        .sources
        .iter()
        .any(|source| source.identity.as_ref() == package)
        || lock
            .dependency_selections
            .iter()
            .any(|selection| selection.identity.as_ref() == package);
    if model.is_none() && !source {
        return Ok(Some(application.refuse(
            CheckedPackageRefusalCode::MissingDeclaration,
            alias_at(&["package"]),
            CheckedPackageRefusalCause::MissingSelection,
        )));
    }
    let Some(model) = model else {
        if !is_declaration_key_of(package, node) {
            return Ok(Some(application.refuse(
                CheckedPackageRefusalCode::InvalidPackage,
                alias_at(&["node"]),
                CheckedPackageRefusalCause::InvalidValue,
            )));
        }
        return Ok(None);
    };
    let mut budget = Budget::new(meter, model.root, model.bytes);
    let Some(resolved) = model.alias_resolved_node(node, &mut budget)? else {
        return Ok(Some(application.refuse(
            CheckedPackageRefusalCode::MissingDeclaration,
            alias_at(&["node"]),
            CheckedPackageRefusalCause::MissingName,
        )));
    };
    let declaration = member_declaration(operation);
    if resolved.as_ref() == declaration && resolved.is_some() {
        return Ok(None);
    }
    let mut failure = application.refuse(
        CheckedPackageRefusalCode::IllTyped,
        alias_at(&[]),
        CheckedPackageRefusalCause::TypeMismatch,
    );
    if let ValidationFailure::Refused(refusal) = &mut failure {
        refusal.building_mut().type_argument_detail = Some(Box::new(CheckedTypeArgumentRefusalDetail {
            expected: resolved,
            actual: declaration.cloned(),
        }));
    }
    Ok(Some(failure))
}

#[allow(clippy::too_many_arguments)] // The event walk marks outlive each application.
#[ix_trace_rs::string_edge]
#[implements("FR-038-AC-24", "FR-019-AC-15", "FR-322-AC-482")]
#[implements("FSpec-FR-772-AC-3")]
fn operation_defect(
    application: Application<'_>,
    graph: &Graph<'_>,
    lock: &CheckedPackageLockV2,
    owners: &ModelOwners<'_>,
    references: DependencyReferences<'_>,
    resolution: OperationResolution<'_>,
    events: &mut EventReach,
    meter: &mut WorkMeter,
    admitted_views: &mut Vec<(usize, CheckedOperationViews)>,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let OperationResolution {
        scoped_domain,
        catalog,
        fast_index,
        binder_reads,
        opaque_law_definitions,
        allow_unselected_law_definitions,
    } = resolution;
    let Graph {
        nodes,
        kinds,
        index,
        ..
    } = *graph;
    let node = application.node;
    let Some(
        term @ CheckedTerm::Application {
            operator,
            operation: operation_value,
            ..
        },
    ) = graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
    else {
        return Ok(None);
    };
    if let Some(raw) = &operation_value.record().malformed {
        let at = application.body(&["operation"]);
        let at =
            CheckedApplicationOperationRecord::wire_fault(super::TermNode::of(raw), at.clone())
                .unwrap_or(at);
        return Ok(Some(ValidationFailure::refused(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            at,
        )));
    }
    let Some(operation) = OperationWire::from_record(operation_value.record(), meter)? else {
        return Ok(Some(ValidationFailure::refused(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            application.body(&["operation"]),
        )));
    };
    work_at_path(
        meter,
        &OperationPath::Read(application.read_node().key("body").key("operation")),
        1 + u64::try_from(operation.laws.len()).unwrap_or(u64::MAX)
            + u64::try_from(operation.leaves.len()).unwrap_or(u64::MAX),
    )?;
    let mut structural = StructuralTypes::default();
    let refuse = |path: JsonPointer, cause| {
        let path = if operation.identity.as_ref() == "filament.op.collection.sum.carried_quantity" {
            node_pointer(application.position)
        } else {
            path
        };
        Ok(Some(application.refuse(
            CheckedPackageRefusalCode::InvalidPackage,
            path,
            cause,
        )))
    };
    let law_at = |law: usize, member: &str| {
        application
            .body(&["operation", "laws"])
            .index(law)
            .key(member)
    };

    let Some(entry) = catalog.entry(&operation.identity) else {
        return refuse(
            application.body(&["operation", "identity"]),
            CheckedPackageRefusalCause::UnknownOperation,
        );
    };
    if *operator != entry.operator {
        return refuse(
            application.body(&["operator"]),
            CheckedPackageRefusalCause::OperationClassMismatch,
        );
    }
    if operation.laws.len() < entry.laws.len() {
        return refuse(
            application.body(&["operation", "laws"]),
            CheckedPackageRefusalCause::OperationLawMissing,
        );
    }
    if operation.laws.len() > entry.laws.len() {
        // Too many, not too few: a law the catalogued entry admits no role
        // for is a mismatch against what it declares, not a shortfall. The
        // first law past the catalogued roles is the one at fault.
        return refuse(
            application
                .body(&["operation", "laws"])
                .index(entry.laws.len()),
            CheckedPackageRefusalCause::OperationLawMismatch,
        );
    }
    // FSpec FR-322: an entry that names no leaf source lists no leaves; the
    // reference reader refuses a supplied one as a law mismatch, ahead of any
    // selection check.
    if entry.leaves.is_none() && !operation.leaves.is_empty() {
        return refuse(
            application.body(&["operation", "leaves"]).index(0),
            CheckedPackageRefusalCause::OperationLawMismatch,
        );
    }
    for (law_index, (law, role)) in operation.laws.iter().zip(entry.laws.iter()).enumerate() {
        let role = *role;
        if law.role_class() != Some(role) {
            return refuse(
                law_at(law_index, "role"),
                CheckedPackageRefusalCause::OperationLawMismatch,
            );
        }
        // A clause/profile role (`temporal_profile`, `protocol_profile`) has
        // no fixed catalogued definition list of its own — any published
        // profile definition of that kind is eligible — so its legitimacy
        // is exactly whether the lock's own `profile_selections` selected it
        // under this role; a value role (`integer_division`, `ieee_profile`,
        // `text_profile`) is closed over `law_roles`, so a definition
        // outside that fixed list is a mismatch before the lock is
        // consulted at all.
        let selected = if let Some(selection_role) = role.selection_role() {
            lock.profile_selections.iter().any(|selection| {
                selection.role == selection_role && selection.definition == law.definition
            })
        } else {
            let catalogued = catalog.law_role_definitions(role);
            let known = catalogued.is_some_and(|definitions| definitions.contains(&law.definition));
            if !known && !opaque_law_definitions {
                return refuse(
                    law_at(law_index, "definition"),
                    CheckedPackageRefusalCause::OperationLawMismatch,
                );
            }
            lock.definition_selections.contains(&law.definition)
        };
        if !selected && !(allow_unselected_law_definitions && role.selection_role().is_none()) {
            return refuse(
                law_at(law_index, "definition"),
                CheckedPackageRefusalCause::OperationLawUnselected,
            );
        }
    }
    // A member present on the wire is the value at fault; an absent one is
    // a defect of the `operation` object that lacks it.
    let member_or_operation = |member: &str| application.body(&["operation", member]);
    if operation.identity.as_ref() == "filament.op.quantity.convert"
        && carried_result(application, graph).is_some()
        && operation.mode.is_none()
    {
        return Ok(Some(application.refuse(
            CheckedPackageRefusalCode::InvalidPackage,
            node_pointer(application.position),
            CheckedPackageRefusalCause::OperationModeTypeMismatch,
        )));
    }
    match (&entry.mode, &operation.mode) {
        (None, None) => {}
        (Some(kind), Some(mode)) if mode.kind_class() == Some(*kind) => {}
        (Some(_), Some(_)) => {
            return refuse(
                application.body(&["operation", "mode", "kind"]),
                CheckedPackageRefusalCause::OperationModeMismatch,
            );
        }
        (None, Some(_)) | (Some(_), None) => {
            return refuse(
                member_or_operation("mode"),
                CheckedPackageRefusalCause::OperationModeMismatch,
            );
        }
    }
    // Outer `Some` is a member on the wire; inner `None` is a `kind` outside
    // the catalog's vocabulary, which no entry's member matches.
    let wire_member_kind = operation.member_kind_class();
    let member_mismatch = || {
        refuse(
            member_or_operation("member"),
            CheckedPackageRefusalCause::OperationMemberMismatch,
        )
    };
    match (entry.member, wire_member_kind) {
        (None, None) => {}
        (Some(kind), Some(Some(wire_kind))) => {
            // The kind agrees; the member must also be the closed shape that
            // kind has (FSpec FR-370: `temporal_interval`, `fairness`).
            let shaped = operation.member_node().is_some_and(|member| {
                member_is_well_formed_node(wire_kind, member, &operation.member_ids)
            });
            if kind != wire_kind || !shaped {
                return member_mismatch();
            }
        }
        // A `null` member on an interval-capable operator is refused at the
        // application, not at `operation.member` (merged FSpec FR-370).
        (Some(OperationMemberKind::TemporalInterval), None) if operation.member.is_none() => {
            return refuse(
                application.body(&[]),
                CheckedPackageRefusalCause::OperationMemberMismatch,
            );
        }
        (Some(_), Some(None)) | (Some(_), None) | (None, Some(_)) => return member_mismatch(),
    }
    if wire_member_kind == Some(Some(OperationMemberKind::Field)) {
        let Some(member) = operation.member_node() else {
            return member_mismatch();
        };
        let read_form = member.get("read_form");
        let model_projection = operation.field_projection_identity()
            == FieldProjectionIdentity::RecordProject
            && admitted_arguments(application, graph)
                .and_then(|arguments| arguments.first())
                .is_some_and(|argument| is_model_deref_argument(argument, graph));
        let valid = match (model_projection, read_form) {
            (true, Some(value)) => value
                .as_str()
                .and_then(CheckedFieldReadForm::from_wire)
                .is_some(),
            (false, None) => true,
            _ => false,
        };
        if !valid {
            return Ok(Some(ValidationFailure::refused_at(
                CheckedPackageRefusalCode::MalformedWire,
                application.body(&["operation", "member", "read_form"]),
                None,
                application.node.node_id.clone(),
            )));
        }
    }
    if wire_member_kind == Some(Some(OperationMemberKind::TypeArgument)) {
        if let Some(failure) =
            check_type_argument_alias(application, &operation, lock, owners, meter)?
        {
            return Ok(Some(failure));
        }
    }
    let profile_operator = operation
        .member_node()
        .and_then(|member| member.get("operator"))
        .and_then(super::TermNode::as_str);
    if (entry.known == Some(super::KnownOperation::StateTransition)
        && profile_operator != Some("transition"))
        || (entry.known == Some(super::KnownOperation::ProtocolControl)
            && profile_operator == Some("transition"))
    {
        return member_mismatch();
    }

    // FR-322 step 7: the application's own identity checks are done, so its
    // arguments are next, in pre-order; a `dependency_reference` among them
    // is checked here, before the operand checks below.
    references.walk_admitted(
        Referrer {
            node,
            position: application.position,
        },
        term,
        meter,
    )?;
    if let Some(failure) = literal_defect(node, application.position, graph, owners, meter)? {
        return Ok(Some(failure));
    }

    // FSpec's model variant equality rows locate a family mismatch at the
    // whole application node. Inspect the selected document's case payloads;
    // the wire node alone cannot distinguish an enum from a union.
    let selected_variant_family = admitted_arguments(application, graph)
        .and_then(|arguments| arguments.first())
        .and_then(|argument| {
            operand_type_node_typed(argument, graph.nodes, graph.kinds, graph.index)
        })
        .and_then(|type_id| owners.variant_family(type_id));
    if matches!(
        (operation.identity.as_ref(), selected_variant_family),
        ("filament.op.enum.eq" | "filament.op.enum.ne", Some("union"))
            | (
                "filament.op.structural.eq" | "filament.op.structural.ne",
                Some("enum")
            )
    ) {
        return Ok(Some(application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            node_pointer(application.position),
            CheckedPackageRefusalCause::OperatorIneligible,
        )));
    }

    // FR-322: `=` and `!=` over a clock-bearing tuple or union would read its
    // clocks, which only a clock constraint may do.
    if matches!(
        operation.identity.as_ref(),
        "filament.op.structural.eq"
            | "filament.op.structural.ne"
            | "filament.op.enum.eq"
            | "filament.op.enum.ne"
    ) {
        for argument in admitted_arguments(application, graph).unwrap_or_default() {
            let Some(type_id) =
                operand_type_node_typed(argument, graph.nodes, graph.kinds, graph.index)
            else {
                continue;
            };
            if owners.bears_clock(type_id, meter)? {
                return Ok(Some(application.refuse(
                    CheckedPackageRefusalCode::InvalidTimedModel,
                    node_pointer(application.position),
                    CheckedPackageRefusalCause::ClockReadOutsideConstraint,
                )));
            }
        }
    }

    // Carried sums pin their mode from the summand bound and result before
    // comparing either with the type argument (FR-322, carried-quantity sum).
    if operation.identity.as_ref() == "filament.op.collection.sum.carried_quantity" {
        let result = match term {
            CheckedTerm::Application { result_type, .. } => Some(result_type),
            _ => None,
        };
        let bound = admitted_arguments(application, graph)
            .and_then(|arguments| arguments.get(1))
            .and_then(|binder| binder_bound(binder, &operation, graph));
        for type_id in result.into_iter().chain(bound) {
            let pin = carried_unit_and_mode(type_id, graph)
                .map(|(_, mode)| mode)
                .or_else(|| {
                    (resolve_selected_family(type_id, graph, owners) == Some("quantity"))
                        .then_some("exact")
                });
            if pin.is_some_and(|pin| {
                operation
                    .mode
                    .as_ref()
                    .is_some_and(|mode| mode.value.as_ref() != pin)
            }) {
                return refuse(
                    node_pointer(application.position),
                    CheckedPackageRefusalCause::OperationModeTypeMismatch,
                );
            }
        }
        if let Some(failure) = check_carried_member(application, entry, &operation, graph) {
            return Ok(Some(failure));
        }
    }
    if operation.identity.as_ref() == "filament.op.collection.sum.quantity"
        && member_declaration(&operation)
            .is_some_and(|member| carried_unit_and_mode(member, graph).is_some())
    {
        return Ok(Some(application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            node_pointer(application.position),
            CheckedPackageRefusalCause::OperatorIneligible,
        )));
    }
    let projects_event =
        is_event_field_projection(application, &operation, graph, owners, events, meter)?;
    if let Some(failure) = check_event_operands(
        application,
        entry,
        projects_event,
        graph,
        owners,
        events,
        meter,
    )? {
        return Ok(Some(failure));
    }
    let place_presence = check_place_presence(application, &operation, graph, owners, meter)?;
    let place_reference =
        check_place_reference(application, &operation, graph, owners, catalog, meter)?;
    let place_slot_domain = check_place_slot_domain(
        application,
        &operation.identity,
        graph,
        owners,
        scoped_domain,
        meter,
    )?;
    if !place_presence && !place_slot_domain && !place_reference {
        if let Some(failure) = check_operands(
            application,
            &operation,
            entry,
            graph,
            owners,
            catalog,
            fast_index,
            &mut OperationWork {
                meter: &mut *meter,
                structural: &mut structural,
            },
        )? {
            return Ok(Some(failure));
        }
    }
    if let Some(failure) = check_clock_reference_sum(application, &operation, graph) {
        return Ok(Some(failure));
    }
    if let Some(failure) =
        check_ieee_fma_result(application, &operation, entry, graph, owners, catalog)
    {
        return Ok(Some(failure));
    }
    if let Some(failure) =
        check_type_argument_member_result(application, &operation, entry, graph, owners, catalog)
    {
        return Ok(Some(failure));
    }
    if let Some(failure) = check_sequence_bounds(application, &operation, graph, meter)? {
        return Ok(Some(failure));
    }
    if let Some(failure) = check_inner_result(application, entry, graph, owners) {
        return Ok(Some(failure));
    }
    if let Some(failure) = check_state_result(application, entry, graph) {
        return Ok(Some(failure));
    }
    if let Some(failure) =
        check_control_result(application, &operation, graph, owners, binder_reads, meter)?
    {
        return Ok(Some(failure));
    }
    if entry.member == Some(OperationMemberKind::Position) {
        if let Some(failure) = check_tuple_position(application, &operation, graph, owners, meter)?
        {
            return Ok(Some(failure));
        }
    }
    if entry.member == Some(OperationMemberKind::StepIdentityComponent) {
        if let Some(failure) = check_step_identity_project(application, &operation, graph) {
            return Ok(Some(failure));
        }
    }
    // A reference-edge operation's `field` member is resolved by
    // `check_reference_edge`, over a `Reference` operand, not as a field read.
    let edge_operation = entry
        .constraints
        .iter()
        .any(|constraint| constraint.kind == OperationConstraintKind::ReferenceEdge);
    let member_kind = match wire_member_kind.flatten() {
        Some(OperationMemberKind::Field) if edge_operation => None,
        Some(OperationMemberKind::Field) => Some(MemberKind::Field),
        Some(OperationMemberKind::Operation) => Some(MemberKind::Operation),
        // The `temporal_interval` and `fairness` members are checked for their
        // shape above and by the temporal step (profile fit, bounds, the
        // fairness operation's resolution); nothing here reads them further.
        Some(
            OperationMemberKind::Position
            | OperationMemberKind::Element
            | OperationMemberKind::RelationshipEnd
            | OperationMemberKind::TypeArgument
            | OperationMemberKind::ProfileOperator
            | OperationMemberKind::StateClause
            | OperationMemberKind::TemporalInterval
            | OperationMemberKind::Fairness
            | OperationMemberKind::History
            | OperationMemberKind::StepIdentityComponent,
        )
        | None => None,
    };
    if let Some(kind) = member_kind {
        let declaring = member_declaration(&operation).and_then(|declaration| {
            let position = *index.get(declaration)?;
            Some((&nodes[position], kinds[position]))
        });
        match declaring {
            Some((declaring, declaring_kind))
                if super::source_object::is_source_population(declaring, declaring_kind) =>
            {
                if let Some(failure) = check_source_population_member(application, kind, graph) {
                    return Ok(Some(failure));
                }
            }
            Some((declaring, declaring_kind))
                if owners.is_model_declaration_node(declaring, declaring_kind.tag()) =>
            {
                let failure = if projects_event {
                    check_event_field_projection(
                        application,
                        &operation,
                        declaring,
                        graph,
                        owners,
                        meter,
                    )?
                } else {
                    check_model_member(
                        application,
                        &operation,
                        kind,
                        declaring,
                        graph,
                        owners,
                        meter,
                    )?
                };
                if let Some(failure) = failure {
                    return Ok(Some(failure));
                }
            }
            _ if kind == MemberKind::Field => {
                if let Some(failure) = check_field_member(application, &operation, graph, meter)? {
                    return Ok(Some(failure));
                }
            }
            _ => {}
        }
    }
    if matches!(
        entry.known,
        Some(super::KnownOperation::ModelNavigate | super::KnownOperation::ModelReaches)
    ) {
        if let Some(failure) =
            check_relationship_member(application, &operation, graph, owners, meter)?
        {
            return Ok(Some(failure));
        }
    }
    if entry.known == Some(super::KnownOperation::FunctionCall) {
        if let Some(failure) = check_function_call(application, graph, owners, meter)? {
            return Ok(Some(failure));
        }
    }
    if let Some(failure) = check_quantity_conversion(application, &operation, graph) {
        return Ok(Some(failure));
    }
    if let Some(failure) = check_bounded_dimensions(application, &operation, graph, meter) {
        return Ok(Some(failure));
    }
    if let Some(failure) = check_mode_type(application, entry, &operation, graph, owners, catalog) {
        return Ok(Some(failure));
    }
    if operation.identity.as_ref() != "filament.op.collection.sum.carried_quantity" {
        if let Some(failure) = check_carried_member(application, entry, &operation, graph) {
            return Ok(Some(failure));
        }
    }
    let leaf_defect = check_leaf_count(
        application,
        entry,
        &operation,
        graph,
        lock,
        catalog,
        &mut OperationWork {
            meter,
            structural: &mut structural,
        },
    )?;
    if selected_variant_family == Some("union")
        && matches!(
            operation.identity.as_ref(),
            "filament.op.structural.eq" | "filament.op.structural.ne"
        )
        && matches!(
            &leaf_defect,
            Some(ValidationFailure::Refused(refusal))
                if refusal.code == CheckedPackageRefusalCode::InvalidPackage
                    && refusal.cause == Some(CheckedPackageRefusalCause::OperationLawMismatch)
        )
    {
        return Ok(Some(application.refuse(
            CheckedPackageRefusalCode::InvalidPackage,
            node_pointer(application.position),
            CheckedPackageRefusalCause::OperationLawMismatch,
        )));
    }
    if leaf_defect.is_none() {
        let Some(views) = operation.admitted_views(entry, meter)? else {
            return Ok(Some(ValidationFailure::refused(
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                application.body(&["operation"]),
            )));
        };
        meter.push(admitted_views, (application.position, views))?;
    }
    Ok(leaf_defect)
}

#[ix_trace_rs::string_edge]
fn check_clock_reference_sum(
    application: Application<'_>,
    operation: &OperationWire,
    graph: &Graph<'_>,
) -> Option<ValidationFailure> {
    if !operation
        .identity
        .starts_with("filament.op.collection.sum.")
        || admitted_arguments(application, graph)
            .and_then(|arguments| arguments.get(1))
            .and_then(|binder| binder_bound(binder, operation, graph))
            .and_then(|type_id| graph.index.get(type_id).copied())
            .and_then(|position| graph.kinds.get(position))
            != Some(&CheckedNodeKind::ScalarType(ScalarTypeForm::ClockReference))
    {
        return None;
    }
    Some(application.refuse(
        CheckedPackageRefusalCode::IllTyped,
        application.body(&["arguments"]).index(1),
        CheckedPackageRefusalCause::OperatorIneligible,
    ))
}

/// Resolves an argument term's family: `reference` resolves its target node
/// directly (a `population` declaration, a `scalar_type`/`composite_type`
/// node, or an `expression`/`reference` node — the catalog's own `reference`
/// family, an identity/pointer expression, not `composite_type`'s
/// same-named nullable-wrapper form) and, only when the target itself is not
/// one of those (a `value` node — a literal, a `record_value`, ...), falls
/// back to its own `semantic_type` (recursing through `bounded_domain`
/// refinements, e.g. a `float_rounding`/`text_bounds` wrapper, to the family
/// it refines). A `literal` resolves through its declared `type` and an
/// `application` through its `result_type`, except that a clause application
/// (a catalogued `clause` result) has family `clause`. `binding` is the
/// catalog's `binder` family (`filament.op.collection.sum.*`'s bound
/// variable). Every other term shape, and any term whose type does not
/// resolve, is not resolved (`None`), so a caller skips the check it would
/// otherwise support rather than guess.
fn argument_family(
    argument: &CheckedTerm,
    nodes: &[CheckedSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    index: &GraphIndex<'_>,
    fast_index: Option<&FlatWireIndex<'_>>,
    catalog: &OperationCatalog,
    owners: Option<&ModelOwners<'_>>,
) -> Option<&'static str> {
    match argument {
        CheckedTerm::Application { .. } if is_clause_application(argument, catalog) => {
            Some("clause")
        }
        CheckedTerm::Reference { .. }
        | CheckedTerm::Literal { .. }
        | CheckedTerm::Application { .. } => {
            let type_node =
                operand_type_node_typed_with_lookup(argument, nodes, kinds, index, fast_index)?;
            owners.map_or_else(
                || resolve_family_with_lookup(type_node, nodes, kinds, index, fast_index),
                |owners| {
                    resolve_family_from_selected_with_lookup(
                        type_node, nodes, kinds, index, fast_index, owners,
                    )
                },
            )
        }
        CheckedTerm::Binding { .. } => Some("binder"),
        CheckedTerm::Aggregate { .. } => Some("aggregate"),
        CheckedTerm::OperationAnchorBody(_) => None,
        // A `dependency_reference` callee has family `function` (FR-322), and
        // the dependency-reference walk (step 7), which runs before the
        // operand checks, has already refused it anywhere but a
        // `filament.op.function.call` callee, so no operand check reads it.
        CheckedTerm::DependencyReference { .. }
        | CheckedTerm::Frame { .. }
        | CheckedTerm::AbstractionRelation { .. }
        | CheckedTerm::ModelCorrespondence { .. }
        | CheckedTerm::ImplementationGuarantee { .. }
        | CheckedTerm::ComponentComposition { .. }
        | CheckedTerm::StepRead { .. }
        | CheckedTerm::StepIdentityType { .. }
        | CheckedTerm::Refinement { .. }
        | CheckedTerm::ExtensionForm { .. }
        | CheckedTerm::NominalBody(_) => None,
    }
}

/// Whether an `application` term's catalogued operation has result `clause`.
fn is_clause_application(argument: &CheckedTerm, catalog: &OperationCatalog) -> bool {
    let CheckedTerm::Application { operation, .. } = argument else {
        return false;
    };
    operation
        .identity()
        .and_then(|identity| catalog.entry(identity))
        .is_some_and(|entry| entry.result == CatalogResult::Clause)
}

/// The node a `reference` term names, unresolved; `None` for any other term.
/// The operation catalog's operand family a node of this kind denotes
/// directly, or `None` when it has none of its own (a `bounded_domain` then
/// resolves through its semantic type). Exhaustive over every form. An enum
/// is reported as `enum` here; [`resolve_family`] refines it to
/// `ordered_enum` from the node's admitted enum body.
#[implements("FR-322-AC-481")]
#[implements("FR-038-AC-683")]
fn operand_family(kind: CheckedNodeKind) -> Option<&'static str> {
    use CheckedNodeKind as K;
    match kind {
        K::Extension(_) | K::Hybrid(_) | K::TimedModel(_) | K::Probabilistic(_) => None,
        K::ScalarType(
            form @ (ScalarTypeForm::Boolean
            | ScalarTypeForm::Integer
            | ScalarTypeForm::Rational
            | ScalarTypeForm::Decimal
            | ScalarTypeForm::Float32
            | ScalarTypeForm::Float64
            | ScalarTypeForm::Text
            | ScalarTypeForm::String
            | ScalarTypeForm::Bytes
            | ScalarTypeForm::JsonObject
            | ScalarTypeForm::Uuid
            | ScalarTypeForm::Timestamp
            | ScalarTypeForm::ClockReference
            | ScalarTypeForm::Enum),
        ) => Some(form.as_wire()),
        K::ScalarType(
            ScalarTypeForm::Unit
            | ScalarTypeForm::CarriedQuantity
            | ScalarTypeForm::BoundedQuantity,
        ) => Some("quantity"),
        K::ScalarType(
            ScalarTypeForm::Dimension
            | ScalarTypeForm::DimensionEquivalence
            | ScalarTypeForm::CompoundUnit,
        ) => None,
        K::CompositeType(
            form @ (CompositeTypeForm::Option
            | CompositeTypeForm::Sequence
            | CompositeTypeForm::Set
            | CompositeTypeForm::Bag
            | CompositeTypeForm::OrderedSet
            | CompositeTypeForm::Map
            | CompositeTypeForm::Record
            | CompositeTypeForm::Tuple
            | CompositeTypeForm::Union
            | CompositeTypeForm::Reference),
        ) => Some(form.as_wire()),
        K::CompositeType(CompositeTypeForm::Alias) => None,
        K::Relation(RelationForm::Population) => Some("population"),
        K::Relation(
            RelationForm::Relationship
            | RelationForm::Membership
            | RelationForm::CausalRelation
            | RelationForm::Induction
            | RelationForm::Refinement,
        ) => None,
        K::Function(
            FunctionForm::PureFunction | FunctionForm::Predicate | FunctionForm::RecursiveFunction,
        ) => Some("function"),
        // The catalog's `reference` family: an identity/pointer expression
        // (a `reference` term naming a relationship end or declaration),
        // never `composite_type`'s same-named nullable-wrapper form.
        K::Expression(ExpressionForm::Reference) => Some("reference"),
        K::Expression(
            ExpressionForm::Call
            | ExpressionForm::Unary
            | ExpressionForm::Binary
            | ExpressionForm::Conditional
            | ExpressionForm::Case
            | ExpressionForm::Let
            | ExpressionForm::Quantify
            | ExpressionForm::Collection
            | ExpressionForm::Conversion
            | ExpressionForm::Query
            | ExpressionForm::PreRead
            | ExpressionForm::PresenceRead
            | ExpressionForm::ValueRead
            | ExpressionForm::Deref
            | ExpressionForm::Reachability
            | ExpressionForm::PlaceReference
            | ExpressionForm::ClockPredicate,
        ) => None,
        K::BoundedDomain(
            BoundedDomainForm::IntegerRange
            | BoundedDomainForm::RationalRange
            | BoundedDomainForm::DecimalRange
            | BoundedDomainForm::FloatRounding
            | BoundedDomainForm::TextBounds
            | BoundedDomainForm::CollectionBounds
            | BoundedDomainForm::FiniteTracePopulation,
        ) => None,
        K::BoundedDomain(BoundedDomainForm::ModelPopulation) => Some("population"),
        K::Value(
            ValueForm::Literal
            | ValueForm::EnumValue
            | ValueForm::CollectionValue
            | ValueForm::MapValue
            | ValueForm::RecordValue
            | ValueForm::TupleValue
            | ValueForm::UnionValue
            | ValueForm::OptionValue
            | ValueForm::Parameter,
        ) => None,
        // A selected object-identity declaration is the `object` family,
        // the `inner:0` result of
        // `filament.op.model.deref`, which only a `field_owner` position admits.
        K::Model(
            ModelForm::ObjectType
            | ModelForm::StateMachine
            | ModelForm::Process
            | ModelForm::SystemsInterface,
        ) => Some("object"),
        K::Model(ModelForm::RecordValueType) => Some("record"),
        K::Model(ModelForm::TupleValueType) => Some("tuple"),
        K::Model(
            ModelForm::ModelRoot
            | ModelForm::ModelImport
            | ModelForm::ValueType
            | ModelForm::VariantType
            | ModelForm::EventType
            | ModelForm::PersistenceInterface
            | ModelForm::Namespace
            | ModelForm::SystemsPart
            | ModelForm::SystemsPort
            | ModelForm::SystemsConnection
            | ModelForm::SystemsAllocation,
        ) => None,
        K::State(
            StateForm::StateClause
            | StateForm::Frame
            | StateForm::Transition
            | StateForm::OperationAnchor
            | StateForm::Snapshot,
        ) => None,
        // The catalog's `temporal` family: a temporal formula (FSpec FR-370).
        K::Temporal(TemporalForm::Formula) => Some("temporal"),
        K::Temporal(
            TemporalForm::TemporalClause
            | TemporalForm::Fairness
            | TemporalForm::Clock
            | TemporalForm::Window
            | TemporalForm::Activation
            | TemporalForm::Deadline
            | TemporalForm::Terminal
            | TemporalForm::MonitorPlan,
        ) => None,
        K::Protocol(
            ProtocolForm::ProtocolClause
            | ProtocolForm::ProtocolReference
            | ProtocolForm::Role
            | ProtocolForm::Channel
            | ProtocolForm::Queue
            | ProtocolForm::Control
            | ProtocolForm::Obligation
            | ProtocolForm::Compensation
            | ProtocolForm::StepRead,
        ) => None,
        // FSpec FR-322 "Protocol step identity reads": every identity type
        // node, whatever its kind, is of the `step_identity` family.
        K::Protocol(ProtocolForm::StepIdentityType) => Some("step_identity"),
        K::Claim(
            ClaimForm::VerificationClaim
            | ClaimForm::AnalysisClaim
            | ClaimForm::Hyperproperty
            | ClaimForm::SynthesisRequest
            | ClaimForm::StateGraph
            | ClaimForm::StepRelation
            | ClaimForm::Schedulability
            | ClaimForm::ProbabilisticClaim
            | ClaimForm::ValueValidity
            | ClaimForm::OperationContract,
        ) => None,
        K::Correspondence(
            CorrespondenceForm::SourceLocus
            | CorrespondenceForm::ModelCorrespondence
            | CorrespondenceForm::BindingRole
            | CorrespondenceForm::ProfileCorrespondence
            | CorrespondenceForm::AbstractionRelation
            | CorrespondenceForm::ImplementationGuarantee
            | CorrespondenceForm::ComponentComposition,
        ) => None,
    }
}

/// Whether an argument naming a node of this kind names a type itself
/// rather than a value of its semantic type: every form of the five type
/// families, and of the expressions only `reference`. Every form is listed.
#[implements("FR-038-AC-683")]
pub(super) fn is_type_shaped(kind: CheckedNodeKind) -> bool {
    use CheckedNodeKind as K;
    match kind {
        K::Extension(_) | K::Hybrid(_) | K::TimedModel(_) | K::Probabilistic(_) => false,
        K::ScalarType(
            ScalarTypeForm::Boolean
            | ScalarTypeForm::Integer
            | ScalarTypeForm::Rational
            | ScalarTypeForm::Decimal
            | ScalarTypeForm::Float32
            | ScalarTypeForm::Float64
            | ScalarTypeForm::Text
            | ScalarTypeForm::String
            | ScalarTypeForm::Bytes
            | ScalarTypeForm::JsonObject
            | ScalarTypeForm::Uuid
            | ScalarTypeForm::Timestamp
            | ScalarTypeForm::Dimension
            | ScalarTypeForm::DimensionEquivalence
            | ScalarTypeForm::Unit
            | ScalarTypeForm::Enum
            | ScalarTypeForm::CompoundUnit
            | ScalarTypeForm::CarriedQuantity
            | ScalarTypeForm::BoundedQuantity
            | ScalarTypeForm::ClockReference,
        ) => true,
        K::CompositeType(
            CompositeTypeForm::Option
            | CompositeTypeForm::Sequence
            | CompositeTypeForm::Set
            | CompositeTypeForm::Bag
            | CompositeTypeForm::OrderedSet
            | CompositeTypeForm::Map
            | CompositeTypeForm::Record
            | CompositeTypeForm::Tuple
            | CompositeTypeForm::Union
            | CompositeTypeForm::Alias
            | CompositeTypeForm::Reference,
        ) => true,
        K::BoundedDomain(
            BoundedDomainForm::IntegerRange
            | BoundedDomainForm::RationalRange
            | BoundedDomainForm::DecimalRange
            | BoundedDomainForm::FloatRounding
            | BoundedDomainForm::TextBounds
            | BoundedDomainForm::CollectionBounds
            | BoundedDomainForm::ModelPopulation
            | BoundedDomainForm::FiniteTracePopulation,
        ) => true,
        K::Value(
            ValueForm::Literal
            | ValueForm::EnumValue
            | ValueForm::CollectionValue
            | ValueForm::MapValue
            | ValueForm::RecordValue
            | ValueForm::TupleValue
            | ValueForm::UnionValue
            | ValueForm::OptionValue
            | ValueForm::Parameter,
        ) => false,
        K::Expression(ExpressionForm::Reference) => true,
        K::Expression(
            ExpressionForm::Call
            | ExpressionForm::Unary
            | ExpressionForm::Binary
            | ExpressionForm::Conditional
            | ExpressionForm::Case
            | ExpressionForm::Let
            | ExpressionForm::Quantify
            | ExpressionForm::Collection
            | ExpressionForm::Conversion
            | ExpressionForm::Query
            | ExpressionForm::PreRead
            | ExpressionForm::PresenceRead
            | ExpressionForm::ValueRead
            | ExpressionForm::Deref
            | ExpressionForm::Reachability
            | ExpressionForm::PlaceReference
            | ExpressionForm::ClockPredicate,
        ) => false,
        K::Function(
            FunctionForm::PureFunction | FunctionForm::Predicate | FunctionForm::RecursiveFunction,
        ) => true,
        K::Model(
            ModelForm::ModelRoot
            | ModelForm::ModelImport
            | ModelForm::ObjectType
            | ModelForm::ValueType
            | ModelForm::VariantType
            | ModelForm::TupleValueType
            | ModelForm::RecordValueType
            | ModelForm::EventType
            | ModelForm::StateMachine
            | ModelForm::Process
            | ModelForm::PersistenceInterface
            | ModelForm::Namespace
            | ModelForm::SystemsInterface
            | ModelForm::SystemsPart
            | ModelForm::SystemsPort
            | ModelForm::SystemsConnection
            | ModelForm::SystemsAllocation,
        ) => false,
        K::Relation(
            RelationForm::Relationship
            | RelationForm::Population
            | RelationForm::Membership
            | RelationForm::CausalRelation
            | RelationForm::Induction
            | RelationForm::Refinement,
        ) => true,
        K::State(
            StateForm::StateClause
            | StateForm::Frame
            | StateForm::Transition
            | StateForm::OperationAnchor
            | StateForm::Snapshot,
        ) => false,
        // A formula is named as a type-like operand of the `temporal` family:
        // a `reference` to one resolves to that node itself.
        K::Temporal(TemporalForm::Formula) => true,
        K::Temporal(
            TemporalForm::TemporalClause
            | TemporalForm::Fairness
            | TemporalForm::Clock
            | TemporalForm::Window
            | TemporalForm::Activation
            | TemporalForm::Deadline
            | TemporalForm::Terminal
            | TemporalForm::MonitorPlan,
        ) => false,
        K::Protocol(
            ProtocolForm::ProtocolClause
            | ProtocolForm::ProtocolReference
            | ProtocolForm::Role
            | ProtocolForm::Channel
            | ProtocolForm::Queue
            | ProtocolForm::Control
            | ProtocolForm::Obligation
            | ProtocolForm::Compensation
            | ProtocolForm::StepRead,
        ) => false,
        K::Protocol(ProtocolForm::StepIdentityType) => true,
        K::Claim(
            ClaimForm::VerificationClaim
            | ClaimForm::AnalysisClaim
            | ClaimForm::Hyperproperty
            | ClaimForm::SynthesisRequest
            | ClaimForm::StateGraph
            | ClaimForm::StepRelation
            | ClaimForm::Schedulability
            | ClaimForm::ProbabilisticClaim
            | ClaimForm::ValueValidity
            | ClaimForm::OperationContract,
        ) => false,
        K::Correspondence(
            CorrespondenceForm::SourceLocus
            | CorrespondenceForm::ModelCorrespondence
            | CorrespondenceForm::BindingRole
            | CorrespondenceForm::ProfileCorrespondence
            | CorrespondenceForm::AbstractionRelation
            | CorrespondenceForm::ImplementationGuarantee
            | CorrespondenceForm::ComponentComposition,
        ) => false,
    }
}

/// The operand family of the type `type_id` names: its own, or, for a
/// `bounded_domain`, that of the type its `semantic_type` names, however long
/// the chain of bounded domains is. The walk is iterative and follows each node
/// once, so a chain has no length limit and a cycle of bounded domains, which
/// ends at no type, names no family (`None`), as an unresolved type does.
pub(super) fn resolve_family(
    type_id: &CheckedNodeId,
    nodes: &[CheckedSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    index: &GraphIndex<'_>,
) -> Option<&'static str> {
    resolve_family_with_lookup(type_id, nodes, kinds, index, None)
}

fn resolve_family_with_lookup(
    type_id: &CheckedNodeId,
    nodes: &[CheckedSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    index: &GraphIndex<'_>,
    fast_index: Option<&FlatWireIndex<'_>>,
) -> Option<&'static str> {
    index.begin_walk();
    let result = resolve_family_with(
        type_id,
        |visit| {
            Ok::<_, std::convert::Infallible>(match visit {
                FamilyVisit::Node(id) => operand_position(id, index, fast_index)
                    .and_then(|position| Some((nodes.get(position)?, *kinds.get(position)?))),
                FamilyVisit::Forward => None,
            })
        },
        &mut |id| index.first_visit(id),
    );
    match result {
        Ok(FamilyResolution::Family(family)) => Some(family),
        Ok(FamilyResolution::NoFamily | FamilyResolution::Malformed(_)) => None,
        Err(never) => match never {},
    }
}

/// Resolve a selected model variant from its retained cases before the
/// ordinary graph vocabulary, which has no selected payload information.
fn resolve_selected_family(
    type_id: &CheckedNodeId,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
) -> Option<&'static str> {
    resolve_family_from_selected(type_id, graph.nodes, graph.kinds, graph.index, owners)
}

fn resolve_family_from_selected(
    type_id: &CheckedNodeId,
    nodes: &[CheckedSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    index: &GraphIndex<'_>,
    owners: &ModelOwners<'_>,
) -> Option<&'static str> {
    resolve_family_from_selected_with_lookup(type_id, nodes, kinds, index, None, owners)
}

fn resolve_family_from_selected_with_lookup(
    type_id: &CheckedNodeId,
    nodes: &[CheckedSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    index: &GraphIndex<'_>,
    fast_index: Option<&FlatWireIndex<'_>>,
    owners: &ModelOwners<'_>,
) -> Option<&'static str> {
    index.begin_walk();
    let result = resolve_family_with_selected(
        type_id,
        |visit| {
            Ok::<_, std::convert::Infallible>(match visit {
                FamilyVisit::Node(id) => operand_position(id, index, fast_index)
                    .and_then(|position| Some((nodes.get(position)?, *kinds.get(position)?))),
                FamilyVisit::Forward => None,
            })
        },
        |id| owners.variant_family(id),
        &mut |id| index.first_visit(id),
    );
    match result {
        Ok(FamilyResolution::Family(family)) => Some(family),
        Ok(FamilyResolution::NoFamily | FamilyResolution::Malformed(_)) => None,
        Err(never) => match never {},
    }
}

/// Logical operations in the reader-owned family walk. A caller may charge
/// these operations without duplicating the catalog's family semantics.
pub(super) enum FamilyVisit<'a> {
    Node(&'a CheckedNodeId),
    Forward,
}

/// Distinguishes absent/cyclic targets from present types outside the catalog's families.
pub(super) enum FamilyResolution {
    Family(&'static str),
    NoFamily,
    Malformed(CheckedNodeId),
}

pub(super) trait NominalEnumOrder {
    fn enum_ordered(&self) -> Option<bool>;
}

#[cfg(test)]
impl NominalEnumOrder for serde_json::Value {
    fn enum_ordered(&self) -> Option<bool> {
        let body = super::identity::NominalBody::from_value(self, JsonPointer::root()).ok()?;
        match body.kind() {
            super::identity::NominalBodyKind::Enum { ordered, .. } => Some(*ordered),
            _ => None,
        }
    }
}

impl NominalEnumOrder for CheckedTerm {
    fn enum_ordered(&self) -> Option<bool> {
        match self {
            CheckedTerm::NominalBody(body) => match body.kind() {
                super::identity::NominalBodyKind::Enum { ordered, .. } => Some(*ordered),
                _ => None,
            },
            _ => None,
        }
    }
}

impl NominalEnumOrder for super::CheckedJson {
    fn enum_ordered(&self) -> Option<bool> {
        let body = super::TermNode::of(self);
        if body.get("term").and_then(super::TermNode::as_str) != Some("enum") {
            return None;
        }
        body.get("ordered").and_then(super::TermNode::as_bool)
    }
}

pub(super) fn resolve_family_with<'a, E, Body: NominalEnumOrder + 'a>(
    type_id: &CheckedNodeId,
    visit: impl FnMut(
        FamilyVisit<'_>,
    )
        -> Result<Option<(&'a super::CheckedSemanticNodeV2<Body>, CheckedNodeKind)>, E>,
    first_visit: &mut dyn FnMut(&CheckedNodeId) -> bool,
) -> Result<FamilyResolution, E> {
    resolve_family_with_selected(type_id, visit, |_| None, first_visit)
}

pub(super) fn resolve_family_with_selected<'a, E, Body: NominalEnumOrder + 'a>(
    type_id: &CheckedNodeId,
    mut visit: impl FnMut(
        FamilyVisit<'_>,
    ) -> Result<
        Option<(&'a super::CheckedSemanticNodeV2<Body>, CheckedNodeKind)>,
        E,
    >,
    mut selected_family: impl FnMut(&CheckedNodeId) -> Option<&'static str>,
    first_visit: &mut dyn FnMut(&CheckedNodeId) -> bool,
) -> Result<FamilyResolution, E> {
    let mut current = type_id;
    loop {
        let Some((node, kind)) = visit(FamilyVisit::Node(current))? else {
            return Ok(FamilyResolution::Malformed(current.clone()));
        };
        if !first_visit(&node.node_id) {
            return Ok(FamilyResolution::Malformed(node.node_id.clone()));
        }
        if let Some(family) = selected_family(&node.node_id) {
            return Ok(FamilyResolution::Family(family));
        }
        if kind == CheckedNodeKind::Model(ModelForm::VariantType)
            && matches!(
                node.owner.as_ref(),
                Some(super::CheckedNodeOwner::Model { .. })
            )
        {
            return Ok(FamilyResolution::Family("enum"));
        }
        if kind == CheckedNodeKind::ScalarType(ScalarTypeForm::Enum) {
            let ordered = node.body.enum_ordered().unwrap_or(false);
            return Ok(FamilyResolution::Family(if ordered {
                "ordered_enum"
            } else {
                "enum"
            }));
        }
        let direct = operand_family(kind);
        if let Some(family) = direct {
            return Ok(FamilyResolution::Family(family));
        }
        if kind.tag() != CheckedNodeTag::BoundedDomain {
            return Ok(FamilyResolution::NoFamily);
        }
        visit(FamilyVisit::Forward)?;
        current = &node.semantic_type;
    }
}

/// FSpec FR-322 `carried_member`: the `type_argument` member must resolve to a
/// `scalar_type`/`carried_quantity` node. The constraint names no operand, so
/// it is checked against the member alone, and only once the pinned mode has
/// agreed (a mode mismatch refuses first).
fn check_carried_member(
    application: Application<'_>,
    entry: &OperationCatalogEntry,
    operation: &OperationWire,
    graph: &Graph<'_>,
) -> Option<ValidationFailure> {
    if !entry
        .constraints
        .iter()
        .any(|constraint| constraint.kind == OperationConstraintKind::CarriedMember)
    {
        return None;
    }
    let carried = member_declaration(operation)
        .and_then(|member| graph.index.get(member).copied())
        .and_then(|position| graph.kinds.get(position))
        == Some(&CheckedNodeKind::ScalarType(
            ScalarTypeForm::CarriedQuantity,
        ));
    (!carried).then(|| {
        application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            node_pointer(application.position),
            CheckedPackageRefusalCause::OperatorIneligible,
        )
    })
}

/// The `filament.op.temporal.clause` operand holding its activation (FSpec
/// FR-370).
const TEMPORAL_ACTIVATION_OPERAND: usize = 2;

/// What the walks of one read know about the type at one node position.
#[derive(Clone, Copy)]
enum EventMark {
    Unwalked,
    /// Expanded, and no event type found under it.
    Eventless,
    /// A value of it can hold an event value.
    Reaches,
}

/// One type a walk expanded: its node position, and the entry of the walk's
/// list that holds it, `None` for the walk's root.
type ExpandedType = (usize, Option<usize>);

/// Which type nodes of one package graph reach an event type, with the walk
/// marks one read shares across its applications.
#[derive(Default)]
struct EventReach {
    /// Whether the graph or a selected domain package declares an event type.
    /// With none, no type reaches one and nothing is walked.
    declared: bool,
    /// Per node position, what earlier walks found. Empty until a walk first
    /// expands a type.
    marks: Vec<EventMark>,
}

impl EventReach {
    fn new(graph: &Graph<'_>, owners: &ModelOwners<'_>) -> Self {
        Self {
            declared: graph
                .kinds
                .contains(&CheckedNodeKind::Model(ModelForm::EventType))
                || owners.selects_events(),
            marks: Vec::new(),
        }
    }

    /// Whether `term` is a `reference` or a `literal` whose operand type node
    /// reaches an event type ([`Self::type_reaches_event`]).
    fn term_reaches_event(
        &mut self,
        application: Application<'_>,
        term: &CheckedTerm,
        graph: &Graph<'_>,
        owners: &ModelOwners<'_>,
        meter: &mut WorkMeter,
    ) -> Result<bool, ValidationFailure> {
        if !self.declared {
            return Ok(false);
        }
        match operand_type_node_typed(term, graph.nodes, graph.kinds, graph.index) {
            Some(type_id) => self.type_reaches_event(application, type_id, graph, owners, meter),
            None => Ok(false),
        }
    }

    /// Whether the type node `type_id` reaches an event type: it is a
    /// `model`/`event_type` node, or a value of it can hold an event value at
    /// any depth. A structural composite holds the types its body references,
    /// an alias or bounded domain its `semantic_type`, and a model record,
    /// tuple or variant what its selected declaration holds. A
    /// `composite_type`/`reference` value and an object hold an identity, never
    /// an event value. The walk keeps its own worklist and expands each type
    /// node at most once, so a recursive type ends it. When it finds no event
    /// every type it expanded keeps that answer for later walks, and when it
    /// finds one each type on its way to it keeps that one; using a kept answer
    /// is charged as expanding a type is.
    fn type_reaches_event(
        &mut self,
        application: Application<'_>,
        type_id: &CheckedNodeId,
        graph: &Graph<'_>,
        owners: &ModelOwners<'_>,
        meter: &mut WorkMeter,
    ) -> Result<bool, ValidationFailure> {
        if !self.declared {
            return Ok(false);
        }
        let Some(root) = graph.index.get(type_id).copied() else {
            return Ok(false);
        };
        let mut expanded: Vec<ExpandedType> = Vec::new();
        let mut pending: Vec<(usize, Option<usize>)> = Vec::new();
        let mut members: Vec<&CheckedTerm> = Vec::new();
        let mut next = Some((root, None));
        while let Some((position, holder)) = next {
            let (Some(node), Some(&kind)) = (graph.nodes.get(position), graph.kinds.get(position))
            else {
                next = pending.pop();
                continue;
            };
            match self.marks.get(position).copied() {
                Some(EventMark::Reaches) => {
                    work_at_path(meter, &application.read_node().key("node_id"), 1)?;
                    self.keep_reaching(&expanded, holder);
                    return Ok(true);
                }
                Some(EventMark::Eventless) => {
                    work_at_path(meter, &application.read_node().key("node_id"), 1)?;
                    next = pending.pop();
                    continue;
                }
                Some(EventMark::Unwalked) | None => {}
            }
            match kind {
                CheckedNodeKind::Model(ModelForm::EventType) => {
                    self.keep_reaching(&expanded, holder);
                    return Ok(true);
                }
                CheckedNodeKind::Model(
                    ModelForm::RecordValueType | ModelForm::TupleValueType | ModelForm::VariantType,
                ) => {
                    let entry =
                        self.expand(application, (position, holder), &mut expanded, graph, meter)?;
                    if owners.holds_event(&node.node_id, meter)? {
                        self.keep_reaching(&expanded, Some(entry));
                        return Ok(true);
                    }
                }
                CheckedNodeKind::CompositeType(CompositeTypeForm::Alias)
                | CheckedNodeKind::BoundedDomain(_) => {
                    let entry =
                        self.expand(application, (position, holder), &mut expanded, graph, meter)?;
                    if let Some(&inner) = graph.index.get(&node.semantic_type) {
                        meter.push(&mut pending, (inner, Some(entry)))?;
                    }
                }
                CheckedNodeKind::CompositeType(
                    CompositeTypeForm::Option
                    | CompositeTypeForm::Sequence
                    | CompositeTypeForm::Set
                    | CompositeTypeForm::Bag
                    | CompositeTypeForm::OrderedSet
                    | CompositeTypeForm::Map
                    | CompositeTypeForm::Record
                    | CompositeTypeForm::Tuple
                    | CompositeTypeForm::Union,
                ) => {
                    let entry =
                        self.expand(application, (position, holder), &mut expanded, graph, meter)?;
                    if let Some(body) = graph.terms.get(position).and_then(Option::as_ref) {
                        meter.push(&mut members, body)?;
                    }
                    while let Some(term) = members.pop() {
                        work_at_path(meter, &application.read_node().key("node_id"), 1)?;
                        match term {
                            CheckedTerm::Reference { target } => {
                                if let Some(&held) = graph.index.get(target) {
                                    meter.push(&mut pending, (held, Some(entry)))?;
                                }
                            }
                            CheckedTerm::Binding { value, .. } => {
                                meter.push(&mut members, value.as_ref())?;
                            }
                            CheckedTerm::Aggregate { members: inner, .. } => {
                                for member in inner {
                                    meter.push(&mut members, member)?;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            next = pending.pop();
        }
        Ok(false)
    }

    /// Charges the type `expanded_type` names, marks it eventless until the
    /// walk finds otherwise, lists it and returns its entry in that list.
    fn expand(
        &mut self,
        application: Application<'_>,
        expanded_type: ExpandedType,
        expanded: &mut Vec<ExpandedType>,
        graph: &Graph<'_>,
        meter: &mut WorkMeter,
    ) -> Result<usize, ValidationFailure> {
        if self.marks.is_empty() {
            self.marks = meter.filled(graph.nodes.len(), EventMark::Unwalked)?;
        }
        if let Some(mark) = self.marks.get_mut(expanded_type.0) {
            *mark = EventMark::Eventless;
        }
        work_at_path(meter, &application.read_node().key("node_id"), 1)?;
        let entry = expanded.len();
        meter.push(expanded, expanded_type)?;
        Ok(entry)
    }

    /// Ends a walk that found an event: each type on the way from its root to
    /// the entry `holder` reaches one. Any other type it expanded may or may
    /// not, so a later walk expands it again.
    fn keep_reaching(&mut self, expanded: &[ExpandedType], mut holder: Option<usize>) {
        for &(position, _) in expanded {
            if let Some(mark) = self.marks.get_mut(position) {
                *mark = EventMark::Unwalked;
            }
        }
        while let Some(&(position, above)) = holder.and_then(|entry| expanded.get(entry)) {
            if let Some(mark) = self.marks.get_mut(position) {
                *mark = EventMark::Reaches;
            }
            holder = above;
        }
    }
}

/// FR-038: no operation over a value whose type reaches an event type is
/// admitted, whether an argument is such a value ([`EventReach`]) or a
/// `binder` operand holds one in its bound value or body. An event type has no
/// operand family, so the operand checks would skip such an operand. A
/// temporal clause's first operand names its `over` parameter and reads no
/// value; the `guard` in its activation is read as a binder body is. Triggers,
/// captures and protocol binder slots are not read. When `projects_event`, the
/// application is an event field projection ([`is_event_field_projection`]),
/// whose first operand [`check_event_field_projection`] checks instead.
#[implements("FR-038-AC-633", "FR-038-AC-642")]
fn check_event_operands(
    application: Application<'_>,
    entry: &OperationCatalogEntry,
    projects_event: bool,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    events: &mut EventReach,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let Some(arguments) = admitted_arguments(application, graph) else {
        return Ok(None);
    };
    let reads_over = entry.operator == ApplicationOperator::Temporal
        && entry
            .operands
            .first()
            .is_some_and(|operand| operand.class == FamilyClass::Reference);
    let exempt = usize::from(reads_over || projects_event);
    for (position, argument) in arguments.iter().enumerate().skip(exempt) {
        let binder = entry
            .operands
            .get(position)
            .or(entry.rest.as_ref())
            .is_some_and(|operand| operand.class == FamilyClass::Binder);
        let reads_event = match argument {
            CheckedTerm::Binding { value, .. } if binder => bound_value_reads_event(
                application,
                entry.operator,
                value,
                graph,
                owners,
                events,
                meter,
            )?,
            CheckedTerm::Aggregate { members, .. }
                if reads_over && position == TEMPORAL_ACTIVATION_OPERAND =>
            {
                guard_reads_event(
                    application,
                    entry.operator,
                    members,
                    graph,
                    owners,
                    events,
                    meter,
                )?
            }
            _ => events.term_reaches_event(application, argument, graph, owners, meter)?,
        };
        if reads_event {
            return Ok(Some(application.refuse(
                CheckedPackageRefusalCode::IllTyped,
                application.body(&["arguments"]).index(position),
                CheckedPackageRefusalCause::OperatorIneligible,
            )));
        }
    }
    Ok(None)
}

/// Whether the application is an event field projection: a
/// `filament.op.record.project` whose argument 0 is a `reference` whose operand
/// type node is itself a `model`/`event_type` node carrying a `ModelOwner`,
/// whose `field` member's `declaration` names that same node and whose
/// `result_type` reaches no event type. It is the one operation admitted over
/// an event value.
#[implements("FR-038-AC-640", "FR-038-AC-641")]
fn is_event_field_projection(
    application: Application<'_>,
    operation: &OperationWire,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    events: &mut EventReach,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    if operation.field_projection_identity() != FieldProjectionIdentity::RecordProject
        || operation.member_kind_class() != Some(Some(OperationMemberKind::Field))
    {
        return Ok(false);
    }
    let Some(CheckedTerm::Application {
        arguments,
        result_type,
        ..
    }) = graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
    else {
        return Ok(false);
    };
    let Some(receiver @ CheckedTerm::Reference { .. }) = arguments.first() else {
        return Ok(false);
    };
    let Some(operand) = operand_type_node_typed(receiver, graph.nodes, graph.kinds, graph.index)
        .and_then(|type_id| graph.index.get(type_id).copied())
    else {
        return Ok(false);
    };
    let declaring =
        member_declaration(operation).and_then(|declaration| graph.index.get(declaration).copied());
    let event_value = graph.kinds.get(operand)
        == Some(&CheckedNodeKind::Model(ModelForm::EventType))
        && graph
            .nodes
            .get(operand)
            .is_some_and(|node| matches!(node.owner, Some(CheckedNodeOwner::Model { .. })));
    if !event_value || declaring != Some(operand) {
        return Ok(false);
    }
    Ok(!events.type_reaches_event(application, result_type, graph, owners, meter)?)
}

/// Whether a temporal clause's activation holds a `guard` binding that reads a
/// value whose type reaches an event type. The activation's trigger names its
/// binder and is not read.
#[ix_trace_rs::string_edge]
fn guard_reads_event(
    application: Application<'_>,
    operator: ApplicationOperator,
    activation: &[CheckedTerm],
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    events: &mut EventReach,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    for member in activation {
        let CheckedTerm::Binding { name, value, .. } = member else {
            continue;
        };
        if name.as_ref() == "guard"
            && bound_value_reads_event(application, operator, value, graph, owners, events, meter)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a binder operand's bound value or body, or an activation guard,
/// holds a `reference` or `literal` whose type reaches an event type, at any
/// depth of `binding` and `aggregate` terms. A `case` arm is its binder slots
/// and then its body; the slots declare binders and are not read.
fn bound_value_reads_event(
    application: Application<'_>,
    operator: ApplicationOperator,
    value: &CheckedTerm,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    events: &mut EventReach,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    let mut next = Some(match value {
        CheckedTerm::Aggregate { members, .. } if operator == ApplicationOperator::Case => {
            match members.as_slice() {
                [_, body] => body,
                _ => value,
            }
        }
        _ => value,
    });
    // Only an aggregate of several members needs the worklist.
    let mut pending: Vec<&CheckedTerm> = Vec::new();
    while let Some(term) = next {
        match term {
            CheckedTerm::Binding { value, .. } => {
                next = Some(value);
                continue;
            }
            CheckedTerm::Aggregate { members, .. } => {
                if let Some((first, rest)) = members.split_first() {
                    for member in rest {
                        work_at_path(meter, &application.read_node().key("node_id"), 1)?;
                        meter.push(&mut pending, member)?;
                    }
                    next = Some(first);
                    continue;
                }
            }
            _ => {
                if events.term_reaches_event(application, term, graph, owners, meter)? {
                    return Ok(true);
                }
            }
        }
        next = pending.pop();
    }
    Ok(false)
}

#[ix_trace_rs::string_edge]
fn check_operands(
    application: Application<'_>,
    operation: &OperationWire,
    entry: &OperationCatalogEntry,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    catalog: &OperationCatalog,
    fast_index: Option<&FlatWireIndex<'_>>,
    work: &mut OperationWork<'_, '_>,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let Graph {
        nodes,
        kinds,
        index,
        ..
    } = *graph;
    let Some(CheckedTerm::Application {
        arguments: typed_arguments,
        ..
    }) = graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
    else {
        return Ok(None);
    };
    let required = entry.operands.len();
    // `None` names the `arguments` array itself (an arity defect); `Some`
    // names the one argument at fault.
    let ineligible = |argument: Option<usize>| {
        let arguments_at = application.body(&["arguments"]);
        Ok(Some(application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            argument.map_or_else(|| arguments_at.clone(), |at| arguments_at.clone().index(at)),
            CheckedPackageRefusalCause::OperatorIneligible,
        )))
    };
    if entry.rest.is_none() {
        if typed_arguments.len() != required {
            return ineligible(None);
        }
    } else if typed_arguments.len() < required {
        return ineligible(None);
    }
    if let Some(failure) = check_quantifier_domain_only_use(
        application,
        operation,
        typed_arguments,
        graph,
        catalog,
        work.meter,
    )? {
        return Ok(Some(failure));
    }
    if let Some(failure) =
        check_quantifier_slot_binder(application, operation, typed_arguments, graph, work.meter)?
    {
        return Ok(Some(failure));
    }
    if operation.identity.as_ref() != "filament.op.quantity.convert"
        && (operation.identity.starts_with("filament.op.quantity.")
            || operation.identity.as_ref() == "filament.op.collection.sum.quantity")
    {
        for argument in typed_arguments {
            let type_id = operand_type_node_typed(argument, nodes, kinds, index);
            if type_id
                .as_ref()
                .is_some_and(|id| carried_unit_and_mode(id, graph).is_some())
            {
                return Ok(Some(application.refuse(
                    CheckedPackageRefusalCode::IllTyped,
                    node_pointer(application.position),
                    CheckedPackageRefusalCause::OperatorIneligible,
                )));
            }
        }
    }
    let mut string_in_text_mode = false;
    for (position, expected) in entry.operands.iter().enumerate() {
        // Leaf-source operators require a value or type-bearing first
        // operand. These member terms have no operand family or type; do not
        // let an absent family bypass the operand check.
        if position == 0
            && matches!(
                entry.leaves.as_ref(),
                Some(CatalogLeafSource::OperandZero | CatalogLeafSource::InnerZero)
            )
            && matches!(
                typed_arguments.first(),
                Some(
                    CheckedTerm::Binding { .. }
                        | CheckedTerm::Aggregate { .. }
                        | CheckedTerm::Frame { .. }
                        | CheckedTerm::AbstractionRelation { .. }
                        | CheckedTerm::ImplementationGuarantee { .. }
                        | CheckedTerm::ComponentComposition { .. }
                        | CheckedTerm::StepRead { .. }
                        | CheckedTerm::StepIdentityType { .. }
                )
            )
        {
            return ineligible(Some(0));
        }
        // FSpec FR-370: a temporal clause's first argument is a `reference`
        // to the `value`/`parameter` node of its `over` parameter. It is not
        // family-resolved (resolving it would give the parameter's own
        // family); it fits the `reference` operand exactly when it is a
        // `reference` term.
        if entry.operator == ApplicationOperator::Temporal
            && position == 0
            && expected.class == FamilyClass::Reference
        {
            if !matches!(typed_arguments.first(), Some(CheckedTerm::Reference { .. })) {
                return ineligible(Some(0));
            }
            continue;
        }
        if let Some(actual) = typed_arguments.get(position).and_then(|argument| {
            argument_family(
                argument,
                nodes,
                kinds,
                index,
                fast_index,
                catalog,
                Some(owners),
            )
        }) {
            if !catalog.family_fits(actual, expected) {
                if entry.mode == Some(OperationModeKind::TextProfile)
                    && FamilyClass::from_wire(actual) == FamilyClass::String
                {
                    string_in_text_mode = true;
                } else {
                    return ineligible(Some(position));
                }
            }
        }
    }
    if let Some(rest_family) = &entry.rest {
        for (offset, argument) in typed_arguments
            .get(required..)
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            if let Some(actual) = argument_family(
                argument,
                nodes,
                kinds,
                index,
                fast_index,
                catalog,
                Some(owners),
            ) {
                if !catalog.family_fits(actual, rest_family) {
                    if entry.mode == Some(OperationModeKind::TextProfile)
                        && FamilyClass::from_wire(actual) == FamilyClass::String
                    {
                        string_in_text_mode = true;
                    } else {
                        return ineligible(Some(required.saturating_add(offset)));
                    }
                }
            }
        }
    }
    // A native String cannot inherit a Text profile. Arity and other operand
    // family defects take precedence; these checks reuse the family lookups.
    if string_in_text_mode {
        return Ok(Some(application.refuse(
            CheckedPackageRefusalCode::InvalidPackage,
            application.body(&["operation", "mode", "value"]),
            CheckedPackageRefusalCause::OperationModeTypeMismatch,
        )));
    }
    for constraint in &entry.constraints {
        if constraint
            .operands
            .iter()
            .any(|position| usize::try_from(*position).is_err())
        {
            continue;
        }
        let mut indices = work.meter.vec(constraint.operands.len())?;
        for position in &constraint.operands {
            indices.push(usize::try_from(*position).expect("checked catalogue operand position"));
        }
        if indices
            .iter()
            .any(|position| *position >= typed_arguments.len())
        {
            continue;
        }
        match constraint.kind {
            OperationConstraintKind::SameFamily => {
                let family = |position| {
                    typed_arguments.get(position).and_then(|argument| {
                        argument_family(
                            argument,
                            nodes,
                            kinds,
                            index,
                            fast_index,
                            catalog,
                            Some(owners),
                        )
                    })
                };
                if indices.iter().all(|&position| family(position).is_some()) {
                    if let Some(pair) = indices
                        .windows(2)
                        .position(|pair| family(pair[0]) != family(pair[1]))
                    {
                        return ineligible(indices.get(pair + 1).copied());
                    }
                }
            }
            OperationConstraintKind::SameType => {
                let ty = |position| {
                    typed_arguments.get(position).and_then(|argument| {
                        operand_type_node_typed_with_lookup(
                            argument, nodes, kinds, index, fast_index,
                        )
                    })
                };
                if indices.iter().all(|&position| ty(position).is_some()) {
                    if let Some(pair) = indices
                        .windows(2)
                        .position(|pair| ty(pair[0]) != ty(pair[1]))
                    {
                        return ineligible(indices.get(pair + 1).copied());
                    }
                }
            }
            OperationConstraintKind::ConformingReference => {
                if let [first, second] = indices[..] {
                    if let Some(failure) = check_conforming_reference(
                        application,
                        [first, second],
                        graph,
                        owners,
                        work.meter,
                    )? {
                        return Ok(Some(failure));
                    }
                }
            }
            OperationConstraintKind::BoundIsMember => {
                if matches!(
                    operation.identity.as_ref(),
                    "filament.op.collection.fold" | "filament.op.collection.reduce"
                ) {
                    for position in &indices {
                        if matches!(typed_arguments.get(*position),
                            Some(CheckedTerm::Binding { value, .. })
                                if matches!(value.as_ref(), CheckedTerm::Aggregate { .. }))
                        {
                            // Charge the two additional edges through the
                            // singleton aggregate and its element binding.
                            work.meter
                                .charge(2, || node_pointer(application.position))?;
                        }
                    }
                }
                let member = member_declaration(operation);
                let held = member.as_ref().is_some_and(|member| {
                    indices.iter().all(|position| {
                        typed_arguments
                            .get(*position)
                            .and_then(|binder| binder_bound(binder, operation, graph))
                            .as_ref()
                            == Some(member)
                    })
                });
                if !held {
                    return Ok(Some(application.refuse(
                        CheckedPackageRefusalCode::IllTyped,
                        node_pointer(application.position),
                        CheckedPackageRefusalCause::OperatorIneligible,
                    )));
                }
            }
            // The catalog declares these, and this reader enforces none of
            // them (see the module documentation); each is named so a member
            // added to the vocabulary is a compile error here.
            OperationConstraintKind::SameDimension
            | OperationConstraintKind::InnerType
            | OperationConstraintKind::MemberOf
            | OperationConstraintKind::MemberFamily
            | OperationConstraintKind::BoundFamily
            | OperationConstraintKind::ExactConversion
            | OperationConstraintKind::RangeNarrowing
            | OperationConstraintKind::RationalNarrowing
            | OperationConstraintKind::ScaleReduction
            | OperationConstraintKind::PromotesExact
            | OperationConstraintKind::UniformRest
            | OperationConstraintKind::PlaceSlotTerms
            | OperationConstraintKind::PlaceIdentityTerms
            | OperationConstraintKind::PlaceHasId
            | OperationConstraintKind::QuantifierDomainOnly => {}
            // FSpec FR-440: only `filament.op.control.case` catalogues this. A
            // constraint that does not hold, or that names anything but one
            // scrutinee, refuses at the `case` node: it is never skipped.
            OperationConstraintKind::UnionArms => {
                let held = if let [scrutinee] = indices[..] {
                    union_arms_hold(
                        application,
                        scrutinee,
                        required,
                        graph,
                        owners,
                        work.meter,
                        work.structural,
                    )?
                } else {
                    false
                };
                if !held {
                    return Ok(Some(application.refuse(
                        CheckedPackageRefusalCode::IllTyped,
                        node_pointer(application.position),
                        CheckedPackageRefusalCause::OperatorIneligible,
                    )));
                }
            }
            // Checked by `check_carried_member`, after the pinned mode.
            OperationConstraintKind::CarriedMember => {}
            OperationConstraintKind::ReferenceEdge => {
                if let [first, second] = indices[..] {
                    if let Some(failure) = check_reference_edge(
                        application,
                        operation,
                        [first, second],
                        graph,
                        owners,
                        work.meter,
                    )? {
                        return Ok(Some(failure));
                    }
                }
            }
        }
    }
    Ok(None)
}

/// Resolve a binder's body type, including the two binders of a fold step.
#[ix_trace_rs::string_edge]
fn binder_bound<'a>(
    binder: &'a CheckedTerm,
    operation: &OperationWire,
    graph: &'a Graph<'_>,
) -> Option<&'a CheckedNodeId> {
    let CheckedTerm::Binding { value, .. } = binder else {
        return None;
    };
    let value = match (operation.identity.as_ref(), value.as_ref()) {
        (
            "filament.op.collection.fold" | "filament.op.collection.reduce",
            CheckedTerm::Aggregate { members, .. },
        ) => {
            // The accumulator contains exactly one element binder. Its step,
            // rather than the aggregate wrapper, determines the bound type.
            let [CheckedTerm::Binding { value, .. }] = members.as_slice() else {
                return None;
            };
            value.as_ref()
        }
        _ => value.as_ref(),
    };
    operand_type_node_typed(value, graph.nodes, graph.kinds, graph.index)
}

/// The IEEE FMA catalog entries require their result to have the same fixed
/// float family as their three operands.
#[ix_trace_rs::string_edge]
fn check_ieee_fma_result(
    application: Application<'_>,
    operation: &OperationWire,
    entry: &OperationCatalogEntry,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    catalog: &OperationCatalog,
) -> Option<ValidationFailure> {
    if !matches!(
        operation.identity.as_ref(),
        "filament.op.ieee.float32.fma" | "filament.op.ieee.float64.fma"
    ) {
        return None;
    }
    let result_type = graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
        .and_then(|term| match term {
            CheckedTerm::Application { result_type, .. } => Some(result_type),
            _ => None,
        });
    let typed = match (&entry.result, result_type) {
        (CatalogResult::Other(expected), Some(result_type)) => {
            resolve_selected_family(result_type, graph, owners)
                .is_some_and(|actual| catalog.family_fits(actual, expected))
        }
        _ => false,
    };
    (!typed).then(|| {
        application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            application.body(&["result_type"]),
            CheckedPackageRefusalCause::OperatorIneligible,
        )
    })
}

/// The members of the structural union or selected model union `type_id`
/// names, through aliases and bounded domains; `None` for another family.
fn union_type<'g>(
    type_id: &CheckedNodeId,
    graph: &Graph<'g>,
    owners: &'g ModelOwners<'_>,
    meter: &mut WorkMeter,
    structural: &mut StructuralTypes,
    at: &impl DiagnosticPath,
) -> Result<Option<Vec<UnionMember<'g>>>, ValidationFailure> {
    let Some((position, kind)) = structural.resolve(type_id, graph, meter, at)? else {
        return Ok(None);
    };
    match kind {
        CheckedNodeKind::CompositeType(CompositeTypeForm::Union) => {
            match graph.terms.get(position).and_then(Option::as_ref) {
                Some(term) => typed_union_type_body(term, meter),
                None => Ok(None),
            }
        }
        CheckedNodeKind::Model(ModelForm::VariantType) => {
            selected_union_members(&graph.nodes[position].node_id, owners, meter)
        }
        _ => Ok(None),
    }
}

/// Selected model cases have no union-type body node. Their payload keys come
/// from the selected document, in UTF-8 case-name order.
fn selected_union_members<'m>(
    type_id: &CheckedNodeId,
    owners: &'m ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<Vec<UnionMember<'m>>>, ValidationFailure> {
    let Some(owner) = owners.owner_by_key(type_id) else {
        return Ok(None);
    };
    if owner.form != DeclarationForm::VariantType {
        return Ok(None);
    }
    let Some(cases) = owner.package.variant_types.get(owner.node) else {
        return Ok(None);
    };
    if !cases.values().any(|case| case.payload.is_some()) {
        return Ok(None);
    }
    let mut budget = Budget::new(meter, owner.package.root, owner.package.bytes);
    budget.charge(units(cases.len()))?;
    let mut members = budget.vec(cases.len(), "union_members")?;
    for (name, case) in cases {
        let payload = if let Some(payload_type) = &case.payload {
            let Some(member_type) = owner.package.element_type_in(payload_type, &mut budget)?
            else {
                return Ok(None);
            };
            // A clock holds no data value and has no type node: the case is a
            // member of payload arity 0 in every data read (FR-322 "Clock
            // positions and payloads").
            if matches!(member_type, MemberType::Clock) {
                budget.vec(0, "union_payload")?
            } else {
                let id = member_type
                    .node_id_in(&owner.package.checked_package, &mut budget)?
                    .ok_or_else(|| {
                        ValidationFailure::refused(
                            CheckedPackageRefusalCode::InvalidSemanticGraph,
                            budget.row(),
                        )
                    })?;
                let mut payload = budget.vec(1, "union_payload")?;
                payload.push(id);
                payload
            }
        } else {
            Vec::new()
        };
        members.push(UnionMember { name, payload });
    }
    Ok(Some(members))
}

/// FSpec FR-440's `union_arms` constraint: the arguments past the scrutinee
/// are exactly one arm per member of the scrutinee's union, in member
/// declaration order, each a `binding` named by its member whose value is an
/// `aggregate` of a binder aggregate and the arm body; the binder aggregate
/// holds as many `reference`s to `value`/`parameter` nodes as the member's
/// payload arity, each binder's `semantic_type` the payload type at its
/// position; and every arm body has the application's `result_type`, or
/// conforms to it when that is a record value type (FR-347).
fn union_arms_hold(
    application: Application<'_>,
    scrutinee: usize,
    arms_from: usize,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
    structural: &mut StructuralTypes,
) -> Result<bool, ValidationFailure> {
    let Graph {
        nodes,
        kinds,
        index,
        ..
    } = *graph;
    let arguments = admitted_arguments(application, graph).unwrap_or_default();
    let type_id = arguments
        .get(scrutinee)
        .and_then(|argument| operand_type_node_typed(argument, nodes, kinds, index));
    let Some(type_id) = type_id else {
        return Ok(false);
    };
    let Some(members) = union_type(
        type_id,
        graph,
        owners,
        meter,
        structural,
        &OperationPath::Read(
            super::stage_storage::Path::root()
                .key("semantic_graph")
                .key("nodes")
                .index(application.position)
                .key("body")
                .key("operation"),
        ),
    )?
    else {
        return Ok(false);
    };
    let result_type = graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
        .and_then(|term| match term {
            CheckedTerm::Application { result_type, .. } => Some(result_type),
            _ => None,
        });
    let arms = arguments.get(arms_from..).unwrap_or_default();
    if arms.len() != members.len() {
        return Ok(false);
    }
    for (member, arm) in members.iter().zip(arms) {
        let CheckedTerm::Binding { name, value, .. } = arm else {
            return Ok(false);
        };
        if name.as_ref() != member.name {
            return Ok(false);
        }
        let CheckedTerm::Aggregate { members: parts, .. } = value.as_ref() else {
            return Ok(false);
        };
        let [binders, body] = parts.as_slice() else {
            return Ok(false);
        };
        let mut binders_hold = match binders {
            CheckedTerm::Aggregate {
                members: binders, ..
            } => Some(binders.as_slice()).filter(|binders| binders.len() == member.payload.len()),
            _ => None,
        }
        .is_some();
        if binders_hold {
            if let CheckedTerm::Aggregate {
                members: binders, ..
            } = binders
            {
                for (binder, payload) in binders.iter().zip(&member.payload) {
                    if !binder_matches_payload(binder, payload, graph, meter)? {
                        binders_hold = false;
                        break;
                    }
                }
            }
        }
        // Implements: FR-347. an arm body conforms to a record `result_type`; a binder is
        // bound to the payload type and stays exact.
        let Some(result) = result_type else {
            return Ok(false);
        };
        if !binders_hold
            || !admits_at_result(
                result,
                operand_type_node_typed(body, nodes, kinds, index),
                graph,
                owners,
                meter,
            )?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether the rebuilt key `held` is the key `expected`, compared through the
/// meter: both may nest as deep as their operand chains.
fn same_key(
    held: Option<&CheckedNodeId>,
    expected: &CheckedNodeId,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    match held {
        Some(held) => Ok(meter.compare_ids(held, expected)? == std::cmp::Ordering::Equal),
        None => Ok(false),
    }
}

fn binder_matches_payload(
    binder: &CheckedTerm,
    payload: &CheckedNodeId,
    graph: &Graph<'_>,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    let Some(position) =
        referenced_type(binder).and_then(|target| graph.index.get(target).copied())
    else {
        return Ok(false);
    };
    if graph.kinds[position] != CheckedNodeKind::Value(ValueForm::Parameter) {
        return Ok(false);
    }
    let expected = graph.structural_id(payload).unwrap_or(payload);
    same_key(
        graph.structural_id(&graph.nodes[position].semantic_type),
        expected,
        meter,
    )
}

/// Whether a node of this kind is a type node: a `scalar_type`,
/// `composite_type` or `bounded_domain`.
fn is_type_node(kind: CheckedNodeKind) -> bool {
    // Implements: FR-347. a model record value type is a type a union payload may name.
    kind == CheckedNodeKind::Model(ModelForm::RecordValueType)
        || matches!(
            kind.tag(),
            CheckedNodeTag::ScalarType
                | CheckedNodeTag::CompositeType
                | CheckedNodeTag::BoundedDomain
        )
}

/// Merged FSpec FR-440 join 1, the first check of a node's joins at the
/// operation step: a `case` application stands only at the body root of an
/// `expression`/`case` node. An `expression` node whose form contradicts its root
/// application's operator class (an `expression`/`case` node whose body is no
/// `case` application, an `expression` node of another form whose body root is
/// one) is `invalid_semantic_graph` at the node's `body`; a `case` application
/// as the body root of a node that is no `expression` node is
/// `ill_typed`/`operator-ineligible` at the node. A `case` nested in another term
/// was refused ahead of every identity check, with every other nested
/// application (`flat_wire`).
fn case_placement_defect(
    position: usize,
    graph: &Graph<'_>,
    meter: &mut WorkMeter,
) -> Option<ValidationFailure> {
    let node = &graph.nodes[position];
    let kind = graph.kinds[position];
    let root_is_case = matches!(
        graph.terms.get(position).and_then(Option::as_ref),
        Some(CheckedTerm::Application {
            operator: ApplicationOperator::Case,
            ..
        })
    );
    let is_case_node = kind == CheckedNodeKind::Expression(ExpressionForm::Case);
    let application = Application { node, position };
    let at = application.read_node();
    let mut refuse = |code, path, cause| {
        let mut refusal = super::stage_storage::Refusal::new(code, path).at_node(&node.node_id);
        if let Some(cause) = cause {
            refusal = refusal.because(cause);
        }
        Some(super::stage_storage::refuse(
            meter,
            &super::stage_storage::Site::new(
                super::PackageReadStage::Graph,
                position,
                super::graph_storage::node_form(&node.node_tag),
                path,
            ),
            refusal,
        ))
    };
    match (is_case_node, root_is_case) {
        (true, true) | (false, false) => None,
        (true, false) => refuse(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            at.key("body"),
            None,
        ),
        (false, true) if kind.tag() == CheckedNodeTag::Expression => refuse(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            at.key("body"),
            None,
        ),
        (false, true) => refuse(
            CheckedPackageRefusalCode::IllTyped,
            at,
            Some(CheckedPackageRefusalCause::OperatorIneligible),
        ),
    }
}

/// FSpec FR-440's reader joins 1 and 2, checked at the operation step in
/// structural node-id order: a union type holds no member name twice
/// (`invalid_package`/`duplicate-member`) and every payload reference names a
/// type node (`ill_typed`/`operator-ineligible`); a union value's
/// `semantic_type` is a structural or selected model union type node; its
/// binding names a member of it, and
/// its payload terms are that member's payload in count and in type, a record
/// payload type also admitting a conforming record (FR-347)
/// (`ill_typed`/`type-mismatch`). Each is located at the node. A body that is
/// not its form's closed shape was refused by the structural stage.
fn union_defect(
    position: usize,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let Graph {
        nodes,
        kinds,
        index,
        ..
    } = *graph;
    let node = &nodes[position];
    let refuse = |code, cause| {
        Some(ValidationFailure::refused_at(
            code,
            node_pointer(position),
            Some(cause),
            node.node_id.clone(),
        ))
    };
    let kind = kinds[position];
    if kind == CheckedNodeKind::CompositeType(CompositeTypeForm::Union) {
        let Some(term) = graph.terms.get(position).and_then(Option::as_ref) else {
            return Ok(None);
        };
        let Some(members) = typed_union_type_body(term, meter)? else {
            return Ok(None);
        };
        let mut names = meter.vec(members.len())?;
        names.extend(members.iter().map(|member| member.name));
        names.sort_unstable();
        if names.windows(2).any(|pair| pair[0] == pair[1]) {
            return Ok(refuse(
                CheckedPackageRefusalCode::InvalidPackage,
                CheckedPackageRefusalCause::DuplicateMember,
            ));
        }
        let payload_is_type = members
            .iter()
            .flat_map(|member| &member.payload)
            .all(|target| {
                index
                    .get(target)
                    .is_none_or(|&target| is_type_node(kinds[target]))
            });
        return Ok((!payload_is_type).then(|| {
            ValidationFailure::refused_at(
                CheckedPackageRefusalCode::IllTyped,
                node_pointer(position),
                Some(CheckedPackageRefusalCause::OperatorIneligible),
                node.node_id.clone(),
            )
        }));
    }
    if kind == CheckedNodeKind::Value(ValueForm::UnionValue) {
        let Some((name, payload)) = graph
            .terms
            .get(position)
            .and_then(Option::as_ref)
            .and_then(typed_union_value_body)
        else {
            return Ok(None);
        };
        // A `semantic_type` that is no node of the graph is the generic edge
        // resolution's refusal, later.
        let Some(&declared) = index.get(&node.semantic_type) else {
            return Ok(None);
        };
        let mismatch = || {
            refuse(
                CheckedPackageRefusalCode::IllTyped,
                CheckedPackageRefusalCause::TypeMismatch,
            )
        };
        let members = match kinds[declared] {
            CheckedNodeKind::CompositeType(CompositeTypeForm::Union) => {
                match graph.terms.get(declared).and_then(Option::as_ref) {
                    Some(term) => typed_union_type_body(term, meter)?,
                    None => None,
                }
            }
            CheckedNodeKind::Model(ModelForm::VariantType) => {
                selected_union_members(&node.semantic_type, owners, meter)?
            }
            _ => None,
        };
        let Some(members) = members else {
            if kinds[declared] == CheckedNodeKind::CompositeType(CompositeTypeForm::Union) {
                return Ok(None);
            }
            return Ok(mismatch());
        };
        let Some(member) = members.iter().find(|member| member.name == name) else {
            return Ok(mismatch());
        };
        if member.payload.len() != payload.len() {
            return Ok(mismatch());
        }
        // Implements: FR-347. a payload term conforms to a record payload type.
        for (term, expected) in payload.iter().zip(&member.payload) {
            // Leave an unresolved body reference to the graph reference join,
            // which reports the missing target at that reference's path.
            if matches!(term, CheckedTerm::Reference { target } if !index.contains_key(target)) {
                return Ok(None);
            }
            if !conforms_to_type(
                expected,
                operand_type_node_typed(term, nodes, kinds, index),
                graph,
                owners,
                meter,
            )? {
                return Ok(mismatch());
            }
        }
    }
    Ok(None)
}

/// FR-347/TC-448: each data term in a tuple value conforms to the declared
/// type at the same data-position ordinal. Clock positions in selected model
/// tuples are metadata and have no corresponding tuple-value term.
fn tuple_value_defect(
    position: usize,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let Graph {
        nodes,
        kinds,
        index,
        ..
    } = *graph;
    let node = &nodes[position];
    if kinds[position] != CheckedNodeKind::Value(ValueForm::TupleValue) {
        return Ok(None);
    }
    let Some(values) = graph
        .terms
        .get(position)
        .and_then(Option::as_ref)
        .and_then(typed_aggregate)
    else {
        return Ok(None);
    };
    // An unresolved semantic_type edge is reported by the graph reference
    // join. Other non-tuple types are handled by the node-form/type checks.
    let Some(&declared) = index.get(&node.semantic_type) else {
        return Ok(None);
    };
    let mismatch = || {
        Some(ValidationFailure::refused_at(
            CheckedPackageRefusalCode::IllTyped,
            node_pointer(position),
            Some(CheckedPackageRefusalCause::TypeMismatch),
            node.node_id.clone(),
        ))
    };

    match kinds[declared] {
        CheckedNodeKind::CompositeType(CompositeTypeForm::Tuple) => {
            let Some(type_term) = graph.terms.get(declared).and_then(Option::as_ref) else {
                return Ok(None);
            };
            let Some(expected) = typed_aggregate(type_term) else {
                return Ok(None);
            };
            if values.len() != expected.len() {
                return Ok(mismatch());
            }
            for (value, expected) in values.iter().zip(expected) {
                let Some(expected) = typed_reference(expected) else {
                    return Ok(None);
                };
                if matches!(value, CheckedTerm::Reference { target } if !index.contains_key(target))
                {
                    return Ok(None);
                }
                if !conforms_to_type(
                    expected,
                    operand_type_node_typed(value, nodes, kinds, index),
                    graph,
                    owners,
                    meter,
                )? {
                    return Ok(mismatch());
                }
            }
        }
        CheckedNodeKind::Model(ModelForm::TupleValueType) => {
            let owner = match owners.recover(&nodes[declared]) {
                Ok(owner) => owner,
                Err(_) => return Ok(None),
            };
            let Some(positions) = owner.package.tuple_types.get(owner.node) else {
                return Ok(None);
            };
            let mut value = values.iter();
            let mut data_positions = 0;
            for position_ref in positions {
                let Some(member_type) = owner.package.element_type(position_ref) else {
                    return Ok(None);
                };
                if member_type == MemberType::Clock {
                    continue;
                }
                data_positions += 1;
                let Some(value_term) = value.next() else {
                    return Ok(mismatch());
                };
                if matches!(value_term, CheckedTerm::Reference { target } if !index.contains_key(target))
                {
                    return Ok(None);
                }
                let actual = operand_type_node_typed(value_term, nodes, kinds, index);
                let conforms = if let MemberType::Record(expected) = &member_type {
                    let expected_name = match expected.path.last() {
                        Some(CheckedNodePathSegment::Name(name)) => name.as_ref(),
                        _ => return Ok(None),
                    };
                    let Some(actual) = actual.and_then(|actual| index.get(actual).copied()) else {
                        return Ok(mismatch());
                    };
                    if kinds[actual] != CheckedNodeKind::Model(ModelForm::RecordValueType) {
                        false
                    } else {
                        let Ok(actual_owner) = owners.recover(&nodes[actual]) else {
                            return Ok(mismatch());
                        };
                        if !std::ptr::eq(actual_owner.package, owner.package) {
                            false
                        } else {
                            let mut budget =
                                Budget::new(meter, owner.package.root, owner.package.bytes);
                            owner.package.conforms_to(
                                actual_owner.node,
                                expected_name,
                                &mut budget,
                            )?
                        }
                    }
                } else {
                    let expected = member_type.node_id_in(
                        &owner.package.checked_package,
                        &mut Budget::new(meter, owner.package.root, owner.package.bytes),
                    )?;
                    let Some(expected) = expected else {
                        return Ok(None);
                    };
                    conforms_to_type(&expected, actual, graph, owners, meter)?
                };
                if !conforms {
                    return Ok(mismatch());
                }
            }
            if data_positions != values.len() || value.next().is_some() {
                return Ok(mismatch());
            }
        }
        _ => return Ok(None),
    }
    Ok(None)
}

/// Implements: FR-347. whether the type node `actual` is the type node keyed `expected`
/// or, when `expected` is a selected record value type, a recovered
/// `model`/`record_value_type` node of the same selected document with a
/// chain of declared supertypes to it. Any other type is compared exactly.
///
/// The walk is [`DomainModel::conforms_to`](super::model_members::DomainModel),
/// charged to the selection that declares the expected record; an exact match
/// charges nothing.
fn conforms_to_type(
    expected: &CheckedNodeId,
    actual: Option<&CheckedNodeId>,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    let Some(actual) = actual else {
        return Ok(false);
    };
    let Some(actual_key) = graph.structural_id(actual) else {
        return Ok(false);
    };
    if meter.compare_ids(
        actual_key,
        graph.structural_id(expected).unwrap_or(expected),
    )? == std::cmp::Ordering::Equal
    {
        return Ok(true);
    }
    let Some(parameter) = owners.record_by_key(expected) else {
        return Ok(false);
    };
    let Some(&position) = graph.index.get(actual) else {
        return Ok(false);
    };
    if graph.kinds[position] != CheckedNodeKind::Model(ModelForm::RecordValueType) {
        return Ok(false);
    }
    let Ok(argument) = owners.recover(&graph.nodes[position]) else {
        return Ok(false);
    };
    if argument.form != DeclarationForm::RecordValueType
        || !std::ptr::eq(argument.package, parameter.package)
    {
        return Ok(false);
    }
    let mut budget = Budget::new(meter, parameter.package.root, parameter.package.bytes);
    parameter
        .package
        .conforms_to(argument.node, parameter.node, &mut budget)
}

/// Implements: FR-322 "Integer containment": the type node `expected`
/// integer-contains the type node `actual` exactly when `expected` is the
/// builtin `Integer` node and `actual` is a `bounded_domain`/`integer_range`
/// node, or both are `integer_range` nodes and `actual`'s bounds lie within
/// `expected`'s. Nothing else is contained: a rational, decimal, IEEE or
/// quantity type, a constructor over a contained element and `Integer` at an
/// `Int[..]` are not.
fn integer_contains(
    expected: &CheckedNodeId,
    actual: &CheckedNodeId,
    graph: &Graph<'_>,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    let (Some(&expected), Some(&actual)) = (graph.index.get(expected), graph.index.get(actual))
    else {
        return Ok(false);
    };
    let range = CheckedNodeKind::BoundedDomain(BoundedDomainForm::IntegerRange);
    let mut bounds = |position: usize| -> Result<Option<(Integer, Integer)>, ValidationFailure> {
        let Some((lower, upper)) = graph
            .terms
            .get(position)
            .and_then(Option::as_ref)
            .and_then(super::extension::integer_range_bounds)
        else {
            return Ok(None);
        };
        Ok(meter.exact_integer(lower)?.zip(meter.exact_integer(upper)?))
    };
    if graph.kinds.get(actual) != Some(&range) {
        return Ok(false);
    }
    Ok(match graph.kinds.get(expected) {
        Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Integer)) => true,
        Some(kind) if *kind == range => match (bounds(expected)?, bounds(actual)?) {
            (Some((expected_lower, expected_upper)), Some((lower, upper))) => {
                expected_lower <= lower && upper <= expected_upper
            }
            _ => false,
        },
        _ => false,
    })
}

/// Implements: FR-322 "Integer containment": a result position admits the
/// term's type node `actual` at `expected` when it is `expected`, conforms to
/// the record `expected` ([`conforms_to_type`]) or `expected` integer-contains
/// it. Call arguments, union payloads, tuple positions and slots do not use
/// this: they keep [`conforms_to_type`] alone.
fn admits_at_result(
    expected: &CheckedNodeId,
    actual: Option<&CheckedNodeId>,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    if conforms_to_type(expected, actual, graph, owners, meter)? {
        return Ok(true);
    }
    match actual {
        Some(actual) => integer_contains(expected, actual, graph, meter),
        None => Ok(false),
    }
}

/// Implements: FR-322 "Integer containment" ("The `if` check"): a
/// `filament.op.control.if` application's two branches and a
/// `filament.op.control.let` application's body are admitted at the
/// application's `result_type` ([`admits_at_result`]); any other is
/// `ill_typed`/`operator-ineligible` at the application. A term whose type
/// node does not resolve takes no check. The `let` binder link and binder
/// check of FR-322 are made first ([`check_let_binder`]).
#[ix_trace_rs::string_edge]
fn check_control_result(
    application: Application<'_>,
    operation: &OperationWire,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    binder_reads: Option<&BinderReads<'_>>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let branches = match operation.identity.as_ref() {
        "filament.op.control.if" => 1..3,
        "filament.op.control.let" => 1..2,
        _ => return Ok(None),
    };
    let Graph {
        nodes,
        kinds,
        index,
        ..
    } = *graph;
    let Some(CheckedTerm::Application {
        arguments,
        result_type,
        ..
    }) = graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
    else {
        return Ok(None);
    };
    let refuse = || {
        application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            node_pointer(application.position),
            CheckedPackageRefusalCause::OperatorIneligible,
        )
    };
    if operation.identity.as_ref() == "filament.op.control.let" {
        if let Some(failure) =
            check_let_binder(application, arguments, graph, owners, binder_reads, meter)?
        {
            return Ok(Some(failure));
        }
    }
    for branch in arguments.get(branches).unwrap_or_default() {
        let Some(actual) = operand_type_node_typed(branch, nodes, kinds, index) else {
            continue;
        };
        if !admits_at_result(result_type, Some(actual), graph, owners, meter)? {
            return Ok(Some(refuse()));
        }
    }
    Ok(None)
}

/// The `(name, level)` a `value`/`parameter` node at `position` declares.
fn parameter_name_level<'g>(position: usize, graph: &Graph<'g>) -> Option<(&'g str, &'g str)> {
    let Some(CheckedTerm::Aggregate { members, .. }) =
        graph.terms.get(position).and_then(Option::as_ref)
    else {
        return None;
    };
    let (mut name, mut level) = (None, None);
    for member in members {
        let CheckedTerm::Binding {
            name: field, value, ..
        } = member
        else {
            continue;
        };
        let CheckedTerm::Literal { value, .. } = value.as_ref() else {
            continue;
        };
        match field.internal_kind() {
            super::TermBindingName::Name => name = value.as_str(),
            super::TermBindingName::Level => level = value.as_str(),
            _ => {}
        }
    }
    Some((name?, level?))
}

/// Implements: FR-322 "The binder link" and "The `let` binder check": the
/// binding term of a `filament.op.control.let` application carries `binder`,
/// a `value`/`parameter` node of the binding's name that is among the
/// application's `dependencies`; no read of the body names another node of
/// the binder's name and level; and the binder's `semantic_type` admits the
/// bound value's type ([`admits_at_result`]), whether or not the body reads
/// the binder. Never matches a binder by name.
#[ix_trace_rs::string_edge]
fn check_let_binder(
    application: Application<'_>,
    arguments: &[CheckedTerm],
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    binder_reads: Option<&BinderReads<'_>>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let Some(CheckedTerm::Binding {
        name,
        binder,
        value,
    }) = arguments.first()
    else {
        return Ok(None);
    };
    let invalid = |path, meter: &mut WorkMeter| {
        application.refuse_read(
            CheckedPackageRefusalCode::InvalidPackage,
            path,
            CheckedPackageRefusalCause::InvalidValue,
            meter,
        )
    };
    let Some(binder) = binder else {
        return Ok(Some(invalid(
            application
                .read_node()
                .key("body")
                .key("arguments")
                .index(0),
            meter,
        )));
    };
    let at_binder = || {
        application
            .read_node()
            .key("body")
            .key("arguments")
            .index(0)
            .key("binder")
    };
    let Some(position) = graph.index.get(binder).copied() else {
        return Ok(Some(invalid(at_binder(), meter)));
    };
    work_at_path(meter, &application.read_node().key("node_id"), 1)?;
    let mut listed = false;
    for dependency in &application.node.dependencies {
        work_at_path(meter, &application.read_node().key("node_id"), 1)?;
        if graph.index.get(dependency).copied() == Some(position) {
            listed = true;
            break;
        }
    }
    let declared = (graph.kinds.get(position)
        == Some(&CheckedNodeKind::Value(ValueForm::Parameter)))
    .then(|| parameter_name_level(position, graph))
    .flatten();
    let Some(_) = declared.filter(|(declared_name, _)| listed && *declared_name == name.as_ref())
    else {
        return Ok(Some(invalid(at_binder(), meter)));
    };
    let local_reads;
    let reads = match binder_reads {
        Some(reads) => reads,
        None => {
            local_reads = BinderReads::new(graph, meter)?;
            &local_reads
        }
    };
    if let Some(failure) = reads.wrong_read(application.position, position, graph, meter)? {
        return Ok(Some(failure));
    }
    // The binder check proper.
    let Some(bound) = operand_type_node_typed(value, graph.nodes, graph.kinds, graph.index) else {
        return Ok(None);
    };
    if admits_at_result(
        &graph.nodes[position].semantic_type,
        Some(bound),
        graph,
        owners,
        meter,
    )? {
        return Ok(None);
    }
    Ok(Some(application.refuse_read(
        CheckedPackageRefusalCode::IllTyped,
        application.read_node(),
        CheckedPackageRefusalCause::OperatorIneligible,
        meter,
    )))
}

/// Implements: FR-347 "Result positions": the root of a `function` or `expression` node
/// has the node's `semantic_type`, or conforms to it when that is a record
/// value type; else `ill_typed`/`type-mismatch` at the node. The root of a
/// `function` node is the node its body binding `body` references; an
/// application body is its own root. A node whose body names no root takes
/// no check.
fn body_root_defect(
    position: usize,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let Graph {
        nodes,
        kinds,
        index,
        ..
    } = *graph;
    let node = &nodes[position];
    let tag = kinds[position].tag();
    if !matches!(tag, CheckedNodeTag::Function | CheckedNodeTag::Expression) {
        return Ok(None);
    }
    let root_type = match graph.terms.get(position).and_then(Option::as_ref) {
        Some(CheckedTerm::Application { result_type, .. }) => Some(result_type),
        Some(CheckedTerm::Aggregate { members, .. }) if tag == CheckedNodeTag::Function => members
            .iter()
            .find_map(|member| match member {
                CheckedTerm::Binding { name, value, .. }
                    if name.internal_kind() == super::TermBindingName::Body =>
                {
                    Some(value.as_ref())
                }
                _ => None,
            })
            .and_then(|root| operand_type_node_typed(root, nodes, kinds, index)),
        _ => None,
    };
    let Some(root_type) = root_type else {
        return Ok(None);
    };
    if admits_at_result(&node.semantic_type, Some(root_type), graph, owners, meter)? {
        return Ok(None);
    }
    Ok(Some(ValidationFailure::refused_at(
        CheckedPackageRefusalCode::IllTyped,
        node_pointer(position),
        Some(CheckedPackageRefusalCause::TypeMismatch),
        node.node_id.clone(),
    )))
}

/// Implements: FR-347 "Function-call arguments": the arguments after a `reference`
/// callee are as many as the callee function node's body binding
/// `parameters` lists, and each is its parameter's type or conforms to it.
/// A callee without the binding takes no check; a binding that is present
/// and malformed is refused at the callee argument.
fn check_function_call(
    application: Application<'_>,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let Graph {
        nodes,
        kinds,
        index,
        ..
    } = *graph;
    let ineligible = |path: JsonPointer| {
        Ok(Some(application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            path,
            CheckedPackageRefusalCause::OperatorIneligible,
        )))
    };
    let argument_at = |position: usize| application.body(&["arguments"]).index(position);
    let arguments = admitted_arguments(application, graph).unwrap_or_default();
    let Some(callee) = arguments.first().and_then(referenced_type) else {
        return Ok(None);
    };
    let Some(&callee) = index.get(callee) else {
        return Ok(None);
    };
    if kinds[callee].tag() != CheckedNodeTag::Function {
        return Ok(None);
    }
    let Some(CheckedTerm::Aggregate { members, .. }) =
        graph.terms.get(callee).and_then(Option::as_ref)
    else {
        return Ok(None);
    };
    let Some(present) = members
        .iter()
        .position(|member| matches!(member, CheckedTerm::Binding { name, .. } if name.internal_kind() == super::TermBindingName::Parameters))
    else {
        return Ok(None);
    };
    // Borrowed from the graph and walked in place: no owned parameter-type
    // list is built, so this check requests no heap storage.
    let entries: Option<&[CheckedTerm]> = (present == 0)
        .then(|| match &members[present] {
            CheckedTerm::Binding { value, .. } => Some(value.as_ref()),
            _ => None,
        })
        .flatten()
        .and_then(|term| match term {
            CheckedTerm::Aggregate { members, .. } => Some(members.as_slice()),
            _ => None,
        });
    let parameter_type = |entry: &CheckedTerm| -> Option<&CheckedNodeId> {
        let position = *index.get(referenced_type(entry)?)?;
        (kinds[position] == CheckedNodeKind::Value(ValueForm::Parameter))
            .then(|| &nodes[position].semantic_type)
    };
    let Some(entries) =
        entries.filter(|entries| entries.iter().all(|entry| parameter_type(entry).is_some()))
    else {
        return ineligible(argument_at(0));
    };
    if arguments.len().saturating_sub(1) != entries.len() {
        return ineligible(application.body(&["arguments"]));
    }
    for (offset, entry) in entries.iter().enumerate() {
        let Some(expected) = parameter_type(entry) else {
            return ineligible(argument_at(0));
        };
        let position = offset.saturating_add(1);
        if !conforms_to_type(
            expected,
            operand_type_node_typed(&arguments[position], nodes, kinds, index),
            graph,
            owners,
            meter,
        )? {
            return ineligible(argument_at(position));
        }
    }
    Ok(None)
}

/// FR-322 "Reaches over a field": the `reference_edge` constraint of
/// `filament.op.model.reaches_field` holds exactly when, in order, operand 0 is
/// `Reference<D>` for the member's declaring node `D`; the member resolves
/// on `D` to a field owned by object type `T`; the field's type is
/// `Reference<T>`, `Option<Reference<T>>` or a bounded
/// `Sequence<Reference<T>>`; and operand 1 is a `Reference<B>` whose object
/// type `B` is `T` or a declared subtype of `T`. An operand whose type cannot be resolved cannot
/// be shown to satisfy the edge and is refused.
fn check_reference_edge(
    application: Application<'_>,
    operation: &OperationWire,
    operands: [usize; 2],
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let [source, target] = operands;
    let member_at = |member: &str| application.body(&["operation", "member", member]);
    let argument_at = |position: usize| application.body(&["arguments"]).index(position);
    let ineligible = |path: JsonPointer| {
        Ok(Some(model_refusal(
            application,
            path,
            ModelRefusal::ineligible(),
        )))
    };
    let arguments = admitted_arguments(application, graph).unwrap_or_default();
    let reference_operand = |position: usize| {
        let type_id = operand_type_node_typed(
            arguments.get(position)?,
            graph.nodes,
            graph.kinds,
            graph.index,
        )?;
        reference_target(type_id, graph)
    };
    let declaring = member_declaration(operation)
        .and_then(|declaration| graph.index.get(declaration).copied())
        .map(|position| (&graph.nodes[position], graph.kinds[position].tag()));
    let Some((declaring, tag)) = declaring else {
        return ineligible(member_at("declaration"));
    };
    if !owners.is_model_declaration_node(declaring, tag) {
        return ineligible(member_at("declaration"));
    }
    if reference_operand(source) != Some(&declaring.node_id) {
        return ineligible(argument_at(source));
    }
    let owner = match owners.recover(declaring) {
        Ok(owner) => owner,
        Err(refusal) => {
            return Ok(Some(model_refusal(
                application,
                member_at("declaration"),
                refusal,
            )));
        }
    };
    if owner.object_type().is_none() {
        return ineligible(member_at("name"));
    }
    let name = operation
        .member_node()
        .and_then(|member| member.get("name"))
        .and_then(super::TermNode::as_str)
        .unwrap_or("");
    let resolved = {
        let mut budget = Budget::new(meter, owner.package.root, owner.package.bytes);
        match owner
            .package
            .resolve(owner.node, MemberKind::Field, name, &mut budget)
        {
            Ok(resolved) => resolved,
            Err(ModelFailure::Refused(refusal)) => {
                return Ok(Some(model_refusal(application, member_at("name"), refusal)));
            }
            Err(ModelFailure::Limit(failure)) => return Err(failure),
        }
    };
    let Resolved::Field(field) = resolved else {
        return ineligible(member_at("name"));
    };
    // `T`: the object type that declares the resolved field.
    let Some(edge_owner) = owner
        .package
        .object_types
        .iter()
        .find(|(_, declared)| declared.fields.iter().any(|f| f.identity == field.identity))
        .map(|(node, _)| node.as_ref())
    else {
        return ineligible(member_at("name"));
    };
    let Some(edge_form) = owner.package.end_declaration_form(edge_owner) else {
        return ineligible(member_at("name"));
    };
    let Some(edge_id) = owners.declaration_id(&owner.package.identity, edge_owner, edge_form)
    else {
        return ineligible(member_at("name"));
    };
    let edge = MemberType::Reference(edge_id.clone());
    let is_edge = match owner.package.field_type_charged(
        field.declaration,
        &mut super::model_members::Budget::new(meter, owner.package.root, owner.package.bytes),
        "member_type",
    )? {
        Some(MemberType::Option(inner)) => *inner == edge,
        Some(MemberType::Collection {
            kind: CollectionKind::Sequence,
            element,
            bounds: Some(_),
        }) => *element == edge,
        Some(reference) => reference == edge,
        None => false,
    };
    if !is_edge {
        return ineligible(member_at("name"));
    }
    let Some(end) = reference_operand(target) else {
        return ineligible(argument_at(target));
    };
    let Some(end_position) = graph.index.get(end).copied() else {
        return ineligible(argument_at(target));
    };
    let end_node = &graph.nodes[end_position];
    if !owners.is_model_declaration_node(end_node, graph.kinds[end_position].tag()) {
        return ineligible(argument_at(target));
    }
    let end_owner = match owners.recover(end_node) {
        Ok(end_owner) => end_owner,
        Err(refusal) => {
            return Ok(Some(model_refusal(
                application,
                argument_at(target),
                refusal,
            )));
        }
    };
    if !std::ptr::eq(end_owner.package, owner.package) || end_owner.object_type().is_none() {
        return ineligible(argument_at(target));
    }
    let mut budget = Budget::new(meter, owner.package.root, owner.package.bytes);
    if owner
        .package
        .conforms_to(end_owner.node, edge_owner, &mut budget)?
    {
        // The population link is the last check of the member. It is read
        // against the field owner `T`, not the member's `declaration`.
        if operation
            .member_node()
            .and_then(|member| member.get("population"))
            .is_none()
        {
            return Ok(None);
        }
        Ok(check_linked_population(
            application,
            operation,
            graph,
            edge_id,
        ))
    } else {
        ineligible(argument_at(target))
    }
}

/// The admitted member's declaring identity, including a typed fairness target.
fn member_declaration(operation: &OperationWire) -> Option<&CheckedNodeId> {
    if operation.member_kind_class() == Some(Some(OperationMemberKind::Fairness)) {
        operation.member_ids.target_declaration.as_ref()
    } else {
        operation.member_key("declaration")
    }
}

/// A selected tuple's positions live in its document, not in the declaration
/// node body. Validate the named tuple and ordinal against that document before
/// accepting the application result type.
fn check_tuple_position(
    application: Application<'_>,
    operation: &OperationWire,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    // The published TW-18..20 wire cases locate tuple-project failures at
    // the application node as a whole.
    let member_at = || node_pointer(application.position);
    let ineligible = || {
        Ok(Some(application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            member_at(),
            CheckedPackageRefusalCause::OperatorIneligible,
        )))
    };
    let Some(member) = operation.member_node() else {
        return ineligible();
    };
    let Some(arguments) = admitted_arguments(application, graph) else {
        return ineligible();
    };
    let operand_type = arguments.first().and_then(|argument| {
        operand_type_node_typed(argument, graph.nodes, graph.kinds, graph.index)
    });
    let declaring = member_declaration(operation).and_then(|id| graph.index.get(id).copied());
    let is_selected_tuple = |position: usize| {
        graph.kinds[position] == CheckedNodeKind::Model(ModelForm::TupleValueType)
    };
    let selected_operand = operand_type
        .as_ref()
        .and_then(|id| graph.index.get(id).copied())
        .is_some_and(is_selected_tuple);
    let selected_declaration = declaring.is_some_and(is_selected_tuple);
    if !selected_operand && !selected_declaration {
        return Ok(None);
    }
    let Some(declaring) = declaring.filter(|position| is_selected_tuple(*position)) else {
        return ineligible();
    };
    let declaration = &graph.nodes[declaring];
    let owner = match owners.recover(declaration) {
        Ok(owner) => owner,
        Err(_) => return ineligible(),
    };
    let Some(positions) = owner.package.tuple_types.get(owner.node) else {
        return ineligible();
    };
    let Some(ordinal) = member.get("position").and_then(|position| {
        position
            .as_u64()
            .or_else(|| position.as_str()?.parse::<u64>().ok())
    }) else {
        return ineligible();
    };
    let Some(position_ref) = usize::try_from(ordinal)
        .ok()
        .and_then(|ordinal| positions.get(ordinal))
    else {
        return ineligible();
    };
    if owner.package.duration_unit_absent(
        position_ref,
        &mut Budget::new(meter, owner.package.root, owner.package.bytes),
    )? {
        return Ok(Some(application.refuse(
            CheckedPackageRefusalCode::MissingDeclaration,
            member_at(),
            CheckedPackageRefusalCause::MissingName,
        )));
    }
    let Some(position_type) = owner.package.element_type_in(
        position_ref,
        &mut super::model_members::Budget::new(meter, owner.package.root, owner.package.bytes),
    )?
    else {
        return ineligible();
    };
    if operand_type != Some(&declaration.node_id) {
        return ineligible();
    }
    // A clock position is read only as the clock operand of an atomic clock
    // constraint, never projected into a value position (FR-322 "Clock
    // positions and payloads").
    if matches!(position_type, MemberType::Clock) {
        return Ok(Some(application.refuse(
            CheckedPackageRefusalCode::InvalidTimedModel,
            member_at(),
            CheckedPackageRefusalCause::ClockReadOutsideConstraint,
        )));
    }
    let mut budget = Budget::new(meter, owner.package.root, owner.package.bytes);
    budget.charge(1)?;
    let Some(expected_type) = position_type.node_id_in(
        &application.node.node_id.package,
        &mut Budget::new(meter, owner.package.root, owner.package.bytes),
    )?
    else {
        return Ok(Some(ValidationFailure::refused(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            node_pointer(application.position),
        )));
    };
    let result_type = graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
        .and_then(|term| match term {
            CheckedTerm::Application { result_type, .. } => Some(result_type),
            _ => None,
        });
    if !same_key(
        result_type.and_then(|id| graph.structural_id(id)),
        &expected_type,
        meter,
    )? {
        return ineligible();
    }
    Ok(None)
}

/// FSpec FR-322 "Delivery shape": `filament.op.step_identity.project` reads a
/// component of a `delivery` value. Operand 0 is typed by the `delivery`
/// identity type node and the member names `message` or `index`; the result is
/// the `message` identity type node or the `scalar_type`/`integer` node
/// respectively. Any other operand type, member name or result type refuses
/// `ill_typed`/`operator-ineligible` at the application.
#[implements("FR-322-AC-482")]
fn check_step_identity_project(
    application: Application<'_>,
    operation: &OperationWire,
    graph: &Graph<'_>,
) -> Option<ValidationFailure> {
    let ineligible = || {
        Some(application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            node_pointer(application.position),
            CheckedPackageRefusalCause::OperatorIneligible,
        ))
    };
    let identity_kind = |id: &CheckedNodeId| {
        let position = *graph.index.get(id)?;
        match (
            graph.kinds.get(position)?,
            graph.terms.get(position)?.as_ref()?,
        ) {
            (
                CheckedNodeKind::Protocol(ProtocolForm::StepIdentityType),
                CheckedTerm::StepIdentityType { kind },
            ) => Some(*kind),
            _ => None,
        }
    };
    let Some(arguments) = admitted_arguments(application, graph) else {
        return ineligible();
    };
    let operand_kind = match arguments {
        [argument] => operand_type_node_typed(argument, graph.nodes, graph.kinds, graph.index)
            .and_then(identity_kind),
        _ => None,
    };
    if operand_kind != Some(super::StepIdentityKind::Delivery) {
        return ineligible();
    }
    let result_type = match graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
    {
        Some(CheckedTerm::Application { result_type, .. }) => result_type,
        _ => return ineligible(),
    };
    let result_is = match operation
        .member_node()
        .and_then(|member| member.get("name"))
        .and_then(super::TermNode::as_str)
    {
        Some("message") => identity_kind(result_type) == Some(super::StepIdentityKind::Message),
        Some("index") => graph.index.get(result_type).is_some_and(|position| {
            graph.kinds.get(*position)
                == Some(&CheckedNodeKind::ScalarType(ScalarTypeForm::Integer))
        }),
        _ => false,
    };
    if result_is {
        None
    } else {
        ineligible()
    }
}

/// The selected relationship end of a `navigate` or `reaches` application.
fn check_relationship_member(
    application: Application<'_>,
    operation: &OperationWire,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let member_at = |member: &str| application.body(&["operation", "member", member]);
    let argument_at = |position: usize| application.body(&["arguments"]).index(position);
    let refuse = |path: JsonPointer, refusal: ModelRefusal| {
        Ok(Some(model_refusal(application, path, refusal)))
    };
    let ineligible = |path: JsonPointer| refuse(path, ModelRefusal::ineligible());
    let Some(declaring) = member_declaration(operation).and_then(|id| graph.index.get(id).copied())
    else {
        return refuse(member_at("declaration"), ModelRefusal::unselected());
    };
    let node = &graph.nodes[declaring];
    if super::source_object::is_source_population(node, graph.kinds[declaring]) {
        return ineligible(member_at("declaration"));
    }
    if !owners.is_model_declaration_node(node, graph.kinds[declaring].tag()) {
        return refuse(member_at("declaration"), ModelRefusal::unselected());
    }
    let owner = match owners.recover(node) {
        Ok(owner) => owner,
        Err(refusal) => return refuse(member_at("declaration"), refusal),
    };
    if owner.form != DeclarationForm::Relationship {
        return ineligible(member_at("declaration"));
    }
    let Some(relationship) = owner.package.relationships.get(owner.node) else {
        return refuse(member_at("declaration"), ModelRefusal::unselected());
    };
    let mut budget = Budget::new(meter, owner.package.root, owner.package.bytes);
    budget.charge(1)?;
    let name = operation
        .member_node()
        .and_then(|member| member.get("name"))
        .and_then(super::TermNode::as_str)
        .unwrap_or("");
    let selected = match relationship.select_ends(name) {
        Ok(selected) => selected,
        Err(EndSelectionError::MissingName) => {
            return refuse(member_at("name"), ModelRefusal::missing_name());
        }
        Err(EndSelectionError::Ambiguous) => {
            return refuse(member_at("name"), ModelRefusal::ambiguous());
        }
    };
    let SelectedEnds {
        receiver,
        destination,
        forward,
    } = selected;
    let arguments = admitted_arguments(application, graph).unwrap_or_default();
    let operand_owner = |position: usize| {
        let Some(argument) = arguments.get(position) else {
            return Ok(None);
        };
        let Some(type_id) =
            operand_type_node_typed(argument, graph.nodes, graph.kinds, graph.index)
        else {
            return Ok(None);
        };
        let Some(target) = reference_target(type_id, graph) else {
            return Ok(None);
        };
        let Some(&at) = graph.index.get(target) else {
            return Ok(None);
        };
        let node = &graph.nodes[at];
        if !owners.is_model_declaration_node(node, graph.kinds[at].tag()) {
            return Ok(None);
        }
        owners.recover(node).map(Some)
    };
    let actual_receiver = match operand_owner(0) {
        Ok(Some(owner)) => owner,
        Ok(None) => return ineligible(argument_at(0)),
        Err(refusal) => return refuse(argument_at(0), refusal),
    };
    if !std::ptr::eq(actual_receiver.package, owner.package)
        || actual_receiver.object_type().is_none()
        || !owner
            .package
            .conforms_to(actual_receiver.node, &receiver.type_ref, &mut budget)?
    {
        return ineligible(argument_at(0));
    }
    let reaches = super::KnownOperation::from_wire(&operation.identity)
        == Some(super::KnownOperation::ModelReaches);
    if reaches {
        let actual_target = match operand_owner(1) {
            Ok(Some(owner)) => owner,
            Ok(None) => return ineligible(argument_at(1)),
            Err(refusal) => return refuse(argument_at(1), refusal),
        };
        if !std::ptr::eq(actual_target.package, owner.package)
            || actual_target.object_type().is_none()
            || !owner
                .package
                .conforms_to(actual_target.node, &receiver.type_ref, &mut budget)?
        {
            return ineligible(argument_at(1));
        }
    }
    if !relationship.direction.admits(forward) {
        return ineligible(member_at("name"));
    }
    if owner
        .package
        .end_declaration_form(&destination.type_ref)
        .is_none()
    {
        return ineligible(member_at("name"));
    }
    // FSpec FR-322 supplies this structural label in the member. The selected
    // document establishes the destination kind above; its node need not be in
    // this graph, and the reader must not derive a replacement label.
    let Some(destination_id) = operation.member_key("destination_type") else {
        return Ok(Some(ValidationFailure::refused(
            CheckedPackageRefusalCode::MalformedWire,
            member_at("destination_type"),
        )));
    };
    let member_type = match relationship.navigation_type(forward, meter.clone_id(destination_id)?) {
        Ok(member_type) => member_type,
        Err(refusal) => return refuse(member_at("name"), refusal),
    };
    if reaches && relationship.source.type_ref != relationship.target.type_ref {
        return ineligible(member_at("name"));
    }
    let expected = if reaches {
        MemberType::Boolean
    } else {
        member_type
    };
    let Some(expected_id) = expected.node_id_in(
        &application.node.node_id.package,
        &mut Budget::new(meter, owner.package.root, owner.package.bytes),
    )?
    else {
        return ineligible(application.body(&["result_type"]));
    };
    let result = graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
        .and_then(|term| match term {
            CheckedTerm::Application { result_type, .. } => Some(result_type),
            _ => None,
        });
    if !same_key(
        result.and_then(|id| graph.structural_id(id)),
        &expected_id,
        meter,
    )? {
        return ineligible(application.body(&["result_type"]));
    }
    // The population link is the last check of the member: every earlier defect
    // keeps its present outcome.
    let Some(_named) = operation
        .member_node()
        .and_then(|member| member.get("population"))
    else {
        return Ok(None);
    };
    if !reaches {
        return ineligible(member_at("population"));
    }
    // The population belongs to the end selected by the member's role. The
    // producer-supplied destination label does not define that end's type.
    let Some(role_end_form) = owner.package.end_declaration_form(&receiver.type_ref) else {
        return ineligible(member_at("population"));
    };
    let Some(role_end_id) =
        owners.declaration_id(&owner.package.identity, &receiver.type_ref, role_end_form)
    else {
        return ineligible(member_at("population"));
    };
    Ok(check_linked_population(
        application,
        operation,
        graph,
        role_end_id,
    ))
}

/// A linked `population` member key: the node must be a `model_population`
/// node with a `Type` occurrence and a bounded or admitted-unbounded derived
/// shape, over exactly `expected`, the object type the walk covers (the
/// relationship role end of a `reaches`, the field owner `T` of a
/// `reaches_field`). Refuses `ill_typed`/`operator-ineligible` at the member's
/// `population` pointer.
fn check_linked_population(
    application: Application<'_>,
    operation: &OperationWire,
    graph: &Graph<'_>,
    expected: &CheckedNodeId,
) -> Option<ValidationFailure> {
    let member_at = |member: &str| application.body(&["operation", "member", member]);
    let term_of = |id: &CheckedNodeId| {
        graph
            .index
            .get(id)
            .and_then(|&at| graph.terms.get(at))
            .and_then(Option::as_ref)
    };
    let linked = operation
        .member_key("population")
        .and_then(|id| graph.index.get(id).copied())
        .and_then(|position| Some((graph.nodes.get(position)?, graph.kinds.get(position)?)))
        .filter(|(node, kind)| {
            is_model_population(**kind)
                && least_type_occurrence(node).is_some()
                && term_of(&node.node_id).is_some_and(|term| {
                    population_maximum(term).is_some()
                        || matches!(term, CheckedTerm::Aggregate { members, .. } if members.is_empty())
                })
        })
        .map(|(node, _)| node);
    let ill_typed = || {
        Some(model_refusal(
            application,
            member_at("population"),
            ModelRefusal::ineligible(),
        ))
    };
    let Some(population) = linked else {
        return ill_typed();
    };
    if population_object_type_typed(population, term_of).as_ref() != Some(expected) {
        return ill_typed();
    }
    None
}

/// The node a `composite_type`/`reference` type node's body references: `X`
/// of `Reference<X>`. `None` for any other node.
fn reference_target<'g>(
    type_id: &CheckedNodeId,
    graph: &'g Graph<'_>,
) -> Option<&'g CheckedNodeId> {
    let position = *graph.index.get(type_id)?;
    if *graph.kinds.get(position)? != CheckedNodeKind::CompositeType(CompositeTypeForm::Reference) {
        return None;
    }
    let CheckedTerm::Aggregate { members, .. } = graph.terms.get(position)?.as_ref()? else {
        return None;
    };
    let [CheckedTerm::Reference { target }] = members.as_slice() else {
        return None;
    };
    Some(target)
}

/// A model-owned member refusal at `path`.
fn model_refusal(
    application: Application<'_>,
    path: JsonPointer,
    refusal: ModelRefusal,
) -> ValidationFailure {
    application.refuse(refusal.code, path, refusal.cause)
}

/// FR-322 "Reference conformance" (STD-101): the two `reference` operands'
/// object types, recovered by step 2 even when both name one type node, are
/// object type declarations of one selected document, one conforming to the
/// other along declared supertypes. An operand whose type resolves to no
/// node is left to the checks that report an unresolved argument.
fn check_conforming_reference(
    application: Application<'_>,
    operands: [usize; 2],
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let at = |position: usize| application.body(&["arguments"]).index(position);
    let ineligible = |position: usize| {
        Ok(Some(model_refusal(
            application,
            at(position),
            ModelRefusal::ineligible(),
        )))
    };
    let mut recovered = meter.vec(2)?;
    let Some(arguments) = admitted_arguments(application, graph) else {
        return Ok(None);
    };
    for position in operands {
        let Some(type_id) = arguments.get(position).and_then(|argument| {
            operand_type_node_typed(argument, graph.nodes, graph.kinds, graph.index)
        }) else {
            return Ok(None);
        };
        let Some(target) = reference_target(type_id, graph) else {
            return ineligible(position);
        };
        let Some(target_position) = graph.index.get(target) else {
            return Ok(None);
        };
        let target_node = &graph.nodes[*target_position];
        if !owners.is_model_declaration_node(target_node, graph.kinds[*target_position].tag()) {
            return ineligible(position);
        }
        match owners.recover(target_node) {
            Ok(owner) => recovered.push(owner),
            Err(refusal) => {
                return Ok(Some(model_refusal(application, at(position), refusal)));
            }
        }
    }
    let [a, b] = recovered.as_slice() else {
        return Ok(None);
    };
    // A declaration that is no object type is the fault of its own operand;
    // two documents, or two types that do not conform, fault the pair, whose
    // refusal is at the second operand.
    for (position, owner) in operands.into_iter().zip([a, b]) {
        if owner.object_type().is_none() {
            return ineligible(position);
        }
    }
    if !std::ptr::eq(a.package, b.package) {
        return ineligible(operands[1]);
    }
    let mut budget = Budget::new(meter, a.package.root, a.package.bytes);
    if a.package.conforms(a.node, b.node, &mut budget)? {
        Ok(None)
    } else {
        ineligible(operands[1])
    }
}

/// The `inner:<n>` result form over a `reference` operand
/// (`filament.op.model.deref`): the application's `result_type` is the node
/// the operand's `Reference<X>` names, and that node has a family, so a
/// `deref` of a relationship reference types nothing an operand admits.
/// Other `inner:<n>` operands are not checked here.
// Parses the catalog's `inner:<n>` result-form text.
fn check_inner_result(
    application: Application<'_>,
    entry: &OperationCatalogEntry,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
) -> Option<ValidationFailure> {
    let CatalogResult::Inner(operand) = &entry.result else {
        return None;
    };
    let operand = *operand;
    let type_id = operand_type_node_typed(
        admitted_arguments(application, graph)?.get(operand)?,
        graph.nodes,
        graph.kinds,
        graph.index,
    )?;
    let inner = reference_target(type_id, graph)?;
    let result_type = graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
        .and_then(|term| match term {
            CheckedTerm::Application { result_type, .. } => Some(result_type),
            _ => None,
        });
    let typed =
        result_type == Some(inner) && resolve_selected_family(inner, graph, owners).is_some();
    (!typed).then(|| {
        application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            application.body(&["result_type"]),
            CheckedPackageRefusalCause::OperatorIneligible,
        )
    })
}

/// A state clause or transition declares a Boolean result (FSpec FR-341).
fn check_state_result(
    application: Application<'_>,
    entry: &OperationCatalogEntry,
    graph: &Graph<'_>,
) -> Option<ValidationFailure> {
    if !matches!(
        entry.operator,
        ApplicationOperator::StateClause | ApplicationOperator::StateTransition
    ) {
        return None;
    }
    let result_type = graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
        .and_then(|term| match term {
            CheckedTerm::Application { result_type, .. } => Some(result_type),
            _ => None,
        });
    let boolean = result_type
        .and_then(|result_type| graph.index.get(result_type).copied())
        .and_then(|position| graph.kinds.get(position))
        == Some(&CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean))
        && (entry.operator != ApplicationOperator::StateTransition
            || result_type == Some(&application.node.semantic_type));
    (!boolean).then(|| {
        application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            application.body(&["result_type"]),
            CheckedPackageRefusalCause::OperatorIneligible,
        )
    })
}

/// The clock-place form of `present` uses the place's selector domains, not
/// the catalog's ordinary one-option operand shape.
#[ix_trace_rs::string_edge]
fn check_place_presence(
    application: Application<'_>,
    operation: &OperationWire,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    if application.node.semantic_form.as_ref() != "presence_read"
        || operation.identity.as_ref() != "filament.op.option.present"
    {
        return Ok(false);
    }
    let Some(arguments) = admitted_arguments(application, graph) else {
        return Ok(false);
    };
    let arguments_at = application.read_node().key("body").key("arguments");
    let first = arguments.first();
    let place = first
        .and_then(|argument| match argument {
            CheckedTerm::Reference { target } => graph.index.get(target).copied(),
            _ => None,
        })
        .filter(|&position| {
            graph.kinds.get(position)
                == Some(&CheckedNodeKind::TimedModel(super::TimedModelForm::Place))
        });
    let Some(place) = place else {
        let option = first
            .and_then(|argument| {
                operand_type_node_typed(argument, graph.nodes, graph.kinds, graph.index)
            })
            .and_then(|type_id| resolve_selected_family(type_id, graph, owners))
            == Some("option");
        if option {
            return Ok(false);
        }
        return Err(application.refuse_read(
            CheckedPackageRefusalCode::IllTyped,
            application
                .read_node()
                .key("body")
                .key("arguments")
                .index(0),
            CheckedPackageRefusalCause::OperatorIneligible,
            meter,
        ));
    };
    let Some(place_body) = graph.terms.get(place).and_then(Option::as_ref) else {
        return Ok(false);
    };
    let Some((model, selectors)) = super::timed_model::place_template(place_body) else {
        return Ok(false);
    };
    work_at_path(
        meter,
        &OperationPath::Read(application.read_node().key("body").key("arguments")),
        units(selectors.len()),
    )?;
    if arguments.len() != selectors.len() + 2 {
        return Err(application.refuse_read(
            CheckedPackageRefusalCode::IllTyped,
            application.read_node().key("body").key("arguments"),
            CheckedPackageRefusalCause::OperatorIneligible,
            meter,
        ));
    }
    let result_type = graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
        .and_then(|term| match term {
            CheckedTerm::Application { result_type, .. } => Some(result_type),
            _ => None,
        });
    if result_type
        .and_then(|id| graph.index.get(id).copied())
        .and_then(|position| graph.kinds.get(position))
        != Some(&CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean))
        || !same_key(result_type, &application.node.semantic_type, meter)?
    {
        return Err(application.refuse_read(
            CheckedPackageRefusalCode::IllTyped,
            application.read_node().key("body").key("result_type"),
            CheckedPackageRefusalCause::OperatorIneligible,
            meter,
        ));
    }
    let owner_type = presence_value_type(&arguments[1], graph);
    let owner_family = owner_type
        .and_then(|type_id| resolve_family(type_id, graph.nodes, graph.kinds, graph.index));
    if owner_family == Some("object") {
        return Err(application.refuse_read(
            CheckedPackageRefusalCode::IllTyped,
            arguments_at.index(1),
            CheckedPackageRefusalCause::OperatorIneligible,
            meter,
        ));
    }
    if owner_family != Some("reference") {
        return Err(application.refuse_read(
            CheckedPackageRefusalCode::IllTyped,
            arguments_at.index(1),
            CheckedPackageRefusalCause::TypeMismatch,
            meter,
        ));
    }
    let owner_type = owner_type.and_then(|type_id| reference_target(type_id, graph));
    if !reference_owner_conforms(owner_type, model, graph, owners, meter)? {
        return Err(application.refuse_read(
            CheckedPackageRefusalCode::IllTyped,
            application
                .read_node()
                .key("body")
                .key("arguments")
                .index(1),
            CheckedPackageRefusalCause::TypeMismatch,
            meter,
        ));
    }
    for (offset, selector) in selectors.iter().enumerate() {
        let argument_index = offset + 2;
        let actual = presence_value_type(&arguments[argument_index], graph);
        if !same_key(actual, selector, meter)? {
            return Err(application.refuse_read(
                CheckedPackageRefusalCode::IllTyped,
                application
                    .read_node()
                    .key("body")
                    .key("arguments")
                    .index(argument_index),
                CheckedPackageRefusalCause::TypeMismatch,
                meter,
            ));
        }
    }
    Ok(true)
}

/// FR-829: a clock-place reference carries its structural place operand, a
/// directly typed reference owner, and one selector for each slot step.
#[ix_trace_rs::string_edge]
fn check_place_reference(
    application: Application<'_>,
    operation: &OperationWire,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    catalog: &OperationCatalog,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    if operation.identity.as_ref() != "filament.op.clock_reference.ref" {
        return Ok(false);
    }
    let arguments_at = application.read_node().key("body").key("arguments");
    let refuse = |meter: &mut WorkMeter, path, cause| {
        application.refuse_read(CheckedPackageRefusalCode::IllTyped, path, cause, meter)
    };
    if application.node.semantic_form.as_ref() != "place_reference" {
        return Err(refuse(
            meter,
            application.read_node().key("semantic_form"),
            CheckedPackageRefusalCause::OperatorIneligible,
        ));
    }
    let Some(arguments) = admitted_arguments(application, graph) else {
        return Ok(false);
    };
    let place = arguments
        .first()
        .and_then(|argument| match argument {
            CheckedTerm::Reference { target } => graph.index.get(target).copied(),
            _ => None,
        })
        .filter(|&position| {
            graph.kinds.get(position)
                == Some(&CheckedNodeKind::TimedModel(super::TimedModelForm::Place))
        });
    let Some(place) = place else {
        return Err(refuse(
            meter,
            arguments_at.index(0),
            CheckedPackageRefusalCause::OperatorIneligible,
        ));
    };
    let Some(place_body) = graph.terms.get(place).and_then(Option::as_ref) else {
        return Ok(false);
    };
    let Some((model, selectors)) = super::timed_model::place_template(place_body) else {
        return Ok(false);
    };
    work_at_path(
        meter,
        &OperationPath::Read(arguments_at),
        units(selectors.len()),
    )?;
    if arguments.len() != selectors.len() + 2 {
        return Err(refuse(
            meter,
            arguments_at,
            CheckedPackageRefusalCause::OperatorIneligible,
        ));
    }
    if place_path_has_map_slot(place_body) {
        return Err(refuse(
            meter,
            arguments_at.index(0),
            CheckedPackageRefusalCause::TypeMismatch,
        ));
    }
    let owner = &arguments[1];
    let owner_family = argument_family(
        owner,
        graph.nodes,
        graph.kinds,
        graph.index,
        None,
        catalog,
        Some(owners),
    );
    if owner_family == Some("object") {
        return Err(refuse(
            meter,
            arguments_at.index(1),
            CheckedPackageRefusalCause::OperatorIneligible,
        ));
    }
    if owner_family != Some("reference") {
        return Err(refuse(
            meter,
            arguments_at.index(1),
            CheckedPackageRefusalCause::TypeMismatch,
        ));
    }
    let owner_type =
        presence_value_type(owner, graph).and_then(|type_id| reference_target(type_id, graph));
    if !reference_owner_conforms(owner_type, model, graph, owners, meter)? {
        return Err(refuse(
            meter,
            arguments_at.index(1),
            CheckedPackageRefusalCause::TypeMismatch,
        ));
    }
    for (offset, selector) in selectors.iter().enumerate() {
        if !same_key(
            presence_value_type(&arguments[offset + 2], graph),
            selector,
            meter,
        )? {
            return Err(refuse(
                meter,
                arguments_at.index(offset + 2),
                CheckedPackageRefusalCause::TypeMismatch,
            ));
        }
    }
    let result_type = graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
        .and_then(|term| match term {
            CheckedTerm::Application { result_type, .. } => Some(result_type),
            _ => None,
        });
    if result_type
        .and_then(|id| graph.index.get(id).copied())
        .and_then(|position| graph.kinds.get(position))
        != Some(&CheckedNodeKind::ScalarType(ScalarTypeForm::ClockReference))
        || !same_key(result_type, &application.node.semantic_type, meter)?
    {
        return Err(refuse(
            meter,
            application.read_node().key("body").key("result_type"),
            CheckedPackageRefusalCause::TypeMismatch,
        ));
    }
    Ok(true)
}

#[ix_trace_rs::string_edge]
fn place_path_has_map_slot(place: &CheckedTerm) -> bool {
    operation_bound(place, 1)
        .map(operation_typed_members)
        .is_some_and(|steps| {
            steps.iter().any(|step| {
                operation_spelling(operation_bound(step, 0)) == Some("slot")
                    && operation_spelling(operation_bound(step, 1)) == Some("map")
            })
        })
}

/// Whether an owner's `Reference<T>` points to the place model or to a
/// selected subtype of that model.
fn reference_owner_conforms(
    actual: Option<&CheckedNodeId>,
    expected: &CheckedNodeId,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    let Some(actual) = actual else {
        return Ok(false);
    };
    if same_key(Some(actual), expected, meter)? {
        return Ok(true);
    }
    let (Some(&actual_position), Some(&expected_position)) =
        (graph.index.get(actual), graph.index.get(expected))
    else {
        return Ok(false);
    };
    let actual_node = &graph.nodes[actual_position];
    let expected_node = &graph.nodes[expected_position];
    if !owners.is_model_declaration_node(actual_node, graph.kinds[actual_position].tag())
        || !owners.is_model_declaration_node(expected_node, graph.kinds[expected_position].tag())
    {
        return Ok(false);
    }
    let (Ok(actual_owner), Ok(expected_owner)) =
        (owners.recover(actual_node), owners.recover(expected_node))
    else {
        return Ok(false);
    };
    if !std::ptr::eq(actual_owner.package, expected_owner.package) {
        return Ok(false);
    }
    if actual_owner.object_type().is_none() || expected_owner.object_type().is_none() {
        return Ok(false);
    }
    let mut budget = Budget::new(meter, actual_owner.package.root, actual_owner.package.bytes);
    actual_owner
        .package
        .conforms_to(actual_owner.node, expected_owner.node, &mut budget)
}

/// FR-772: admit the derived slot set as a collection-quantifier domain or
/// an authenticated scoped guard-family domain.
/// The clock place is a structural operand, followed by its owner and every
/// selector except the final slot selector.
#[ix_trace_rs::string_edge]
#[implements("FSpec-FR-772-AC-3")]
fn check_place_slot_domain(
    application: Application<'_>,
    identity: &str,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    scoped_domain: bool,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    if identity != "filament.op.option.slots" {
        return Ok(false);
    }
    if application.node.semantic_form.as_ref() != "presence_read" {
        return Err(application.refuse_read(
            CheckedPackageRefusalCode::IllTyped,
            application.read_node().key("semantic_form"),
            CheckedPackageRefusalCause::OperatorIneligible,
            meter,
        ));
    }
    let Some(arguments) = admitted_arguments(application, graph) else {
        return Ok(false);
    };
    let arguments_at = application.read_node().key("body").key("arguments");
    let refuse = |meter: &mut WorkMeter, path| {
        application.refuse_read(
            CheckedPackageRefusalCode::IllTyped,
            path,
            CheckedPackageRefusalCause::OperatorIneligible,
            meter,
        )
    };
    let place = arguments
        .first()
        .and_then(|argument| match argument {
            CheckedTerm::Reference { target } => graph.index.get(target).copied(),
            _ => None,
        })
        .filter(|&position| {
            graph.kinds.get(position)
                == Some(&CheckedNodeKind::TimedModel(super::TimedModelForm::Place))
        });
    let Some(place) = place else {
        return Err(refuse(meter, arguments_at.index(0)));
    };
    let Some(place_body) = graph.terms.get(place).and_then(Option::as_ref) else {
        return Ok(false);
    };
    let Some(path_steps) = operation_bound(place_body, 1).map(operation_typed_members) else {
        return Ok(false);
    };
    let Some(mut last_step) = path_steps.last() else {
        return Err(refuse(meter, arguments_at.index(0)));
    };
    if operation_spelling(operation_bound(last_step, 0)) != Some("slot") {
        if !scoped_domain {
            return Err(refuse(meter, arguments_at.index(0)));
        }
        let mut selected = None;
        for step in path_steps.iter().rev() {
            work_at_path(meter, &OperationPath::Read(arguments_at.index(0)), 1)?;
            if operation_spelling(operation_bound(step, 0)) == Some("slot") {
                selected = Some(step);
                break;
            }
        }
        let Some(slot) = selected else {
            return Err(refuse(meter, arguments_at.index(0)));
        };
        last_step = slot;
    }
    let Some((model, selectors)) = super::timed_model::place_template(place_body) else {
        return Err(refuse(meter, arguments_at.index(0)));
    };
    let selector_count = selectors.len();
    if selector_count == 0 || arguments.len() != selector_count + 1 {
        return Err(refuse(meter, arguments_at));
    }
    work_at_path(
        meter,
        &OperationPath::Read(arguments_at),
        units(selector_count),
    )?;
    let Some(last_selector) = selectors.iter().last() else {
        return Err(refuse(meter, arguments_at.index(0)));
    };
    let result_type = graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
        .and_then(|term| match term {
            CheckedTerm::Application { result_type, .. } => Some(result_type),
            _ => None,
        });
    if !slot_domain_result_matches(result_type, last_selector, last_step, graph) {
        return Err(refuse(
            meter,
            application.read_node().key("body").key("result_type"),
        ));
    }
    let raw_owner_type = presence_value_type(&arguments[1], graph);
    let owner_family = raw_owner_type
        .and_then(|type_id| resolve_family(type_id, graph.nodes, graph.kinds, graph.index));
    if owner_family == Some("object") {
        return Err(application.refuse_read(
            CheckedPackageRefusalCode::IllTyped,
            arguments_at.index(1),
            CheckedPackageRefusalCause::OperatorIneligible,
            meter,
        ));
    }
    if owner_family != Some("reference") {
        return Err(application.refuse_read(
            CheckedPackageRefusalCode::IllTyped,
            arguments_at.index(1),
            CheckedPackageRefusalCause::TypeMismatch,
            meter,
        ));
    }
    let owner_type = raw_owner_type.and_then(|type_id| reference_target(type_id, graph));
    if !reference_owner_conforms(owner_type, model, graph, owners, meter)? {
        return Err(application.refuse_read(
            CheckedPackageRefusalCode::IllTyped,
            arguments_at.index(1),
            CheckedPackageRefusalCause::TypeMismatch,
            meter,
        ));
    }
    for (index, (argument, selector)) in arguments.iter().skip(2).zip(selectors.iter()).enumerate()
    {
        let actual = presence_value_type(argument, graph);
        if !same_key(actual, selector, meter)? {
            return Err(application.refuse_read(
                CheckedPackageRefusalCode::IllTyped,
                arguments_at.index(index + 2),
                CheckedPackageRefusalCause::TypeMismatch,
                meter,
            ));
        }
    }
    // A slot domain omits the last selector from its arguments; the loop above
    // checks only the outer selectors that remain in the path.
    Ok(true)
}

/// Check only this family's slot application at the timed-model step.
/// Catalog/law checks and unrelated applications retain the operation step.
#[implements("FSpec-FR-772-AC-3", "FR-038-AC-321")]
pub(super) fn validate_scoped_slot_arguments<'g>(
    nodes: &'g [CheckedSemanticNodeV2],
    kinds: &'g [CheckedNodeKind],
    terms: &'g [Option<CheckedTerm>],
    index: &'g GraphIndex<'g>,
    owners: &ModelOwners<'_>,
    position: usize,
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    let Some(CheckedTerm::Application { operation, .. }) =
        terms.get(position).and_then(Option::as_ref)
    else {
        return Ok(());
    };
    let Some(identity) = operation.identity() else {
        return Ok(());
    };
    let graph = Graph {
        nodes,
        kinds,
        terms,
        index,
        structural_keys: &[],
    };
    let previous = meter.site();
    meter.at_node(position, "guard_domain_arguments");
    let checked = check_place_slot_domain(
        Application {
            node: &nodes[position],
            position,
        },
        identity,
        &graph,
        owners,
        true,
        meter,
    );
    meter.restore_site(previous);
    checked.map(|_| ())
}

fn slot_domain_result_matches(
    result_type: Option<&CheckedNodeId>,
    selector: &CheckedNodeId,
    last_step: &CheckedTerm,
    graph: &Graph<'_>,
) -> bool {
    let Some(result_type) = result_type else {
        return false;
    };
    let Some(result_position) = graph.index.get(result_type).copied() else {
        return false;
    };
    let Some(result_kind) = graph.kinds.get(result_position) else {
        return false;
    };
    let (set_type, bounded) = match result_kind {
        CheckedNodeKind::CompositeType(CompositeTypeForm::Set) => (result_type, false),
        CheckedNodeKind::BoundedDomain(BoundedDomainForm::CollectionBounds) => {
            (&graph.nodes[result_position].semantic_type, true)
        }
        _ => return false,
    };
    let Some(set_position) = graph.index.get(set_type).copied() else {
        return false;
    };
    if graph.kinds.get(set_position)
        != Some(&CheckedNodeKind::CompositeType(CompositeTypeForm::Set))
    {
        return false;
    }
    let Some(CheckedTerm::Aggregate { members, .. }) =
        graph.terms.get(set_position).and_then(Option::as_ref)
    else {
        return false;
    };
    let [CheckedTerm::Reference { target }] = members.as_slice() else {
        return false;
    };
    if target != selector {
        return false;
    }
    if !bounded {
        return true;
    }
    let Some(CheckedTerm::Aggregate { members, .. }) =
        graph.terms.get(result_position).and_then(Option::as_ref)
    else {
        return false;
    };
    let (Some(minimum), Some(maximum)) = (
        members
            .iter()
            .find_map(|member| super::structural::typed_binding(member, "min"))
            .and_then(|term| operation_spelling(Some(term))),
        members
            .iter()
            .find_map(|member| super::structural::typed_binding(member, "max"))
            .and_then(|term| operation_spelling(Some(term))),
    ) else {
        return false;
    };
    if minimum.parse::<u64>().ok() != Some(0) {
        return false;
    }
    // The terminal slot step spells the collection's declared maximum; the
    // row join requires it to equal the maximum on the row before the slot.
    slot_step_maximum(last_step)
        .is_some_and(|expected| maximum.parse::<u64>().ok() == Some(expected))
}

/// The maximum a slot step spells as an integer literal, or as a decimal text.
fn slot_step_maximum(step: &CheckedTerm) -> Option<u64> {
    match operation_bound(step, 4)? {
        CheckedTerm::Literal { value, .. } => value
            .as_u64()
            .or_else(|| value.as_str().and_then(|text| text.parse().ok())),
        _ => None,
    }
}

fn operation_bound(term: &CheckedTerm, index: usize) -> Option<&CheckedTerm> {
    match operation_typed_members(term).get(index)? {
        CheckedTerm::Binding { value, .. } => Some(value),
        _ => None,
    }
}

fn operation_typed_members(term: &CheckedTerm) -> &[CheckedTerm] {
    match term {
        CheckedTerm::Aggregate { members, .. } => members,
        _ => &[],
    }
}

fn operation_spelling(term: Option<&CheckedTerm>) -> Option<&str> {
    match term? {
        CheckedTerm::Literal { value, .. } => value.as_str(),
        _ => None,
    }
}

#[implements("FSpec-FR-772-AC-4", "FSpec-FR-772-AC-5")]
fn check_quantifier_domain_only_use(
    application: Application<'_>,
    operation: &OperationWire,
    arguments: &[CheckedTerm],
    graph: &Graph<'_>,
    catalog: &OperationCatalog,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let arguments_at = application.read_node().key("body").key("arguments");
    let is_quantifier = matches!(
        operation.identity.as_ref(),
        "filament.op.collection.forall" | "filament.op.collection.exists"
    );
    let is_size = executable_size(
        graph.kinds[application.position],
        &operation.identity,
        arguments.len(),
    );
    for (index, argument) in arguments.iter().enumerate() {
        work_at_path(meter, &arguments_at, 1)?;
        let CheckedTerm::Reference { target } = argument else {
            continue;
        };
        let Some(position) = graph.index.get(target).copied() else {
            continue;
        };
        let Some(CheckedTerm::Application { operation, .. }) =
            graph.terms.get(position).and_then(Option::as_ref)
        else {
            continue;
        };
        let Some(identity) = operation.identity() else {
            continue;
        };
        let slot_domain_only = catalog.entry(identity).is_some_and(|entry| {
            entry
                .constraints
                .iter()
                .any(|constraint| constraint.kind == OperationConstraintKind::QuantifierDomainOnly)
        });
        if slot_domain_only && !(index == 0 && (is_quantifier || (is_size && identity == SLOTS))) {
            return Ok(Some(application.refuse_read(
                CheckedPackageRefusalCode::IllTyped,
                arguments_at.index(index),
                CheckedPackageRefusalCause::OperatorIneligible,
                meter,
            )));
        }
    }
    Ok(None)
}

fn check_quantifier_slot_binder(
    application: Application<'_>,
    operation: &OperationWire,
    arguments: &[CheckedTerm],
    graph: &Graph<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    if !matches!(
        operation.identity.as_ref(),
        "filament.op.collection.forall" | "filament.op.collection.exists"
    ) {
        return Ok(None);
    }
    let Some(CheckedTerm::Reference { target: domain_id }) = arguments.first() else {
        return Ok(None);
    };
    let Some(domain_position) = graph.index.get(domain_id).copied() else {
        return Ok(None);
    };
    let Some(CheckedTerm::Application {
        operation: domain_operation,
        arguments: domain_arguments,
        ..
    }) = graph.terms.get(domain_position).and_then(Option::as_ref)
    else {
        return Ok(None);
    };
    if domain_operation.identity() != Some("filament.op.option.slots") {
        return Ok(None);
    }
    let expected_type = domain_arguments
        .first()
        .and_then(|place| match place {
            CheckedTerm::Reference { target } => graph.index.get(target).copied(),
            _ => None,
        })
        .and_then(|position| graph.terms.get(position).and_then(Option::as_ref))
        .and_then(super::timed_model::place_template)
        .and_then(|(_, selectors)| selectors.iter().last().cloned());
    let binder_at = application.body(&["arguments"]).index(1);
    let Some(expected_type) = expected_type else {
        // The slot-domain node reports a malformed place on its own; this
        // check owns the binder join only when its selector type is recoverable.
        return Ok(None);
    };
    let Some(CheckedTerm::Binding { name, value, .. }) = arguments.get(1) else {
        return Ok(Some(application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            binder_at,
            CheckedPackageRefusalCause::TypeMismatch,
        )));
    };
    let mut binder_type = None;
    for (position, kind) in graph.kinds.iter().enumerate() {
        work_at_path(meter, &application.read_node().key("node_id"), 1)?;
        if *kind != CheckedNodeKind::Value(ValueForm::Parameter) {
            continue;
        }
        let Some(CheckedTerm::Aggregate { members, .. }) =
            graph.terms.get(position).and_then(Option::as_ref)
        else {
            continue;
        };
        let mut parameter_name = None;
        for member in members {
            work_at_path(meter, &application.read_node().key("node_id"), 1)?;
            if let CheckedTerm::Binding {
                name: field, value, ..
            } = member
            {
                if field.internal_kind() == super::TermBindingName::Name {
                    if let CheckedTerm::Literal { value, .. } = value.as_ref() {
                        parameter_name = value.as_str();
                    }
                }
            }
        }
        if parameter_name != Some(name.as_ref())
            || expression_scope_depth(
                value,
                &graph.nodes[position].node_id,
                graph,
                application,
                meter,
            )?
            .is_none()
        {
            continue;
        }
        if binder_type
            .replace(&graph.nodes[position].semantic_type)
            .is_some()
        {
            return Ok(Some(application.refuse(
                CheckedPackageRefusalCode::IllTyped,
                binder_at,
                CheckedPackageRefusalCause::TypeMismatch,
            )));
        }
    }
    if !same_key(binder_type, &expected_type, meter)? {
        return Ok(Some(application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            binder_at,
            CheckedPackageRefusalCause::TypeMismatch,
        )));
    }
    Ok(None)
}

fn presence_value_type<'a>(
    argument: &'a CheckedTerm,
    graph: &'a Graph<'_>,
) -> Option<&'a CheckedNodeId> {
    match argument {
        CheckedTerm::Reference { target } => {
            let position = *graph.index.get(target)?;
            let kind = *graph.kinds.get(position)?;
            if is_type_shaped(kind) || kind.tag() == CheckedNodeTag::Model {
                return None;
            }
            Some(&graph.nodes.get(position)?.semantic_type)
        }
        CheckedTerm::Literal { type_id, .. } => Some(type_id),
        CheckedTerm::Application { result_type, .. } => Some(result_type),
        _ => None,
    }
}

/// FR-322 "Model-owned members" steps 2 to 4 for a `field` or `operation`
/// member whose declaring node is a model declaration node, at the
/// application's `operator-ineligible` check. A field is read over an
/// operand of the declaring node's type, or of a record conforming to it when
/// that is a record value type (`member_of`); an operation is dispatched on a
/// `Reference<X>` receiver of that node, with one argument per parameter,
/// each of its parameter's type node, or a record conforming to a record
/// parameter's type (FR-347). The member type is compared with the
/// application's `result_type` by node key.
fn check_model_member(
    application: Application<'_>,
    operation: &OperationWire,
    kind: MemberKind,
    declaring: &CheckedSemanticNodeV2,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let member_at = |member: &str| application.body(&["operation", "member", member]);
    let argument_at = |position: usize| application.body(&["arguments"]).index(position);
    let refuse = |path: JsonPointer, refusal: ModelRefusal| {
        Ok(Some(model_refusal(application, path, refusal)))
    };
    let ineligible = |path: JsonPointer| refuse(path, ModelRefusal::ineligible());
    let Some(arguments) = admitted_arguments(application, graph) else {
        return Ok(None);
    };
    let type_node = |position: usize| {
        arguments.get(position).and_then(|argument| {
            operand_type_node_typed(argument, graph.nodes, graph.kinds, graph.index)
        })
    };
    let owner = match owners.recover(declaring) {
        Ok(owner) => owner,
        Err(refusal) => return refuse(member_at("declaration"), refusal),
    };
    if kind == MemberKind::Field
        && owner.form != DeclarationForm::RecordValueType
        && !arguments
            .first()
            .is_some_and(|argument| is_model_deref_argument(argument, graph))
    {
        return ineligible(argument_at(0));
    }
    // Implements: FR-347. the operand is the declaring type, or a record that conforms to
    // it when that type is a record value type.
    if kind == MemberKind::Field
        && !conforms_to_type(&declaring.node_id, type_node(0), graph, owners, meter)?
    {
        return ineligible(argument_at(0));
    }
    let name = member_name_text(operation);
    // A field is read on an object or a record value type; a record owns no
    // operation.
    let Some(object) = owner.package.field_owner(owner.node) else {
        return ineligible(member_at("name"));
    };
    if kind == MemberKind::Operation && owner.form == DeclarationForm::RecordValueType {
        return ineligible(member_at("name"));
    }
    let mut budget = Budget::new(meter, owner.package.root, owner.package.bytes);
    let resolved = match owner.package.resolve(owner.node, kind, name, &mut budget) {
        Ok(resolved) => resolved,
        Err(ModelFailure::Refused(refusal)) => return refuse(member_at("name"), refusal),
        Err(ModelFailure::Limit(failure)) => return Err(failure),
    };
    let member_type = match resolved {
        Resolved::Field(field) => {
            let Some(member_type) = field.member_type.as_ref() else {
                let member_type = owner.package.field_type_charged(
                    field.declaration,
                    &mut Budget::new(meter, owner.package.root, owner.package.bytes),
                    "member_type",
                )?;
                return check_member_result(
                    application,
                    owner.package,
                    member_type.as_ref(),
                    graph,
                    meter,
                );
            };
            return check_member_result(
                application,
                owner.package,
                Some(member_type),
                graph,
                meter,
            );
        }
        Resolved::Operation(resolved) => {
            if object.interface {
                return ineligible(member_at("name"));
            }
            let receiver = MemberType::Reference(meter.clone_id(&declaring.node_id)?);
            let Some(receiver_id) = receiver.node_id_in(
                &application.node.node_id.package,
                &mut Budget::new(meter, owner.package.root, owner.package.bytes),
            )?
            else {
                return ineligible(argument_at(0));
            };
            if !same_key(
                type_node(0).and_then(|id| graph.structural_id(id)),
                &receiver_id,
                meter,
            )? {
                return ineligible(argument_at(0));
            }
            if arguments.len().saturating_sub(1) != resolved.parameters.len() {
                return ineligible(application.body(&["arguments"]));
            }
            for (offset, parameter) in resolved.parameters.iter().enumerate() {
                let position = offset.saturating_add(1);
                let Some(expected) = owner.package.slot_type_charged(
                    parameter,
                    false,
                    &mut super::model_members::Budget::new(
                        meter,
                        owner.package.root,
                        owner.package.bytes,
                    ),
                    "member_type",
                )?
                else {
                    return ineligible(member_at("name"));
                };
                let Some(expected_id) = expected.node_id_in(
                    &application.node.node_id.package,
                    &mut Budget::new(meter, owner.package.root, owner.package.bytes),
                )?
                else {
                    return ineligible(argument_at(position));
                };
                if !conforms_to_type(&expected_id, type_node(position), graph, owners, meter)? {
                    return ineligible(argument_at(position));
                }
            }
            if let Some(result) = resolved.result.as_ref() {
                owner.package.slot_type_charged(
                    result,
                    false,
                    &mut Budget::new(meter, owner.package.root, owner.package.bytes),
                    "member_type",
                )?
            } else {
                None
            }
        }
    };
    check_member_result(
        application,
        owner.package,
        member_type.as_ref(),
        graph,
        meter,
    )
}

/// FR-322 steps 2 to 4 for an event field projection's `field` member: the
/// declaring node recovers its selected event type, `name` resolves among that
/// type's exposed effective fields, and the application's `result_type` is the
/// node of the field's member type. The projection reads the declaring type
/// itself, so no operand conformance is left to check.
#[implements("FR-038-AC-640", "FR-038-AC-641")]
fn check_event_field_projection(
    application: Application<'_>,
    operation: &OperationWire,
    declaring: &CheckedSemanticNodeV2,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let member_at = |member: &str| application.body(&["operation", "member", member]);
    let refuse = |path: JsonPointer, refusal: ModelRefusal| {
        Ok(Some(model_refusal(application, path, refusal)))
    };
    let (package, event) = match owners.recover_event_type(declaring) {
        Ok(recovered) => recovered,
        Err(refusal) => return refuse(member_at("declaration"), refusal),
    };
    let mut budget = Budget::new(meter, package.root, package.bytes);
    let field = match package.resolve(
        event,
        MemberKind::Field,
        member_name_text(operation),
        &mut budget,
    ) {
        Ok(Resolved::Field(field)) => field,
        Ok(Resolved::Operation(_)) => {
            return refuse(member_at("name"), ModelRefusal::ineligible());
        }
        Err(ModelFailure::Refused(refusal)) => return refuse(member_at("name"), refusal),
        Err(ModelFailure::Limit(failure)) => return Err(failure),
    };
    if let Some(member_type) = field.member_type.as_ref() {
        check_member_result(application, package, Some(member_type), graph, meter)
    } else {
        let member_type = package.field_type_charged(
            field.declaration,
            &mut Budget::new(meter, package.root, package.bytes),
            "member_type",
        )?;
        check_member_result(application, package, member_type.as_ref(), graph, meter)
    }
}

/// The `name` a member names, empty when it carries none.
fn member_name_text(operation: &OperationWire) -> &str {
    operation
        .member_node()
        .and_then(|member| member.get("name"))
        .and_then(super::TermNode::as_str)
        .unwrap_or("")
}

/// FR-322 step 4: the resolved member's type, `None` when it has none, against
/// the application's `result_type` by node key.
fn check_member_result(
    application: Application<'_>,
    package: &super::model_members::DomainModel,
    member_type: Option<&MemberType>,
    graph: &Graph<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let ineligible = |path: JsonPointer| {
        Ok(Some(model_refusal(
            application,
            path,
            ModelRefusal::ineligible(),
        )))
    };
    let Some(member_type) = member_type else {
        return ineligible(application.body(&["operation", "member", "name"]));
    };
    let result_type = graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
        .and_then(|term| match term {
            CheckedTerm::Application { result_type, .. } => Some(result_type),
            _ => None,
        });
    let Some(member_id) = member_type.node_id_in(
        &application.node.node_id.package,
        &mut Budget::new(meter, package.root, package.bytes),
    )?
    else {
        return ineligible(application.body(&["result_type"]));
    };
    if !same_key(
        result_type.and_then(|id| graph.structural_id(id)),
        &member_id,
        meter,
    )? {
        return ineligible(application.body(&["result_type"]));
    }
    Ok(None)
}

/// A source-declared population reference as the `declaration` of a `field` or
/// `operation` member: refused exactly where the model-owned check refuses a
/// model population, at the receiver operand of a field read and at the
/// member's `name` of an operation member.
fn check_source_population_member(
    application: Application<'_>,
    kind: MemberKind,
    graph: &Graph<'_>,
) -> Option<ValidationFailure> {
    admitted_arguments(application, graph)?;
    let path = if kind == MemberKind::Field {
        application.body(&["arguments"]).index(0)
    } else {
        application.body(&["operation", "member", "name"])
    };
    Some(application.refuse(
        CheckedPackageRefusalCode::IllTyped,
        path,
        CheckedPackageRefusalCause::OperatorIneligible,
    ))
}

/// The one `operation.member` shape an upstream mutation exercises in full: a
/// `field` member's `name` must actually be declared on the record type its
/// `declaration` names (that type's own `body` is an `aggregate` of
/// `binding` members, one per field, exactly the shape the record-type
/// fixture nodes carry).
fn check_field_member(
    application: Application<'_>,
    operation: &OperationWire,
    graph: &Graph<'_>,
    meter: &mut WorkMeter,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let Some(member) = operation.member_node() else {
        return Ok(None);
    };
    let Some(declaration) = operation.member_key("declaration") else {
        return Ok(None);
    };
    let Some(name) = member.get("name").and_then(|name| name.as_str()) else {
        return Ok(None);
    };
    let Some(&position) = graph.index.get(declaration) else {
        return Ok(Some(application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            application.body(&["operation", "member", "declaration"]),
            CheckedPackageRefusalCause::OperatorIneligible,
        )));
    };
    let Some(Some(CheckedTerm::Aggregate { members, .. })) = graph.terms.get(position) else {
        return Ok(None);
    };
    let bound = members.iter().find_map(|entry| match entry {
        CheckedTerm::Binding {
            name: found, value, ..
        } if found.as_ref() == name => Some(value.as_ref()),
        _ => None,
    });
    let Some(bound) = bound else {
        return Ok(Some(application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            application.body(&["operation", "member", "name"]),
            CheckedPackageRefusalCause::OperatorIneligible,
        )));
    };
    // FR-367: a field of a source-declared object type reads at the type its
    // binding names.
    if !super::source_object::is_source_declared_object_type(
        &graph.nodes[position],
        graph.kinds[position],
    ) {
        return Ok(None);
    }
    let result_type = graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
        .and_then(|term| match term {
            CheckedTerm::Application { result_type, .. } => Some(result_type),
            _ => None,
        });
    let expected = super::source_object::bound_type(bound).and_then(|id| graph.structural_id(id));
    let held = result_type.and_then(|id| graph.structural_id(id));
    let matches = match expected {
        Some(expected) => same_key(held, expected, meter)?,
        None => false,
    };
    Ok((!matches).then(|| {
        application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            application.body(&["result_type"]),
            CheckedPackageRefusalCause::OperatorIneligible,
        )
    }))
}

/// The type-node id an operand resolves to: a `literal` names its declared
/// `type` and an `application` its `result_type`; a `reference` argument whose direct target is itself
/// type-shaped (a `scalar_type`, `composite_type` or `bounded_domain` node)
/// names that type directly; otherwise (a `value` node — a literal, a
/// `record_value`, ...) it is that node's own `semantic_type`. The same
/// resolution [`argument_family`] uses, kept separate because a pin lookup
/// and `same_type` need the type node itself (e.g. `float_rounding`), not
/// the family name [`resolve_family`] reduces it to. Every other term
/// resolves to no type.
fn referenced_operand_type<'a>(
    target: &'a CheckedNodeId,
    nodes: &'a [CheckedSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    index: &GraphIndex<'_>,
) -> Option<&'a CheckedNodeId> {
    let position = *index.get(target)?;
    let target_node = &nodes[position];
    if is_type_shaped(*kinds.get(position)?) {
        Some(target)
    } else {
        Some(&target_node.semantic_type)
    }
}

/// The admitted-term form of `operand_type_node` for union payloads.
fn operand_type_node_typed<'a>(
    argument: &'a CheckedTerm,
    nodes: &'a [CheckedSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    index: &GraphIndex<'_>,
) -> Option<&'a CheckedNodeId> {
    operand_type_node_typed_with_lookup(argument, nodes, kinds, index, None)
}

fn operand_type_node_typed_with_lookup<'a>(
    argument: &'a CheckedTerm,
    nodes: &'a [CheckedSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    index: &GraphIndex<'_>,
    fast_index: Option<&FlatWireIndex<'_>>,
) -> Option<&'a CheckedNodeId> {
    let target = match argument {
        CheckedTerm::Literal { type_id, .. } => return Some(type_id),
        CheckedTerm::Application { result_type, .. } => return Some(result_type),
        CheckedTerm::Reference { target } => target,
        _ => return None,
    };
    if let Some(fast_index) = fast_index {
        let position = fast_index.get(target, index)?;
        let target_node = &nodes[position];
        if is_type_shaped(*kinds.get(position)?) {
            Some(target)
        } else {
            Some(&target_node.semantic_type)
        }
    } else {
        referenced_operand_type(target, nodes, kinds, index)
    }
}

/// The value a type node's own declaration pins for a type-pinned mode kind
/// (`rounding`, `text_profile`): a `bounded_domain` wrapper's `aggregate`
/// body carries exactly one `binding` named for the kind, e.g.
/// `float_rounding`'s `{"term":"binding","name":"rounding","value":{"term":
/// "literal", ..., "value": "nearest-even"}}`.
fn type_pin<'t>(
    type_id: &CheckedNodeId,
    kind: OperationModeKind,
    terms: &'t [Option<CheckedTerm>],
    index: &GraphIndex<'_>,
) -> Option<&'t str> {
    let CheckedTerm::Aggregate { members, .. } = terms.get(*index.get(type_id)?)?.as_ref()? else {
        return None;
    };
    members.iter().find_map(|entry| match entry {
        CheckedTerm::Binding { name, value, .. } if name.as_ref() == kind.as_wire() => {
            let CheckedTerm::Literal { value, .. } = value.as_ref() else {
                return None;
            };
            value.as_str()
        }
        _ => None,
    })
}

fn check_mode_type(
    application: Application<'_>,
    entry: &OperationCatalogEntry,
    operation: &OperationWire,
    graph: &Graph<'_>,
    owners: &ModelOwners<'_>,
    catalog: &super::operation_catalog::OperationCatalog,
) -> Option<ValidationFailure> {
    let Graph {
        nodes,
        kinds,
        index,
        terms,
        ..
    } = *graph;
    let mode = operation.mode.as_ref()?;
    let mode_kind = mode.kind_class()?;
    if !catalog.is_type_pinned_mode(mode_kind) {
        return None;
    }
    let result_type = graph
        .terms
        .get(application.position)
        .and_then(Option::as_ref)
        .and_then(|term| match term {
            CheckedTerm::Application { result_type, .. } => Some(result_type),
            _ => None,
        });
    let operand_types = entry
        .operands
        .iter()
        .enumerate()
        .filter_map(|(position, expected)| {
            let type_id = operand_type_node_typed(
                admitted_arguments(application, graph)?.get(position)?,
                nodes,
                kinds,
                index,
            )?;
            let family = resolve_selected_family(type_id, graph, owners)?;
            catalog.family_fits(family, expected).then_some(type_id)
        });
    // A conversion is pinned by its result alone. Other operations compare
    // every participating operand and their result against the same mode.
    let types = result_type.into_iter().chain(
        (entry.operator != ApplicationOperator::Convert)
            .then_some(operand_types)
            .into_iter()
            .flatten(),
    );
    for type_id in types {
        let Some(family) = resolve_selected_family(type_id, graph, owners) else {
            continue;
        };
        let pin = type_pin(type_id, mode_kind, terms, index).or_else(|| {
            (mode_kind == OperationModeKind::Rounding
                && matches!(family, "decimal" | "float32" | "float64" | "quantity"))
            .then_some("exact")
        });
        if pin.is_some_and(|pinned| pinned != mode.value.as_ref()) {
            return Some(application.refuse(
                CheckedPackageRefusalCode::InvalidPackage,
                application.body(&["operation", "mode", "value"]),
                CheckedPackageRefusalCause::OperationModeTypeMismatch,
            ));
        }
    }
    None
}

/// The admitted `reference` term's target, as a node id.
fn referenced_type(term: &CheckedTerm) -> Option<&CheckedNodeId> {
    let CheckedTerm::Reference { target } = term else {
        return None;
    };
    Some(target)
}

/// The inner type of an `option`, `sequence`, `set`, `bag` or `ordered_set`
/// type node: its first member's reference target.
fn inner_type(
    type_id: &CheckedNodeId,
    graph: &Graph<'_>,
    meter: &mut WorkMeter,
    structural: &mut StructuralTypes,
    at: &impl DiagnosticPath,
) -> Result<Option<CheckedNodeId>, ValidationFailure> {
    let Some((position, kind)) = structural.resolve(type_id, graph, meter, at)? else {
        return Ok(None);
    };
    let CheckedNodeKind::CompositeType(
        CompositeTypeForm::Option
        | CompositeTypeForm::Sequence
        | CompositeTypeForm::Set
        | CompositeTypeForm::Bag
        | CompositeTypeForm::OrderedSet,
    ) = kind
    else {
        return Ok(None);
    };
    graph
        .terms
        .get(position)
        .and_then(Option::as_ref)
        .and_then(|term| match term {
            CheckedTerm::Aggregate { members, .. } => members.first(),
            _ => None,
        })
        .and_then(referenced_type)
        .map(|id| meter.clone_id(id))
        .transpose()
}

/// Why the leaves of a compared type could not be derived.
enum LeafWalkEnd {
    /// A node on the walk does not resolve or is not shaped as its form
    /// requires, a text leaf pins no profile, or an option or collection
    /// leads back to itself with no record or tuple between the two visits
    /// (a record-free cycle, which has no composite to anchor a recursion
    /// leaf).
    Unresolved,
    /// The work budget ran out.
    Work(ValidationFailure),
}

/// The `text_profile` a text type pins: the first node of its alias and
/// bounded-domain chain that binds one (FSpec FR-322). Every node of a chain
/// walked has the same answer as the node it forwards to, so each is memoised
/// in `memo`, and each step not already known is charged to `meter`: a long
/// alias chain named by many fields costs its length once, not once per field.
fn text_profile_pin(
    type_id: &CheckedNodeId,
    walk: &mut LeafWalk<'_, '_, '_>,
) -> Result<Option<Box<str>>, LeafWalkEnd> {
    let (nodes, kinds, index) = (walk.nodes, walk.kinds, walk.index);
    let Some(mut position) = index.get(type_id).copied() else {
        return Ok(None);
    };
    let mut walked = Vec::new();
    let mut seen = Vec::new();
    let found = loop {
        if let Some(known) = walk.pins.get(&position) {
            break known
                .as_deref()
                .map(|pin| walk.meter.boxed_str(pin))
                .transpose()
                .map_err(LeafWalkEnd::Work)?;
        }
        let at = &walk.at;
        work_at_path(walk.meter, at, 1).map_err(LeafWalkEnd::Work)?;
        let node = &nodes[position];
        walk.meter
            .push(&mut walked, position)
            .map_err(LeafWalkEnd::Work)?;
        walk.meter
            .insert_sorted(&mut seen, position)
            .map_err(LeafWalkEnd::Work)?;
        if let Some(pin) = type_pin(
            &node.node_id,
            OperationModeKind::TextProfile,
            walk.terms,
            index,
        ) {
            break Some(walk.meter.boxed_str(pin).map_err(LeafWalkEnd::Work)?);
        }
        let Some(kind) = kinds.get(position).copied() else {
            break None;
        };
        let forwards = kind == CheckedNodeKind::CompositeType(CompositeTypeForm::Alias)
            || matches!(kind, CheckedNodeKind::BoundedDomain(form)
                if !matches!(form,
                    BoundedDomainForm::ModelPopulation
                        | BoundedDomainForm::FiniteTracePopulation));
        if !forwards || node.semantic_type == node.node_id {
            break None;
        }
        match index.get(&node.semantic_type) {
            // A chain that revisits a node is a cycle: no pin.
            Some(next) if seen.binary_search(next).is_err() => position = *next,
            _ => break None,
        }
    };
    for position in walked {
        let pin = found
            .as_deref()
            .map(|pin| walk.meter.boxed_str(pin))
            .transpose()
            .map_err(LeafWalkEnd::Work)?;
        walk.pins
            .insert(position, pin, walk.meter)
            .map_err(LeafWalkEnd::Work)?;
    }
    Ok(found)
}

/// The outcome of comparing the supplied leaves with the derived ones: the
/// `text_profile` each text leaf's type pins (`None` for a recursion leaf),
/// or the fault.
type LeafShape = Result<Vec<Option<Box<str>>>, LeafFault>;

/// Where the supplied leaves depart from the derived ones.
enum LeafFault {
    /// Fewer leaves supplied than derived: `operation-law-missing` at
    /// `operation.leaves`.
    Missing,
    /// A text leaf with no place left, at `operation.leaves/<i>`.
    Unplaced(usize),
    /// Entry `i` is not the leaf derived for its place, or carries the wrong
    /// laws: `operation-law-mismatch` at its `path` or `laws`.
    Member(usize, &'static str),
}

/// What a type node anchors on the walk.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Anchor {
    /// A `record` or `tuple`: open between entering its fields or positions
    /// and leaving them. An edge to an open composite is a reentry.
    Composite,
    /// An option or collection: noted per path, so that reaching it again
    /// with no composite entered between the two visits is refused.
    Wrapper,
    /// Any other node, which has no children.
    Leaf,
}

/// One edge of the type and the structural node it leads to: the path
/// segments it adds (`field:<name>`, `position:<n>` or `inner`, or, through a
/// union, `member:<Name>` then `position:<i>`) and where it leads.
struct LeafChild {
    segments: Vec<Box<str>>,
    /// The edge's target as the type names it. A text type's profile is read
    /// through it, since the pin lives in a wrapper above the shared `text`
    /// scalar.
    target: CheckedNodeId,
    /// The node `target` resolves to through aliases and bounded domains.
    position: usize,
    kind: CheckedNodeKind,
}

/// A type node's edges as its body names them: the segments and the target
/// node key, in declaration order.
type RawEdges = Vec<(Vec<Box<str>>, CheckedNodeId)>;

/// A type node's anchor and its outgoing edges, in declaration order.
struct Expansion {
    anchor: Anchor,
    children: Vec<LeafChild>,
}

/// One type node being walked: how many of its edges are done and, when
/// counting, the running count.
struct LeafFrame {
    position: usize,
    component: usize,
    expansion: Rc<Expansion>,
    next: usize,
    total: usize,
    /// No composite reachable from the node was open where it was entered, so
    /// its count is its own and is memoised when the frame completes.
    closed: bool,
    /// How many path segments the path held when the node was entered, so
    /// leaving one of its edges restores exactly that path.
    path_len: usize,
}

/// A node's own contribution: a count, or edges still to walk.
enum LeafEntry {
    Count(usize),
    Pushed,
}

/// What visiting one edge of the derivation left to do.
enum Visited {
    /// Nothing below the edge to walk: a leaf was placed, a reentry was
    /// placed or skipped, or the subtree holds no leaf.
    Done,
    /// A frame was pushed for the edge's node.
    Descended,
    Fault(LeafFault),
}

/// The composites on the current path: the `record` and `tuple` nodes the
/// walk is inside, between entering their fields or positions and leaving
/// them. The set is the path only, never every composite visited.
#[derive(Default)]
struct OpenComposites {
    /// Each open composite and the number of path segments the path held when
    /// it was entered (the `d` of a recursion leaf).
    entered_at: SortedTable<usize, usize>,
    /// How many composites of each strongly connected component are open.
    per_component: SortedTable<usize, usize>,
}

impl OpenComposites {
    fn open(
        &mut self,
        position: usize,
        component: usize,
        depth: usize,
        meter: &mut WorkMeter,
    ) -> Result<(), ValidationFailure> {
        self.entered_at.insert(position, depth, meter)?;
        if let Some(open) = self.per_component.get_mut(&component) {
            *open += 1;
        } else {
            self.per_component.insert(component, 1, meter)?;
        }
        Ok(())
    }

    fn close(&mut self, position: usize, component: usize) {
        self.entered_at.remove(&position);
        if let Some(open) = self.per_component.get_mut(&component) {
            *open = open.saturating_sub(1);
        }
    }

    fn depth_of(&self, position: usize) -> Option<usize> {
        self.entered_at.get(&position).copied()
    }

    /// Whether a composite of `component` is open. An open composite is an
    /// ancestor of the node being entered, so one reachable from that node
    /// shares its component, and a memoised count applies only when none is
    /// open.
    fn touches(&self, component: usize) -> bool {
        self.per_component
            .get(&component)
            .is_some_and(|open| *open > 0)
    }

    fn len(&self) -> usize {
        self.entered_at.len()
    }
}

/// Whether `leaf` is a recursion leaf, `recursion:<d>` as its last segment.
struct RecursionLeafDepth;

impl RecursionLeafDepth {
    #[ix_trace_rs::string_edge]
    fn from_wire(segment: &str) -> Option<Self> {
        let depth = segment.strip_prefix("recursion:")?;
        (!depth.is_empty() && depth.bytes().all(|byte| byte.is_ascii_digit())).then_some(Self)
    }
}

fn is_recursion_leaf(leaf: &OperationLeafWire) -> bool {
    leaf.path
        .last()
        .and_then(|segment| RecursionLeafDepth::from_wire(segment))
        .is_some()
}

/// Whether `leaf`'s path is `prefix` followed, when `last` is given, by that
/// one segment.
fn path_is(leaf: &OperationLeafWire, prefix: &[Box<str>], last: Option<&str>) -> bool {
    let (head, tail) = match leaf.path.split_last() {
        Some((tail, head)) if last.is_some() => (head, Some(tail.as_ref())),
        _ => (leaf.path.as_slice(), None),
    };
    tail == last && head == prefix
}

/// Derives the leaves of a compared type (FSpec FR-322: one entry for each
/// `text` leaf, plus, for a type that reaches itself, one recursion leaf at
/// each reentry into a composite from which text is reachable), walking
/// `record` fields, `tuple` positions and the inner type of an `option`,
/// `sequence`, `set`, `bag` or `ordered_set`. [`LeafWalk::count`] counts the
/// derived leaves; [`LeafWalk::first_leaf_fault`] derives them one at a time
/// in declaration order and compares each with the supplied one.
///
/// The open composites are the `record` and `tuple` nodes on the current
/// path. An edge to one is a reentry: it is not followed, it contributes no
/// text leaf, and it derives one recursion leaf where text is reachable from
/// that composite. A node's memoised count is its count with no composite
/// reachable from it open, so it applies at a use only when none is open
/// there (see [`OpenComposites::touches`]). An option or collection is noted
/// while it is on the path; reaching it again with no composite entered
/// between the two visits is a record-free cycle, which is refused. Every
/// edge entered, a reentry included, is charged to the work meter. The walks
/// are iterative over an explicit heap stack, so nesting and cycles cost
/// heap, never call stack, and the work budget alone bounds them.
///
/// The expected paths are never listed up front, since a shared-field type
/// has exponentially many. Once the count has settled, and the supplied list
/// is not shorter, the pass skips every subtree the memo says derives no
/// leaf, so its cost is bounded by the supplied leaves times the depth times
/// the width of a node's fields (a sibling holding no text is entered and
/// skipped) for a type that reaches no open composite, and by the work
/// budget for one that does.
struct LeafWalk<'g, 'm, 'b> {
    nodes: &'g [CheckedSemanticNodeV2],
    kinds: &'g [CheckedNodeKind],
    index: &'g GraphIndex<'g>,
    terms: &'g [Option<CheckedTerm>],
    meter: &'m mut WorkMeter<'b>,
    structural: &'m mut StructuralTypes,
    at: OperationPath,
    operation_at: OperationPath,
    /// Each node's derived-leaf count where no composite reachable from it
    /// was open.
    memo: SortedTable<usize, usize>,
    /// The profile each alias or domain node of a text type's chain pins.
    pins: SortedTable<usize, Option<Box<str>>>,
    /// Each node below the compared type, expanded once.
    expanded: SortedTable<usize, Rc<Expansion>>,
    /// The strongly connected component of each node.
    component_of: SortedTable<usize, usize>,
    /// Whether a `text` type is reachable from each component.
    component_text: Vec<bool>,
    /// Whether an IEEE type is reachable from each component. A compared
    /// type reaching one is ineligible even though it has no text leaf.
    component_ieee: Vec<bool>,
    open: OpenComposites,
    /// The open-composite count at each held visit of an option or
    /// collection, dropped when the walk leaves the node.
    noted: SortedTable<usize, Vec<usize>>,
    stack: Vec<LeafFrame>,
}

/// One node of the component search and how many of its edges are done.
struct ComponentVisit {
    position: usize,
    expansion: Rc<Expansion>,
    next: usize,
}

impl<'g, 'm, 'b> LeafWalk<'g, 'm, 'b> {
    fn new(
        graph: Graph<'g>,
        meter: &'m mut WorkMeter<'b>,
        structural: &'m mut StructuralTypes,
        at: impl Into<OperationPath>,
        operation_at: impl Into<OperationPath>,
    ) -> LeafWalk<'g, 'm, 'b> {
        LeafWalk {
            nodes: graph.nodes,
            kinds: graph.kinds,
            index: graph.index,
            terms: graph.terms,
            meter,
            structural,
            at: at.into(),
            operation_at: operation_at.into(),
            memo: SortedTable::new(),
            pins: SortedTable::new(),
            expanded: SortedTable::new(),
            component_of: SortedTable::new(),
            component_text: Vec::new(),
            component_ieee: Vec::new(),
            open: OpenComposites::default(),
            noted: SortedTable::new(),
            stack: Vec::new(),
        }
    }

    /// One unit to the work budget, at `operation.leaves`.
    fn charge(&mut self) -> Result<(), LeafWalkEnd> {
        let at = &self.at;
        work_at_path(self.meter, at, 1).map_err(LeafWalkEnd::Work)
    }

    /// The anchor and edges of the node at `position`: a `record`'s
    /// fields, a `tuple`'s positions, the inner type of an option or
    /// collection, and a union's payload positions, each under its member.
    /// A union is an open composite like a record or tuple: a cycle through
    /// one is a recursion leaf, never a record-free cycle (FSpec FR-322
    /// "Structural leaf walk").
    fn children(
        &mut self,
        position: usize,
        kind: CheckedNodeKind,
    ) -> Result<(Anchor, RawEdges), LeafWalkEnd> {
        let terms = self.terms;
        let members = || match terms.get(position).and_then(Option::as_ref) {
            Some(CheckedTerm::Aggregate { members, .. }) => Ok(members.as_slice()),
            _ => Err(LeafWalkEnd::Unresolved),
        };
        let meter = &mut self.meter;
        let reference =
            |term| super::structural::typed_reference(term).ok_or(LeafWalkEnd::Unresolved);
        match kind {
            CheckedNodeKind::CompositeType(CompositeTypeForm::Record) => {
                let members = members()?;
                let mut edges = meter.vec(members.len()).map_err(LeafWalkEnd::Work)?;
                for member in members {
                    let CheckedTerm::Binding { name, value, .. } = member else {
                        return Err(LeafWalkEnd::Unresolved);
                    };
                    let target = if let CheckedTerm::Aggregate { members, .. } = value.as_ref() {
                        let [CheckedTerm::Binding { name, value, .. }] = members.as_slice() else {
                            return Err(LeafWalkEnd::Unresolved);
                        };
                        if name.internal_kind() != super::TermBindingName::Optional {
                            return Err(LeafWalkEnd::Unresolved);
                        }
                        let target = reference(value)?;
                        let position = *self.index.get(target).ok_or(LeafWalkEnd::Unresolved)?;
                        if self.kinds.get(position)
                            != Some(&CheckedNodeKind::CompositeType(CompositeTypeForm::Option))
                        {
                            return Err(LeafWalkEnd::Unresolved);
                        }
                        target
                    } else {
                        reference(value)?
                    };
                    let mut segments = meter.vec(1).map_err(LeafWalkEnd::Work)?;
                    segments.push(
                        meter
                            .formatted(format_args!("field:{name}"))
                            .map_err(LeafWalkEnd::Work)?,
                    );
                    edges.push((segments, meter.clone_id(target).map_err(LeafWalkEnd::Work)?));
                }
                Ok((Anchor::Composite, edges))
            }
            CheckedNodeKind::CompositeType(CompositeTypeForm::Tuple) => {
                let members = members()?;
                let mut edges = meter.vec(members.len()).map_err(LeafWalkEnd::Work)?;
                for (at, member) in members.iter().enumerate() {
                    let target = reference(member)?;
                    let mut segments = meter.vec(1).map_err(LeafWalkEnd::Work)?;
                    segments.push(
                        meter
                            .formatted(format_args!("position:{at}"))
                            .map_err(LeafWalkEnd::Work)?,
                    );
                    edges.push((segments, meter.clone_id(target).map_err(LeafWalkEnd::Work)?));
                }
                Ok((Anchor::Composite, edges))
            }
            // A union payload adds member:<Name>, position:<i> before its
            // payload type's own path, including for a single payload.
            CheckedNodeKind::CompositeType(CompositeTypeForm::Union) => {
                let members = members()?;
                if members.is_empty() {
                    return Err(LeafWalkEnd::Unresolved);
                }
                let mut edges = Vec::new();
                for member in members {
                    let CheckedTerm::Binding { name, value, .. } = member else {
                        return Err(LeafWalkEnd::Unresolved);
                    };
                    if !super::identity::is_identifier(name) {
                        return Err(LeafWalkEnd::Unresolved);
                    }
                    let CheckedTerm::Aggregate {
                        members: payload, ..
                    } = value.as_ref()
                    else {
                        return Err(LeafWalkEnd::Unresolved);
                    };
                    for (at, member) in payload.iter().enumerate() {
                        let target = reference(member)?;
                        let mut segments = meter.vec(2).map_err(LeafWalkEnd::Work)?;
                        segments.push(
                            meter
                                .formatted(format_args!("member:{name}"))
                                .map_err(LeafWalkEnd::Work)?,
                        );
                        segments.push(
                            meter
                                .formatted(format_args!("position:{at}"))
                                .map_err(LeafWalkEnd::Work)?,
                        );
                        let target = meter.clone_id(target).map_err(LeafWalkEnd::Work)?;
                        meter
                            .push(&mut edges, (segments, target))
                            .map_err(LeafWalkEnd::Work)?;
                    }
                }
                Ok((Anchor::Composite, edges))
            }
            CheckedNodeKind::CompositeType(
                CompositeTypeForm::Option
                | CompositeTypeForm::Sequence
                | CompositeTypeForm::Set
                | CompositeTypeForm::Bag
                | CompositeTypeForm::OrderedSet,
            ) => {
                let target = reference(members()?.first().ok_or(LeafWalkEnd::Unresolved)?)?;
                let mut edges = meter.vec(1).map_err(LeafWalkEnd::Work)?;
                let mut segments = meter.vec(1).map_err(LeafWalkEnd::Work)?;
                segments.push(meter.boxed_str("inner").map_err(LeafWalkEnd::Work)?);
                edges.push((segments, meter.clone_id(target).map_err(LeafWalkEnd::Work)?));
                Ok((Anchor::Wrapper, edges))
            }
            _ => Ok((Anchor::Leaf, Vec::new())),
        }
    }

    /// The edge adding `segments` to `target`, resolved to its structural node.
    fn edge(
        &mut self,
        segments: Vec<Box<str>>,
        target: CheckedNodeId,
    ) -> Result<LeafChild, LeafWalkEnd> {
        let graph = Graph {
            nodes: self.nodes,
            kinds: self.kinds,
            index: self.index,
            terms: self.terms,
            structural_keys: &[],
        };
        let (position, kind) = self
            .structural
            .resolve(&target, &graph, self.meter, &self.operation_at)
            .map_err(LeafWalkEnd::Work)?
            .ok_or(LeafWalkEnd::Unresolved)?;
        Ok(LeafChild {
            segments,
            target,
            position,
            kind,
        })
    }

    fn expansion(&self, position: usize) -> Result<Rc<Expansion>, LeafWalkEnd> {
        self.expanded
            .get(&position)
            .cloned()
            .ok_or(LeafWalkEnd::Unresolved)
    }

    fn component(&self, position: usize) -> Result<usize, LeafWalkEnd> {
        self.component_of
            .get(&position)
            .copied()
            .ok_or(LeafWalkEnd::Unresolved)
    }

    /// Whether a `text` type is reachable from the composite at `component`.
    fn reaches_text(&self, component: usize) -> Result<bool, LeafWalkEnd> {
        self.component_text
            .get(component)
            .copied()
            .ok_or(LeafWalkEnd::Unresolved)
    }

    /// Finds the strongly connected components of the type graph below
    /// `root`, and for each whether a `text` type is reachable from it, one
    /// unit of work per node. The walks need both: an open composite that
    /// is reachable from a node shares the node's component (it is an
    /// ancestor on the path), and a reentry derives a recursion leaf only
    /// where text is reachable. Iterative (Tarjan), on a heap stack.
    fn analyse(&mut self, root: &LeafChild) -> Result<(), LeafWalkEnd> {
        // Each node's discovery number and lowest reachable number.
        let mut numbers: SortedTable<usize, (usize, usize)> = SortedTable::new();
        let mut members: Vec<usize> = Vec::new();
        let mut calls: Vec<ComponentVisit> = Vec::new();
        self.discover(root, &mut numbers, &mut members, &mut calls)?;
        while let Some(call) = calls.last_mut() {
            let expansion = Rc::clone(&call.expansion);
            let position = call.position;
            if let Some(child) = expansion.children.get(call.next) {
                call.next += 1;
                match numbers.get(&child.position).copied() {
                    Some((number, _)) if !self.component_of.contains_key(&child.position) => {
                        // An edge to a node still on the member stack.
                        let (_, low) = numbers.get_mut(&position).ok_or(LeafWalkEnd::Unresolved)?;
                        *low = (*low).min(number);
                    }
                    Some(_) => {}
                    None => self.discover(child, &mut numbers, &mut members, &mut calls)?,
                }
                continue;
            }
            calls.pop();
            let (number, low) = numbers
                .get(&position)
                .copied()
                .ok_or(LeafWalkEnd::Unresolved)?;
            if let Some(parent) = calls.last() {
                let (_, parent_low) = numbers
                    .get_mut(&parent.position)
                    .ok_or(LeafWalkEnd::Unresolved)?;
                *parent_low = (*parent_low).min(low);
            }
            if low == number {
                self.close_component(position, &mut members)?;
            }
        }
        Ok(())
    }

    /// Expands the node `edge` leads to and starts its component search.
    fn discover(
        &mut self,
        edge: &LeafChild,
        numbers: &mut SortedTable<usize, (usize, usize)>,
        members: &mut Vec<usize>,
        calls: &mut Vec<ComponentVisit>,
    ) -> Result<(), LeafWalkEnd> {
        self.charge()?;
        let (anchor, raw) = self.children(edge.position, edge.kind)?;
        let mut children = self.meter.vec(raw.len()).map_err(LeafWalkEnd::Work)?;
        for (segment, target) in raw {
            children.push(self.edge(segment, target)?);
        }
        self.meter
            .reserve(std::mem::size_of::<Expansion>() + 2 * std::mem::size_of::<usize>())
            .map_err(LeafWalkEnd::Work)?;
        let expansion = Rc::new(Expansion { anchor, children });
        self.expanded
            .insert(edge.position, Rc::clone(&expansion), self.meter)
            .map_err(LeafWalkEnd::Work)?;
        let number = numbers.len();
        numbers
            .insert(edge.position, (number, number), self.meter)
            .map_err(LeafWalkEnd::Work)?;
        self.meter
            .push(members, edge.position)
            .map_err(LeafWalkEnd::Work)?;
        self.meter
            .push(
                calls,
                ComponentVisit {
                    position: edge.position,
                    expansion,
                    next: 0,
                },
            )
            .map_err(LeafWalkEnd::Work)?;
        Ok(())
    }

    /// Pops the component rooted at `root` off the member stack and records
    /// whether a `text` type is reachable from it: one of its members is
    /// text, or an edge leaves it for a component that reaches text (every
    /// such component is already closed).
    fn close_component(
        &mut self,
        root: usize,
        members: &mut Vec<usize>,
    ) -> Result<(), LeafWalkEnd> {
        let component = self.component_text.len();
        let mut closed = Vec::new();
        while let Some(member) = members.pop() {
            self.component_of
                .insert(member, component, self.meter)
                .map_err(LeafWalkEnd::Work)?;
            self.meter
                .push(&mut closed, member)
                .map_err(LeafWalkEnd::Work)?;
            if member == root {
                break;
            }
        }
        let mut text = false;
        let mut ieee = false;
        for member in &closed {
            let kind = self.kinds.get(*member).copied();
            text |= kind == Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Text));
            ieee |= matches!(
                kind,
                Some(CheckedNodeKind::ScalarType(
                    ScalarTypeForm::Float32 | ScalarTypeForm::Float64
                ))
            );
            for child in &self.expansion(*member)?.children {
                let other = self.component(child.position)?;
                if other != component {
                    text |= self.reaches_text(other)?;
                    ieee |= self
                        .component_ieee
                        .get(other)
                        .copied()
                        .ok_or(LeafWalkEnd::Unresolved)?;
                }
            }
        }
        self.meter
            .push(&mut self.component_text, text)
            .map_err(LeafWalkEnd::Work)?;
        self.meter
            .push(&mut self.component_ieee, ieee)
            .map_err(LeafWalkEnd::Work)?;
        Ok(())
    }

    /// The edge from the root of the compared type, which names no segment.
    fn root_edge(&mut self, root: &CheckedNodeId) -> Result<LeafChild, LeafWalkEnd> {
        let root = self.meter.clone_id(root).map_err(LeafWalkEnd::Work)?;
        self.edge(Vec::new(), root)
    }

    /// One edge entered while counting: its own contribution, or the frame
    /// of its edges still to sum. Every entry, a reentry included, is one
    /// unit of work.
    fn enter(&mut self, edge: &LeafChild) -> Result<LeafEntry, LeafWalkEnd> {
        self.charge()?;
        // A text leaf whose type chain pins no profile cannot be decided
        // (FSpec FR-322: the type is ineligible). The pin lives in a wrapper
        // above the shared `text` scalar, so it is read at every visit.
        if edge.kind == CheckedNodeKind::ScalarType(ScalarTypeForm::Text) {
            text_profile_pin(&edge.target, self)?.ok_or(LeafWalkEnd::Unresolved)?;
            return Ok(LeafEntry::Count(1));
        }
        let component = self.component(edge.position)?;
        if self.open.depth_of(edge.position).is_some() {
            // A reentry: no text leaf, and the recursion leaf where text is
            // reachable.
            return Ok(LeafEntry::Count(usize::from(self.reaches_text(component)?)));
        }
        let closed = !self.open.touches(component);
        if closed {
            if let Some(count) = self.memo.get(&edge.position) {
                return Ok(LeafEntry::Count(*count));
            }
        }
        let expansion = self.expansion(edge.position)?;
        if expansion.children.is_empty() {
            self.memo
                .insert(edge.position, 0, self.meter)
                .map_err(LeafWalkEnd::Work)?;
            return Ok(LeafEntry::Count(0));
        }
        match expansion.anchor {
            Anchor::Composite => self
                .open
                .open(edge.position, component, 0, self.meter)
                .map_err(LeafWalkEnd::Work)?,
            Anchor::Wrapper => {
                let composites = self.open.len();
                if !self.noted.contains_key(&edge.position) {
                    self.noted
                        .insert(edge.position, Vec::new(), self.meter)
                        .map_err(LeafWalkEnd::Work)?;
                }
                let held = self
                    .noted
                    .get_mut(&edge.position)
                    .ok_or(LeafWalkEnd::Unresolved)?;
                if held.last() == Some(&composites) {
                    // Reached again with no composite entered between the two
                    // visits: a record-free cycle.
                    return Err(LeafWalkEnd::Unresolved);
                }
                self.meter
                    .push(held, composites)
                    .map_err(LeafWalkEnd::Work)?;
            }
            Anchor::Leaf => {}
        }
        self.meter
            .push(
                &mut self.stack,
                LeafFrame {
                    position: edge.position,
                    component,
                    expansion,
                    next: 0,
                    total: 0,
                    closed,
                    // Counting derives no paths.
                    path_len: 0,
                },
            )
            .map_err(LeafWalkEnd::Work)?;
        Ok(LeafEntry::Pushed)
    }

    /// Leaves the node of a finished counting frame: it is no longer open or
    /// noted, and its count is memoised where it did not depend on an open
    /// composite.
    fn leave(&mut self, frame: &LeafFrame) -> Result<(), LeafWalkEnd> {
        match frame.expansion.anchor {
            Anchor::Composite => self.open.close(frame.position, frame.component),
            Anchor::Wrapper => {
                if let Some(held) = self.noted.get_mut(&frame.position) {
                    held.pop();
                    if held.is_empty() {
                        self.noted.remove(&frame.position);
                    }
                }
            }
            Anchor::Leaf => {}
        }
        if frame.closed {
            self.memo
                .insert(frame.position, frame.total, self.meter)
                .map_err(LeafWalkEnd::Work)?;
        }
        Ok(())
    }

    /// The number of leaves the compared type derives: its text leaves and
    /// its recursion leaves.
    fn count(&mut self, root: &CheckedNodeId) -> Result<usize, LeafWalkEnd> {
        let root = self.root_edge(root)?;
        self.analyse(&root)?;
        if self
            .component_ieee
            .get(self.component(root.position)?)
            .copied()
            .ok_or(LeafWalkEnd::Unresolved)?
        {
            return Err(LeafWalkEnd::Unresolved);
        }
        let mut finished = match self.enter(&root)? {
            LeafEntry::Count(count) => Some(count),
            LeafEntry::Pushed => None,
        };
        loop {
            if let Some(count) = finished.take() {
                let Some(frame) = self.stack.last_mut() else {
                    return Ok(count);
                };
                frame.total = frame.total.saturating_add(count);
            }
            let Some(frame) = self.stack.last_mut() else {
                return Err(LeafWalkEnd::Unresolved);
            };
            let expansion = Rc::clone(&frame.expansion);
            let at = frame.next;
            if let Some(child) = expansion.children.get(at) {
                frame.next += 1;
                finished = match self.enter(child)? {
                    LeafEntry::Count(count) => Some(count),
                    LeafEntry::Pushed => None,
                };
            } else if let Some(frame) = self.stack.pop() {
                self.leave(&frame)?;
                finished = Some(frame.total);
            }
        }
    }

    /// The first supplied leaf, by index, that is not the one the type
    /// derives for its place, and how: the pass follows the derivation in
    /// order, and at each place the next supplied entry must be the leaf
    /// derived there. A text leaf must carry its expected path and exactly
    /// one catalogued `text_profile` law; a recursion leaf must sit at its
    /// reentry with the `d` the reentered composite was entered at, and carry
    /// no law. An entry left over once every derived leaf is placed is
    /// unplaced. Must run after [`LeafWalk::count`] of `root`, with at least
    /// as many leaves supplied as that count. When every leaf fits, returns
    /// the `text_profile` each text leaf's type pins, in order.
    fn first_leaf_fault(
        &mut self,
        root: &CheckedNodeId,
        supplied: &[OperationLeafWire],
        text_laws: &[CheckedArtifactRef],
    ) -> Result<LeafShape, LeafWalkEnd> {
        let root = self.root_edge(root)?;
        let mut pins: Vec<Option<Box<str>>> = Vec::new();
        let mut path: Vec<Box<str>> = Vec::new();
        self.open = OpenComposites::default();
        let mut visited = self.visit(&root, &path, supplied, text_laws, &mut pins)?;
        'walk: loop {
            match visited {
                Visited::Fault(fault) => return Ok(Err(fault)),
                Visited::Done => {
                    // Back to the path of the node whose edge was visited.
                    let Some(frame) = self.stack.last() else {
                        break 'walk;
                    };
                    path.truncate(frame.path_len);
                }
                Visited::Descended => {}
            }
            visited = loop {
                let Some(frame) = self.stack.last_mut() else {
                    break 'walk;
                };
                let expansion = Rc::clone(&frame.expansion);
                if let Some(child) = expansion.children.get(frame.next) {
                    frame.next += 1;
                    self.meter
                        .room(&mut path, child.segments.len())
                        .map_err(LeafWalkEnd::Work)?;
                    for segment in &child.segments {
                        path.push(self.meter.boxed_str(segment).map_err(LeafWalkEnd::Work)?);
                    }
                    break self.visit(child, &path, supplied, text_laws, &mut pins)?;
                }
                if let Some(frame) = self.stack.pop() {
                    if frame.expansion.anchor == Anchor::Composite {
                        self.open.close(frame.position, frame.component);
                    }
                }
                if let Some(parent) = self.stack.last() {
                    path.truncate(parent.path_len);
                }
            };
        }
        Ok(match supplied.get(pins.len()) {
            None => Ok(pins),
            Some(leaf) if is_recursion_leaf(leaf) => Err(LeafFault::Member(pins.len(), "path")),
            Some(_) => Err(LeafFault::Unplaced(pins.len())),
        })
    }

    /// One edge of the derivation, entered with `path` ending in its segment:
    /// a text leaf or a reentry that derives a recursion leaf is compared
    /// with the next supplied entry; a node that derives nothing is skipped
    /// when its memoised count says so; any other is descended into. Every
    /// edge is one unit of work.
    fn visit(
        &mut self,
        edge: &LeafChild,
        path: &[Box<str>],
        supplied: &[OperationLeafWire],
        text_laws: &[CheckedArtifactRef],
        pins: &mut Vec<Option<Box<str>>>,
    ) -> Result<Visited, LeafWalkEnd> {
        self.charge()?;
        let placed = pins.len();
        if edge.kind == CheckedNodeKind::ScalarType(ScalarTypeForm::Text) {
            let pin = text_profile_pin(&edge.target, self)?.ok_or(LeafWalkEnd::Unresolved)?;
            let Some(leaf) = supplied.get(placed) else {
                return Ok(Visited::Fault(LeafFault::Missing));
            };
            let lawful = matches!(
                leaf.laws.as_slice(),
                [law] if law.role_class() == Some(LawRole::TextProfile)
                    && text_laws.contains(&law.definition)
            );
            if is_recursion_leaf(leaf) || !path_is(leaf, path, None) {
                return Ok(Visited::Fault(LeafFault::Member(placed, "path")));
            }
            if !lawful {
                return Ok(Visited::Fault(LeafFault::Member(placed, "laws")));
            }
            self.meter
                .push(pins, Some(pin))
                .map_err(LeafWalkEnd::Work)?;
            return Ok(Visited::Done);
        }
        let component = self.component(edge.position)?;
        if let Some(depth) = self.open.depth_of(edge.position) {
            if self.reaches_text(component)? {
                let Some(leaf) = supplied.get(placed) else {
                    return Ok(Visited::Fault(LeafFault::Missing));
                };
                let segment = self
                    .meter
                    .formatted(format_args!("recursion:{depth}"))
                    .map_err(LeafWalkEnd::Work)?;
                if !is_recursion_leaf(leaf) || !path_is(leaf, path, Some(&segment)) {
                    return Ok(Visited::Fault(LeafFault::Member(placed, "path")));
                }
                if !leaf.laws.is_empty() {
                    return Ok(Visited::Fault(LeafFault::Member(placed, "laws")));
                }
                self.meter.push(pins, None).map_err(LeafWalkEnd::Work)?;
            }
            return Ok(Visited::Done);
        }
        let expansion = self.expansion(edge.position)?;
        let closed = !self.open.touches(component);
        if expansion.children.is_empty() || (closed && self.memo.get(&edge.position) == Some(&0)) {
            return Ok(Visited::Done);
        }
        if expansion.anchor == Anchor::Composite {
            self.open
                .open(edge.position, component, path.len(), self.meter)
                .map_err(LeafWalkEnd::Work)?;
        }
        self.meter
            .push(
                &mut self.stack,
                LeafFrame {
                    position: edge.position,
                    component,
                    expansion,
                    next: 0,
                    total: 0,
                    closed,
                    path_len: path.len(),
                },
            )
            .map_err(LeafWalkEnd::Work)?;
        Ok(Visited::Descended)
    }
}

/// FSpec FR-322: for an entry naming a leaf source, `operation.leaves` lists,
/// in declaration order, one entry for every `text` leaf of the compared
/// type, each with that leaf's path (`field:<name>`, `member:<Name>`,
/// `position:<n>`, `inner`) and one `text_profile` law. A type that reaches
/// itself through a record, tuple or union is admitted (FR-038, "Recursive
/// compared types"): its text leaves are followed by, at each reentry into a
/// composite from which text is reachable, a recursion leaf `{path: p +
/// "recursion:<d>", laws: [], mode: null}`, as FSpec FR-322 "Structural leaf
/// walk" states and both V2 schemas admit. A type with no leaf takes
/// an empty list; fewer entries than derived leaves is `operation-law-missing`,
/// and then one in-order pass places each supplied entry: a leaf that is not
/// the one derived for its place (a wrong or misordered path, a recursion leaf
/// anywhere it is not derived), an extra one, or a text leaf whose laws are not
/// exactly one catalogued `text_profile` definition is
/// `operation-law-mismatch`; a leaf law the lock does not select is
/// `operation-law-unselected`. Each text leaf's `mode` must be a catalogued
/// `text_profile` mode (`operation-mode-mismatch` when absent, of another kind
/// or of an uncatalogued value) and equal the profile its text type pins
/// (`operation-mode-type-mismatch`); a recursion leaf carries no mode.
/// `result_inner` expects leaves only for a `set`, `bag` or `ordered_set`
/// result; any other result expects none, so a supplied leaf is a mismatch. A
/// compared type that has a node that does not resolve, a text leaf pinning no
/// profile, or an option or collection that leads back to itself with no
/// record or tuple between the two visits is `ill_typed`/`operator-ineligible`;
/// one too large for the work budget is the budget's refusal. A compared type
/// reaching `float32` or `float64` is ineligible even though those nodes add
/// no text leaf. A required compared type that cannot be resolved refuses at
/// `operation.leaves` rather than accepting an arbitrary leaf list.
fn check_leaf_count(
    application: Application<'_>,
    entry: &OperationCatalogEntry,
    operation: &OperationWire,
    graph: &Graph<'_>,
    lock: &CheckedPackageLockV2,
    catalog: &OperationCatalog,
    work: &mut OperationWork<'_, '_>,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let Graph {
        nodes,
        kinds,
        index,
        ..
    } = *graph;
    let Some(source) = entry.leaves.as_ref() else {
        return Ok(None);
    };
    let arguments = admitted_arguments(application, graph).unwrap_or_default();
    let operation_path = super::stage_storage::Path::root()
        .key("semantic_graph")
        .key("nodes")
        .index(application.position)
        .key("body")
        .key("operation");
    let operation_at = OperationPath::Read(operation_path);
    let at = OperationPath::Read(operation_path.key("leaves"));
    let ineligible = |path| {
        Ok(Some(application.refuse(
            CheckedPackageRefusalCode::IllTyped,
            path,
            CheckedPackageRefusalCause::OperatorIneligible,
        )))
    };
    // Outer `None`: a required type could not be resolved. Inner `None`:
    // this admitted result kind has no leaf source (a sequence, for example).
    let compared: Option<Option<CheckedNodeId>> = match source {
        CatalogLeafSource::OperandZero => arguments
            .first()
            .and_then(|argument| operand_type_node_typed(argument, nodes, kinds, index))
            .map(|id| work.meter.clone_id(id))
            .transpose()?
            .map(Some),
        CatalogLeafSource::InnerZero => {
            match arguments
                .first()
                .and_then(|argument| operand_type_node_typed(argument, nodes, kinds, index))
            {
                Some(ty) => {
                    inner_type(ty, graph, work.meter, work.structural, &operation_at)?.map(Some)
                }
                None => None,
            }
        }
        CatalogLeafSource::ResultInner => {
            let result = graph
                .terms
                .get(application.position)
                .and_then(Option::as_ref)
                .and_then(|term| match term {
                    CheckedTerm::Application { result_type, .. } => Some(result_type),
                    _ => None,
                });
            match result {
                Some(result) => {
                    match work
                        .structural
                        .resolve(result, graph, work.meter, &operation_at)?
                    {
                        Some((
                            _,
                            CheckedNodeKind::CompositeType(
                                CompositeTypeForm::Set
                                | CompositeTypeForm::Bag
                                | CompositeTypeForm::OrderedSet,
                            ),
                        )) => {
                            inner_type(result, graph, work.meter, work.structural, &operation_at)?
                                .map(Some)
                        }
                        Some(_) => Some(None),
                        None => None,
                    }
                }
                None => None,
            }
        }
        _ => return ineligible(at.pointer()),
    };
    let Some(compared) = compared else {
        return ineligible(at.pointer());
    };
    let Some(compared) = compared else {
        return if operation.leaves.is_empty() {
            Ok(None)
        } else {
            Ok(Some(application.refuse(
                CheckedPackageRefusalCode::InvalidPackage,
                at.index(0),
                CheckedPackageRefusalCause::OperationLawMismatch,
            )))
        };
    };
    let mut walk = LeafWalk::new(
        *graph,
        work.meter,
        work.structural,
        at.clone(),
        operation_at,
    );
    let refuse = |code, path: JsonPointer, cause| Ok(Some(application.refuse(code, path, cause)));
    let walked = walk.count(&compared).and_then(|derived| {
        if operation.leaves.len() < derived {
            return Ok(Err(LeafFault::Missing));
        }
        let text_laws = catalog
            .law_role_definitions(LawRole::TextProfile)
            .unwrap_or_default();
        walk.first_leaf_fault(&compared, &operation.leaves, text_laws)
    });
    match walked {
        Ok(Err(LeafFault::Missing)) => refuse(
            CheckedPackageRefusalCode::InvalidPackage,
            at.pointer(),
            CheckedPackageRefusalCause::OperationLawMissing,
        ),
        Ok(Err(LeafFault::Unplaced(leaf))) => refuse(
            CheckedPackageRefusalCode::InvalidPackage,
            at.index(leaf),
            CheckedPackageRefusalCause::OperationLawMismatch,
        ),
        Ok(Err(LeafFault::Member(leaf, member))) => refuse(
            CheckedPackageRefusalCode::InvalidPackage,
            at.index(leaf).key(member),
            CheckedPackageRefusalCause::OperationLawMismatch,
        ),
        Ok(Ok(pins)) => {
            // Every leaf now carries its one catalogued law; the lock must
            // select it, then each mode must be a catalogued `text_profile`
            // and the profile its leaf's type pins.
            let unselected = operation.leaves.iter().position(|leaf| {
                leaf.laws
                    .first()
                    .is_some_and(|law| !lock.definition_selections.contains(&law.definition))
            });
            if let Some(leaf) = unselected {
                return refuse(
                    CheckedPackageRefusalCode::InvalidPackage,
                    at.index(leaf).key("laws").index(0).key("definition"),
                    CheckedPackageRefusalCause::OperationLawUnselected,
                );
            }
            for (at_leaf, (leaf, pin)) in operation.leaves.iter().zip(&pins).enumerate() {
                let leaf_at = || at.index(at_leaf);
                let admitted = match &leaf.mode {
                    // A recursion leaf carries no mode.
                    Some(_) if pin.is_none() => Err(leaf_at().key("mode")),
                    None if pin.is_none() => Ok(()),
                    None => Err(leaf_at().key("mode")),
                    Some(mode) if mode.kind_class() != Some(OperationModeKind::TextProfile) => {
                        Err(leaf_at().key("mode").key("kind"))
                    }
                    Some(mode)
                        if !catalog
                            .mode_value_admitted(OperationModeKind::TextProfile, &mode.value) =>
                    {
                        Err(leaf_at().key("mode").key("value"))
                    }
                    Some(_) => Ok(()),
                };
                if let Err(path) = admitted {
                    return refuse(
                        CheckedPackageRefusalCode::InvalidPackage,
                        path,
                        CheckedPackageRefusalCause::OperationModeMismatch,
                    );
                }
            }
            for (at_leaf, (leaf, pin)) in operation.leaves.iter().zip(&pins).enumerate() {
                let Some(pin) = pin else { continue };
                if leaf.mode.as_ref().is_some_and(|mode| mode.value != *pin) {
                    return refuse(
                        CheckedPackageRefusalCode::InvalidPackage,
                        at.clone().index(at_leaf).key("mode").key("value"),
                        CheckedPackageRefusalCause::OperationModeTypeMismatch,
                    );
                }
            }
            Ok(None)
        }
        Err(LeafWalkEnd::Unresolved) => refuse(
            CheckedPackageRefusalCode::IllTyped,
            at.pointer(),
            CheckedPackageRefusalCause::OperatorIneligible,
        ),
        Err(LeafWalkEnd::Work(failure)) => Err(failure),
    }
}

#[cfg(test)]
mod tests {
    use super::super::operation_catalog::operation_catalog;
    use super::super::CheckedSelectionRole;
    use super::{
        admitted_arguments, check_member_result, conforms_to_type, is_type_shaped, operand_family,
        operand_type_node_typed, operation_defect, Application, ApplicationOperator, CheckedNodeId,
        CheckedNodeKind, CheckedNodeTag, CheckedPackageLockV2, CheckedPackageRefusalCause,
        CheckedPackageRefusalCode, CheckedSemanticNodeV2, DependencyReferences, ExpressionForm,
        Graph, LawRole, MemberKind, ModelOwners, OperationWire, StructuralTypes,
        SuppliedDependencies, TemporalForm, ValidationFailure, WorkMeter,
    };
    use crate::checked_package::shared::{
        CheckedArtifactRef, CheckedPackageLimit, CheckedSelection, JsonPointer,
    };
    use ix_trace_rs::trace;
    use serde_json::{json, Value};

    /// FR-322 rule 5 reports the conflict whose later member is first in
    /// graph order, not the one a group sort reaches first or last.
    #[trace("TC-048", "FR-322-AC-492", "FR-038-AC-583")]
    #[test]
    fn the_earliest_alias_conflict_is_reported() {
        // Alias ("p", "b") conflicts at position 3 (earlier 0); ("p", "a")
        // conflicts at position 5 (earlier 1); ("p", "c") does not conflict.
        let mut rows = vec![
            (("p", "b"), &1, 0),
            (("p", "a"), &1, 1),
            (("p", "c"), &1, 2),
            (("p", "b"), &2, 3),
            (("p", "c"), &1, 4),
            (("p", "a"), &2, 5),
        ];
        assert_eq!(super::first_alias_conflict(&mut rows), Some((3, 0)));
        let mut calm = vec![
            (("p", "a"), &1, 0),
            (("p", "a"), &1, 1),
            (("p", "b"), &2, 2),
        ];
        assert_eq!(super::first_alias_conflict(&mut calm), None);
        // The conflict names the first differing member of its group.
        let mut three = vec![
            (("p", "a"), &1, 0),
            (("p", "a"), &1, 4),
            (("p", "a"), &2, 7),
            (("p", "a"), &3, 9),
        ];
        assert_eq!(super::first_alias_conflict(&mut three), Some((7, 0)));
    }

    #[trace("TC-472", "FR-038-AC-508", "FR-038-AC-511")]
    #[test]
    fn correspondence_member_work_denial_builds_only_a_paid_pointer() {
        use super::super::{
            NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource, PackageReadResource,
            PackageReadStage,
        };

        let body = json!({
            "term": "model_correspondence",
            "literal_types": [node_id('t')],
            "members": [{"type_ref": 0, "value": 7}, {"type_ref": 0, "value": 8}],
        });
        let nodes = [
            graph_node(
                'c',
                "correspondence",
                "model_correspondence",
                &node_id('t'),
                body,
            ),
            scalar_type_node('t', "integer"),
        ];
        let graph = Graph {
            nodes: &nodes,
            kinds: &kinds_of(&nodes),
            index: &[(&nodes[0].node_id, 0), (&nodes[1].node_id, 1)]
                .into_iter()
                .collect(),
            structural_keys: &[],
            terms: &decoded_terms(&nodes),
        };
        let owners = ModelOwners::default();
        let path = "/semantic_graph/nodes/0/body/members/1";
        let bytes = path.len() as u64;
        for (storage, expected, requested) in [(bytes - 1, None, 0), (bytes, Some(path), bytes)] {
            let mut budget = NativeJoinBudget::new(1, 0).with_read_storage_limit(storage);
            let mut result = None;
            let allocation = allocation_counter::measure(|| {
                let mut meter = WorkMeter::over(&mut budget);
                meter.at_node(0, "correspondence");
                result = Some(super::literal_defect(
                    &nodes[0], 0, &graph, &owners, &mut meter,
                ));
            });
            let Some(Err(ValidationFailure::Budget(stop))) = result else {
                panic!("the second member must exhaust work: {result:?}");
            };
            assert_eq!(stop.resource, PackageReadResource::Work);
            assert_eq!(stop.amount, 1);
            assert_eq!(stop.path.as_ref().map(JsonPointer::as_str), expected);
            assert_eq!(budget.consumed().work, 1);
            assert_eq!(
                budget.first_unpaid_locus(),
                Some(NativeJoinLocus {
                    source: NativeJoinLocusSource::PackageRead(PackageReadStage::Graph, 0),
                    form: "correspondence",
                })
            );
            assert_eq!(allocation.bytes_total, requested);
            assert_eq!(budget.read_storage_consumed(), requested);
        }
    }

    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn presence_refusal_prepays_the_pointer_and_owned_node_locus() {
        let id = super::super::test_support::id('a');
        let node: CheckedSemanticNodeV2 = serde_json::from_value(json!({
            "node_id":id,"schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"expression","semantic_form":"query","semantic_type":id,
            "dependencies":[],"occurrences":[{"role":"expression","ordinal":0}],
            "body":{"term":"aggregate","members":[]}
        }))
        .expect("typed metadata fixture");
        let application = Application {
            node: &node,
            position: 13,
        };
        let run = |limit| {
            let mut budget =
                crate::NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
            let mut outcome = None;
            let measured = allocation_counter::measure(|| {
                let mut meter = WorkMeter::over(&mut budget);
                outcome = Some(
                    application.refuse_read(
                        CheckedPackageRefusalCode::IllTyped,
                        application
                            .read_node()
                            .key("body")
                            .key("arguments")
                            .index(3),
                        CheckedPackageRefusalCause::TypeMismatch,
                        &mut meter,
                    ),
                );
            });
            (outcome.expect("ran"), measured.bytes_total, budget)
        };
        let (refused, allocated, budget) = run(u64::MAX);
        let charged = budget.read_storage_consumed();
        assert_eq!(allocated, charged);
        assert!(matches!(&refused, ValidationFailure::Refused(failure)
            if failure.code == CheckedPackageRefusalCode::IllTyped
                && failure.cause == Some(CheckedPackageRefusalCause::TypeMismatch)
                && failure.primary_path().is_some_and(|path| path.as_str() == "/semantic_graph/nodes/13/body/arguments/3")
                && failure.locus.as_ref() == Some(&node.node_id)));
        let (exact, allocated, budget) = run(charged);
        assert_eq!(exact, refused);
        assert_eq!(allocated, budget.read_storage_consumed());
        let (short, allocated, budget) = run(charged - 1);
        assert!(matches!(short, ValidationFailure::Budget(_)));
        assert_eq!((allocated, budget.read_storage_consumed()), (0, 0));
        assert_eq!(
            budget.first_unpaid_read_storage(),
            Some(u128::from(charged))
        );
    }

    #[trace("TC-048", "FR-038-AC-100", "TC-472", "FR-038-AC-510", "FR-038-AC-511")]
    #[test]
    fn case_placement_faults_prepay_paths_and_node_copies_before_allocation() {
        use crate::checked_package::v2::{CheckedPackagePendingOutcome, NativeJoinBudget};
        use CheckedPackageRefusalCause::OperatorIneligible;
        use CheckedPackageRefusalCode::{IllTyped, InvalidSemanticGraph};
        for (tag, form, operator, expected_fault) in [
            (
                "expression",
                "case",
                "unary",
                Some((InvalidSemanticGraph, None, "/body")),
            ),
            (
                "expression",
                "call",
                "case",
                Some((InvalidSemanticGraph, None, "/body")),
            ),
            (
                "function",
                "pure_function",
                "case",
                Some((IllTyped, Some(OperatorIneligible), "")),
            ),
            ("expression", "case", "case", None),
            ("expression", "call", "unary", None),
        ] {
            let identity = if operator == "case" {
                "filament.op.control.case"
            } else {
                "filament.op.boolean.not"
            };
            let mut node = application_node(identity, operator);
            node.node_tag = tag.into();
            node.semantic_form = form.into();
            let nodes = [node];
            let kinds = kinds_of(&nodes);
            let terms = decoded_terms(&nodes);
            assert!(terms[0].is_some(), "the existing fixture decodes");
            let index: GraphIndex<'_> = [(&nodes[0].node_id, 0)].into_iter().collect();
            let graph = Graph {
                nodes: &nodes,
                kinds: &kinds,
                terms: &terms,
                index: &index,
                structural_keys: &[],
            };
            let run = |budget: &mut NativeJoinBudget| {
                let mut outcome = None;
                let allocated = allocation_counter::measure(|| {
                    outcome = Some(super::case_placement_defect(
                        0,
                        &graph,
                        &mut WorkMeter::over(budget),
                    ));
                })
                .bytes_total;
                (outcome.unwrap(), allocated)
            };
            let Some((code, cause, suffix)) = expected_fault else {
                let mut budget = NativeJoinBudget::new(0, 0);
                assert_eq!(run(&mut budget), (None, 0));
                assert_eq!(budget.read_storage_consumed(), 0);
                assert_eq!(budget.consumed().work, 0);
                assert_eq!(budget.take_paid(), None);
                assert_eq!(budget.take_pending(), None);
                continue;
            };
            let mut ample = NativeJoinBudget::new(0, 0).with_read_storage_limit(u64::MAX);
            let (expected, allocated) = run(&mut ample);
            let Some(ValidationFailure::Refused(refusal)) = &expected else {
                panic!("placement fault")
            };
            assert_eq!(refusal.code, code);
            assert_eq!(refusal.cause, cause);
            assert_eq!(
                refusal.primary_path().unwrap().as_str(),
                format!("/semantic_graph/nodes/0{suffix}")
            );
            assert_eq!(refusal.locus.as_ref(), Some(&nodes[0].node_id));
            let required = ample.read_storage_consumed();
            assert_eq!(allocated, required);
            assert_eq!(
                ample.take_paid(),
                Some(CheckedPackagePendingOutcome::Refused(code))
            );
            assert_eq!(ample.consumed().work, 0);
            let mut exact = NativeJoinBudget::new(0, 0).with_read_storage_limit(required);
            assert_eq!(run(&mut exact), (expected.clone(), required));
            for limit in [0, required - 1] {
                let mut short = NativeJoinBudget::new(0, 0).with_read_storage_limit(limit);
                assert!(matches!(
                    run(&mut short),
                    (Some(ValidationFailure::Budget(_)), 0)
                ));
                assert_eq!(short.read_storage_consumed(), 0);
                assert_eq!(
                    short.first_unpaid_read_storage(),
                    Some(u128::from(required))
                );
                assert_eq!(
                    short.first_unpaid_locus(),
                    Some(super::super::NativeJoinLocus {
                        source: super::super::NativeJoinLocusSource::PackageRead(
                            super::super::PackageReadStage::Graph,
                            0
                        ),
                        form: "diagnostic",
                    })
                );
                assert_eq!(
                    short.take_pending(),
                    Some(CheckedPackagePendingOutcome::Refused(code))
                );
                assert_eq!(short.consumed().work, 0);
            }
            let mut repeated = NativeJoinBudget::new(0, 0).with_read_storage_limit(2 * required);
            assert_eq!(run(&mut repeated), (expected.clone(), required));
            assert_eq!(run(&mut repeated), (expected, required));
            assert_eq!(repeated.read_storage_consumed(), 2 * required);
            assert_eq!(repeated.consumed().work, 0);
            assert_eq!(repeated.first_unpaid_read_storage(), None);
        }
    }

    fn edit_body(node: &mut CheckedSemanticNodeV2, edit: impl FnOnce(&mut Value)) {
        let mut body = node.body.to_value();
        edit(&mut body);
        node.body =
            super::super::CheckedJson::from_serializable(&body).expect("edited body is canonical");
    }

    fn decoded_terms(nodes: &[CheckedSemanticNodeV2]) -> Vec<Option<super::CheckedTerm>> {
        nodes
            .iter()
            .map(|node| super::CheckedTerm::decode_admitted(&node.body.to_value()).ok())
            .collect()
    }

    fn pointer(text: &str) -> JsonPointer {
        JsonPointer::parse(text).expect("test pointer")
    }

    fn assert_work(
        result: Result<Option<ValidationFailure>, ValidationFailure>,
        limit: u64,
        consumed: u64,
    ) {
        let Err(ValidationFailure::Incomplete(incomplete)) = result else {
            panic!("expected typed Work, got {result:?}");
        };
        assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
        assert_eq!(incomplete.limit, limit);
        assert_eq!(incomplete.consumed, consumed);
        assert_eq!(consumed, limit + 1);
        assert!(matches!(
            incomplete.path,
            Some(ref path)
                if path == &pointer("/semantic_graph/nodes/0/body/operation")
                    || path == &pointer("/semantic_graph/nodes/0/body/operation/leaves")
        ));
    }

    /// The located refusal `operation_defect` builds, at `path`.
    fn refused_at(
        code: CheckedPackageRefusalCode,
        path: &str,
        cause: Option<CheckedPackageRefusalCause>,
        locus: CheckedNodeId,
    ) -> ValidationFailure {
        ValidationFailure::refused_at(code, pointer(path), cause, locus)
    }
    use super::super::graph_storage::GraphIndex;
    use std::collections::BTreeMap;

    fn relationship_member_outcome(
        relation: Value,
        role: &str,
        receiver_type: &str,
        operation_identity: &str,
        result_key: &CheckedNodeId,
    ) -> Option<(
        CheckedPackageRefusalCode,
        CheckedPackageRefusalCause,
        String,
    )> {
        relationship_member_outcome_with_graph(
            relation,
            role,
            receiver_type,
            operation_identity,
            result_key,
            |_, _, _| {},
        )
        .0
    }

    fn relationship_member_outcome_with_graph(
        relation: Value,
        role: &str,
        receiver_type: &str,
        operation_identity: &str,
        result_key: &CheckedNodeId,
        configure: impl FnOnce(&mut Vec<CheckedSemanticNodeV2>, &mut Vec<CheckedNodeKind>, &mut Value),
    ) -> (
        Option<(
            CheckedPackageRefusalCode,
            CheckedPackageRefusalCause,
            String,
        )>,
        u64,
    ) {
        use crate::checked_package::v2::model_members::{
            declaration_id, tests as model_tests, DeclarationForm, MemberType,
        };
        let destination_name = if relation["targetEnd"]["role"].as_str() == Some(role) {
            relation["sourceEnd"]["type"].as_str()
        } else {
            relation["targetEnd"]["type"].as_str()
        }
        .expect("selected relationship destination type")
        .to_owned();
        let model = model_tests::read(&model_tests::relationship_document(vec![relation]))
            .expect("selected document admits");
        let mut meter = WorkMeter::new(100_000);
        let identity = "acme/orders";
        let widget = "ix://acme/orders/Widget";
        let gadget = "ix://acme/orders/Gadget";
        let relationship = "ix://acme/orders/relationship/Widget-links-Gadget";
        let keys = [widget, gadget, relationship].map(|name| {
            let form = if name == relationship {
                DeclarationForm::Relationship
            } else {
                DeclarationForm::ObjectType
            };
            declaration_id(identity, form, name)
        });
        let [widget_key, gadget_key, relationship_key] = &keys;
        let destination_key =
            declaration_id(identity, DeclarationForm::ObjectType, &destination_name);
        let receiver_key = if receiver_type == widget {
            widget_key
        } else {
            gadget_key
        };
        let reference_key = MemberType::Reference(receiver_key.clone())
            .node_id("checked")
            .expect("reference ID");
        let id = |node: &CheckedNodeId| json!(node);
        let mut operation = plain_operation(operation_identity);
        operation["member"] = json!({
            "kind": "relationship_end", "declaration": id(relationship_key), "name": role,
            "destination_type": id(&destination_key),
        });
        let operator = if operation_identity == "filament.op.model.reaches" {
            "reaches"
        } else {
            "query"
        };
        let mut application = custom_application_node(
            operator,
            operation.clone(),
            vec![json!({"term": "reference", "target": id(&node_id('r'))})],
        );
        if operation_identity == "filament.op.model.reaches" {
            edit_body(&mut application, |body| {
                body["arguments"]
                    .as_array_mut()
                    .expect("arguments")
                    .push(json!({"term": "reference", "target": id(&node_id('r'))}));
            });
        }
        edit_body(&mut application, |body| {
            body["result_type"] = id(result_key)
        });
        let object = |key: &CheckedNodeId, name: &str| {
            let mut node = graph_node(
                'o',
                "model",
                "object_type",
                &node_id('o'),
                json!({"term": "aggregate", "members": []}),
            );
            node.node_id = key.clone();
            node.semantic_type = node.node_id.clone();
            node.owner = Some(
                serde_json::from_value(json!({
                    "kind": "model", "identity": identity, "node": name,
                }))
                .expect("owner"),
            );
            node
        };
        let mut relation_node = graph_node(
            'l',
            "relation",
            "relationship",
            &node_id('l'),
            json!({"term": "aggregate", "members": []}),
        );
        relation_node.node_id = relationship_key.clone();
        relation_node.semantic_type = relation_node.node_id.clone();
        relation_node.owner = Some(
            serde_json::from_value(json!({
                "kind": "model", "identity": identity, "node": relationship,
            }))
            .expect("owner"),
        );
        let mut reference_node = graph_node(
            'e',
            "composite_type",
            "reference",
            &node_id('e'),
            json!({"term": "aggregate", "members": [{"term": "reference", "target": id(receiver_key)}]}),
        );
        reference_node.node_id = reference_key;
        reference_node.semantic_type = reference_node.node_id.clone();
        let mut parameter = graph_node(
            'r',
            "value",
            "parameter",
            &reference_node.node_id,
            json!({"term": "aggregate", "members": []}),
        );
        parameter.node_id = node_id('r');
        let mut nodes = vec![
            application,
            object(widget_key, widget),
            object(gadget_key, gadget),
            relation_node,
            reference_node,
            parameter,
        ];
        let mut kinds = kinds_of(&nodes);
        configure(&mut nodes, &mut kinds, &mut operation);
        edit_body(&mut nodes[0], |body| body["operation"] = operation.clone());
        if !nodes.iter().any(|node| node.node_id == *result_key) {
            let boolean = result_key == &MemberType::Boolean.node_id("checked").expect("boolean");
            let mut result_node = graph_node(
                't',
                if boolean {
                    "scalar_type"
                } else {
                    "composite_type"
                },
                if boolean { "boolean" } else { "reference" },
                result_key,
                json!({"term": "aggregate", "members": []}),
            );
            result_node.node_id = result_key.clone();
            result_node.semantic_type = result_key.clone();
            kinds.extend(kinds_of(std::slice::from_ref(&result_node)));
            nodes.push(result_node);
        }
        let structural_keys: Vec<_> = nodes
            .iter()
            .map(|node| std::sync::Arc::new(node.node_id.clone()))
            .collect();
        // This isolated operation test predates the indexed package envelope.
        // Give its structural model-member IDs consistent flat fixture IDs
        // before typed wire decoding; the selected model owner/name joins are
        // still exercised by the operation checker below.
        let mut fixture_ids = std::collections::BTreeMap::new();
        for node in &mut nodes {
            let mut value = serde_json::to_value(&*node).expect("raw fixture node");
            flatten_fixture_ids(&mut value, &mut fixture_ids);
            *node = serde_json::from_value(value).expect("flat fixture node");
        }
        flatten_fixture_ids(&mut operation, &mut fixture_ids);
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(at, node)| (&node.node_id, at))
            .collect();
        let owners =
            ModelOwners::new(std::slice::from_ref(&model), &nodes, |_| Ok(())).expect("owners");
        let mut terms = decoded_terms(&nodes);
        if let Some(super::CheckedTerm::Application { result_type, .. }) =
            terms.get_mut(0).and_then(Option::as_mut)
        {
            *result_type = translated_fixture_result(result_key, &fixture_ids);
        }
        let graph = Graph {
            nodes: &nodes,
            terms: &terms,
            kinds: &kinds,
            index: &index,
            structural_keys: &structural_keys,
        };
        let operation: super::OperationWire = serde_json::from_value(operation).expect("operation");
        let outcome = super::check_relationship_member(
            Application {
                node: &nodes[0],
                position: 0,
            },
            &operation,
            &graph,
            &owners,
            &mut meter,
        )
        .expect("work budget")
        .map(|failure| match failure {
            ValidationFailure::Refused(refusal) => (
                refusal.code,
                refusal.cause.expect("typed cause"),
                refusal.loci[0].path.clone().expect("path").to_string(),
            ),
            other => panic!("expected refusal, got {other:?}"),
        });
        (outcome, meter.consumed())
    }

    fn flatten_fixture_ids(
        value: &mut Value,
        aliases: &mut std::collections::BTreeMap<String, Value>,
    ) {
        match value {
            Value::Object(object)
                if object.len() == 3
                    && object.contains_key("package")
                    && object.contains_key("path")
                    && object.contains_key("ordinal") =>
            {
                let nested = object["path"]
                    .as_array()
                    .is_some_and(|path| path.iter().any(Value::is_object));
                if nested {
                    let key = serde_json::to_string(&*object).expect("fixture node id");
                    let next = aliases.len();
                    *value = aliases
                        .entry(key)
                        .or_insert_with(|| {
                            json!({
                                "package": object["package"],
                                "path": [format!("fixture-{next}")],
                                "ordinal": object["ordinal"],
                            })
                        })
                        .clone();
                }
            }
            Value::Object(object) => {
                for member in object.values_mut() {
                    flatten_fixture_ids(member, aliases);
                }
            }
            Value::Array(array) => {
                for member in array {
                    flatten_fixture_ids(member, aliases);
                }
            }
            _ => {}
        }
    }

    fn translated_fixture_result(
        id: &CheckedNodeId,
        aliases: &std::collections::BTreeMap<String, Value>,
    ) -> CheckedNodeId {
        let key = serde_json::to_string(&serde_json::to_value(id).expect("model fixture id"))
            .expect("model fixture key");
        if let Some(alias) = aliases.get(&key) {
            return CheckedNodeId::from_value(alias).expect("flat model fixture id");
        }
        let mut translated = id.clone();
        for segment in &mut translated.path {
            if let crate::checked_package::shared::CheckedNodePathSegment::Node(operand) = segment {
                *operand = std::sync::Arc::new(translated_fixture_result(operand, aliases));
            }
        }
        translated
    }

    /// Exercise the real caller with a checked selected model and its real owners.
    /// Only this private graph's retained kind/raw metadata are damaged below;
    /// the mismatched states do not claim package admission.
    #[trace("TC-048", "FR-038-AC-274")]
    #[test]
    fn tc_048_relationship_population_caller_uses_retained_kind() {
        use crate::checked_package::v2::model_members::{
            declaration_id, tests as model_tests, DeclarationForm, MemberType,
        };
        use crate::checked_package::v2::{BoundedDomainForm, CompositeTypeForm};
        let mut relation = model_tests::relationship();
        relation["targetEnd"]["type"] = json!("ix://acme/orders/Widget");
        let boolean = MemberType::Boolean.node_id("checked").expect("boolean key");
        let widget = "ix://acme/orders/Widget";
        let gadget = "ix://acme/orders/Gadget";
        let run = |raw_population: bool,
                   typed_population: bool,
                   population_object: &str,
                   destination_label: &str| {
            relationship_member_outcome_with_graph(
                relation.clone(),
                "links",
                widget,
                "filament.op.model.reaches",
                &boolean,
                |nodes, kinds, operation| {
                    operation["member"]["destination_type"] = json!(declaration_id(
                        "acme/orders",
                        DeclarationForm::ObjectType,
                        destination_label,
                    ));
                    let reference = if population_object == widget {
                        nodes[4].node_id.clone()
                    } else {
                        let object = declaration_id(
                            "acme/orders",
                            DeclarationForm::ObjectType,
                            population_object,
                        );
                        let reference = MemberType::Reference(object.clone())
                            .node_id("checked")
                            .expect("population reference key");
                        let mut reference_node = graph_node(
                            'g',
                            "composite_type",
                            "reference",
                            &reference,
                            json!({"term": "aggregate", "members": [
                                {"term": "reference", "target": object}
                            ]}),
                        );
                        reference_node.node_id = reference.clone();
                        reference_node.semantic_type = reference.clone();
                        kinds.push(CheckedNodeKind::CompositeType(CompositeTypeForm::Reference));
                        nodes.push(reference_node);
                        reference
                    };
                    let set = graph_node(
                        'c',
                        "composite_type",
                        "set",
                        &node_id('c'),
                        json!({"term": "aggregate", "members": [
                            {"term": "reference", "target": reference}
                        ]}),
                    );
                    let mut population = graph_node(
                        'd',
                        "bounded_domain",
                        "model_population",
                        &set.node_id,
                        json!({"term": "aggregate", "members": [
                            {"term": "binding", "name": "max", "value": {
                                "term": "literal", "type": node_id('f'),
                                "value_kind": "integer", "value": "3"
                            }}
                        ]}),
                    );
                    population.occurrences = serde_json::from_value(json!([
                        {"role": "type", "ordinal": 0}
                    ]))
                    .expect("type occurrence");
                    operation["member"]["population"] = json!(population.node_id);
                    let population_kind = if typed_population {
                        CheckedNodeKind::BoundedDomain(BoundedDomainForm::ModelPopulation)
                    } else {
                        CheckedNodeKind::BoundedDomain(BoundedDomainForm::IntegerRange)
                    };
                    if !raw_population {
                        population.node_tag = "scalar_type".into();
                        population.semantic_form = "integer".into();
                    }
                    kinds.push(CheckedNodeKind::CompositeType(CompositeTypeForm::Set));
                    kinds.push(population_kind);
                    nodes.extend([set, population]);
                },
            )
        };
        let baseline = run(true, true, widget, gadget);
        assert_eq!(
            baseline.0, None,
            "the role-end population admits despite a different destination label"
        );
        assert_eq!(
            run(true, true, widget, widget).0,
            baseline.0,
            "changing only the producer destination label cannot change the population check"
        );
        let wrong_object = run(true, true, gadget, gadget);
        assert_eq!(
            wrong_object.0,
            Some((
                CheckedPackageRefusalCode::IllTyped,
                CheckedPackageRefusalCause::OperatorIneligible,
                "/semantic_graph/nodes/0/body/operation/member/population".into(),
            )),
            "matching the destination label must not admit the wrong role-end type"
        );
        let raw_nonpopulation = run(false, true, widget, gadget);
        assert_eq!(
            raw_nonpopulation, baseline,
            "retained population kind preserves result and actual work"
        );
        let typed_nonpopulation = run(true, false, widget, gadget);
        assert_eq!(
            typed_nonpopulation.0,
            Some((
                CheckedPackageRefusalCode::IllTyped,
                CheckedPackageRefusalCause::OperatorIneligible,
                "/semantic_graph/nodes/0/body/operation/member/population".into(),
            ))
        );
        println!(
            "relationship_population_caller baseline_work={} raw_mismatch_work={} typed_mismatch_work={}",
            baseline.1, raw_nonpopulation.1, typed_nonpopulation.1
        );
    }

    #[trace(
        "TC-048",
        "FR-038-AC-169",
        "FR-038-AC-170",
        "FR-038-AC-171",
        "FR-038-AC-172"
    )]
    #[test]
    fn tc_048_relationship_end_binding_resolves_roles_before_navigation_and_reachability() {
        use crate::checked_package::v2::model_members::{
            declaration_id, tests::relationship, DeclarationForm, MemberType,
        };
        let widget = declaration_id(
            "acme/orders",
            DeclarationForm::ObjectType,
            "ix://acme/orders/Widget",
        );
        let gadget = declaration_id(
            "acme/orders",
            DeclarationForm::ObjectType,
            "ix://acme/orders/Gadget",
        );
        let reference = MemberType::Reference(gadget)
            .node_id("checked")
            .expect("reference");
        let option = MemberType::Option(Box::new(MemberType::Reference(widget.clone())))
            .node_id("checked")
            .expect("option");
        let boolean = MemberType::Boolean.node_id("checked").expect("boolean");
        let navigate = "filament.op.model.navigate";
        assert_eq!(
            relationship_member_outcome(
                relationship(),
                "links",
                "ix://acme/orders/Widget",
                navigate,
                &reference
            ),
            None
        );
        assert_eq!(
            relationship_member_outcome(
                relationship(),
                "linkedBy",
                "ix://acme/orders/Gadget",
                navigate,
                &option
            ),
            None
        );
        assert_eq!(
            relationship_member_outcome(
                relationship(),
                "absent",
                "ix://acme/orders/Gadget",
                navigate,
                &node_id('w')
            ),
            Some((
                CheckedPackageRefusalCode::MissingDeclaration,
                CheckedPackageRefusalCause::MissingName,
                "/semantic_graph/nodes/0/body/operation/member/name".into()
            ))
        );
        assert_eq!(
            relationship_member_outcome(
                relationship(),
                "links",
                "ix://acme/orders/Gadget",
                navigate,
                &reference
            ),
            Some((
                CheckedPackageRefusalCode::IllTyped,
                CheckedPackageRefusalCause::OperatorIneligible,
                "/semantic_graph/nodes/0/body/arguments/0".into()
            ))
        );
        assert_eq!(
            relationship_member_outcome(
                relationship(),
                "links",
                "ix://acme/orders/Widget",
                navigate,
                &node_id('w')
            ),
            Some((
                CheckedPackageRefusalCode::IllTyped,
                CheckedPackageRefusalCause::OperatorIneligible,
                "/semantic_graph/nodes/0/body/result_type".into()
            ))
        );
        let mut direction = relationship();
        direction["direction"] = json!("source-to-target");
        assert_eq!(
            relationship_member_outcome(
                direction,
                "linkedBy",
                "ix://acme/orders/Gadget",
                navigate,
                &option
            ),
            Some((
                CheckedPackageRefusalCode::IllTyped,
                CheckedPackageRefusalCause::OperatorIneligible,
                "/semantic_graph/nodes/0/body/operation/member/name".into()
            ))
        );
        for multiplicity in [
            json!({"lower": 0, "ordered": false, "unique": true}),
            json!({"lower": 0, "upper": 1, "ordered": true, "unique": true}),
        ] {
            let mut relation = relationship();
            relation["targetEnd"]["multiplicity"] = multiplicity;
            assert_eq!(
                relationship_member_outcome(
                    relation,
                    "links",
                    "ix://acme/orders/Widget",
                    navigate,
                    &reference
                ),
                Some((
                    CheckedPackageRefusalCode::UnsupportedConstruct,
                    CheckedPackageRefusalCause::ExpressionForm,
                    "/semantic_graph/nodes/0/body/operation/member/name".into()
                ))
            );
        }
        let mut self_relationship = relationship();
        self_relationship["targetEnd"]["type"] = json!("ix://acme/orders/Widget");
        assert_eq!(
            relationship_member_outcome(
                self_relationship.clone(),
                "links",
                "ix://acme/orders/Widget",
                "filament.op.model.reaches",
                &boolean
            ),
            None
        );
        assert_eq!(
            relationship_member_outcome(
                self_relationship,
                "links",
                "ix://acme/orders/Widget",
                "filament.op.model.reaches",
                &node_id('w')
            ),
            Some((
                CheckedPackageRefusalCode::IllTyped,
                CheckedPackageRefusalCause::OperatorIneligible,
                "/semantic_graph/nodes/0/body/result_type".into()
            ))
        );
        assert_eq!(
            relationship_member_outcome(
                relationship(),
                "links",
                "ix://acme/orders/Widget",
                "filament.op.model.reaches",
                &boolean
            ),
            Some((
                CheckedPackageRefusalCode::IllTyped,
                CheckedPackageRefusalCause::OperatorIneligible,
                "/semantic_graph/nodes/0/body/operation/member/name".into()
            ))
        );
    }

    /// A catalogued identity used correctly throughout this module's tests:
    /// zero laws, no mode, no member, two plain-literal operands (so the
    /// unexercised operand-family/type machinery never needs a second graph
    /// node to resolve against).
    const CATALOGUED_IDENTITY: &str = "filament.op.integer.add";
    /// Obviously synthetic; must never collide with a real catalogued
    /// identity.
    const UNCATALOGUED_IDENTITY: &str = "filament.op.test-only.not-a-real-operation";
    /// Catalogued with one required law role (`integer_division`), operator
    /// `binary`, two `integer` operands, no mode, no member.
    const INTEGER_DIV_IDENTITY: &str = "filament.op.integer.div";
    /// Catalogued with operator `binary`, two `decimal` operands, a required
    /// `rounding` mode, no laws, no member.
    const DECIMAL_ADD_IDENTITY: &str = "filament.op.decimal.add";
    /// Catalogued with operator `convert`, one `quantity` operand, a
    /// required `rounding` mode, a required `type_argument` member, no laws.
    const QUANTITY_CONVERT_IDENTITY: &str = "filament.op.quantity.convert";
    /// Catalogued with operator `query`, one `record` operand, a required
    /// `field` member, no laws, no mode.
    const RECORD_PROJECT_IDENTITY: &str = "filament.op.record.project";
    /// Catalogued with operator `binary`, two `structural_kind` operands, a
    /// `same_type` constraint and `leaves: "operand:0"`, no laws, no mode,
    /// no member.
    const STRUCTURAL_EQ_IDENTITY: &str = "filament.op.structural.eq";

    fn node_id(byte: char) -> CheckedNodeId {
        CheckedNodeId {
            package: "checked".into(),
            path: vec![super::super::CheckedNodePathSegment::Name(
                byte.to_string().into(),
            )],
            ordinal: 0,
        }
    }

    #[trace("TC-048", "FR-038-AC-114")]
    #[test]
    fn operand_wire_lookup_matches_ordered_index_for_flat_and_nested_ids() {
        use super::{CheckedNodePathSegment as Segment, FlatWireIndex};
        let named = node_id('a');
        let indexed = CheckedNodeId {
            package: "checked".into(),
            path: vec![Segment::Index(1)],
            ordinal: 0,
        };
        let nested = CheckedNodeId {
            package: "checked".into(),
            path: vec![Segment::Node(std::sync::Arc::new(named.clone()))],
            ordinal: 0,
        };
        let index: GraphIndex<'_> = [(&named, 0), (&indexed, 1), (&nested, 2)]
            .into_iter()
            .collect();
        let fast = FlatWireIndex::new(&index, &mut WorkMeter::new(u64::MAX)).expect("flat index");
        for id in [&named, &indexed, &nested, &node_id('z')] {
            assert_eq!(fast.get(id, &index), index.get(id).copied());
        }
        let flat_index: GraphIndex<'_> = [(&named, 0), (&indexed, 1)].into_iter().collect();
        let flat =
            FlatWireIndex::new(&flat_index, &mut WorkMeter::new(u64::MAX)).expect("flat index");
        assert_eq!(flat.get(&nested, &flat_index), None);
    }

    /// A flat operand lookup charges its exact sorted table before creating it.
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn flat_operand_lookup_allocates_only_charged_storage() {
        use super::FlatWireIndex;
        let ids: Vec<_> = ('a'..='f').map(node_id).collect();
        let index: GraphIndex<'_> = ids.iter().enumerate().map(|(at, id)| (id, at)).collect();
        let run = |limit| {
            let mut budget =
                crate::NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
            let mut result = None;
            let allocations = allocation_counter::measure(|| {
                result = Some(FlatWireIndex::new(
                    &index,
                    &mut WorkMeter::over(&mut budget),
                ));
            });
            (
                result.expect("lookup ran"),
                allocations.bytes_total,
                budget.read_storage_consumed(),
            )
        };
        let (lookup, allocated, charged) = run(u64::MAX);
        let lookup = lookup.expect("sufficient budget");
        for (at, id) in ids.iter().enumerate() {
            assert_eq!(lookup.get(id, &index), Some(at));
        }
        assert!(charged > 0);
        assert_eq!(allocated, charged, "the table is the only heap request");
        assert!(run(charged).0.is_ok());
        let (denied, allocated, _) = run(charged - 1);
        assert!(denied.is_err());
        assert_eq!(allocated, 0, "denied table is never allocated");
    }

    #[trace("TC-048", "FR-038-AC-117")]
    #[test]
    fn operand_wire_lookup_avoids_deep_comparisons_for_unresolved_keys() {
        use super::{CheckedNodePathSegment as Segment, FlatWireIndex};
        use crate::checked_package::shared::checked_node_comparisons;
        let ids: Vec<_> = (0..8_000)
            .map(|ordinal| CheckedNodeId {
                package: "checked".into(),
                path: vec![Segment::Name("argument".into()), Segment::Index(ordinal)],
                ordinal: 0,
            })
            .collect();
        let index: GraphIndex<'_> = ids.iter().enumerate().map(|(at, id)| (id, at)).collect();
        let fast = FlatWireIndex::new(&index, &mut WorkMeter::new(u64::MAX)).expect("flat index");
        let deep = CheckedNodeId {
            package: "checked".into(),
            path: vec![Segment::Node(std::sync::Arc::new(ids[0].clone()))],
            ordinal: 0,
        };
        checked_node_comparisons::reset();
        for _ in 0..8_000 {
            assert_eq!(fast.get(&deep, &index), None);
        }
        assert_eq!(checked_node_comparisons::count(), 0);
    }

    /// The default `operation` wire shape every fixture below starts from:
    /// `identity`, zero laws, no mode, no member, no leaves. Individual
    /// tests override exactly the field their refusal needs to be wrong.
    fn plain_operation(identity: &str) -> Value {
        json!({
            "identity": identity,
            "laws": [],
            "mode": null,
            "member": null,
            "leaves": [],
        })
    }

    /// Unit fixtures enter the operation stage directly. Supply the term
    /// members that body admission would already have required, while leaving
    /// each test's operation record and selected operand values intact.
    fn admitted_fixture_term(mut value: Value, type_id: &CheckedNodeId) -> Value {
        match value.get("term").and_then(Value::as_str) {
            Some("literal") => {
                let object = value.as_object_mut().expect("term object");
                object.entry("type").or_insert_with(|| json!(type_id));
                object
                    .entry("value_kind")
                    .or_insert_with(|| json!("integer"));
                object.entry("value").or_insert(Value::Null);
            }
            Some("application") => {
                let object = value.as_object_mut().expect("term object");
                object
                    .entry("result_type")
                    .or_insert_with(|| json!(type_id));
                if let Some(arguments) = object.get_mut("arguments").and_then(Value::as_array_mut) {
                    for argument in arguments {
                        *argument = admitted_fixture_term(std::mem::take(argument), type_id);
                    }
                }
            }
            Some("aggregate") => {
                if let Some(members) = value.get_mut("members").and_then(Value::as_array_mut) {
                    for member in members {
                        *member = admitted_fixture_term(std::mem::take(member), type_id);
                    }
                }
            }
            Some("binding") => {
                if let Some(child) = value.get_mut("value") {
                    *child = admitted_fixture_term(std::mem::take(child), type_id);
                }
            }
            Some("reference") => {
                value
                    .as_object_mut()
                    .expect("term object")
                    .entry("target")
                    .or_insert_with(|| json!(type_id));
            }
            _ => {}
        }
        value
    }

    /// A single-node `application` term with a caller-supplied `operator`,
    /// `operation` wire value and `arguments`. `node_id`/`semantic_type` are
    /// placeholders `operation_defect` never inspects for its own checks.
    fn custom_application_node(
        operator: &str,
        operation: Value,
        arguments: Vec<Value>,
    ) -> CheckedSemanticNodeV2 {
        let fixture_type = node_id('2');
        let arguments: Vec<Value> = arguments
            .into_iter()
            .map(|argument| admitted_fixture_term(argument, &fixture_type))
            .collect();
        let value = json!({
            "node_id": node_id('1'),
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "expression",
            "semantic_form": "call",
            "semantic_type": node_id('2'),
            "dependencies": [],
            "occurrences": [],
            "body": {
                "term": "application",
                "operator": operator,
                "arguments": arguments,
                "operation": operation,
                "result_type": fixture_type,
            },
        });
        serde_json::from_value(value).expect("test fixture node is well-formed")
    }

    /// A minimal single-node `application` term whose `operation.identity`
    /// is `identity` and whose `operator` is `operator`. Arguments are plain
    /// `literal` terms (not `reference`/`binding`), so `argument_family`
    /// resolves them to `None` and `check_operands` skips the family checks
    /// that would otherwise need a second, referenced graph node — the only
    /// thing this fixture needs to reach is the catalog lookup inside
    /// `operation_defect`.
    fn application_node(identity: &str, operator: &str) -> CheckedSemanticNodeV2 {
        custom_application_node(
            operator,
            plain_operation(identity),
            vec![
                json!({ "term": "literal", "value": 1 }),
                json!({ "term": "literal", "value": 2 }),
            ],
        )
    }

    /// A bare graph node with caller-supplied tag/form/semantic-type/body,
    /// keyed on `id_byte`. Used to build the second and third nodes
    /// `check_field_member`, `check_mode_type` and `check_leaves` resolve an
    /// operand's declared type through.
    fn graph_node(
        id_byte: char,
        node_tag: &str,
        semantic_form: &str,
        semantic_type: &CheckedNodeId,
        body: Value,
    ) -> CheckedSemanticNodeV2 {
        let body = admitted_fixture_term(body, semantic_type);
        let value = json!({
            "node_id": node_id(id_byte),
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": node_tag,
            "semantic_form": semantic_form,
            "semantic_type": node_id(id_byte),
            "dependencies": [],
            "occurrences": [],
            "body": {},
        });
        // This isolated internal graph uses already resolved structural IDs.
        // Its raw body is inspected by the operation checker; round-tripping
        // those IDs through the public indexed wire decoder would incorrectly
        // turn this unit fixture into an old-wire package.
        let mut node: CheckedSemanticNodeV2 =
            serde_json::from_value(value).expect("test fixture node is well-formed");
        node.semantic_type = semantic_type.clone();
        node.body = super::super::CheckedJson::from_serializable(&body).expect("canonical body");
        node
    }

    /// One `operation.laws[]` entry.
    fn law_json(role: &str, definition: Value) -> Value {
        json!({ "role": role, "definition": definition })
    }

    /// A syntactically valid `CheckedArtifactRef` guaranteed absent from
    /// every catalogued law-role definition list.
    fn dummy_law_definition(marker: char) -> Value {
        json!({
            "authority": "test",
            "identity": format!("test-{marker}"),
        })
    }

    /// The `{authority, identity}` of the catalog's own first
    /// `integer_division` law-role definition
    /// (`filament.value.integer-division.truncating/v1`), so
    /// `catalog.entry(...)` recognizes it as catalogued while the empty lock
    /// leaves it unselected.
    fn real_integer_division_truncating_definition() -> Value {
        json!({
            "authority": "agent-ix",
            "identity": "filament.value.integer-division.truncating/v1",
        })
    }

    /// A lock with nothing selected; every test identity here carries zero
    /// laws, so nothing in `operation_defect` ever consults its selections.
    fn empty_lock() -> CheckedPackageLockV2 {
        let placeholder = CheckedArtifactRef {
            authority: Box::from("test"),
            identity: Box::from("test"),
        };
        CheckedPackageLockV2 {
            sources: Vec::new(),
            edition: CheckedSelection {
                role: CheckedSelectionRole::Edition,
                definition: placeholder,
            },
            profile_selections: Vec::new(),
            definition_selections: Vec::new(),
            required_features: Vec::new(),
            dependency_selections: Vec::new(),
            refinement_internals: None,
            dependency_clock_selections: None,
        }
    }

    fn defect_for(
        node: &CheckedSemanticNodeV2,
    ) -> Result<Option<ValidationFailure>, ValidationFailure> {
        let nodes = std::slice::from_ref(node);
        let index: GraphIndex<'_> = [(&node.node_id, 0)].into_iter().collect();
        let lock = empty_lock();
        let mut meter = WorkMeter::new(1_000);
        let kinds = kinds_of(nodes);
        let terms = decoded_terms(nodes);
        operation_defect(
            Application { node, position: 0 },
            &Graph {
                nodes,
                terms: &terms,
                kinds: &kinds,
                index: &index,
                structural_keys: &[],
            },
            &lock,
            &ModelOwners::default(),
            DependencyReferences::new(&SuppliedDependencies::default()),
            super::OperationResolution {
                scoped_domain: false,
                catalog: operation_catalog(),
                fast_index: None,
                binder_reads: None,
                opaque_law_definitions: false,
                allow_unselected_law_definitions: false,
            },
            &mut super::EventReach::default(),
            &mut meter,
            &mut Vec::new(),
        )
    }

    #[trace("FR-349-AC-2")]
    #[test]
    fn admitted_operation_identity_comes_from_the_retained_term() {
        let mut node = application_node(CATALOGUED_IDENTITY, "binary");
        edit_body(&mut node, |body| {
            body["result_type"] = json!(node_id('2'));
            body["arguments"] = json!([
                {"term": "literal", "type": node_id('2'), "value_kind": "integer", "value": "1"},
                {"term": "literal", "type": node_id('2'), "value_kind": "integer", "value": "2"}
            ]);
        });
        let expected = defect_for(&node);
        let retained =
            super::CheckedTerm::decode_admitted(&node.body.to_value()).expect("admitted term");
        edit_body(&mut node, |body| {
            body["operation"]["identity"] = json!(UNCATALOGUED_IDENTITY);
        });
        let nodes = std::slice::from_ref(&node);
        let kinds = kinds_of(nodes);
        let index: GraphIndex<'_> = [(&node.node_id, 0)].into_iter().collect();
        let terms = [Some(retained)];
        let actual = operation_defect(
            Application {
                node: &node,
                position: 0,
            },
            &Graph {
                nodes,
                kinds: &kinds,
                index: &index,
                terms: &terms,
                structural_keys: &[],
            },
            &empty_lock(),
            &ModelOwners::default(),
            DependencyReferences::new(&SuppliedDependencies::default()),
            super::OperationResolution {
                scoped_domain: false,
                catalog: operation_catalog(),
                fast_index: None,
                binder_reads: None,
                opaque_law_definitions: false,
                allow_unselected_law_definitions: false,
            },
            &mut super::EventReach::default(),
            &mut WorkMeter::new(1_000),
            &mut Vec::new(),
        );
        assert_eq!(actual, expected);
    }

    /// Each node's kind, decoded as intake decodes it.
    fn kinds_of(nodes: &[CheckedSemanticNodeV2]) -> Vec<CheckedNodeKind> {
        nodes
            .iter()
            .map(|node| {
                let tag = CheckedNodeTag::from_wire(&node.node_tag).expect("test node tag");
                CheckedNodeKind::decode(tag, &node.semantic_form).expect("test node form")
            })
            .collect()
    }

    /// Like [`defect_for`], but for a multi-node graph: `nodes[0]` is the
    /// `application` node under test; the rest are the type/declaration
    /// nodes its `operation` or `arguments` reference by id.
    fn defect_for_graph(
        nodes: Vec<CheckedSemanticNodeV2>,
    ) -> Result<Option<ValidationFailure>, ValidationFailure> {
        defect_for_graph_locked(nodes, &empty_lock())
    }

    /// The first catalogued `text_profile` law definition, as the wire
    /// carries it.
    fn text_law_definition() -> Value {
        let definitions = operation_catalog()
            .law_role_definitions(LawRole::TextProfile)
            .expect("the catalog lists text_profile definitions");
        serde_json::to_value(&definitions[0]).expect("definition serializes")
    }

    /// A lock selecting the catalogued `text_profile` definition.
    fn text_selecting_lock() -> CheckedPackageLockV2 {
        let mut lock = empty_lock();
        lock.definition_selections =
            vec![serde_json::from_value(text_law_definition()).expect("definition deserializes")];
        lock
    }

    fn defect_for_graph_locked(
        nodes: Vec<CheckedSemanticNodeV2>,
        lock: &CheckedPackageLockV2,
    ) -> Result<Option<ValidationFailure>, ValidationFailure> {
        defect_for_graph_mode(nodes, lock, false)
    }

    fn defect_for_graph_mode(
        nodes: Vec<CheckedSemanticNodeV2>,
        lock: &CheckedPackageLockV2,
        opaque_law_definitions: bool,
    ) -> Result<Option<ValidationFailure>, ValidationFailure> {
        defect_for_graph_metered_mode(nodes, lock, 1_000, opaque_law_definitions)
    }

    /// [`defect_for_graph_locked`] under a work budget of `limit` units.
    fn defect_for_graph_metered(
        nodes: Vec<CheckedSemanticNodeV2>,
        lock: &CheckedPackageLockV2,
        limit: u64,
    ) -> Result<Option<ValidationFailure>, ValidationFailure> {
        defect_for_graph_metered_mode(nodes, lock, limit, false)
    }

    fn defect_for_graph_metered_mode(
        nodes: Vec<CheckedSemanticNodeV2>,
        lock: &CheckedPackageLockV2,
        limit: u64,
        opaque_law_definitions: bool,
    ) -> Result<Option<ValidationFailure>, ValidationFailure> {
        measured_defect_for_graph_mode(nodes, lock, limit, opaque_law_definitions).0
    }

    fn measured_defect_for_graph(
        nodes: Vec<CheckedSemanticNodeV2>,
        lock: &CheckedPackageLockV2,
        limit: u64,
    ) -> (Result<Option<ValidationFailure>, ValidationFailure>, u64) {
        measured_defect_for_graph_mode(nodes, lock, limit, false)
    }

    fn measured_defect_for_graph_mode(
        nodes: Vec<CheckedSemanticNodeV2>,
        lock: &CheckedPackageLockV2,
        limit: u64,
        opaque_law_definitions: bool,
    ) -> (Result<Option<ValidationFailure>, ValidationFailure>, u64) {
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position))
            .collect();
        let mut meter = WorkMeter::new(limit);
        let kinds = kinds_of(&nodes);
        let terms = decoded_terms(&nodes);
        let structural_keys: Vec<_> = nodes
            .iter()
            .map(|node| std::sync::Arc::new(node.node_id.clone()))
            .collect();
        let result = operation_defect(
            Application {
                node: &nodes[0],
                position: 0,
            },
            &Graph {
                nodes: &nodes,
                terms: &terms,
                kinds: &kinds,
                index: &index,
                structural_keys: &structural_keys,
            },
            lock,
            &ModelOwners::default(),
            DependencyReferences::new(&SuppliedDependencies::default()),
            super::OperationResolution {
                scoped_domain: false,
                catalog: operation_catalog(),
                fast_index: None,
                binder_reads: None,
                opaque_law_definitions,
                allow_unselected_law_definitions: false,
            },
            &mut super::EventReach::default(),
            &mut meter,
            &mut Vec::new(),
        );
        (result, meter.consumed())
    }

    fn node_ref(fill: u8) -> serde_json::Value {
        json!({ "package": "checked", "path": [format!("{fill:02x}")], "ordinal": 0 })
    }

    /// The family of a type reached through a chain of `bounded_domain` nodes
    /// does not depend on the chain's length: one of 300 resolves to the family
    /// at its end, as one of 1 does; a cycle of bounded domains and a chain that
    /// ends at a node of no family name none; and a type outside the graph names
    /// none. The walk is iterative and follows each node once.
    #[trace("TC-048", "FR-038-AC-117")]
    #[test]
    fn tc_048_a_bounded_domain_chain_resolves_whatever_its_length() {
        const CHAIN: usize = 300;
        let id = |position: usize| json!({"package":"checked", "path":[position.to_string()], "ordinal":0});
        let node = |position: usize,
                    tag: &str,
                    form: &str,
                    semantic_type: usize|
         -> CheckedSemanticNodeV2 {
            serde_json::from_value(json!({
                "node_id": id(position),
                "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": tag,
                "semantic_form": form,
                "semantic_type": id(semantic_type),
                "dependencies": [],
                "occurrences": [],
                "body": {"term": "aggregate", "members": []},
            }))
            .expect("node")
        };
        // Node 0 is an integer; nodes 1..=CHAIN are bounded domains, each over
        // the one before it; nodes CHAIN+1 and CHAIN+2 are a cycle of bounded
        // domains; node CHAIN+3 is a bounded domain over a `claim`, which has
        // no operand family.
        let mut nodes = vec![node(0, "scalar_type", "integer", 0)];
        nodes.extend(
            (1..=CHAIN)
                .map(|position| node(position, "bounded_domain", "integer_range", position - 1)),
        );
        nodes.push(node(
            CHAIN + 1,
            "bounded_domain",
            "integer_range",
            CHAIN + 2,
        ));
        nodes.push(node(
            CHAIN + 2,
            "bounded_domain",
            "integer_range",
            CHAIN + 1,
        ));
        nodes.push(node(
            CHAIN + 3,
            "bounded_domain",
            "integer_range",
            CHAIN + 4,
        ));
        nodes.push(node(CHAIN + 4, "claim", "verification_claim", CHAIN + 4));
        let kinds = nodes
            .iter()
            .map(|node| {
                CheckedNodeKind::decode(
                    CheckedNodeTag::from_wire(&node.node_tag).expect("tag"),
                    &node.semantic_form,
                )
                .expect("kind")
            })
            .collect::<Vec<_>>();
        let index = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position))
            .collect::<GraphIndex<'_>>();
        let family = |position: usize| {
            let at: CheckedNodeId = serde_json::from_value(id(position)).expect("id");
            super::resolve_family(&at, &nodes, &kinds, &index)
        };
        assert_eq!(family(0), Some("integer"));
        assert_eq!(family(1), Some("integer"));
        assert_eq!(family(CHAIN), Some("integer"));
        assert_eq!(family(CHAIN + 1), None, "a cycle ends at no type");
        assert_eq!(family(CHAIN + 2), None);
        assert_eq!(family(CHAIN + 3), None, "a chain ending at no family");
        assert_eq!(family(CHAIN + 100), None, "a type outside the graph");
    }

    /// The operand classification over every kind the closed vocabularies
    /// produce: which catalog family a node denotes directly, and whether an
    /// argument naming it names a type. Pinned whole, so an edit to either
    /// exhaustive table that moves any one form is caught here.
    #[trace("TC-048", "FR-038-AC-87")]
    #[test]
    fn operand_classification_is_exactly_the_catalog_mapping() {
        let families = CheckedNodeKind::all()
            .into_iter()
            .filter_map(|kind| {
                Some((
                    kind.tag().as_wire(),
                    kind.form_wire(),
                    operand_family(kind)?,
                ))
            })
            .collect::<Vec<_>>();
        assert_eq!(
            families,
            [
                ("scalar_type", "boolean", "boolean"),
                ("scalar_type", "integer", "integer"),
                ("scalar_type", "rational", "rational"),
                ("scalar_type", "decimal", "decimal"),
                ("scalar_type", "float32", "float32"),
                ("scalar_type", "float64", "float64"),
                ("scalar_type", "text", "text"),
                ("scalar_type", "string", "string"),
                ("scalar_type", "bytes", "bytes"),
                ("scalar_type", "json_object", "json_object"),
                ("scalar_type", "uuid", "uuid"),
                ("scalar_type", "timestamp", "timestamp"),
                ("scalar_type", "unit", "quantity"),
                ("scalar_type", "enum", "enum"),
                ("scalar_type", "carried_quantity", "quantity"),
                ("scalar_type", "bounded_quantity", "quantity"),
                ("scalar_type", "clock_reference", "clock_reference"),
                ("composite_type", "option", "option"),
                ("composite_type", "sequence", "sequence"),
                ("composite_type", "set", "set"),
                ("composite_type", "bag", "bag"),
                ("composite_type", "ordered_set", "ordered_set"),
                ("composite_type", "map", "map"),
                ("composite_type", "record", "record"),
                ("composite_type", "tuple", "tuple"),
                ("composite_type", "union", "union"),
                ("composite_type", "reference", "reference"),
                ("bounded_domain", "model_population", "population"),
                ("expression", "reference", "reference"),
                ("function", "pure_function", "function"),
                ("function", "predicate", "function"),
                ("function", "recursive_function", "function"),
                ("model", "object_type", "object"),
                ("model", "tuple_value_type", "tuple"),
                ("model", "record_value_type", "record"),
                ("model", "state_machine", "object"),
                ("model", "process", "object"),
                ("model", "systems_interface", "object"),
                ("relation", "population", "population"),
                ("temporal", "formula", "temporal"),
                ("protocol", "step_identity_type", "step_identity"),
            ]
        );
        // Type-shaped is the five type families, every form of each, plus
        // the `reference` expression, the protocol step-identity type and the
        // temporal formula; checked for every kind of the taxonomy, so
        // flipping any single form is caught.
        for kind in CheckedNodeKind::all() {
            let expected = matches!(
                kind.tag(),
                CheckedNodeTag::ScalarType
                    | CheckedNodeTag::CompositeType
                    | CheckedNodeTag::BoundedDomain
                    | CheckedNodeTag::Relation
                    | CheckedNodeTag::Function
            ) || kind == CheckedNodeKind::Expression(ExpressionForm::Reference)
                || kind == CheckedNodeKind::Protocol(crate::ProtocolForm::StepIdentityType)
                || kind == CheckedNodeKind::Temporal(TemporalForm::Formula);
            assert_eq!(is_type_shaped(kind), expected, "{kind:?}");
        }
    }

    /// IR-1059 slice 2: FR-322 step 4 gives native floats scalar type nodes
    /// and resolved units their quantity node. Selected variant payloads
    /// retain those exact keys in case order.
    #[test]
    fn selected_model_union_float_payloads_have_scalar_node_keys() {
        use crate::checked_package::v2::model_members::{
            declaration_id, tests as model_tests, DeclarationForm, MemberType,
        };
        const VARIANT: &str = "ix://acme/orders/Measurements";
        const UNIT: &str = "ix://filament/unit/acme/orders/ms";
        let unit_key = node_id('u');
        let variant = json!({
            "identity": VARIANT,
            "kind": {"module": "acme/orders", "name": "variant"},
            "variants": [
                {"identity": format!("{VARIANT}/Z32"), "name": "Z32",
                 "payloadType": "ix://filament/native/Float32"},
                {"identity": format!("{VARIANT}/A64"), "name": "A64",
                 "payloadType": "ix://filament/native/Float64"},
                {"identity": format!("{VARIANT}/MUnit"), "name": "MUnit",
                 "payloadType": UNIT},
            ],
        });
        let mut selected = model_tests::document(vec![variant]);
        selected["constructs"]
            .as_array_mut()
            .expect("constructs")
            .push(json!({"kind":{"module":"acme/orders","name":"variant"},
                "construct":{"meaning":"filament.meaning.model.variant-type/v1"}}));
        let unit_refs =
            model_tests::unit_refs_of(BTreeMap::from([(UNIT.into(), unit_key.clone())]));
        let model = model_tests::read_with_unit_refs(&selected, &unit_refs)
            .expect("float and resolved unit payloads admit at model intake");
        let type_id = declaration_id("acme/orders", DeclarationForm::VariantType, VARIANT);
        let mut variant_node = graph_node(
            'v',
            "model",
            "variant_type",
            &type_id,
            json!({"term":"aggregate","members":[]}),
        );
        variant_node.node_id = type_id.clone();
        variant_node.owner = Some(
            serde_json::from_value(json!({
                "kind":"model","identity":"acme/orders","node":VARIANT,
            }))
            .expect("model owner"),
        );
        let owners = ModelOwners::new(
            std::slice::from_ref(&model),
            std::slice::from_ref(&variant_node),
            |_| Ok(()),
        )
        .expect("owners");
        let members =
            super::selected_union_members(&type_id, &owners, &mut WorkMeter::new(100_000))
                .expect("bounded member resolution")
                .expect("payload union");
        assert_eq!(members.len(), 3);
        for (member, name, member_type) in [
            (&members[0], "A64", MemberType::Float64),
            (&members[1], "MUnit", MemberType::Quantity(unit_key.clone())),
            (&members[2], "Z32", MemberType::Float32),
        ] {
            assert_eq!(member.name, name);
            assert_eq!(member.payload.len(), 1);
            let expected = member_type
                .node_id("checked")
                .expect("structural payload ID");
            assert_eq!(member.payload[0], expected);
        }
    }

    /// An `application` node whose `operation.identity` is absent from the
    /// catalog is refused `invalid_package`/`unknown-operation`. This is the
    /// criterion the deleted private-sourced fixture tree used to carry (see
    /// agent-ix/filament-contract-ir#166): without it, the `catalog.entry(...)`
    /// lookup in `operation_defect` could be replaced by an always-`Some`
    /// admission and nothing in this crate's test suite would notice.
    #[trace("TC-048", "FR-038-AC-81")]
    #[test]
    fn operation_defect_refuses_uncatalogued_identity() {
        let node = application_node(UNCATALOGUED_IDENTITY, "binary");

        let result = defect_for(&node);

        assert_eq!(
            result,
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                "/semantic_graph/nodes/0/body/operation/identity",
                Some(CheckedPackageRefusalCause::UnknownOperation),
                node.node_id.clone(),
            ))),
            "an uncatalogued operation.identity must be refused as unknown-operation, got {result:?}"
        );
    }

    /// Control for the test above: the same node shape, with a real
    /// catalogued identity used exactly as its catalog entry requires
    /// (matching operator, arity and operand shape), is admitted — not
    /// refused for `unknown-operation` or anything else. Without this
    /// control, a reader that refused every node would satisfy the assertion
    /// above just as well as the real check does.
    #[trace("TC-048", "FR-038-AC-81")]
    #[test]
    fn operation_defect_admits_catalogued_identity_used_correctly() {
        // Guard against catalog drift: fail loudly here, not by way of a
        // confusing assertion failure below, if this identity is ever
        // removed or reshaped upstream.
        let entry = operation_catalog()
            .entry(CATALOGUED_IDENTITY)
            .unwrap_or_else(|| {
                panic!("{CATALOGUED_IDENTITY} must be catalogued for this control to be meaningful")
            });
        assert_eq!(entry.operator.as_wire(), "binary");
        assert_eq!(entry.operands.len(), 2);

        let node = application_node(CATALOGUED_IDENTITY, "binary");

        let result = defect_for(&node);

        assert_eq!(
            result,
            Ok(None),
            "a catalogued identity used correctly must not be refused, got {result:?}"
        );
    }

    /// FR-040 field-table admission derives a declared field's alias type
    /// once. Repeated expression reads then reuse that retained value instead
    /// of charging the alias walk again in `check_model_member`.
    #[trace("TC-048", "FR-038-AC-30")]
    #[test]
    fn repeated_model_field_reads_reuse_the_admitted_member_type() {
        use crate::checked_package::v2::model_members::{declaration_id, DeclarationForm};

        fn run(
            limit: u64,
            unsupported_field_type: bool,
        ) -> (Result<(), ValidationFailure>, u64, u64) {
            use crate::checked_package::v2::model_fields::build_field_tables;
            use crate::checked_package::v2::model_members::{
                tests as model_tests, Budget, Resolved,
            };
            use crate::checked_package::v2::{CheckedNodeKind, CheckedNodeTag};

            const WIDGET: &str = "ix://acme/orders/Widget";
            let type_ref = if unsupported_field_type {
                "ix://acme/orders/NumberMap"
            } else {
                "ix://acme/orders/Digit"
            };
            let named_type = if unsupported_field_type {
                json!({
                    "identity": "ix://acme/orders/NumberMap", "kind": "map",
                    "keys": "ix://filament/native/String",
                    "values": "ix://filament/native/Integer", "bound": {"lower": 0}
                })
            } else {
                json!({
                    "identity": "ix://acme/orders/Digit", "displayName": "Digit",
                    "kind": {"module": "acme/orders", "name": "digit"},
                    "roles": [], "extensions": [], "unknownPolicy": "reject",
                    "scalar": "integer",
                    "constraints": [
                        {"keyword": "min", "operands": {"value": 0}},
                        {"keyword": "max", "operands": {"value": "9"}},
                    ],
                })
            };
            let document = model_tests::document(vec![
                named_type,
                model_tests::object_type(
                    WIDGET,
                    &[],
                    vec![model_tests::field(WIDGET, "digit", type_ref)],
                ),
            ]);
            let mut meter = WorkMeter::new(limit);
            let model = model_tests::read(&document).expect("selected model reads");
            let mut models = [model];
            if let Err(failure) = build_field_tables(&mut models, &mut meter) {
                return (Err(failure), meter.consumed(), u64::MAX);
            }
            let admission_work = meter.consumed();
            let model = &models[0];
            let declaration = declaration_id("acme/orders", DeclarationForm::ObjectType, WIDGET);
            let member_type = model.fields.member_type(WIDGET, "digit").flatten();
            if !unsupported_field_type {
                assert!(member_type.is_some(), "supported field type is retained");
            } else {
                assert!(
                    member_type.is_none(),
                    "map with a data leaf has no member type"
                );
            }
            let result_type = member_type
                .and_then(|member_type| member_type.node_id("checked"))
                .unwrap_or_else(|| node_id('t'));

            let mut owner_node = graph_node(
                'w',
                "model",
                "object_type",
                &declaration,
                json!({"term": "aggregate", "members": []}),
            );
            owner_node.node_id = declaration.clone();
            owner_node.semantic_type = declaration.clone();
            owner_node.owner = Some(
                serde_json::from_value(json!({
                    "kind": "model", "identity": "acme/orders", "node": WIDGET,
                }))
                .expect("selected object owner"),
            );

            let mut operation = plain_operation("filament.op.record.project");
            operation["member"] = json!({
                "kind": "field", "declaration": declaration, "name": "digit",
            });
            let mut dereference = custom_application_node(
                "query",
                plain_operation("filament.op.model.deref"),
                vec![],
            );
            dereference.node_id = node_id('d');
            dereference.semantic_type = declaration.clone();
            let mut expression = custom_application_node(
                "query",
                operation.clone(),
                vec![json!({"term": "reference", "target": node_ref_of('d')})],
            );
            edit_body(&mut expression, |body| {
                body["result_type"] = json!(result_type);
            });
            let mut result_node = graph_node(
                't',
                "scalar_type",
                "integer",
                &result_type,
                json!({"term": "aggregate", "members": []}),
            );
            result_node.node_id = result_type.clone();
            result_node.semantic_type = result_type.clone();
            let mut nodes = vec![expression, owner_node, dereference, result_node];
            let structural_keys: Vec<_> = nodes
                .iter()
                .map(|node| std::sync::Arc::new(node.node_id.clone()))
                .collect();
            let mut fixture_ids = std::collections::BTreeMap::new();
            for node in &mut nodes {
                let mut value = serde_json::to_value(&*node).expect("raw fixture node");
                flatten_fixture_ids(&mut value, &mut fixture_ids);
                *node = serde_json::from_value(value).expect("flat fixture node");
            }
            flatten_fixture_ids(&mut operation, &mut fixture_ids);
            let translated_result_type = translated_fixture_result(&result_type, &fixture_ids);
            let kinds: Vec<_> = nodes
                .iter()
                .map(|node| {
                    let tag = CheckedNodeTag::from_wire(&node.node_tag).expect("node tag");
                    CheckedNodeKind::decode(tag, &node.semantic_form).expect("node kind")
                })
                .collect();
            let mut terms = decoded_terms(&nodes);
            if let Some(super::CheckedTerm::Application {
                result_type: admitted_result,
                ..
            }) = terms.get_mut(0).and_then(Option::as_mut)
            {
                *admitted_result = translated_result_type;
            }
            let index: super::GraphIndex<'_> = nodes
                .iter()
                .enumerate()
                .map(|(position, node)| (&node.node_id, position))
                .collect();
            let graph = Graph {
                nodes: &nodes,
                kinds: &kinds,
                index: &index,
                structural_keys: &structural_keys,
                terms: &terms,
            };
            let owners = ModelOwners::new(std::slice::from_ref(model), &nodes, |_| Ok(()))
                .expect("selected model owners");
            let member =
                crate::checked_package::v2::CheckedJson::from_serializable(&operation["member"])
                    .expect("canonical member");
            let operation = OperationWire {
                identity: "filament.op.record.project".into(),
                laws: Vec::new(),
                mode: None,
                member: Some(member),
                leaves: Vec::new(),
                member_ids: Default::default(),
            };
            let application = Application {
                node: &nodes[0],
                position: 0,
            };

            // Compute the exact read-path work independently: operand
            // conformance, field resolution, and either result checking or
            // the original charged type derivation when no type is retained.
            // This is deliberately independent of `check_model_member`, so
            // reintroducing a per-read `field_type_charged` walk makes the
            // assertion below fail by the alias-walk charge.
            let mut expected_meter = WorkMeter::new(u64::MAX);
            let arguments = admitted_arguments(application, &graph).expect("application args");
            let operand_type =
                operand_type_node_typed(&arguments[0], graph.nodes, graph.kinds, graph.index)
                    .expect("typed dereference operand");
            assert!(conforms_to_type(
                &nodes[1].node_id,
                Some(operand_type),
                &graph,
                &owners,
                &mut expected_meter,
            )
            .expect("operand conformance"));
            let owner = owners.recover(&nodes[1]).expect("model declaration owner");
            let mut budget =
                Budget::new(&mut expected_meter, owner.package.root, owner.package.bytes);
            let Resolved::Field(field) = owner
                .package
                .resolve(owner.node, MemberKind::Field, "digit", &mut budget)
                .expect("field resolution")
            else {
                panic!("the selected member is a field")
            };
            drop(budget);
            if let Some(member_type) = field.member_type.as_ref() {
                check_member_result(
                    application,
                    owner.package,
                    Some(member_type),
                    &graph,
                    &mut expected_meter,
                )
                .expect("member result check");
            } else {
                assert!(owner
                    .package
                    .field_type_charged(
                        field.declaration,
                        &mut Budget::new(
                            &mut expected_meter,
                            owner.package.root,
                            owner.package.bytes,
                        ),
                        "member_type",
                    )
                    .expect("fallback derivation is funded")
                    .is_none());
            }
            let reads = if unsupported_field_type { 1_usize } else { 2 };
            let expected_total = admission_work + reads as u64 * expected_meter.consumed();

            for _ in 0..reads {
                let result = super::check_model_member(
                    application,
                    &operation,
                    MemberKind::Field,
                    &nodes[1],
                    &graph,
                    &owners,
                    &mut meter,
                );
                match result {
                    Ok(None) if !unsupported_field_type => {}
                    Ok(Some(failure)) | Err(failure) => {
                        return (Err(failure), meter.consumed(), expected_total);
                    }
                    Ok(None) => return (Ok(()), meter.consumed(), expected_total),
                }
            }
            (Ok(()), meter.consumed(), expected_total)
        }

        fn assert_work_incomplete_at_selected_owner(result: Result<(), ValidationFailure>) {
            let Err(ValidationFailure::Incomplete(incomplete)) = result else {
                panic!("expected typed Work incompleteness, got {result:?}")
            };
            assert_eq!(
                incomplete.limit_kind,
                crate::checked_package::shared::CheckedPackageLimit::Work
            );
            assert_eq!(
                incomplete.path.as_ref().map(ToString::to_string).as_deref(),
                Some("/semantic_graph/nodes/0/owner")
            );
        }

        let (at_limit, actual, exact) = run(u64::MAX, false);
        assert_eq!(at_limit, Ok(()));
        assert!(exact > 0, "field-table admission and reads are charged");
        assert_eq!(
            actual, exact,
            "the two expression reads use the retained type without another alias walk"
        );
        assert_eq!(
            run(exact, false).0,
            Ok(()),
            "the exact admitted work is sufficient"
        );
        assert_work_incomplete_at_selected_owner(run(exact - 1, false).0);

        let (unsupported, actual, exact) = run(u64::MAX, true);
        assert!(matches!(unsupported, Err(ValidationFailure::Refused(_))));
        assert_eq!(
            actual, exact,
            "the missing cached type uses its charged fallback"
        );
        assert!(matches!(
            run(exact, true).0,
            Err(ValidationFailure::Refused(_))
        ));
        assert_work_incomplete_at_selected_owner(run(exact - 1, true).0);
    }

    /// `filament.op.model.reaches_field` whose member declaration names no node
    /// of the graph cannot satisfy `reference_edge`: it refuses as
    /// `ill_typed`/`operator-ineligible` at the member's declaration.
    #[trace("TC-048", "FR-038-AC-84")]
    #[test]
    fn operation_defect_refuses_a_reference_edge_with_no_declaring_node() {
        let node = custom_application_node(
            "reaches",
            json!({
                "identity": "filament.op.model.reaches_field",
                "laws": [], "mode": null, "leaves": [],
                "member": {"kind": "field", "declaration": node_ref(3), "name": "next"},
            }),
            vec![
                json!({ "term": "literal", "value": 1 }),
                json!({ "term": "literal", "value": 2 }),
            ],
        );
        let node_id = node.node_id.clone();
        assert_eq!(
            defect_for(&node),
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::IllTyped,
                "/semantic_graph/nodes/0/body/operation/member/declaration",
                Some(CheckedPackageRefusalCause::OperatorIneligible),
                node_id,
            )))
        );
    }

    /// `filament.op.collection.sum.carried_quantity` with rounding mode `mode`
    /// and a `type_argument` member declared by the node keyed `declared`,
    /// beside a node `member_form` keyed `4` that is also the result type.
    fn carried_sum_defect(
        member_form: &str,
        mode: &str,
        declared: char,
    ) -> (
        CheckedSemanticNodeV2,
        Result<Option<ValidationFailure>, ValidationFailure>,
    ) {
        let mut operation = plain_operation("filament.op.collection.sum.carried_quantity");
        operation["mode"] = json!({ "kind": "rounding", "value": mode });
        operation["member"] = json!({
            "kind": "type_argument",
            "declaration": node_id(declared),
        });
        let mut application = custom_application_node(
            "collection",
            operation,
            vec![
                json!({ "term": "reference", "target": node_id('5') }),
                json!({ "term": "binding", "name": "x", "value": {
                    "term": "reference", "target": node_id('7'),
                }}),
            ],
        );
        edit_body(&mut application, |body| {
            body["result_type"] = json!(node_id('4'))
        });
        let parameter = |id, name, type_id| {
            graph_node(
                id,
                "value",
                "parameter",
                &node_id(type_id),
                json!({"term":"aggregate","members":[
                    {"term":"binding","name":"name","value":{"term":"literal",
                        "type":node_id('8'),"value_kind":"text","value":name}},
                    {"term":"binding","name":"level","value":{"term":"literal",
                        "type":node_id('9'),"value_kind":"integer","value":"0"}},
                ]}),
            )
        };
        let result = defect_for_graph(vec![
            application.clone(),
            scalar_type_node('4', member_form),
            parameter('5', "q", '6'),
            graph_node(
                '6',
                "composite_type",
                "sequence",
                &node_id('6'),
                json!({"term":"aggregate","members":[{"term":"reference","target":node_id('4')}]}),
            ),
            parameter('7', "x", '4'),
            unpinned_text_node('8'),
            scalar_type_node('9', "integer"),
        ]);
        (application, result)
    }

    /// The `carried_member` constraint of the catalog's carried-quantity sum:
    /// a `type_argument` that is not a `scalar_type`/`carried_quantity` node
    /// refuses
    /// `ill_typed`/`operator-ineligible` at the application.
    #[trace("TC-048", "FR-038-AC-519")]
    #[test]
    fn carried_member_refuses_a_type_argument_that_is_not_a_carried_quantity() {
        for (form, declared) in [
            ("unit", '4'),
            ("compound_unit", '4'),
            ("bounded_quantity", '4'),
        ] {
            let (application, result) = carried_sum_defect(form, "exact", declared);
            assert_eq!(
                result,
                Ok(Some(refused_at(
                    CheckedPackageRefusalCode::IllTyped,
                    "/semantic_graph/nodes/0",
                    Some(CheckedPackageRefusalCause::OperatorIneligible),
                    application.node_id.clone(),
                ))),
                "a `{form}` type argument declared by `{declared}`"
            );
        }
    }

    /// The same application over a `carried_quantity` type argument satisfies
    /// `carried_member` and is not refused.
    #[trace("TC-048", "FR-038-AC-519")]
    #[test]
    fn carried_member_admits_a_carried_quantity_type_argument() {
        let (_, result) = carried_sum_defect("carried_quantity", "exact", '4');
        assert_eq!(result, Ok(None));
    }

    /// The pinned rounding mode is checked before `carried_member`: a unit
    /// type argument under a mode its type does not pin refuses
    /// `invalid_package`/`operation-mode-type-mismatch`, not
    /// `operator-ineligible`.
    #[trace("TC-048", "FR-038-AC-519")]
    #[test]
    fn carried_member_is_checked_only_once_the_pinned_mode_agrees() {
        let (application, result) = carried_sum_defect("unit", "nearest-even", '4');
        assert_eq!(
            result,
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                "/semantic_graph/nodes/0",
                Some(CheckedPackageRefusalCause::OperationModeTypeMismatch),
                application.node_id.clone(),
            )))
        );
    }

    /// `operator-class-mismatch`: agent-ix/filament-contract-ir#171. `binary` is
    /// catalogued for [`CATALOGUED_IDENTITY`]; supplying `unary` must be
    /// refused before arity or anything else is checked.
    #[trace("TC-048", "FR-038-AC-81")]
    #[test]
    fn operation_defect_refuses_wrong_operator_class() {
        let node = application_node(CATALOGUED_IDENTITY, "unary");

        let result = defect_for(&node);

        assert_eq!(
            result,
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                "/semantic_graph/nodes/0/body/operator",
                Some(CheckedPackageRefusalCause::OperationClassMismatch),
                node.node_id.clone(),
            ))),
            "an operator that disagrees with the catalogued entry's operator class must be \
             refused as operation-class-mismatch, got {result:?}"
        );
    }

    /// `operation-law-missing`: agent-ix/filament-contract-ir#171.
    /// [`INTEGER_DIV_IDENTITY`] requires one `integer_division` law;
    /// supplying zero must be refused.
    #[trace("TC-048", "FR-038-AC-82")]
    #[test]
    fn operation_defect_refuses_missing_laws() {
        let node = custom_application_node(
            "binary",
            plain_operation(INTEGER_DIV_IDENTITY),
            vec![
                json!({ "term": "literal", "value": 1 }),
                json!({ "term": "literal", "value": 2 }),
            ],
        );

        let result = defect_for(&node);

        assert_eq!(
            result,
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                "/semantic_graph/nodes/0/body/operation/laws",
                Some(CheckedPackageRefusalCause::OperationLawMissing),
                node.node_id.clone(),
            ))),
            "fewer laws than the catalogued entry requires must be refused as \
             operation-law-missing, got {result:?}"
        );
    }

    /// `operation-law-mismatch` (too many laws): agent-ix/filament-contract-ir#171.
    /// [`CATALOGUED_IDENTITY`] requires zero laws; supplying one must be
    /// refused as a mismatch, not admitted as extra.
    #[trace("TC-048", "FR-038-AC-82")]
    #[test]
    fn operation_defect_refuses_too_many_laws() {
        let mut operation = plain_operation(CATALOGUED_IDENTITY);
        operation["laws"] = json!([law_json("anything", dummy_law_definition('a'))]);
        let node = custom_application_node(
            "binary",
            operation,
            vec![
                json!({ "term": "literal", "value": 1 }),
                json!({ "term": "literal", "value": 2 }),
            ],
        );

        let result = defect_for(&node);

        assert_eq!(
            result,
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                "/semantic_graph/nodes/0/body/operation/laws/0",
                Some(CheckedPackageRefusalCause::OperationLawMismatch),
                node.node_id.clone(),
            ))),
            "more laws than the catalogued entry admits must be refused as \
             operation-law-mismatch, got {result:?}"
        );
    }

    /// `operation-law-mismatch` (role order): agent-ix/filament-contract-ir#171.
    /// [`INTEGER_DIV_IDENTITY`]'s one required role is `integer_division`; a
    /// law naming any other role at that position must be refused. The
    /// definition is [`real_integer_division_truncating_definition`] (a
    /// genuinely catalogued `integer_division` definition, not a dummy one)
    /// deliberately: if the role check is skipped, the catalog-membership
    /// and lock-selection checks further down key off the *catalogued*
    /// entry's role, not the wire's declared role, so a dummy definition
    /// would still be refused — just under a different cause
    /// (`operation-law-mismatch` for an uncatalogued definition) — and this
    /// test would not distinguish the role check being gone from it being
    /// present.
    #[trace("TC-048", "FR-038-AC-82")]
    #[test]
    fn operation_defect_refuses_wrong_law_role() {
        let mut operation = plain_operation(INTEGER_DIV_IDENTITY);
        operation["laws"] = json!([law_json(
            "not_integer_division",
            real_integer_division_truncating_definition()
        )]);
        let node = custom_application_node(
            "binary",
            operation,
            vec![
                json!({ "term": "literal", "value": 1 }),
                json!({ "term": "literal", "value": 2 }),
            ],
        );

        let result = defect_for(&node);

        assert_eq!(
            result,
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                "/semantic_graph/nodes/0/body/operation/laws/0/role",
                Some(CheckedPackageRefusalCause::OperationLawMismatch),
                node.node_id.clone(),
            ))),
            "a law whose role does not match the catalogued entry's role order must be \
             refused as operation-law-mismatch, got {result:?}"
        );
    }

    /// `operation-law-mismatch` (uncatalogued definition):
    /// agent-ix/filament-contract-ir#171. `integer_division` is a value role
    /// closed over the catalog's own definition list; a definition outside
    /// that list must be refused before the lock is even consulted.
    #[trace("TC-048", "FR-038-AC-56")]
    #[test]
    fn operation_defect_refuses_uncatalogued_law_definition() {
        let mut operation = plain_operation(INTEGER_DIV_IDENTITY);
        operation["laws"] = json!([law_json("integer_division", dummy_law_definition('c'))]);
        let node = custom_application_node(
            "binary",
            operation,
            vec![
                json!({ "term": "literal", "value": 1 }),
                json!({ "term": "literal", "value": 2 }),
            ],
        );

        let result = defect_for(&node);

        assert_eq!(
            result,
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                "/semantic_graph/nodes/0/body/operation/laws/0/definition",
                Some(CheckedPackageRefusalCause::OperationLawMismatch),
                node.node_id.clone(),
            ))),
            "a law definition absent from the catalogued role's own definition list must be \
             refused as operation-law-mismatch, got {result:?}"
        );
    }

    /// `operation-law-unselected`: agent-ix/filament-contract-ir#171. A
    /// catalogued `integer_division` definition
    /// ([`real_integer_division_truncating_definition`], copied byte-for-byte
    /// from the catalog) is known to `catalog.entry(...)`, so this exercises
    /// the *lock selection* check specifically, not the catalog-membership
    /// check the previous test covers: `empty_lock` selects nothing, so it
    /// must still be refused.
    #[trace("TC-048", "FR-038-AC-56")]
    #[test]
    fn operation_defect_refuses_unselected_law_definition() {
        let mut operation = plain_operation(INTEGER_DIV_IDENTITY);
        operation["laws"] = json!([law_json(
            "integer_division",
            real_integer_division_truncating_definition()
        )]);
        let node = custom_application_node(
            "binary",
            operation,
            vec![
                json!({ "term": "literal", "value": 1 }),
                json!({ "term": "literal", "value": 2 }),
            ],
        );

        let result = defect_for(&node);

        assert_eq!(
            result,
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                "/semantic_graph/nodes/0/body/operation/laws/0/definition",
                Some(CheckedPackageRefusalCause::OperationLawUnselected),
                node.node_id.clone(),
            ))),
            "a catalogued law definition absent from the lock's own selections must be \
             refused as operation-law-unselected, got {result:?}"
        );
    }

    /// An `integer.div` application whose one law is `definition`.
    fn integer_division_node(definition: Value) -> CheckedSemanticNodeV2 {
        let mut operation = plain_operation(INTEGER_DIV_IDENTITY);
        operation["laws"] = json!([law_json("integer_division", definition)]);
        custom_application_node(
            "binary",
            operation,
            vec![
                json!({ "term": "literal", "value": 1 }),
                json!({ "term": "literal", "value": 2 }),
            ],
        )
    }

    /// FR-038-AC-56: a value-role law admits only when its `{authority,
    /// identity}` pair is catalogued for the role and is a
    /// `lock.definition_selections` row, compared by those two members alone.
    #[trace("TC-048", "FR-038-AC-56")]
    #[test]
    fn tc_048_a_value_role_law_joins_the_catalog_and_the_lock_by_authority_and_identity() {
        let catalogued = real_integer_division_truncating_definition();
        let mut lock = empty_lock();
        lock.definition_selections =
            vec![serde_json::from_value(catalogued.clone()).expect("a definition reference")];
        let at = "/semantic_graph/nodes/0/body/operation/laws/0/definition";

        // The selected, catalogued pair admits.
        let node = integer_division_node(catalogued.clone());
        assert_eq!(defect_for_graph_locked(vec![node], &lock), Ok(None));

        // A pair the role does not catalogue refuses `operation-law-mismatch`,
        // an empty pair included, and so does the catalogued identity under
        // another authority: the pair is the whole comparison.
        for (name, definition) in [
            ("another pair", dummy_law_definition('c')),
            ("empty pair", json!({ "authority": "", "identity": "" })),
            (
                "another authority",
                json!({
                    "authority": "other",
                    "identity": catalogued["identity"],
                }),
            ),
        ] {
            let node = integer_division_node(definition);
            assert_eq!(
                defect_for_graph_locked(vec![node.clone()], &lock),
                Ok(Some(refused_at(
                    CheckedPackageRefusalCode::InvalidPackage,
                    at,
                    Some(CheckedPackageRefusalCause::OperationLawMismatch),
                    node.node_id.clone(),
                ))),
                "{name}"
            );
        }

        // A catalogued pair the lock does not select refuses
        // `operation-law-unselected`.
        let node = integer_division_node(catalogued);
        assert_eq!(
            defect_for_graph_locked(vec![node.clone()], &empty_lock()),
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                at,
                Some(CheckedPackageRefusalCause::OperationLawUnselected),
                node.node_id.clone(),
            )))
        );
    }

    /// TC-3217 / FR-110-AC-16: the structural reader keeps the law pair
    /// opaque but still requires the exact lock row to accompany it.
    #[trace("TC-3217", "FR-110-AC-16")]
    #[test]
    fn structural_mode_admits_only_paired_opaque_value_law_rows() {
        let ceiling = json!({
            "authority": "agent-ix",
            "identity": "filament.value.integer-division.ceiling/v1",
        });
        let node = integer_division_node(ceiling.clone());
        let mut lock = empty_lock();
        lock.definition_selections =
            vec![serde_json::from_value(ceiling.clone()).expect("opaque definition row")];
        assert_eq!(
            defect_for_graph_mode(vec![node.clone()], &lock, true),
            Ok(None),
            "the structural mode retains the exact opaque pair when both sites agree"
        );

        let mut lock_only = empty_lock();
        lock_only.definition_selections =
            vec![serde_json::from_value(ceiling).expect("opaque definition row")];
        let floor_node = integer_division_node(real_integer_division_truncating_definition());
        assert_eq!(
            defect_for_graph_mode(vec![floor_node.clone()], &lock_only, true),
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                "/semantic_graph/nodes/0/body/operation/laws/0/definition",
                Some(CheckedPackageRefusalCause::OperationLawUnselected),
                floor_node.node_id.clone(),
            ))),
            "a lock-only edit remains structurally inconsistent"
        );
    }

    /// `operation-mode-mismatch`: agent-ix/filament-contract-ir#171.
    /// [`DECIMAL_ADD_IDENTITY`] requires a `rounding` mode; a missing mode
    /// must be refused.
    #[trace("TC-048", "FR-038-AC-83")]
    #[test]
    fn operation_defect_refuses_mode_mismatch() {
        let node = custom_application_node(
            "binary",
            plain_operation(DECIMAL_ADD_IDENTITY),
            vec![
                json!({ "term": "literal", "value": 1 }),
                json!({ "term": "literal", "value": 2 }),
            ],
        );

        let result = defect_for(&node);

        assert_eq!(
            result,
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                "/semantic_graph/nodes/0/body/operation/mode",
                Some(CheckedPackageRefusalCause::OperationModeMismatch),
                node.node_id.clone(),
            ))),
            "a missing mode where the catalogued entry requires one must be refused as \
             operation-mode-mismatch, got {result:?}"
        );
    }

    /// `operation-member-mismatch`: agent-ix/filament-contract-ir#171.
    /// [`QUANTITY_CONVERT_IDENTITY`] requires a `type_argument` member; the
    /// mode is set to match so the member check, not the mode check, is what
    /// fails.
    #[trace("TC-048", "FR-038-AC-84")]
    #[test]
    fn operation_defect_refuses_member_mismatch() {
        let mut operation = plain_operation(QUANTITY_CONVERT_IDENTITY);
        operation["mode"] = json!({ "kind": "rounding", "value": "exact" });
        let node = custom_application_node(
            "convert",
            operation,
            vec![json!({ "term": "literal", "value": 1 })],
        );

        let result = defect_for(&node);

        assert_eq!(
            result,
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                "/semantic_graph/nodes/0/body/operation/member",
                Some(CheckedPackageRefusalCause::OperationMemberMismatch),
                node.node_id.clone(),
            ))),
            "a missing member where the catalogued entry requires one must be refused as \
             operation-member-mismatch, got {result:?}"
        );
    }

    #[trace("TC-064", "FR-067-AC-2")]
    #[test]
    fn isolated_operation_step_refuses_state_protocol_member_crossovers() {
        let definition = dummy_law_definition('p');
        let mut lock = empty_lock();
        lock.profile_selections = vec![CheckedSelection {
            role: CheckedSelectionRole::ProtocolProfile,
            definition: serde_json::from_value(definition.clone())
                .expect("selected protocol profile"),
        }];
        for (identity, operator, member) in [
            (
                "filament.op.state.transition",
                "state_transition",
                "sequence",
            ),
            (
                "filament.op.protocol.control",
                "protocol_control",
                "transition",
            ),
        ] {
            let mut operation = plain_operation(identity);
            operation["laws"] = json!([law_json("protocol_profile", definition.clone())]);
            operation["member"] = json!({"kind":"profile_operator", "operator":member});
            let node = custom_application_node(operator, operation, vec![]);
            let result = defect_for_graph_locked(vec![node.clone()], &lock);
            assert_eq!(
                result,
                Ok(Some(refused_at(
                    CheckedPackageRefusalCode::InvalidPackage,
                    "/semantic_graph/nodes/0/body/operation/member",
                    Some(CheckedPackageRefusalCause::OperationMemberMismatch),
                    node.node_id.clone(),
                ))),
                "{identity}: isolated step must refuse the cross-member before operand checks"
            );
        }
    }

    /// `operator-ineligible` (arity): agent-ix/filament-contract-ir#171.
    /// [`CATALOGUED_IDENTITY`] takes exactly two operands and admits no
    /// `rest`; three arguments must be refused by `check_operands`.
    #[trace("TC-048", "FR-038-AC-85")]
    #[test]
    fn operation_defect_refuses_wrong_arity() {
        let node = custom_application_node(
            "binary",
            plain_operation(CATALOGUED_IDENTITY),
            vec![
                json!({ "term": "literal", "value": 1 }),
                json!({ "term": "literal", "value": 2 }),
                json!({ "term": "literal", "value": 3 }),
            ],
        );

        let result = defect_for(&node);

        assert_eq!(
            result,
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::IllTyped,
                "/semantic_graph/nodes/0/body/arguments",
                Some(CheckedPackageRefusalCause::OperatorIneligible),
                node.node_id.clone(),
            ))),
            "an argument count that disagrees with the catalogued entry's fixed arity must be \
             refused as operator-ineligible, got {result:?}"
        );
    }

    /// `operator-ineligible` (field member): agent-ix/filament-contract-ir#171.
    /// [`RECORD_PROJECT_IDENTITY`] requires a `field` member; this exercises
    /// `check_field_member` specifically (reached only once the generic
    /// member-kind check above already passed) by naming a field its
    /// declared record type does not declare.
    #[trace("TC-048", "FR-038-AC-84")]
    #[test]
    fn operation_defect_refuses_undeclared_field_member() {
        let record_type = node_id('7');
        let record_node = graph_node(
            '7',
            "composite_type",
            "record",
            &node_id('8'),
            json!({
                "term": "aggregate",
                "members": [
                    {
                        "term": "binding",
                        "name": "other_field",
                        "value": {
                            "term": "reference",
                            "target": node_ref_of('9'),
                        },
                    },
                ],
            }),
        );

        let mut operation = plain_operation(RECORD_PROJECT_IDENTITY);
        operation["member"] = json!({
            "kind": "field",
            "declaration": record_type,
            "name": "missing_field",
        });
        let root = custom_application_node(
            "query",
            operation,
            vec![json!({ "term": "literal", "value": 1 })],
        );

        let result = defect_for_graph(vec![root.clone(), record_node]);

        assert_eq!(
            result,
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::IllTyped,
                "/semantic_graph/nodes/0/body/operation/member/name",
                Some(CheckedPackageRefusalCause::OperatorIneligible),
                root.node_id.clone(),
            ))),
            "a field member naming a field its declared record type does not declare must be \
             refused as operator-ineligible, got {result:?}"
        );
    }

    /// `operation-mode-type-mismatch` (operand): agent-ix/filament-contract-ir#171.
    /// [`DECIMAL_ADD_IDENTITY`]'s first operand is a `reference` to a
    /// `bounded_domain` node whose own body pins `rounding` to
    /// `"nearest-even"`; the operation's own mode value disagrees, so
    /// `check_mode_type` must refuse it.
    #[trace("TC-048", "FR-038-AC-83")]
    #[test]
    fn operation_defect_refuses_mode_type_mismatch_on_operand() {
        let decimal_scalar = graph_node('5', "scalar_type", "decimal", &node_id('6'), json!({}));
        let decimal_range = graph_node(
            '4',
            "bounded_domain",
            "decimal_range",
            &node_id('5'),
            json!({
                "term": "aggregate",
                "members": [
                    {
                        "term": "binding",
                        "name": "rounding",
                        "value": { "term": "literal", "value": "nearest-even" },
                    },
                ],
            }),
        );

        let mut operation = plain_operation(DECIMAL_ADD_IDENTITY);
        operation["mode"] = json!({ "kind": "rounding", "value": "toward-zero" });
        let root = custom_application_node(
            "binary",
            operation,
            vec![
                json!({
                    "term": "reference",
                    "target": node_ref_of('4'),
                }),
                json!({ "term": "literal", "value": 0 }),
            ],
        );

        let result = defect_for_graph(vec![root.clone(), decimal_range, decimal_scalar]);

        assert_eq!(
            result,
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                "/semantic_graph/nodes/0/body/operation/mode/value",
                Some(CheckedPackageRefusalCause::OperationModeTypeMismatch),
                root.node_id.clone(),
            ))),
            "a mode value that disagrees with what the first operand's own type pins must be \
             refused as operation-mode-type-mismatch, got {result:?}"
        );
    }

    /// `operation-mode-type-mismatch` (leaf): agent-ix/filament-contract-ir#171.
    /// [`STRUCTURAL_EQ_IDENTITY`]'s first operand is a `record` whose
    /// `name` field's own text type pins the `nfc` `text_profile`; a
    /// `["field:name"]` leaf whose `text_profile` mode value (`nfd`) is a
    /// catalogued value other than the pinned one must be refused by
    /// `check_leaf_count`, independent of the operation's own top-level mode
    /// (left absent here, so `check_mode_type` never fires first). The leaf
    /// carries its `text_profile` law, so the leaf shape settles first.
    #[trace("TC-048", "FR-038-AC-44")]
    #[test]
    fn operation_defect_refuses_mode_type_mismatch_on_leaf() {
        let record_node = graph_node(
            'r',
            "composite_type",
            "record",
            &node_id('t'),
            json!({
                "term": "aggregate",
                "members": [
                    {
                        "term": "binding",
                        "name": "name",
                        "value": {
                            "term": "reference",
                            "target": node_ref_of('f'),
                        },
                    },
                ],
            }),
        );
        let field_type_node = graph_node(
            'f',
            "bounded_domain",
            "text_bounds",
            &node_id('t'),
            json!({
                "term": "aggregate",
                "members": [
                    {
                        "term": "binding",
                        "name": "text_profile",
                        "value": { "term": "literal", "value": "nfc" },
                    },
                ],
            }),
        );

        let mut operation = plain_operation(STRUCTURAL_EQ_IDENTITY);
        operation["leaves"] = json!([
            {
                "path": ["field:name"],
                "mode": { "kind": "text_profile", "value": "nfd" },
                "laws": [law_json("text_profile", text_law_definition())],
            }
        ]);
        let root = custom_application_node(
            "binary",
            operation,
            vec![
                json!({
                    "term": "reference",
                    "target": node_ref_of('r'),
                }),
                reference_to('p'),
            ],
        );

        let result = defect_for_graph_locked(
            vec![
                root.clone(),
                record_node,
                field_type_node,
                scalar_type_node('t', "text"),
                parameter_of('p', 'r'),
            ],
            &text_selecting_lock(),
        );

        assert_eq!(
            result,
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                "/semantic_graph/nodes/0/body/operation/leaves/0/mode/value",
                Some(CheckedPackageRefusalCause::OperationModeTypeMismatch),
                root.node_id.clone(),
            ))),
            "a leaf mode value that disagrees with what the named field's own type pins must \
             be refused as operation-mode-type-mismatch, got {result:?}"
        );
    }

    /// A scalar type node of `form` keyed on `id_byte`. A `text` node binds
    /// the `nfc` profile on itself, so a text type found through it pins one
    /// as the reference requires of every text leaf; [`unpinned_text_node`]
    /// is the one that pins none.
    fn scalar_type_node(id_byte: char, form: &str) -> CheckedSemanticNodeV2 {
        let members = if form == "text" {
            json!([{
                "term": "binding",
                "name": "text_profile",
                "value": { "term": "literal", "value": "nfc" },
            }])
        } else {
            json!([])
        };
        graph_node(
            id_byte,
            "scalar_type",
            form,
            &node_id('t'),
            json!({ "term": "aggregate", "members": members }),
        )
    }

    /// A `text` scalar that pins no profile.
    fn unpinned_text_node(id_byte: char) -> CheckedSemanticNodeV2 {
        graph_node(
            id_byte,
            "scalar_type",
            "text",
            &node_id('t'),
            json!({ "term": "aggregate", "members": [] }),
        )
    }

    /// A `reference` term naming the node keyed on `id_byte`.
    fn reference_to(id_byte: char) -> Value {
        json!({
            "term": "reference",
            "target": node_ref_of(id_byte),
        })
    }

    /// A record type keyed on `id_byte` with one field per `(name, type)`.
    fn record_type_node(id_byte: char, fields: &[(&str, char)]) -> CheckedSemanticNodeV2 {
        let members: Vec<Value> = fields
            .iter()
            .map(|(name, type_byte)| {
                json!({ "term": "binding", "name": name, "value": reference_to(*type_byte) })
            })
            .collect();
        graph_node(
            id_byte,
            "composite_type",
            "record",
            &node_id(id_byte),
            json!({ "term": "aggregate", "members": members }),
        )
    }

    /// A one-member collection/option type keyed on `id_byte` over `inner`.
    fn collection_type_node(id_byte: char, form: &str, inner: char) -> CheckedSemanticNodeV2 {
        graph_node(
            id_byte,
            "composite_type",
            form,
            &node_id(id_byte),
            json!({ "term": "aggregate", "members": [reference_to(inner)] }),
        )
    }

    /// A `parameter` value keyed on `id_byte` whose type is `type_byte`.
    fn parameter_of(id_byte: char, type_byte: char) -> CheckedSemanticNodeV2 {
        graph_node(
            id_byte,
            "value",
            "parameter",
            &node_id(type_byte),
            json!({ "term": "aggregate", "members": [] }),
        )
    }

    /// `identity` over the two parameters keyed `a` and `b`, supplying
    /// `leaves` as the operation's leaf list, against `types`.
    fn leaves_defect(
        identity: &str,
        leaves: Value,
        types: Vec<CheckedSemanticNodeV2>,
        operands: impl IntoIterator<Item = char>,
    ) -> (
        Result<Option<ValidationFailure>, ValidationFailure>,
        CheckedNodeId,
    ) {
        leaves_defect_result(identity, leaves, types, operands, None)
    }

    /// [`leaves_defect`] for an application whose `result_type` names the
    /// node keyed `result`.
    fn leaves_defect_result(
        identity: &str,
        leaves: Value,
        types: Vec<CheckedSemanticNodeV2>,
        operands: impl IntoIterator<Item = char>,
        result: Option<char>,
    ) -> (
        Result<Option<ValidationFailure>, ValidationFailure>,
        CheckedNodeId,
    ) {
        leaves_defect_locked(
            identity,
            leaves,
            types,
            operands,
            result,
            &text_selecting_lock(),
        )
    }

    /// [`leaves_defect_result`] against `lock`.
    fn leaves_defect_locked(
        identity: &str,
        leaves: Value,
        types: Vec<CheckedSemanticNodeV2>,
        operands: impl IntoIterator<Item = char>,
        result: Option<char>,
        lock: &CheckedPackageLockV2,
    ) -> (
        Result<Option<ValidationFailure>, ValidationFailure>,
        CheckedNodeId,
    ) {
        leaves_defect_metered(identity, leaves, types, operands, result, lock, 1_000)
    }

    /// [`leaves_defect_locked`] under a work budget of `limit` units.
    fn leaves_defect_metered(
        identity: &str,
        leaves: Value,
        mut types: Vec<CheckedSemanticNodeV2>,
        operands: impl IntoIterator<Item = char>,
        result: Option<char>,
        lock: &CheckedPackageLockV2,
        limit: u64,
    ) -> (
        Result<Option<ValidationFailure>, ValidationFailure>,
        CheckedNodeId,
    ) {
        let mut operation = plain_operation(identity);
        operation["leaves"] = leaves;
        let mut root = custom_application_node(
            if identity.contains("structural") {
                "binary"
            } else {
                "collection"
            },
            operation,
            operands.into_iter().map(reference_to).collect(),
        );
        if let Some(result) = result {
            edit_body(&mut root, |body| {
                body["result_type"] = json!(node_ref_of(result))
            });
        }
        let locus = root.node_id.clone();
        let mut graph = vec![root];
        graph.append(&mut types);
        (defect_for_graph_metered(graph, lock, limit), locus)
    }

    fn leaves_missing(
        locus: CheckedNodeId,
    ) -> Result<Option<ValidationFailure>, ValidationFailure> {
        Ok(Some(refused_at(
            CheckedPackageRefusalCode::InvalidPackage,
            "/semantic_graph/nodes/0/body/operation/leaves",
            Some(CheckedPackageRefusalCause::OperationLawMissing),
            locus,
        )))
    }

    /// FSpec FR-322: `leaves` lists one entry per text leaf of the compared
    /// type, so an all-integer record has none and `[]` is admitted for
    /// `structural.eq` and `structural.ne`.
    #[trace("TC-048", "FR-038-AC-43")]
    #[test]
    fn tc_048_leaf_source_admits_empty_leaves_over_a_type_without_text() {
        for identity in ["filament.op.structural.eq", "filament.op.structural.ne"] {
            let types = vec![
                record_type_node('r', &[("x", 'i'), ("y", 'i')]),
                scalar_type_node('i', "integer"),
                parameter_of('a', 'r'),
                parameter_of('b', 'r'),
            ];
            let (result, _) = leaves_defect(identity, json!([]), types, ['a', 'b']);
            assert_eq!(
                result,
                Ok(None),
                "{identity} over an all-integer record has no text leaf, so `leaves: []` \
                 must be admitted, got {result:?}"
            );
        }
    }

    #[trace("TC-048", "FR-038-AC-229", "FR-038-AC-230")]
    #[test]
    fn required_leaf_source_type_never_defaults_to_an_empty_list() {
        let cases = [
            (
                "operand:0",
                "filament.op.structural.eq",
                vec![parameter_of('a', 'z'), parameter_of('b', 'z')],
                vec!['a', 'b'],
                None,
            ),
            (
                "inner:0",
                "filament.op.collection.contains",
                vec![
                    collection_type_node('s', "sequence", 'z'),
                    parameter_of('a', 's'),
                ],
                vec!['a', 'a'],
                None,
            ),
            (
                "result_inner",
                "filament.op.collection.set",
                vec![collection_type_node('s', "set", 'z')],
                vec![],
                Some('s'),
            ),
        ];
        for (source, identity, nodes, operands, result) in cases {
            for leaves in [json!([]), json!([text_leaf(&[])])] {
                let (outcome, locus) =
                    leaves_defect_result(identity, leaves, nodes.clone(), operands.clone(), result);
                assert_eq!(outcome, leaves_ineligible(locus), "{source}");
            }
        }
    }

    #[trace("TC-048", "FR-038-AC-231")]
    #[test]
    fn compared_ieee_reachability_is_distinct_from_text_leaf_count() {
        for form in ["float32", "float64"] {
            let nodes = vec![
                record_type_node('r', &[("value", 'f')]),
                scalar_type_node('f', form),
                parameter_of('a', 'r'),
                parameter_of('b', 'r'),
            ];
            for identity in ["filament.op.structural.eq", "filament.op.structural.ne"] {
                for leaves in [json!([]), json!([text_leaf(&["field:value"])])] {
                    let (outcome, locus) =
                        leaves_defect(identity, leaves, nodes.clone(), ['a', 'b']);
                    assert_eq!(outcome, leaves_ineligible(locus), "{form} {identity}");
                }
            }
        }
    }

    /// The `inner:0` leaf source (`collection.contains`) over a set of
    /// integers has no text leaf either.
    #[trace("TC-048", "FR-038-AC-43")]
    #[test]
    fn tc_048_inner_leaf_source_admits_empty_leaves_over_a_type_without_text() {
        let types = vec![
            collection_type_node('s', "set", 'i'),
            scalar_type_node('i', "integer"),
            parameter_of('a', 's'),
            parameter_of('b', 'i'),
        ];
        let (result, _) = leaves_defect(
            "filament.op.collection.contains",
            json!([]),
            types,
            ['a', 'b'],
        );
        assert_eq!(
            result,
            Ok(None),
            "collection.contains over a set of integers has no text leaf, so `leaves: []` \
             must be admitted, got {result:?}"
        );
    }

    /// A text leaf anywhere in the compared type still demands its leaf: a
    /// record with a text field, nested one level down, with no leaves is
    /// `operation-law-missing`; so is a set of text.
    #[trace("TC-048", "FR-038-AC-43")]
    #[test]
    fn tc_048_leaf_source_refuses_empty_leaves_over_a_type_with_text() {
        let nested = vec![
            record_type_node('r', &[("x", 'i'), ("o", 'q')]),
            record_type_node('q', &[("name", 'x')]),
            scalar_type_node('i', "integer"),
            scalar_type_node('x', "text"),
            parameter_of('a', 'r'),
            parameter_of('b', 'r'),
        ];
        let (result, locus) =
            leaves_defect("filament.op.structural.eq", json!([]), nested, ['a', 'b']);
        assert_eq!(
            result,
            leaves_missing(locus),
            "nested text field, no leaves"
        );

        let texts = vec![
            collection_type_node('s', "set", 'x'),
            scalar_type_node('x', "text"),
            parameter_of('a', 's'),
            parameter_of('b', 'x'),
        ];
        let (result, locus) = leaves_defect(
            "filament.op.collection.contains",
            json!([]),
            texts,
            ['a', 'b'],
        );
        assert_eq!(result, leaves_missing(locus), "set of text, no leaves");
    }

    /// Fewer leaves than text leaves is still law-missing: two text fields,
    /// one leaf supplied.
    #[trace("TC-048", "FR-038-AC-43")]
    #[test]
    fn tc_048_leaf_source_refuses_too_few_leaves() {
        let types = vec![
            record_type_node('r', &[("a", 'x'), ("b", 'x')]),
            scalar_type_node('x', "text"),
            parameter_of('a', 'r'),
            parameter_of('b', 'r'),
        ];
        let (result, locus) = leaves_defect(
            "filament.op.structural.eq",
            json!([{ "path": ["field:a"], "laws": [] }]),
            types,
            ['a', 'b'],
        );
        assert_eq!(result, leaves_missing(locus));
    }

    /// One supplied leaf: `path` with one catalogued `text_profile` law and
    /// the `nfc` profile mode the test text types pin.
    fn text_leaf(path: &[&str]) -> Value {
        json!({
            "path": path,
            "laws": [law_json("text_profile", text_law_definition())],
            "mode": { "kind": "text_profile", "value": "nfc" },
        })
    }

    /// The refusal `check_leaf_count` raises at `operation.leaves` extended by
    /// `suffix`.
    fn leaves_refused(
        locus: CheckedNodeId,
        code: CheckedPackageRefusalCode,
        suffix: &str,
        cause: CheckedPackageRefusalCause,
    ) -> Result<Option<ValidationFailure>, ValidationFailure> {
        Ok(Some(refused_at(
            code,
            &format!("/semantic_graph/nodes/0/body/operation/leaves{suffix}"),
            Some(cause),
            locus,
        )))
    }

    fn leaves_mismatch(
        locus: CheckedNodeId,
        suffix: &str,
    ) -> Result<Option<ValidationFailure>, ValidationFailure> {
        leaves_refused(
            locus,
            CheckedPackageRefusalCode::InvalidPackage,
            suffix,
            CheckedPackageRefusalCause::OperationLawMismatch,
        )
    }

    /// `structural.eq` over a record of `a` and `b` text fields and `c`, an
    /// option of text, plus `i`, an integer: three text leaves.
    fn text_record_types() -> Vec<CheckedSemanticNodeV2> {
        let mut types = vec![
            record_type_node('r', &[("a", 'x'), ("n", 'i'), ("b", 'x'), ("c", 'o')]),
            collection_type_node('o', "option", 'x'),
            scalar_type_node('i', "integer"),
            parameter_of('a', 'r'),
            parameter_of('b', 'r'),
        ];
        types.extend(profiled_text());
        types
    }

    /// The text type keyed `x` as FSL emits it: a `text_bounds` domain that
    /// binds the `nfc` profile over a `text` scalar (keyed `T`) that pins none.
    fn profiled_text() -> [CheckedSemanticNodeV2; 2] {
        [
            graph_node(
                'x',
                "bounded_domain",
                "text_bounds",
                &node_id('T'),
                json!({
                    "term": "aggregate",
                    "members": [{
                        "term": "binding",
                        "name": "text_profile",
                        "value": { "term": "literal", "value": "nfc" },
                    }],
                }),
            ),
            unpinned_text_node('T'),
        ]
    }

    /// FSpec FR-322: the leaves are exactly the text leaves of the compared
    /// type in declaration order, each at its derived path with one
    /// `text_profile` law, and nothing else, whatever the leaf source.
    #[trace("TC-048", "FR-038-AC-44")]
    #[test]
    fn tc_048_leaf_source_admits_exactly_the_derived_leaves() {
        let (result, _) = leaves_defect(
            "filament.op.structural.eq",
            json!([
                text_leaf(&["field:a"]),
                text_leaf(&["field:b"]),
                text_leaf(&["field:c", "inner"]),
            ]),
            text_record_types(),
            ['a', 'b'],
        );
        assert_eq!(result, Ok(None), "record, option");

        let mut tuple = vec![
            tuple_type_node('r', &['x', 'i', 's']),
            collection_type_node('s', "sequence", 'x'),
            scalar_type_node('i', "integer"),
            parameter_of('a', 'r'),
            parameter_of('b', 'r'),
        ];
        tuple.extend(profiled_text());
        let (result, _) = leaves_defect(
            "filament.op.structural.eq",
            json!([
                text_leaf(&["position:0"]),
                text_leaf(&["position:2", "inner"])
            ]),
            tuple,
            ['a', 'b'],
        );
        assert_eq!(result, Ok(None), "tuple, sequence");

        let mut texts = vec![
            collection_type_node('s', "set", 'x'),
            parameter_of('a', 's'),
            parameter_of('b', 'x'),
        ];
        texts.extend(profiled_text());
        let (result, _) = leaves_defect(
            "filament.op.collection.contains",
            json!([text_leaf(&[])]),
            texts,
            ['a', 'b'],
        );
        assert_eq!(
            result,
            Ok(None),
            "inner:0 over a set of text is the empty path"
        );
    }

    /// More leaves than text leaves is `operation-law-mismatch`, never
    /// admitted: two extra leaves over an all-integer record, one extra over
    /// the text record, and three unrelated entries over three text leaves.
    #[trace("TC-048", "FR-038-AC-44")]
    #[test]
    fn tc_048_leaf_source_refuses_extra_and_unrelated_leaves() {
        let integers = vec![
            record_type_node('r', &[("x", 'i'), ("y", 'i')]),
            scalar_type_node('i', "integer"),
            parameter_of('a', 'r'),
            parameter_of('b', 'r'),
        ];
        let (result, locus) = leaves_defect(
            "filament.op.structural.eq",
            json!([text_leaf(&["field:x"]), text_leaf(&["field:y"])]),
            integers,
            ['a', 'b'],
        );
        assert_eq!(
            result,
            leaves_mismatch(locus, "/0"),
            "two leaves over an all-integer record"
        );

        let (result, locus) = leaves_defect(
            "filament.op.structural.eq",
            json!([
                text_leaf(&["field:a"]),
                text_leaf(&["field:b"]),
                text_leaf(&["field:c", "inner"]),
                text_leaf(&["field:a"]),
            ]),
            text_record_types(),
            ['a', 'b'],
        );
        assert_eq!(result, leaves_mismatch(locus, "/3"), "one extra leaf");

        let (result, locus) = leaves_defect(
            "filament.op.structural.eq",
            json!([
                text_leaf(&["field:p"]),
                text_leaf(&["field:q"]),
                text_leaf(&["field:z"]),
            ]),
            text_record_types(),
            ['a', 'b'],
        );
        assert_eq!(
            result,
            leaves_mismatch(locus, "/0/path"),
            "three unrelated leaves over three text leaves"
        );
    }

    /// A leaf at the wrong path, or the right leaves in the wrong order, is
    /// `operation-law-mismatch` at the first leaf that differs.
    #[trace("TC-048", "FR-038-AC-44")]
    #[test]
    fn tc_048_leaf_source_refuses_a_wrong_path_and_a_wrong_order() {
        let run = |leaves: Value| {
            leaves_defect(
                "filament.op.structural.eq",
                leaves,
                text_record_types(),
                ['a', 'b'],
            )
        };
        let (result, locus) = run(json!([
            text_leaf(&["field:a"]),
            text_leaf(&["field:b"]),
            text_leaf(&["field:c"]),
        ]));
        assert_eq!(result, leaves_mismatch(locus, "/2/path"), "missing `inner`");

        let (result, locus) = run(json!([
            text_leaf(&["field:b"]),
            text_leaf(&["field:a"]),
            text_leaf(&["field:c", "inner"]),
        ]));
        assert_eq!(result, leaves_mismatch(locus, "/0/path"), "wrong order");

        let (result, locus) = run(json!([
            text_leaf(&["field:a"]),
            text_leaf(&["position:1"]),
            text_leaf(&["field:c", "inner"]),
        ]));
        assert_eq!(result, leaves_mismatch(locus, "/1/path"), "wrong segment");
    }

    /// Each leaf carries exactly one catalogued `text_profile` law: none, two,
    /// another role and an uncatalogued definition are all
    /// `operation-law-mismatch` at that leaf's `laws`.
    #[trace("TC-048", "FR-038-AC-44")]
    #[test]
    fn tc_048_leaf_source_refuses_a_wrong_or_missing_leaf_law() {
        let with_laws = |laws: Value| {
            let mut leaf = text_leaf(&["field:b"]);
            leaf["laws"] = laws;
            leaves_defect(
                "filament.op.structural.eq",
                json!([
                    text_leaf(&["field:a"]),
                    leaf,
                    text_leaf(&["field:c", "inner"]),
                ]),
                text_record_types(),
                ['a', 'b'],
            )
        };
        let good = || law_json("text_profile", text_law_definition());
        let cases = [
            ("no law", json!([])),
            ("two laws", json!([good(), good()])),
            (
                "another role",
                json!([law_json("integer_division", text_law_definition())]),
            ),
            (
                "an uncatalogued definition",
                json!([law_json("text_profile", dummy_law_definition('9'))]),
            ),
        ];
        for (name, laws) in cases {
            let (result, locus) = with_laws(laws);
            assert_eq!(result, leaves_mismatch(locus, "/1/laws"), "{name}");
        }
    }

    /// A leaf law the lock does not select is `operation-law-unselected`, after
    /// the leaf shape is settled.
    #[trace("TC-048", "FR-038-AC-44")]
    #[test]
    fn tc_048_leaf_source_refuses_an_unselected_leaf_law() {
        let (result, locus) = leaves_defect_locked(
            "filament.op.structural.eq",
            json!([
                text_leaf(&["field:a"]),
                text_leaf(&["field:b"]),
                text_leaf(&["field:c", "inner"]),
            ]),
            text_record_types(),
            ['a', 'b'],
            None,
            &empty_lock(),
        );
        assert_eq!(
            result,
            leaves_refused(
                locus,
                CheckedPackageRefusalCode::InvalidPackage,
                "/0/laws/0/definition",
                CheckedPackageRefusalCause::OperationLawUnselected,
            )
        );
    }

    /// Leaf law selection settles before any leaf mode, as the reference
    /// orders it: a leaf with an unselected law and no mode is
    /// `operation-law-unselected`, not `operation-mode-mismatch`.
    #[trace("TC-048", "FR-038-AC-44")]
    #[test]
    fn tc_048_leaf_law_selection_is_settled_before_leaf_modes() {
        let mut bare = text_leaf(&["field:a"]);
        bare.as_object_mut().expect("leaf").remove("mode");
        let (result, locus) = leaves_defect_locked(
            "filament.op.structural.eq",
            json!([
                bare,
                text_leaf(&["field:b"]),
                text_leaf(&["field:c", "inner"]),
            ]),
            text_record_types(),
            ['a', 'b'],
            None,
            &empty_lock(),
        );
        assert_eq!(
            result,
            leaves_refused(
                locus,
                CheckedPackageRefusalCode::InvalidPackage,
                "/0/laws/0/definition",
                CheckedPackageRefusalCause::OperationLawUnselected,
            )
        );
    }

    /// The `text_profile` pin of an alias chain is memoised and charged, so a
    /// record whose 300 fields each name a different alias of one 300-link
    /// chain costs the chain once (about 600 work units, inside the 1 000 the
    /// test meter allows) rather than once per field, which would exhaust it.
    #[trace("TC-048", "FR-038-AC-44")]
    #[test]
    fn tc_048_text_profile_pin_of_an_alias_chain_is_memoised_and_charged() {
        let id = |level: u32| char::from_u32(0x4e00 + level).expect("test id");
        let alias = |level: u32| id(1000 + level);
        let names: Vec<String> = (0..300).map(|level| format!("f{level}")).collect();
        let fields: Vec<(&str, char)> = names
            .iter()
            .enumerate()
            .map(|(level, name)| (name.as_str(), alias(u32::try_from(level).expect("level"))))
            .collect();
        let mut graph = vec![
            record_type_node('r', &fields),
            parameter_of('a', 'r'),
            parameter_of('b', 'r'),
        ];
        for level in 0..300 {
            let target = if level == 299 { 'x' } else { alias(level + 1) };
            graph.push(forwarding_node(
                alias(level),
                "composite_type",
                "alias",
                target,
            ));
        }
        graph.extend(profiled_text());
        let run = |limit: u64| {
            leaves_defect_metered(
                "filament.op.structural.eq",
                json!([]),
                graph.clone(),
                ['a', 'b'],
                None,
                &text_selecting_lock(),
                limit,
            )
        };
        let (result, locus) = run(1_000);
        assert_eq!(result, leaves_missing(locus));
        // The walk takes about 300 field visits plus 300 chain steps. A budget
        // of 450 holds the visits alone, so only charging the chain steps
        // exhausts it.
        let (result, _) = run(450);
        assert!(
            matches!(&result, Err(failure) if format!("{failure:?}").contains("Work")),
            "the chain steps must be charged to the work budget, got {result:?}"
        );
    }

    /// A shared chain has 299 aliases and a profile-bearing bounded domain:
    /// all 300 distinct forwarding nodes are named by one record's fields.
    fn structural_shared_chain() -> (Vec<CheckedSemanticNodeV2>, Vec<Value>) {
        let alias = |level: u32| char::from_u32(0x5600 + level).expect("test id");
        let names: Vec<String> = (0..300).map(|level| format!("f{level}")).collect();
        let fields: Vec<(&str, char)> = names
            .iter()
            .enumerate()
            .map(|(level, name)| {
                let id = if level == 299 {
                    'x'
                } else {
                    alias(u32::try_from(level).expect("level"))
                };
                (name.as_str(), id)
            })
            .collect();
        let mut nodes = vec![record_type_node('r', &fields)];
        for level in 0..299 {
            let target = if level == 298 { 'x' } else { alias(level + 1) };
            nodes.push(forwarding_node(
                alias(level),
                "composite_type",
                "alias",
                target,
            ));
        }
        nodes.extend(profiled_text());
        let leaves = names
            .iter()
            .map(|name| text_leaf(&[&format!("field:{name}")]))
            .collect();
        (nodes, leaves)
    }

    /// Actual leaf derivation pays for graph caches, paths, keys, expansions
    /// and both walks before each allocation, including the pin memo copies.
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn structural_leaf_walk_allocates_only_charged_storage() {
        let (nodes, leaves) = structural_shared_chain();
        let kinds = kinds_of(&nodes);
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(at, node)| (&node.node_id, at))
            .collect();
        let terms = decoded_terms(&nodes);
        let graph = Graph {
            nodes: &nodes,
            kinds: &kinds,
            index: &index,
            terms: &terms,
            structural_keys: &[],
        };
        let supplied: Vec<super::OperationLeafWire> = leaves
            .into_iter()
            .map(|leaf| serde_json::from_value(leaf).expect("leaf"))
            .collect();
        let catalog = operation_catalog();
        let definitions = catalog
            .law_role_definitions(LawRole::TextProfile)
            .expect("text profile");
        let root = node_id('r');
        let run = |limit| {
            let mut budget =
                crate::NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
            let at = pointer("/semantic_graph/nodes/0/body/operation/leaves");
            let operation_at = pointer("/semantic_graph/nodes/0/body/operation");
            let mut result = None;
            let allocated = allocation_counter::measure(|| {
                let mut meter = WorkMeter::over(&mut budget);
                let mut structural = StructuralTypes::default();
                let mut walk =
                    super::LeafWalk::new(graph, &mut meter, &mut structural, at, operation_at);
                result = Some((|| {
                    let count = walk.count(&root).map_err(|_| ())?;
                    let pins = walk
                        .first_leaf_fault(&root, &supplied, definitions)
                        .map_err(|_| ())?
                        .map_err(|_| ())?;
                    Ok::<_, ()>((count, pins))
                })());
            })
            .bytes_total;
            (
                result.expect("walk ran"),
                allocated,
                budget.read_storage_consumed(),
            )
        };
        let (result, allocated, charged) = run(u64::MAX);
        let (count, pins) = result.expect("sufficient budget");
        assert_eq!(count, 300);
        assert_eq!(pins.len(), 300);
        assert!(pins.iter().all(|pin| pin.as_deref() == Some("nfc")));
        assert!(charged > 0);
        assert_eq!(allocated, charged, "every derivation request was charged");
        assert!(run(charged).0.is_ok());
        assert!(run(charged - 1).0.is_err());
    }

    #[trace("TC-048", "FR-038-AC-224")]
    #[test]
    fn structural_forwarding_is_paid_once_across_both_leaf_passes() {
        let (nodes, leaves) = structural_shared_chain();
        let kinds = kinds_of(&nodes);
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position))
            .collect();
        let terms = decoded_terms(&nodes);
        let structural_keys: Vec<_> = nodes
            .iter()
            .map(|node| std::sync::Arc::new(node.node_id.clone()))
            .collect();
        let graph = Graph {
            nodes: &nodes,
            terms: &terms,
            kinds: &kinds,
            index: &index,
            structural_keys: &structural_keys,
        };
        let supplied: Vec<super::OperationLeafWire> = leaves
            .into_iter()
            .map(|leaf| serde_json::from_value(leaf).expect("lawful leaf"))
            .collect();
        let mut meter = WorkMeter::new(u64::MAX);
        let mut structural = StructuralTypes::default();
        let mut walk = super::LeafWalk::new(
            graph,
            &mut meter,
            &mut structural,
            pointer("/semantic_graph/nodes/0/body/operation/leaves"),
            pointer("/semantic_graph/nodes/0/body/operation"),
        );
        let before_count = walk.meter.consumed();
        assert!(matches!(walk.count(&node_id('r')), Ok(300)));
        let after_count = walk.meter.consumed();
        // Two distinct expanded nodes and 301 entered edges are the count
        // pass's leaf work. Pinning the shared profile chain costs 300 more;
        // the remaining 300 units belong to structural forwarding.
        assert_eq!(after_count - before_count, 2 + 301 + 300 + 300);
        assert_eq!(
            walk.structural.resolved.len(),
            300,
            "count pays each forwarder once"
        );
        let laws = operation_catalog()
            .law_role_definitions(LawRole::TextProfile)
            .expect("text law");
        let placed = walk.first_leaf_fault(&node_id('r'), &supplied, laws);
        assert!(matches!(placed, Ok(Ok(ref pins)) if pins.len() == 300));
        let after_placement = walk.meter.consumed();
        assert_eq!(
            after_placement - after_count,
            301,
            "placement pays only its 301 leaf visits, with no repeated forwarding or pin work"
        );
        assert_eq!(
            walk.structural.resolved.len(),
            300,
            "placement reuses paid suffixes"
        );
        assert_eq!(walk.pins.len(), 300, "pin lookup has its own memo");
    }

    #[trace("TC-048", "FR-038-AC-224")]
    #[test]
    fn text_profile_pin_retains_its_independent_exact_boundary() {
        let (nodes, _) = structural_shared_chain();
        let kinds = kinds_of(&nodes);
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position))
            .collect();
        let terms = decoded_terms(&nodes);
        let graph = Graph {
            nodes: &nodes,
            terms: &terms,
            kinds: &kinds,
            index: &index,
            structural_keys: &[],
        };
        let head = char::from_u32(0x5600).expect("test id");
        let mut meter = WorkMeter::new(300);
        let mut structural = StructuralTypes::default();
        let mut walk = super::LeafWalk::new(
            graph,
            &mut meter,
            &mut structural,
            pointer("/semantic_graph/nodes/0/body/operation/leaves"),
            pointer("/semantic_graph/nodes/0/body/operation"),
        );
        assert!(matches!(
            super::text_profile_pin(&node_id(head), &mut walk),
            Ok(Some(ref pin)) if pin.as_ref() == "nfc"
        ));
        assert_eq!(walk.meter.consumed(), 300);
        assert!(matches!(
            super::text_profile_pin(&node_id('x'), &mut walk),
            Ok(Some(ref pin)) if pin.as_ref() == "nfc"
        ));
        assert_eq!(walk.meter.consumed(), 300);
        assert!(
            walk.structural.resolved.is_empty(),
            "pin lookup did not resolve structural types"
        );

        let mut short_meter = WorkMeter::new(299);
        let mut short_structural = StructuralTypes::default();
        let mut short_walk = super::LeafWalk::new(
            graph,
            &mut short_meter,
            &mut short_structural,
            pointer("/semantic_graph/nodes/0/body/operation/leaves"),
            pointer("/semantic_graph/nodes/0/body/operation"),
        );
        let short = super::text_profile_pin(&node_id(head), &mut short_walk);
        let Err(super::LeafWalkEnd::Work(ValidationFailure::Incomplete(incomplete))) = short else {
            panic!("one less pin unit must return Work");
        };
        assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
        assert_eq!(incomplete.limit, 299);
        assert_eq!(incomplete.consumed, 300);
        assert_eq!(
            incomplete.path,
            Some(pointer("/semantic_graph/nodes/0/body/operation/leaves"))
        );
    }

    #[trace("TC-048", "FR-038-AC-224")]
    #[test]
    fn structural_shared_chain_has_measured_count_and_lawful_boundaries() {
        let (types, lawful) = structural_shared_chain();
        let lock = text_selecting_lock();
        let run = |leaves: Vec<Value>, limit| {
            let mut nodes = vec![];
            let mut operation = plain_operation("filament.op.structural.eq");
            operation["leaves"] = json!(leaves);
            nodes.push(custom_application_node(
                "binary",
                operation,
                vec![reference_to('a'), reference_to('b')],
            ));
            nodes.extend(types.clone());
            nodes.push(parameter_of('a', 'r'));
            nodes.push(parameter_of('b', 'r'));
            let locus = nodes[0].node_id.clone();
            let (result, work) = measured_defect_for_graph(nodes, &lock, limit);
            (result, work, locus)
        };
        let (missing, count_work, locus) = run(Vec::new(), u64::MAX);
        assert_eq!(missing, leaves_missing(locus.clone()));
        assert_eq!(run(Vec::new(), count_work).0, leaves_missing(locus.clone()));
        let (short, consumed, _) = run(Vec::new(), count_work - 1);
        assert_work(short, count_work - 1, consumed);

        let (admitted, lawful_work, _) = run(lawful.clone(), u64::MAX);
        assert_eq!(
            admitted,
            Ok(None),
            "all 300 leaves reach placement and admit"
        );
        assert!(
            lawful_work > count_work,
            "placement and law charges remain paid"
        );
        assert_eq!(run(lawful.clone(), lawful_work).0, Ok(None));
        let (short, consumed, _) = run(lawful, lawful_work - 1);
        assert_work(short, lawful_work - 1, consumed);
    }

    /// Private Graph controls only: these mismatched raw/retained headers are
    /// not reader admissions. The same indexed retained kind owns dispatch.
    fn check_forwarding_population_dispatch(population: bool) {
        let nodes = vec![
            forwarding_node('a', "composite_type", "alias", 'b'),
            forwarding_node(
                'b',
                "bounded_domain",
                if population {
                    "model_population"
                } else {
                    "integer_range"
                },
                'c',
            ),
            scalar_type_node('c', "integer"),
        ];
        let kinds = kinds_of(&nodes);
        let mut damaged = nodes.clone();
        damaged[1].semantic_form = if population {
            "integer_range"
        } else {
            "model_population"
        }
        .into();
        let found = if population {
            (1, kinds[1])
        } else {
            (2, kinds[2])
        };
        let paid = if population { 1 } else { 2 };
        let expected_cache = if population {
            vec![(0, found)]
        } else {
            vec![(0, found), (1, found)]
        };
        for nodes in [&nodes, &damaged] {
            let index = nodes
                .iter()
                .enumerate()
                .map(|(i, node)| (&node.node_id, i))
                .collect();
            let terms = decoded_terms(nodes);
            let graph = Graph {
                nodes,
                kinds: &kinds,
                index: &index,
                terms: &terms,
                structural_keys: &[],
            };
            let at = pointer("/semantic_graph/nodes/0/body/operation");
            let mut structural = StructuralTypes::default();
            let mut meter = WorkMeter::new(u64::MAX);
            assert_eq!(
                structural.resolve(&node_id('a'), &graph, &mut meter, &at),
                Ok(Some(found))
            );
            assert_eq!(meter.consumed(), paid);
            assert_eq!(structural.resolved, expected_cache);
            for head in ['a', 'b', 'a'] {
                assert_eq!(
                    structural.resolve(&node_id(head), &graph, &mut meter, &at),
                    Ok(Some(found))
                );
                assert_eq!(
                    meter.consumed(),
                    paid,
                    "a cached suffix or population stop is free"
                );
                assert_eq!(structural.resolved, expected_cache);
            }
            let mut short = StructuralTypes::default();
            let mut meter = WorkMeter::new(paid - 1);
            let result = short.resolve(&node_id('a'), &graph, &mut meter, &at);
            let Err(ValidationFailure::Incomplete(incomplete)) = result else {
                panic!("the exact forwarding prefix must exhaust its work budget");
            };
            assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
            assert_eq!(incomplete.limit, paid - 1);
            assert_eq!(incomplete.consumed, paid);
            assert_eq!(incomplete.path, Some(at));
            assert!(short.resolved.is_empty(), "an unpaid prefix is not cached");
        }
    }

    #[trace("TC-048")]
    #[test]
    fn forwarding_dispatch_retained_population_stops_despite_raw_nonpopulation() {
        check_forwarding_population_dispatch(true);
    }

    #[trace("TC-048")]
    #[test]
    fn forwarding_dispatch_retained_nonpopulation_forwards_despite_raw_population() {
        check_forwarding_population_dispatch(false);
    }

    fn check_text_pin_population_dispatch(population: bool) {
        let mut nodes = vec![
            forwarding_node('a', "composite_type", "alias", 'b'),
            forwarding_node(
                'b',
                "bounded_domain",
                if population {
                    "model_population"
                } else {
                    "text_bounds"
                },
                'x',
            ),
        ];
        nodes.extend(profiled_text());
        let kinds = kinds_of(&nodes);
        let mut damaged = nodes.clone();
        damaged[1].semantic_form = if population {
            "text_bounds"
        } else {
            "model_population"
        }
        .into();
        let expected = (!population).then(|| Box::<str>::from("nfc"));
        let paid = if population { 2 } else { 3 };
        let expected_pins = (0..paid as usize)
            .map(|i| (i, expected.clone()))
            .collect::<BTreeMap<_, _>>();
        for nodes in [&nodes, &damaged] {
            let index = nodes
                .iter()
                .enumerate()
                .map(|(i, node)| (&node.node_id, i))
                .collect();
            let terms = decoded_terms(nodes);
            let graph = Graph {
                nodes,
                kinds: &kinds,
                index: &index,
                terms: &terms,
                structural_keys: &[],
            };
            let at = pointer("/semantic_graph/nodes/0/body/operation/leaves");
            let mut meter = WorkMeter::new(u64::MAX);
            let mut structural = StructuralTypes::default();
            let mut walk = super::LeafWalk::new(
                graph,
                &mut meter,
                &mut structural,
                at.clone(),
                pointer("/semantic_graph/nodes/0/body/operation"),
            );
            let Ok(actual) = super::text_profile_pin(&node_id('a'), &mut walk) else {
                panic!("exact paid pin traversal must complete");
            };
            assert_eq!(actual, expected);
            assert_eq!(walk.meter.consumed(), paid);
            assert_eq!(
                walk.pins.iter().cloned().collect::<BTreeMap<_, _>>(),
                expected_pins
            );
            for head in ['b', 'a'] {
                let Ok(actual) = super::text_profile_pin(&node_id(head), &mut walk) else {
                    panic!("cached pin result must be free");
                };
                assert_eq!(actual, expected);
                assert_eq!(walk.meter.consumed(), paid);
                assert_eq!(
                    walk.pins.iter().cloned().collect::<BTreeMap<_, _>>(),
                    expected_pins
                );
            }
            assert!(
                walk.structural.resolved.is_empty(),
                "pin and forwarding caches are independent"
            );
            let mut short_meter = WorkMeter::new(paid - 1);
            let mut short_structural = StructuralTypes::default();
            let mut short = super::LeafWalk::new(
                graph,
                &mut short_meter,
                &mut short_structural,
                at.clone(),
                pointer("/semantic_graph/nodes/0/body/operation"),
            );
            let result = super::text_profile_pin(&node_id('a'), &mut short);
            let Err(super::LeafWalkEnd::Work(ValidationFailure::Incomplete(incomplete))) = result
            else {
                panic!("one fewer pin unit must exhaust the same prefix");
            };
            assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
            assert_eq!(incomplete.limit, paid - 1);
            assert_eq!(incomplete.consumed, paid);
            assert_eq!(incomplete.path, Some(at));
            assert!(
                short.pins.is_empty(),
                "an interrupted walk memoises no partial result"
            );
            assert!(short.structural.resolved.is_empty());
        }
    }

    #[trace("TC-048")]
    #[test]
    fn forwarding_dispatch_text_pin_stops_at_retained_population_despite_raw_nonpopulation() {
        check_text_pin_population_dispatch(true);
    }

    #[trace("TC-048")]
    #[test]
    fn forwarding_dispatch_text_pin_follows_retained_nonpopulation_despite_raw_population() {
        check_text_pin_population_dispatch(false);
    }

    /// The pin is paid and inspected before kind availability and self-type
    /// termination; these private states assert traversal order, not admission.
    #[trace("TC-048")]
    #[test]
    fn forwarding_dispatch_text_pin_is_paid_before_kind_and_self_type_checks() {
        let mut node = profiled_text_node('x', "nfc");
        node.semantic_type = node.node_id.clone();
        let nodes = vec![node];
        let terms = decoded_terms(&nodes);
        let index = nodes
            .iter()
            .enumerate()
            .map(|(i, node)| (&node.node_id, i))
            .collect();
        for kinds in [
            kinds_of(&nodes),
            vec![],
            vec![CheckedNodeKind::BoundedDomain(
                super::super::BoundedDomainForm::ModelPopulation,
            )],
        ] {
            let graph = Graph {
                nodes: &nodes,
                kinds: &kinds,
                index: &index,
                terms: &terms,
                structural_keys: &[],
            };
            let at = pointer("/semantic_graph/nodes/0/body/operation/leaves");
            for limit in [0, 1] {
                let mut meter = WorkMeter::new(limit);
                let mut structural = StructuralTypes::default();
                let mut walk = super::LeafWalk::new(
                    graph,
                    &mut meter,
                    &mut structural,
                    at.clone(),
                    pointer("/semantic_graph/nodes/0/body/operation"),
                );
                let result = super::text_profile_pin(&node_id('x'), &mut walk);
                if limit == 0 {
                    let Err(super::LeafWalkEnd::Work(ValidationFailure::Incomplete(incomplete))) =
                        result
                    else {
                        panic!("even a directly readable pin must first be paid");
                    };
                    assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
                    assert_eq!(incomplete.limit, 0);
                    assert_eq!(incomplete.consumed, 1);
                    assert_eq!(incomplete.path, Some(at.clone()));
                    assert!(walk.pins.is_empty());
                } else {
                    let Ok(pin) = result else {
                        panic!("paid pin must precede the kind/self-type check");
                    };
                    assert_eq!(pin.as_deref(), Some("nfc"));
                    assert_eq!(
                        walk.pins.iter().cloned().collect::<BTreeMap<_, _>>(),
                        BTreeMap::from([(0, Some(Box::<str>::from("nfc")))])
                    );
                }
                assert_eq!(walk.meter.consumed(), 1);
            }
        }
    }

    #[trace("TC-048")]
    #[test]
    fn forwarding_dispatch_text_pin_cycles_missing_targets_and_self_types_cache_no_pin() {
        for target in ['a', 'z', 'b'] {
            let nodes = vec![
                forwarding_node('a', "composite_type", "alias", 'b'),
                forwarding_node('b', "bounded_domain", "text_bounds", target),
            ];
            let kinds = kinds_of(&nodes);
            let index = nodes
                .iter()
                .enumerate()
                .map(|(i, node)| (&node.node_id, i))
                .collect();
            let terms = decoded_terms(&nodes);
            let graph = Graph {
                nodes: &nodes,
                kinds: &kinds,
                index: &index,
                terms: &terms,
                structural_keys: &[],
            };
            let at = pointer("/semantic_graph/nodes/0/body/operation/leaves");
            let mut meter = WorkMeter::new(2);
            let mut structural = StructuralTypes::default();
            let mut walk = super::LeafWalk::new(
                graph,
                &mut meter,
                &mut structural,
                at.clone(),
                pointer("/semantic_graph/nodes/0/body/operation"),
            );
            for head in ['a', 'b', 'a'] {
                let Ok(pin) = super::text_profile_pin(&node_id(head), &mut walk) else {
                    panic!("a paid absent pin and its memo must resolve");
                };
                assert_eq!(pin, None);
                assert_eq!(
                    walk.meter.consumed(),
                    2,
                    "a revisited or missing target is not paid again"
                );
                assert_eq!(
                    walk.pins.iter().cloned().collect::<BTreeMap<_, _>>(),
                    BTreeMap::from([(0, None), (1, None)])
                );
            }
            let mut short_meter = WorkMeter::new(1);
            let mut short_structural = StructuralTypes::default();
            let mut short = super::LeafWalk::new(
                graph,
                &mut short_meter,
                &mut short_structural,
                at.clone(),
                pointer("/semantic_graph/nodes/0/body/operation"),
            );
            let result = super::text_profile_pin(&node_id('a'), &mut short);
            let Err(super::LeafWalkEnd::Work(ValidationFailure::Incomplete(incomplete))) = result
            else {
                panic!("the second distinct node must be paid before termination");
            };
            assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
            assert_eq!(incomplete.limit, 1);
            assert_eq!(incomplete.consumed, 2);
            assert_eq!(incomplete.path, Some(at));
            assert!(short.pins.is_empty());
        }
    }

    #[trace("TC-048", "FR-038-AC-224")]
    #[test]
    fn structural_forwarding_charges_each_mixed_chain_suffix_once_per_application() {
        let nodes = vec![
            forwarding_node('a', "composite_type", "alias", 'b'),
            forwarding_node('b', "bounded_domain", "integer_range", 'c'),
            forwarding_node('c', "composite_type", "alias", 'd'),
            scalar_type_node('d', "integer"),
        ];
        let kinds = kinds_of(&nodes);
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position))
            .collect();
        let terms = decoded_terms(&nodes);
        let graph = Graph {
            nodes: &nodes,
            terms: &terms,
            kinds: &kinds,
            index: &index,
            structural_keys: &[],
        };
        let at = pointer("/semantic_graph/nodes/0/body/operation");
        let mut structural = StructuralTypes::default();
        let mut meter = WorkMeter::new(3);
        let expected = Some((3, kinds[3]));
        assert_eq!(
            structural.resolve(&node_id('a'), &graph, &mut meter, &at),
            Ok(expected)
        );
        assert_eq!(meter.consumed(), 3);
        for head in ['a', 'b', 'c', 'd', 'a'] {
            assert_eq!(
                structural.resolve(&node_id(head), &graph, &mut meter, &at),
                Ok(expected)
            );
            assert_eq!(meter.consumed(), 3, "resolved suffix or terminal is free");
        }
        let mut second_application = StructuralTypes::default();
        let mut second_meter = WorkMeter::new(3);
        assert_eq!(
            second_application.resolve(&node_id('a'), &graph, &mut second_meter, &at),
            Ok(expected)
        );
        assert_eq!(second_meter.consumed(), 3);
        let short =
            StructuralTypes::default().resolve(&node_id('a'), &graph, &mut WorkMeter::new(2), &at);
        let Err(ValidationFailure::Incomplete(incomplete)) = short else {
            panic!("third forwarding node must return Work: {short:?}");
        };
        assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
        assert_eq!(incomplete.limit, 2);
        assert_eq!(incomplete.consumed, 3);
        assert_eq!(incomplete.path, Some(at));
    }

    #[trace("TC-048", "FR-038-AC-224")]
    #[test]
    fn structural_forwarding_missing_target_and_cycle_remain_resolution_failures() {
        let cases = [
            forwarding_node('c', "composite_type", "alias", 'z'),
            forwarding_node('c', "composite_type", "alias", 'a'),
        ];
        for last in cases {
            let nodes = vec![
                forwarding_node('a', "composite_type", "alias", 'b'),
                forwarding_node('b', "bounded_domain", "integer_range", 'c'),
                last,
            ];
            let kinds = kinds_of(&nodes);
            let index: GraphIndex<'_> = nodes
                .iter()
                .enumerate()
                .map(|(position, node)| (&node.node_id, position))
                .collect();
            let terms = decoded_terms(&nodes);
            let graph = Graph {
                nodes: &nodes,
                terms: &terms,
                kinds: &kinds,
                index: &index,
                structural_keys: &[],
            };
            let at = pointer("/semantic_graph/nodes/0/body/operation");
            let mut structural = StructuralTypes::default();
            let mut exact = WorkMeter::new(3);
            assert_eq!(
                structural.resolve(&node_id('a'), &graph, &mut exact, &at),
                Ok(None)
            );
            assert_eq!(exact.consumed(), 3);
            let short = StructuralTypes::default().resolve(
                &node_id('a'),
                &graph,
                &mut WorkMeter::new(2),
                &at,
            );
            assert!(matches!(short, Err(ValidationFailure::Incomplete(_))));
        }
    }

    #[trace("TC-048", "FR-038-AC-224")]
    #[test]
    fn union_arms_propagates_structural_work_before_testing_its_constraint() {
        let mut application = custom_application_node(
            "case",
            plain_operation("filament.op.control.case"),
            Vec::new(),
        );
        edit_body(&mut application, |body| {
            body["result_type"] = json!(node_id('i'));
            body["arguments"] = json!([
                reference_to('p'),
                { "term": "binding", "name": "Only", "value": {
                    "term": "aggregate", "members": [
                        { "term": "aggregate", "members": [] }, reference_to('q'),
                    ],
                } },
            ]);
        });
        let union = graph_node(
            'U',
            "composite_type",
            "union",
            &node_id('U'),
            json!({ "term": "aggregate", "members": [{
                "term": "binding", "name": "Only",
                "value": { "term": "aggregate", "members": [] },
            }] }),
        );
        let nodes = vec![
            application,
            parameter_of('p', 'u'),
            forwarding_node('u', "composite_type", "alias", 'U'),
            union,
            parameter_of('q', 'i'),
            scalar_type_node('i', "integer"),
        ];
        let kinds = kinds_of(&nodes);
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position))
            .collect();
        let terms = decoded_terms(&nodes);
        let structural_keys: Vec<_> = nodes
            .iter()
            .map(|node| std::sync::Arc::new(node.node_id.clone()))
            .collect();
        let graph = Graph {
            nodes: &nodes,
            terms: &terms,
            kinds: &kinds,
            index: &index,
            structural_keys: &structural_keys,
        };
        let application = Application {
            node: &nodes[0],
            position: 0,
        };
        let exact = super::union_arms_hold(
            application,
            0,
            1,
            &graph,
            &ModelOwners::default(),
            &mut WorkMeter::new(1),
            &mut StructuralTypes::default(),
        );
        assert_eq!(exact, Ok(true));
        let short = super::union_arms_hold(
            application,
            0,
            1,
            &graph,
            &ModelOwners::default(),
            &mut WorkMeter::new(0),
            &mut StructuralTypes::default(),
        );
        let Err(ValidationFailure::Incomplete(incomplete)) = short else {
            panic!("union constraint must propagate Work: {short:?}");
        };
        assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
        assert_eq!(
            incomplete.path,
            Some(pointer("/semantic_graph/nodes/0/body/operation"))
        );

        let operation_nodes = nodes.clone();
        let (ordinary, total) =
            measured_defect_for_graph(operation_nodes.clone(), &empty_lock(), u64::MAX);
        assert_eq!(ordinary, Ok(None), "the complete case operation admits");
        let forwarding_refusal = (1..total).find_map(|limit| {
            let (outcome, _) =
                measured_defect_for_graph(operation_nodes.clone(), &empty_lock(), limit);
            match outcome {
                Err(ValidationFailure::Incomplete(incomplete))
                    if incomplete.path
                        == Some(pointer("/semantic_graph/nodes/0/body/operation")) =>
                {
                    Some(incomplete)
                }
                _ => None,
            }
        });
        let incomplete = forwarding_refusal.expect("union forwarding has its own Work refusal");
        assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
    }

    #[trace("TC-048", "FR-038-AC-224")]
    #[test]
    fn union_binder_matches_rebuilt_indexed_payload_type() {
        use crate::checked_package::shared::CheckedNodePathSegment;

        let source = scalar_type_node('i', "integer");
        let generated = CheckedNodeId {
            package: "checked".into(),
            path: vec![
                CheckedNodePathSegment::Name("scalar_type".into()),
                CheckedNodePathSegment::Node(std::sync::Arc::new(source.node_id.clone())),
            ],
            ordinal: 0,
        };
        let indexed = CheckedNodeId {
            package: "checked".into(),
            path: vec![
                CheckedNodePathSegment::Name("scalar_type".into()),
                CheckedNodePathSegment::Index(0),
            ],
            ordinal: 0,
        };
        let mut type_node = scalar_type_node('x', "integer");
        type_node.node_id = indexed.clone();
        type_node.semantic_type = indexed.clone();
        let mut binder = parameter_of('q', 'x');
        binder.semantic_type = indexed.clone();
        let nodes = [source, type_node, binder];
        let kinds = kinds_of(&nodes);
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position))
            .collect();
        let terms = decoded_terms(&nodes);
        let structural_keys = [
            std::sync::Arc::new(nodes[0].node_id.clone()),
            std::sync::Arc::new(generated.clone()),
            std::sync::Arc::new(nodes[2].node_id.clone()),
        ];
        let graph = Graph {
            nodes: &nodes,
            kinds: &kinds,
            index: &index,
            structural_keys: &structural_keys,
            terms: &terms,
        };
        let bound = super::CheckedTerm::Reference {
            target: nodes[2].node_id.clone(),
        };
        let mut meter = WorkMeter::new(100);
        assert_eq!(
            super::binder_matches_payload(&bound, &generated, &graph, &mut meter).ok(),
            Some(true)
        );
        assert_eq!(
            super::binder_matches_payload(&bound, &indexed, &graph, &mut meter).ok(),
            Some(true)
        );
        assert_eq!(
            super::binder_matches_payload(&bound, &node_id('z'), &graph, &mut meter).ok(),
            Some(false)
        );
        assert_eq!(
            super::conforms_to_type(
                &generated,
                Some(&indexed),
                &graph,
                &ModelOwners::default(),
                &mut meter,
            ),
            Ok(true),
        );
        assert_eq!(
            super::conforms_to_type(
                &node_id('z'),
                Some(&node_id('z')),
                &graph,
                &ModelOwners::default(),
                &mut meter,
            ),
            Ok(false),
            "an unselected wire type cannot pass by fallback equality",
        );
    }

    #[trace("TC-048", "FR-038-AC-224")]
    #[test]
    fn inner_result_and_leaf_edges_propagate_structural_work() {
        let mut contains = custom_application_node(
            "collection",
            plain_operation("filament.op.collection.contains"),
            vec![reference_to('p'), reference_to('q')],
        );
        edit_body(&mut contains, |body| {
            body["result_type"] = json!(node_id('b'))
        });
        let inner = vec![
            contains,
            forwarding_node('w', "composite_type", "alias", 's'),
            collection_type_node('s', "set", 'i'),
            scalar_type_node('i', "integer"),
            scalar_type_node('b', "boolean"),
            parameter_of('p', 'w'),
            parameter_of('q', 'i'),
        ];

        let mut flatten = custom_application_node(
            "collection",
            plain_operation("filament.op.collection.flatten"),
            vec![reference_to('p')],
        );
        edit_body(&mut flatten, |body| {
            body["result_type"] = json!(node_id('w'))
        });
        let result_inner = vec![
            flatten,
            forwarding_node('w', "composite_type", "alias", 's'),
            collection_type_node('s', "set", 'i'),
            collection_type_node('q', "sequence", 's'),
            scalar_type_node('i', "integer"),
            parameter_of('p', 'q'),
        ];

        let mut record = custom_application_node(
            "binary",
            plain_operation("filament.op.structural.eq"),
            vec![reference_to('p'), reference_to('q')],
        );
        edit_body(&mut record, |body| {
            body["result_type"] = json!(node_id('b'))
        });
        let leaf_edge = vec![
            record,
            record_type_node('r', &[("value", 'w')]),
            forwarding_node('w', "composite_type", "alias", 'i'),
            scalar_type_node('i', "integer"),
            scalar_type_node('b', "boolean"),
            parameter_of('p', 'r'),
            parameter_of('q', 'r'),
        ];

        for (route, nodes) in [
            ("inner:0", inner),
            ("result_inner", result_inner),
            ("leaf edge", leaf_edge),
        ] {
            let mut direct = nodes.clone();
            match route {
                "inner:0" => direct[5].semantic_type = node_id('s'),
                "result_inner" => edit_body(&mut direct[0], |body| {
                    body["result_type"] = json!(node_id('s'))
                }),
                "leaf edge" => {
                    edit_body(&mut direct[1], |body| {
                        body["members"][0]["value"]["target"] = json!(node_id('i'));
                    });
                }
                _ => unreachable!("the test lists every route"),
            }
            let (direct_ordinary, direct_work) =
                measured_defect_for_graph(direct.clone(), &empty_lock(), u64::MAX);
            assert_eq!(
                direct_ordinary,
                Ok(None),
                "{route} direct control must be valid"
            );
            let (ordinary, exact) =
                measured_defect_for_graph(nodes.clone(), &empty_lock(), u64::MAX);
            assert_eq!(ordinary, Ok(None), "{route} operation must be valid");
            assert_eq!(
                exact,
                direct_work + 1,
                "{route} pays one test-authored structural forwarding unit"
            );
            assert_eq!(
                measured_defect_for_graph(nodes.clone(), &empty_lock(), exact).0,
                Ok(None),
                "{route} must admit at its measured operation budget"
            );
            let (short, consumed) =
                measured_defect_for_graph(nodes.clone(), &empty_lock(), exact - 1);
            assert_work(short, exact - 1, consumed);
            let forwarding_work = (0..direct_work).find_map(|limit| {
                let (direct_outcome, _) =
                    measured_defect_for_graph(direct.clone(), &empty_lock(), limit);
                let (forward_outcome, consumed) =
                    measured_defect_for_graph(nodes.clone(), &empty_lock(), limit);
                match (direct_outcome, forward_outcome) {
                    (
                        Err(ValidationFailure::Incomplete(direct_failure)),
                        Err(ValidationFailure::Incomplete(forward_failure)),
                    ) if direct_failure.path
                        == Some(pointer("/semantic_graph/nodes/0/body/operation/leaves"))
                        && forward_failure.path
                            == Some(pointer("/semantic_graph/nodes/0/body/operation")) =>
                    {
                        Some((limit, forward_failure, consumed))
                    }
                    _ => None,
                }
            });
            let (limit, incomplete, consumed) = forwarding_work
                .unwrap_or_else(|| panic!("{route} must fail at its forwarding edge"));
            assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work, "{route}");
            assert_eq!(incomplete.limit, limit, "{route}");
            assert_eq!(incomplete.consumed, limit + 1, "{route}");
            assert_eq!(incomplete.consumed, consumed, "{route}");
        }
    }

    /// An entry that names no leaf source admits no leaves: a supplied one is
    /// `operation-law-mismatch`, as the reference reader refuses it.
    #[trace("TC-048", "FR-038-AC-44")]
    #[test]
    fn tc_048_entry_without_a_leaf_source_refuses_a_supplied_leaf() {
        let mut operation = plain_operation(CATALOGUED_IDENTITY);
        operation["leaves"] = json!([text_leaf(&["field:a"])]);
        let node = custom_application_node(
            "binary",
            operation,
            vec![
                json!({ "term": "literal", "value": 1 }),
                json!({ "term": "literal", "value": 2 }),
            ],
        );
        assert_eq!(
            defect_for(&node),
            leaves_mismatch(node.node_id.clone(), "/0")
        );
    }

    /// The no-source check runs ahead of the per-law selection loop, as the
    /// reference orders it: `integer.div` carries a law the empty lock does not
    /// select, and a supplied leaf is still `operation-law-mismatch`.
    #[trace("TC-048", "FR-038-AC-44")]
    #[test]
    fn tc_048_entry_without_a_leaf_source_refuses_a_leaf_before_law_selection() {
        let mut operation = plain_operation(INTEGER_DIV_IDENTITY);
        operation["laws"] = json!([law_json(
            "integer_division",
            real_integer_division_truncating_definition()
        )]);
        operation["leaves"] = json!([text_leaf(&["field:a"])]);
        let node = custom_application_node(
            "binary",
            operation,
            vec![
                json!({ "term": "literal", "value": 1 }),
                json!({ "term": "literal", "value": 2 }),
            ],
        );
        assert_eq!(
            defect_for(&node),
            leaves_mismatch(node.node_id.clone(), "/0")
        );
    }

    /// `result_inner` over a result that is not a set, bag or ordered set
    /// expects no leaves: `collection.flatten` to a `sequence` of text refuses
    /// one supplied leaf and admits none.
    #[trace("TC-048", "FR-038-AC-44")]
    #[test]
    fn tc_048_result_inner_over_a_sequence_result_refuses_a_supplied_leaf() {
        let mut nested = vec![
            collection_type_node('q', "sequence", 'x'),
            collection_type_node('n', "sequence", 'q'),
            collection_type_node('R', "sequence", 'x'),
            parameter_of('a', 'n'),
        ];
        nested.extend(profiled_text());
        let run = |leaves: Value| {
            leaves_defect_result(
                "filament.op.collection.flatten",
                leaves,
                nested.clone(),
                ['a'],
                Some('R'),
            )
        };
        let (result, locus) = run(json!([text_leaf(&["inner"])]));
        assert_eq!(result, leaves_mismatch(locus, "/0"), "one leaf");
        let (result, _) = run(json!([]));
        assert_eq!(result, Ok(None), "no leaf");
    }

    /// A text leaf whose type pins no `text_profile` is undecidable, as in the
    /// reference: `ill_typed`/`operator-ineligible` at `operation.leaves`,
    /// even when the same `text` scalar is also reached through a pinning
    /// wrapper.
    #[trace("TC-048", "FR-038-AC-44")]
    #[test]
    fn tc_048_text_leaf_pinning_no_profile_is_ineligible() {
        let types = vec![
            record_type_node('r', &[("a", 'x'), ("b", 'T')]),
            parameter_of('a', 'r'),
            parameter_of('b', 'r'),
        ]
        .into_iter()
        .chain(profiled_text())
        .collect::<Vec<_>>();
        for leaves in [
            json!([text_leaf(&["field:a"]), text_leaf(&["field:b"])]),
            json!([]),
        ] {
            let (result, locus) = leaves_defect(
                "filament.op.structural.eq",
                leaves,
                types.clone(),
                ['a', 'b'],
            );
            assert_eq!(result, leaves_ineligible(locus));
        }
    }

    /// Each leaf's mode must be a catalogued `text_profile` mode: absent,
    /// another kind and an uncatalogued value are `operation-mode-mismatch`
    /// at the member at fault; a catalogued value other than the type's pin is
    /// `operation-mode-type-mismatch`.
    #[trace("TC-048", "FR-038-AC-44")]
    #[test]
    fn tc_048_leaf_mode_must_be_the_pinned_text_profile() {
        let with_mode = |mode: Option<Value>| {
            let mut leaf = text_leaf(&["field:b"]);
            match mode {
                Some(mode) => leaf["mode"] = mode,
                None => {
                    leaf.as_object_mut().expect("leaf").remove("mode");
                }
            }
            leaves_defect(
                "filament.op.structural.eq",
                json!([
                    text_leaf(&["field:a"]),
                    leaf,
                    text_leaf(&["field:c", "inner"]),
                ]),
                text_record_types(),
                ['a', 'b'],
            )
        };
        let refused = |locus, suffix: &str, cause| {
            leaves_refused(
                locus,
                CheckedPackageRefusalCode::InvalidPackage,
                suffix,
                cause,
            )
        };
        let mismatch = CheckedPackageRefusalCause::OperationModeMismatch;
        let (result, locus) = with_mode(None);
        assert_eq!(result, refused(locus, "/1/mode", mismatch), "no mode");
        let (result, locus) = with_mode(Some(json!({ "kind": "rounding", "value": "exact" })));
        assert_eq!(
            result,
            refused(locus, "/1/mode/kind", mismatch),
            "another kind"
        );
        let (result, locus) = with_mode(Some(json!({ "kind": "text_profile", "value": "x" })));
        assert_eq!(
            result,
            refused(locus, "/1/mode/value", mismatch),
            "uncatalogued value"
        );
        let (result, locus) = with_mode(Some(json!({ "kind": "text_profile", "value": "nfd" })));
        assert_eq!(
            result,
            refused(
                locus,
                "/1/mode/value",
                CheckedPackageRefusalCause::OperationModeTypeMismatch
            ),
            "catalogued but not the pin"
        );
    }

    /// A tuple type keyed on `id_byte` over `members`.
    fn tuple_type_node(id_byte: char, members: &[char]) -> CheckedSemanticNodeV2 {
        let members: Vec<Value> = members.iter().map(|byte| reference_to(*byte)).collect();
        graph_node(
            id_byte,
            "composite_type",
            "tuple",
            &node_id(id_byte),
            json!({ "term": "aggregate", "members": members }),
        )
    }

    /// An alias or bounded-domain node keyed on `id_byte` that continues
    /// through its semantic type `target`.
    fn forwarding_node(
        id_byte: char,
        tag: &str,
        form: &str,
        target: char,
    ) -> CheckedSemanticNodeV2 {
        graph_node(
            id_byte,
            tag,
            form,
            &node_id(target),
            json!({ "term": "aggregate", "members": [] }),
        )
    }

    fn leaves_ineligible(
        locus: CheckedNodeId,
    ) -> Result<Option<ValidationFailure>, ValidationFailure> {
        Ok(Some(refused_at(
            CheckedPackageRefusalCode::IllTyped,
            "/semantic_graph/nodes/0/body/operation/leaves",
            Some(CheckedPackageRefusalCause::OperatorIneligible),
            locus,
        )))
    }

    /// `structural.eq` over parameters `a` and `b` of the type keyed `r`.
    fn eq_over(
        r: char,
        types: Vec<CheckedSemanticNodeV2>,
    ) -> Result<Option<ValidationFailure>, ValidationFailure> {
        let mut graph = types;
        graph.push(parameter_of('a', r));
        graph.push(parameter_of('b', r));
        leaves_defect("filament.op.structural.eq", json!([]), graph, ['a', 'b']).0
    }

    /// The text leaf is found through an alias, a bounded domain, a tuple
    /// position, an option and a collection inside a record, each with
    /// `leaves` empty; the same shapes over integers are admitted.
    #[trace("TC-048", "FR-038-AC-43")]
    #[test]
    fn tc_048_leaf_walk_reaches_text_through_every_type_form() {
        let probe = |text_tag: &str, text_form: &str| {
            assert_eq!(text_tag, "scalar_type");
            let leaf = |id_byte: char| scalar_type_node(id_byte, text_form);
            let cases: [(&str, Vec<CheckedSemanticNodeV2>); 5] = [
                (
                    "alias",
                    vec![
                        record_type_node('r', &[("f", 'l')]),
                        forwarding_node('l', "composite_type", "alias", 'x'),
                    ],
                ),
                (
                    "bounded domain",
                    vec![
                        record_type_node('r', &[("f", 'd')]),
                        forwarding_node('d', "bounded_domain", "text_bounds", 'x'),
                    ],
                ),
                ("tuple", vec![tuple_type_node('r', &['i', 'x'])]),
                (
                    "option in a record",
                    vec![
                        record_type_node('r', &[("f", 'o')]),
                        collection_type_node('o', "option", 'x'),
                    ],
                ),
                (
                    "set in a record",
                    vec![
                        record_type_node('r', &[("f", 's')]),
                        collection_type_node('s', "set", 'x'),
                    ],
                ),
            ];
            cases.map(|(name, mut types)| {
                types.push(scalar_type_node('i', "integer"));
                types.push(leaf('x'));
                (name, types)
            })
        };
        for (name, types) in probe("scalar_type", "text") {
            let locus = {
                let (_, locus) =
                    leaves_defect("filament.op.structural.eq", json!([]), vec![], ['r', 'r']);
                locus
            };
            assert_eq!(
                eq_over('r', types),
                leaves_missing(locus),
                "{name} over text"
            );
        }
        for (name, types) in probe("scalar_type", "integer") {
            assert_eq!(eq_over('r', types), Ok(None), "{name} over integer");
        }
    }

    /// `result_inner` expects leaves only for a `set`, `bag` or
    /// `ordered_set` result: `collection.flatten` from a sequence of
    /// sequences of text to a sequence of text admits `[]`, as the
    /// reference reader does, while `collection.set` of text and a flatten
    /// whose result is a set of text are law-missing.
    #[trace("TC-048", "FR-038-AC-43")]
    #[test]
    fn tc_048_result_inner_counts_leaves_only_for_set_like_results() {
        let nested = |result_form: &str| {
            vec![
                collection_type_node('q', "sequence", 'x'),
                collection_type_node('n', "sequence", 'q'),
                collection_type_node('R', result_form, 'x'),
                scalar_type_node('x', "text"),
                parameter_of('a', 'n'),
            ]
        };
        let (result, _) = leaves_defect_result(
            "filament.op.collection.flatten",
            json!([]),
            nested("sequence"),
            ['a'],
            Some('R'),
        );
        assert_eq!(result, Ok(None), "sequence result expects no leaves");
        for identity in [
            "filament.op.collection.flatten",
            "filament.op.collection.set",
        ] {
            let operands: &[char] = if identity.ends_with("set") {
                &[]
            } else {
                &['a']
            };
            for form in ["set", "bag", "ordered_set"] {
                let (result, locus) = leaves_defect_result(
                    identity,
                    json!([]),
                    nested(form),
                    operands.iter().copied(),
                    Some('R'),
                );
                assert_eq!(
                    result,
                    leaves_missing(locus),
                    "{identity} to a {form} of text"
                );
            }
        }
    }

    /// A cycle through an option or collection alone, with no record or
    /// tuple between the two visits, is `ill_typed`/`operator-ineligible`
    /// (also under a work limit that would be exhausted by following it), a
    /// field whose type is not in the graph is the same refusal, and a type
    /// that reaches itself through a record is admitted (FR-038-AC-70).
    #[trace("TC-048", "FR-038-AC-43")]
    #[test]
    fn tc_048_leaf_walk_refuses_a_record_free_cycle_and_an_unresolved_node() {
        let (_, locus) = leaves_defect("filament.op.structural.eq", json!([]), vec![], ['r', 'r']);
        let option_of_itself = vec![
            collection_type_node('o', "option", 'o'),
            scalar_type_node('x', "text"),
        ];
        assert_eq!(
            eq_over('o', option_of_itself),
            leaves_ineligible(locus.clone()),
            "option of itself"
        );
        let through_a_record = vec![
            record_type_node('r', &[("name", 'x'), ("next", 'o')]),
            collection_type_node('o', "option", 's'),
            collection_type_node('s', "sequence", 'o'),
            scalar_type_node('x', "text"),
        ];
        assert_eq!(
            eq_over('r', through_a_record),
            leaves_ineligible(locus.clone()),
            "a record holding a field of a record-free cycle"
        );
        let dangling = vec![record_type_node('r', &[("f", 'm')])];
        assert_eq!(
            eq_over('r', dangling),
            leaves_ineligible(locus),
            "unresolved"
        );
        let record_cycle = vec![
            record_type_node('r', &[("next", 'o')]),
            collection_type_node('o', "option", 'r'),
        ];
        assert_eq!(
            eq_over('r', record_cycle),
            Ok(None),
            "a record that reaches itself and no text admits with `leaves` empty"
        );
    }

    /// Nesting is bounded by the work budget, not a depth cutoff: text under
    /// 40 options is still found, and 2000 options of integer exhaust the
    /// budget instead of being admitted or overflowing the stack.
    #[trace("TC-048", "FR-038-AC-43")]
    #[test]
    fn tc_048_leaf_walk_depth_is_bounded_by_the_work_budget() {
        let chain = |depth: u32, leaf: &str| {
            let id = |level: u32| char::from_u32(0x4e00 + level).expect("test id");
            let mut types = vec![scalar_type_node('x', leaf)];
            types.extend((0..depth).map(|level| {
                let inner = if level + 1 == depth {
                    'x'
                } else {
                    id(level + 1)
                };
                collection_type_node(id(level), "option", inner)
            }));
            let outer = if depth == 0 { 'x' } else { id(0) };
            let mut graph = types;
            graph.push(parameter_of('a', outer));
            graph.push(parameter_of('b', outer));
            leaves_defect("filament.op.structural.eq", json!([]), graph, ['a', 'b'])
        };
        let (result, locus) = chain(40, "text");
        assert_eq!(result, leaves_missing(locus), "text under 40 options");
        let (result, _) = chain(40, "integer");
        assert_eq!(result, Ok(None), "integer under 40 options");
        let (result, _) = chain(2000, "integer");
        assert!(
            matches!(&result, Err(failure) if format!("{failure:?}").contains("Work")),
            "2000 nested options must exhaust the work budget, got {result:?}"
        );
    }

    /// The leaf count settles before any leaf's mode: with a leaf whose mode
    /// disagrees with its field's pinned rounding, too few leaves are
    /// `operation-law-missing` and a record-free cycle is
    /// `ill_typed`/`operator-ineligible`, not `operation-mode-type-mismatch`.
    #[trace("TC-048", "FR-038-AC-43")]
    #[test]
    fn tc_048_leaf_count_is_settled_before_leaf_modes() {
        let rounded = || {
            graph_node(
                'f',
                "bounded_domain",
                "decimal_range",
                &node_id('d'),
                json!({
                    "term": "aggregate",
                    "members": [{
                        "term": "binding",
                        "name": "rounding",
                        "value": { "term": "literal", "value": "nearest-even" },
                    }],
                }),
            )
        };
        let bad_leaf = json!([{
            "path": ["field:f"],
            "mode": { "kind": "rounding", "value": "toward-zero" },
            "laws": [],
        }]);
        let run = |fields: &[(&str, char)], mut types: Vec<CheckedSemanticNodeV2>| {
            types.push(record_type_node('r', fields));
            types.push(rounded());
            types.push(scalar_type_node('d', "decimal"));
            types.push(scalar_type_node('x', "text"));
            types.push(parameter_of('a', 'r'));
            types.push(parameter_of('b', 'r'));
            leaves_defect(
                "filament.op.structural.eq",
                bad_leaf.clone(),
                types,
                ['a', 'b'],
            )
        };
        let (result, locus) = run(&[("f", 'f'), ("a", 'x'), ("b", 'x')], vec![]);
        assert_eq!(result, leaves_missing(locus), "too few leaves");
        let (result, locus) = run(
            &[("f", 'f'), ("next", 'o')],
            vec![collection_type_node('o', "option", 'o')],
        );
        assert_eq!(result, leaves_ineligible(locus), "record-free cycle");
    }

    /// Records sharing field types are counted once per type node: 12 levels
    /// of 4 fields all naming the next level (4^12 paths) finish inside the
    /// work budget instead of hanging.
    #[trace("TC-048", "FR-038-AC-43")]
    #[test]
    fn tc_048_leaf_walk_counts_each_shared_type_once() {
        let id = |level: u32| char::from_u32(0x4e00 + level).expect("test id");
        let mut graph = vec![scalar_type_node('i', "integer")];
        for level in 0..12 {
            let below = if level == 11 { 'i' } else { id(level + 1) };
            graph.push(record_type_node(
                id(level),
                &[("a", below), ("b", below), ("c", below), ("d", below)],
            ));
        }
        assert_eq!(eq_over(id(0), graph), Ok(None));
    }

    /// The expected paths are derived lazily, never listed: 16 levels of 10
    /// fields. When every field names the next level over text there are
    /// 10^16 leaves, so any supplied list is refused by count at once; when
    /// only the first field does and the others are integers there is one
    /// leaf at a 16-segment path, which is compared exactly, and a wrong
    /// segment deep in it is refused.
    #[trace("TC-048", "FR-038-AC-44")]
    #[test]
    fn tc_048_leaf_paths_are_derived_lazily_over_a_shared_field_chain() {
        let id = |level: u32| char::from_u32(0x4e00 + level).expect("test id");
        let chain = |shared: bool| {
            let mut graph = vec![
                scalar_type_node('i', "integer"),
                scalar_type_node('x', "text"),
            ];
            let names = ["a", "b", "c", "d", "e", "f", "g", "h", "j", "k"];
            for level in 0..16 {
                let below = if level == 15 { 'x' } else { id(level + 1) };
                let fields: Vec<(&str, char)> = names
                    .iter()
                    .enumerate()
                    .map(|(at, name)| (*name, if shared || at == 0 { below } else { 'i' }))
                    .collect();
                graph.push(record_type_node(id(level), &fields));
            }
            graph.push(parameter_of('a', id(0)));
            graph.push(parameter_of('b', id(0)));
            graph
        };
        let run = |graph, leaves: Value| {
            leaves_defect("filament.op.structural.eq", leaves, graph, ['a', 'b'])
        };

        let (result, locus) = run(chain(true), json!([text_leaf(&["field:a"; 16])]));
        assert_eq!(result, leaves_missing(locus), "10^16 leaves, one supplied");

        let (result, _) = run(chain(false), json!([text_leaf(&["field:a"; 16])]));
        assert_eq!(result, Ok(None), "one leaf at the exact path");

        let mut path = vec!["field:a"; 16];
        path[9] = "field:b";
        let (result, locus) = run(chain(false), json!([text_leaf(&path)]));
        assert_eq!(
            result,
            leaves_mismatch(locus, "/0/path"),
            "wrong deep segment"
        );
    }

    /// Text under 40 options is one leaf at a 40-segment `inner` path.
    #[trace("TC-048", "FR-038-AC-44")]
    #[test]
    fn tc_048_leaf_path_under_nested_options_is_exact() {
        let id = |level: u32| char::from_u32(0x4e00 + level).expect("test id");
        let mut graph = vec![scalar_type_node('x', "text")];
        for level in 0..40 {
            let inner = if level == 39 { 'x' } else { id(level + 1) };
            graph.push(collection_type_node(id(level), "option", inner));
        }
        graph.push(parameter_of('a', id(0)));
        graph.push(parameter_of('b', id(0)));
        let (result, _) = leaves_defect(
            "filament.op.structural.eq",
            json!([text_leaf(&["inner"; 40])]),
            graph.clone(),
            ['a', 'b'],
        );
        assert_eq!(result, Ok(None), "40 `inner` segments");
        let (result, locus) = leaves_defect(
            "filament.op.structural.eq",
            json!([text_leaf(&["inner"; 39])]),
            graph,
            ['a', 'b'],
        );
        assert_eq!(result, leaves_mismatch(locus, "/0/path"), "39 segments");
    }

    /// A text leaf at `path` whose type pins `profile`.
    fn text_leaf_pinning(path: &[&str], profile: &str) -> Value {
        let mut leaf = text_leaf(path);
        leaf["mode"]["value"] = json!(profile);
        leaf
    }

    /// A recursion leaf at `path`: no laws and no mode.
    fn recursion_leaf(path: &[&str]) -> Value {
        json!({ "path": path, "laws": [], "mode": null })
    }

    /// A text type keyed `id_byte` binding `profile` over the `text` scalar
    /// keyed `T` ([`unpinned_text_node`]).
    fn profiled_text_node(id_byte: char, profile: &str) -> CheckedSemanticNodeV2 {
        graph_node(
            id_byte,
            "bounded_domain",
            "text_bounds",
            &node_id('T'),
            json!({
                "term": "aggregate",
                "members": [{
                    "term": "binding",
                    "name": "text_profile",
                    "value": { "term": "literal", "value": profile },
                }],
            }),
        )
    }

    /// `structural.eq` over two parameters of the type keyed `root`, with
    /// `leaves` supplied, against `types`.
    fn eq_leaves(
        root: char,
        mut types: Vec<CheckedSemanticNodeV2>,
        leaves: Value,
    ) -> (
        Result<Option<ValidationFailure>, ValidationFailure>,
        CheckedNodeId,
    ) {
        types.push(parameter_of('a', root));
        types.push(parameter_of('b', root));
        leaves_defect("filament.op.structural.eq", leaves, types, ['a', 'b'])
    }

    /// `record Node { label: Text[nfc]; next?: Node; }`, keyed `N`, its
    /// option `o`, its text `x` and the unpinned scalar `T`.
    fn node_types() -> Vec<CheckedSemanticNodeV2> {
        vec![
            record_type_node('N', &[("label", 'x'), ("next", 'o')]),
            collection_type_node('o', "option", 'N'),
            profiled_text_node('x', "nfc"),
            unpinned_text_node('T'),
        ]
    }

    /// The leaves `Node` derives: its text leaf, then the recursion leaf at
    /// the reentry `next`, `inner`, the composite entered at depth 0.
    fn node_leaves() -> [Value; 2] {
        [
            text_leaf(&["field:label"]),
            recursion_leaf(&["field:next", "inner", "recursion:0"]),
        ]
    }

    /// Equality over a record that reaches itself is admitted with its text
    /// leaf followed by the recursion leaf at the reentry; the text leaf
    /// alone, the recursion leaf alone, and a second text leaf after both are
    /// each refused where the spec places them.
    #[trace("TC-048", "FR-038-AC-70")]
    #[test]
    fn tc_048_equality_over_a_recursive_record_requires_its_recursion_leaf() {
        let [label, recursion] = node_leaves();
        let (result, _) = eq_leaves('N', node_types(), json!([label, recursion]));
        assert_eq!(result, Ok(None), "text leaf and recursion leaf");

        let (result, locus) = eq_leaves('N', node_types(), json!([label]));
        assert_eq!(result, leaves_missing(locus), "text leaf alone");
        let (result, locus) = eq_leaves('N', node_types(), json!([recursion]));
        assert_eq!(result, leaves_missing(locus), "recursion leaf alone");
        let (result, locus) = eq_leaves('N', node_types(), json!([]));
        assert_eq!(result, leaves_missing(locus), "no leaves");

        let (result, locus) = eq_leaves(
            'N',
            node_types(),
            json!([label, recursion, text_leaf(&["field:label"])]),
        );
        assert_eq!(
            result,
            leaves_mismatch(locus, "/2"),
            "a second text leaf has no place left"
        );
    }

    /// The recursion leaf's `d` is the number of path segments the reentered
    /// composite was entered at: `Option<Node>` enters `Node` one segment in.
    #[trace("TC-048", "FR-038-AC-70")]
    #[test]
    fn tc_048_recursion_leaf_depth_counts_the_segments_the_composite_was_entered_at() {
        let mut types = node_types();
        types.push(collection_type_node('p', "option", 'N'));
        let (result, _) = eq_leaves(
            'p',
            types.clone(),
            json!([
                text_leaf(&["inner", "field:label"]),
                recursion_leaf(&["inner", "field:next", "inner", "recursion:1"]),
            ]),
        );
        assert_eq!(result, Ok(None), "Option<Node>");
        let (result, locus) = eq_leaves(
            'p',
            types,
            json!([
                text_leaf(&["inner", "field:label"]),
                recursion_leaf(&["inner", "field:next", "inner", "recursion:0"]),
            ]),
        );
        assert_eq!(
            result,
            leaves_mismatch(locus, "/1/path"),
            "d is 1 here, not 0"
        );
    }

    /// Two records that reach each other in one package: compared at either,
    /// each leaf carries the mode its own text type pins, and the recursion
    /// leaf is at the reentry into the composite compared.
    #[trace("TC-048", "FR-038-AC-70")]
    #[test]
    fn tc_048_mutually_recursive_records_derive_a_recursion_leaf_at_either_end() {
        // A { name: Text[binary-utf8]; b?: B }, B { tag: Text[nfc]; a?: A }.
        let types = || {
            vec![
                record_type_node('P', &[("name", 'y'), ("b", 'u')]),
                collection_type_node('u', "option", 'Q'),
                record_type_node('Q', &[("tag", 'x'), ("a", 'v')]),
                collection_type_node('v', "option", 'P'),
                profiled_text_node('x', "nfc"),
                profiled_text_node('y', "binary-utf8"),
                unpinned_text_node('T'),
            ]
        };
        let (result, _) = eq_leaves(
            'P',
            types(),
            json!([
                text_leaf_pinning(&["field:name"], "binary-utf8"),
                text_leaf_pinning(&["field:b", "inner", "field:tag"], "nfc"),
                recursion_leaf(&["field:b", "inner", "field:a", "inner", "recursion:0"]),
            ]),
        );
        assert_eq!(result, Ok(None), "compared at A");
        let (result, _) = eq_leaves(
            'Q',
            types(),
            json!([
                text_leaf_pinning(&["field:tag"], "nfc"),
                text_leaf_pinning(&["field:a", "inner", "field:name"], "binary-utf8"),
                recursion_leaf(&["field:a", "inner", "field:b", "inner", "recursion:0"]),
            ]),
        );
        assert_eq!(result, Ok(None), "compared at B");
    }

    /// A record that two sibling fields both name is not a cycle: its leaves,
    /// recursion leaf included, are derived under each path, and a list
    /// lacking either recursion leaf is `operation-law-missing`.
    #[trace("TC-048", "FR-038-AC-70")]
    #[test]
    fn tc_048_a_record_named_by_two_fields_derives_its_leaves_under_each() {
        let mut types = node_types();
        types.push(record_type_node('W', &[("x", 'N'), ("y", 'N')]));
        let leaves = [
            text_leaf(&["field:x", "field:label"]),
            recursion_leaf(&["field:x", "field:next", "inner", "recursion:1"]),
            text_leaf(&["field:y", "field:label"]),
            recursion_leaf(&["field:y", "field:next", "inner", "recursion:1"]),
        ];
        let (result, _) = eq_leaves('W', types.clone(), json!(leaves));
        assert_eq!(result, Ok(None), "Two");
        for lacking in [1, 3] {
            let mut without = leaves.to_vec();
            without.remove(lacking);
            let (result, locus) = eq_leaves('W', types.clone(), json!(without));
            assert_eq!(
                result,
                leaves_missing(locus),
                "lacking the recursion leaf at {lacking}"
            );
        }
    }

    /// Recursion through a collection and through a tuple.
    #[trace("TC-048", "FR-038-AC-70")]
    #[test]
    fn tc_048_recursion_through_a_sequence_and_a_tuple_is_admitted() {
        let tree = vec![
            record_type_node('E', &[("label", 'y'), ("kids", 'k')]),
            collection_type_node('k', "sequence", 'E'),
            profiled_text_node('y', "binary-utf8"),
            unpinned_text_node('T'),
        ];
        let (result, _) = eq_leaves(
            'E',
            tree,
            json!([
                text_leaf_pinning(&["field:label"], "binary-utf8"),
                recursion_leaf(&["field:kids", "inner", "recursion:0"]),
            ]),
        );
        assert_eq!(result, Ok(None), "Tree2");

        // Pair = (Text[nfc], Option<Pair>).
        let pair = vec![
            tuple_type_node('Z', &['x', 'o']),
            collection_type_node('o', "option", 'Z'),
            profiled_text_node('x', "nfc"),
            unpinned_text_node('T'),
        ];
        let (result, _) = eq_leaves(
            'Z',
            pair,
            json!([
                text_leaf(&["position:0"]),
                recursion_leaf(&["position:1", "inner", "recursion:0"]),
            ]),
        );
        assert_eq!(result, Ok(None), "Pair");
    }

    /// `Wrap { y: Y; x: X }` over `X { t: Text; n?: Y }` and
    /// `Y { u: Text; x?: X }`: `Y` counts 2 text leaves under `field:y` and 1
    /// under `field:x`, where `X` is open and reachable from it, so a count
    /// memoised for `Y` once is not reused there. Four text leaves and two
    /// recursion leaves.
    #[trace("TC-048", "FR-038-AC-70")]
    #[test]
    fn tc_048_a_memoised_count_is_not_reused_where_a_reachable_composite_is_open() {
        let types = || {
            vec![
                record_type_node('X', &[("t", 'x'), ("n", 'm')]),
                collection_type_node('m', "option", 'Y'),
                record_type_node('Y', &[("u", 'x'), ("x", 'n')]),
                collection_type_node('n', "option", 'X'),
                record_type_node('W', &[("y", 'Y'), ("x", 'X')]),
                profiled_text_node('x', "nfc"),
                unpinned_text_node('T'),
            ]
        };
        let derived = [
            text_leaf(&["field:y", "field:u"]),
            text_leaf(&["field:y", "field:x", "inner", "field:t"]),
            recursion_leaf(&[
                "field:y",
                "field:x",
                "inner",
                "field:n",
                "inner",
                "recursion:1",
            ]),
            text_leaf(&["field:x", "field:t"]),
            text_leaf(&["field:x", "field:n", "inner", "field:u"]),
            recursion_leaf(&[
                "field:x",
                "field:n",
                "inner",
                "field:x",
                "inner",
                "recursion:1",
            ]),
        ];
        let (result, _) = eq_leaves('W', types(), json!(derived));
        assert_eq!(result, Ok(None), "all six");

        let texts: Vec<Value> = [0, 1, 3, 4].iter().map(|at| derived[*at].clone()).collect();
        let (result, locus) = eq_leaves('W', types(), json!(texts));
        assert_eq!(result, leaves_missing(locus), "the four text leaves alone");

        // The derived count settles before any entry is placed: five entries,
        // one of them at a wrong path, are missing a leaf, not mismatched. A
        // count of five (one memo for `Y` regardless of the open set) would
        // place them and refuse the wrong path instead.
        let mut five = derived[..5].to_vec();
        five[1] = text_leaf(&["field:y", "field:x", "inner", "field:q"]);
        let (result, locus) = eq_leaves('W', types(), json!(five));
        assert_eq!(result, leaves_missing(locus), "five of six, one misplaced");

        let mut seven = derived.to_vec();
        seven.push(text_leaf(&["field:x", "field:t"]));
        let (result, locus) = eq_leaves('W', types(), json!(seven));
        assert_eq!(
            result,
            leaves_mismatch(locus, "/6"),
            "a further text leaf after all six"
        );
    }

    /// Two optional text fields name one option node, which is no revisit:
    /// the note on it is dropped when the walk leaves it.
    #[trace("TC-048", "FR-038-AC-70")]
    #[test]
    fn tc_048_one_option_node_serving_two_fields_is_not_a_cycle() {
        let types = vec![
            record_type_node('R', &[("a", 'o'), ("b", 'o')]),
            collection_type_node('o', "option", 'x'),
            profiled_text_node('x', "nfc"),
            unpinned_text_node('T'),
        ];
        let (result, _) = eq_leaves(
            'R',
            types,
            json!([
                text_leaf(&["field:a", "inner"]),
                text_leaf(&["field:b", "inner"]),
            ]),
        );
        assert_eq!(result, Ok(None));

        // The same where no memoised count applies, since the option leads
        // back to the open record: `R { t: Text; a?: R; b?: R }`, one option
        // node for both fields, entered twice in turn.
        let types = vec![
            record_type_node('R', &[("t", 'x'), ("a", 'o'), ("b", 'o')]),
            collection_type_node('o', "option", 'R'),
            profiled_text_node('x', "nfc"),
            unpinned_text_node('T'),
        ];
        let (result, _) = eq_leaves(
            'R',
            types,
            json!([
                text_leaf(&["field:t"]),
                recursion_leaf(&["field:a", "inner", "recursion:0"]),
                recursion_leaf(&["field:b", "inner", "recursion:0"]),
            ]),
        );
        assert_eq!(
            result,
            Ok(None),
            "an option in the cycle serving two fields"
        );
    }

    /// A recursive record that reaches no `text` type expects nothing, not
    /// even a recursion leaf: `structural.eq` and `collection.contains`
    /// admit with `leaves` empty.
    #[trace("TC-048", "FR-038-AC-70")]
    #[test]
    fn tc_048_a_recursive_record_without_text_expects_no_leaves() {
        let list = || {
            vec![
                record_type_node('L', &[("head", 'i'), ("tail", 'o')]),
                collection_type_node('o', "option", 'L'),
                scalar_type_node('i', "integer"),
            ]
        };
        let (result, _) = eq_leaves('L', list(), json!([]));
        assert_eq!(result, Ok(None), "structural.eq");

        let mut set = list();
        set.push(collection_type_node('s', "set", 'L'));
        set.push(parameter_of('a', 's'));
        set.push(parameter_of('b', 'L'));
        let (result, _) = leaves_defect(
            "filament.op.collection.contains",
            json!([]),
            set,
            ['a', 'b'],
        );
        assert_eq!(result, Ok(None), "collection.contains");
    }

    /// A recursion leaf is a leaf of its own place: before the text leaf, at
    /// a wrong path, with a wrong `d`, a second one, one at a reentry of a
    /// type with no text, one carrying a law and one carrying a mode are each
    /// refused where the spec places them.
    #[trace("TC-048", "FR-038-AC-71")]
    #[test]
    fn tc_048_a_recursion_leaf_is_refused_wherever_it_is_not_derived() {
        let [label, recursion] = node_leaves();
        let run = |leaves: Value| eq_leaves('N', node_types(), leaves);
        let refused = |leaves: Value, suffix: &str| {
            let (result, locus) = run(leaves);
            (result, leaves_mismatch(locus, suffix))
        };

        let (result, expected) = refused(json!([recursion, label]), "/0/path");
        assert_eq!(result, expected, "before the text leaf");
        let (result, expected) = refused(
            json!([label, recursion_leaf(&["field:next", "recursion:0"])]),
            "/1/path",
        );
        assert_eq!(result, expected, "a wrong prefix");
        let (result, expected) = refused(
            json!([
                label,
                recursion_leaf(&["field:next", "inner", "recursion:1"])
            ]),
            "/1/path",
        );
        assert_eq!(result, expected, "a wrong d");
        let (result, expected) = refused(json!([label, recursion, recursion]), "/2/path");
        assert_eq!(result, expected, "a second recursion leaf");

        let mut lawful = recursion.clone();
        lawful["laws"] = json!([law_json("text_profile", text_law_definition())]);
        let (result, expected) = refused(json!([label, lawful]), "/1/laws");
        assert_eq!(result, expected, "a recursion leaf with a law");

        let mut moded = recursion.clone();
        moded["mode"] = json!({ "kind": "text_profile", "value": "nfc" });
        let (result, locus) = run(json!([label, moded]));
        assert_eq!(
            result,
            leaves_refused(
                locus,
                CheckedPackageRefusalCode::InvalidPackage,
                "/1/mode",
                CheckedPackageRefusalCause::OperationModeMismatch,
            ),
            "a recursion leaf with a mode"
        );

        let list = vec![
            record_type_node('L', &[("head", 'i'), ("tail", 'o')]),
            collection_type_node('o', "option", 'L'),
            scalar_type_node('i', "integer"),
        ];
        let (result, locus) = eq_leaves(
            'L',
            list,
            json!([recursion_leaf(&["field:tail", "inner", "recursion:0"])]),
        );
        assert_eq!(
            result,
            leaves_mismatch(locus, "/0/path"),
            "a reentry into a composite that reaches no text"
        );
    }

    /// A text leaf inside a recursive record whose type binds no profile is
    /// still ineligible, with the leaves supplied or not; a leaf law the lock
    /// does not select is still `operation-law-unselected`.
    #[trace("TC-048", "FR-038-AC-71")]
    #[test]
    fn tc_048_a_recursive_record_keeps_the_text_leaf_refusals() {
        let unpinned = || {
            vec![
                record_type_node('N', &[("label", 'T'), ("next", 'o')]),
                collection_type_node('o', "option", 'N'),
                unpinned_text_node('T'),
            ]
        };
        for leaves in [json!([]), json!(node_leaves())] {
            let (result, locus) = eq_leaves('N', unpinned(), leaves);
            assert_eq!(result, leaves_ineligible(locus));
        }

        let mut types = node_types();
        types.push(parameter_of('a', 'N'));
        types.push(parameter_of('b', 'N'));
        let (result, locus) = leaves_defect_locked(
            "filament.op.structural.eq",
            json!(node_leaves()),
            types,
            ['a', 'b'],
            None,
            &empty_lock(),
        );
        assert_eq!(
            result,
            leaves_refused(
                locus,
                CheckedPackageRefusalCode::InvalidPackage,
                "/0/laws/0/definition",
                CheckedPackageRefusalCause::OperationLawUnselected,
            )
        );
    }

    /// The work `operation_defect` consumed to admit `structural.eq` over
    /// parameters of the type keyed `root`, with `leaves` supplied.
    fn eq_work(root: char, mut types: Vec<CheckedSemanticNodeV2>, leaves: Value) -> u64 {
        types.push(parameter_of('a', root));
        types.push(parameter_of('b', root));
        let mut operation = plain_operation("filament.op.structural.eq");
        operation["leaves"] = leaves;
        let application = custom_application_node(
            "binary",
            operation,
            ['a', 'b'].into_iter().map(reference_to).collect(),
        );
        let mut nodes = vec![application];
        nodes.append(&mut types);
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position))
            .collect();
        let mut meter = WorkMeter::new(1_000_000);
        let kinds = kinds_of(&nodes);
        let terms = decoded_terms(&nodes);
        let result = operation_defect(
            Application {
                node: &nodes[0],
                position: 0,
            },
            &Graph {
                nodes: &nodes,
                terms: &terms,
                kinds: &kinds,
                index: &index,
                structural_keys: &[],
            },
            &text_selecting_lock(),
            &ModelOwners::default(),
            DependencyReferences::new(&SuppliedDependencies::default()),
            super::OperationResolution {
                scoped_domain: false,
                catalog: operation_catalog(),
                fast_index: None,
                binder_reads: None,
                opaque_law_definitions: false,
                allow_unselected_law_definitions: false,
            },
            &mut super::EventReach::default(),
            &mut meter,
            &mut Vec::new(),
        );
        assert_eq!(result, Ok(None), "the comparison admits");
        meter.consumed()
    }

    /// Every edge entered is one unit of work, a reentry edge included: a
    /// record that holds one more optional field of itself costs the edge
    /// into the option and the edge from it back to the record, once in the
    /// count and once in the pass, and the budget is what bounds a cycle.
    #[trace("TC-048", "FR-038-AC-72")]
    #[test]
    fn tc_048_each_reentry_edge_is_one_unit_of_work() {
        let work = |optionals: usize| {
            let names: Vec<String> = (0..optionals).map(|at| format!("f{at}")).collect();
            let mut fields = vec![("t", 'x')];
            fields.extend(names.iter().map(|name| (name.as_str(), 'o')));
            let types = vec![
                record_type_node('R', &fields),
                collection_type_node('o', "option", 'R'),
                profiled_text_node('x', "nfc"),
                unpinned_text_node('T'),
            ];
            let mut leaves = vec![text_leaf(&["field:t"])];
            leaves.extend(names.iter().map(|name| {
                let field = format!("field:{name}");
                recursion_leaf(&[field.as_str(), "inner", "recursion:0"])
            }));
            eq_work('R', types, json!(leaves))
        };
        // Each added field is four units in the walks (two edges, in the
        // count and again in the pass) and one for the recursion leaf it
        // adds to the operation's own charge per supplied leaf.
        let (one, two, three) = (work(1), work(2), work(3));
        assert_eq!(two - one, 5, "one more optional field of the record");
        assert_eq!(three - two, 5, "and one more");
    }

    /// The component search that decides where a memoised count applies is
    /// charged one unit per reachable type node: an integer field added to a
    /// record costs the node in the search, the edge in the count and the
    /// edge in the pass, three units, where two would mean the search is free.
    #[trace("TC-048", "FR-038-AC-72")]
    #[test]
    fn tc_048_the_component_search_costs_one_unit_per_reachable_type_node() {
        let work = |with_integer: bool| {
            let mut fields = vec![("t", 'x')];
            let mut types = vec![
                profiled_text_node('x', "nfc"),
                unpinned_text_node('T'),
                scalar_type_node('i', "integer"),
            ];
            if with_integer {
                fields.push(("n", 'i'));
            }
            types.push(record_type_node('R', &fields));
            eq_work('R', types, json!([text_leaf(&["field:t"])]))
        };
        assert_eq!(work(true) - work(false), 3);
    }

    /// Only a cycle through a record or tuple is admitted: `T` as an
    /// `Option` of itself, a `Sequence` of itself and a record holding a
    /// field of such a type are `ill_typed`/`operator-ineligible` at a work
    /// limit of 1000, never `incomplete` for `work`, while `R { x: Option<R> }`
    /// admits.
    #[trace("TC-048", "FR-038-AC-71")]
    #[test]
    fn tc_048_a_cycle_through_no_record_or_tuple_is_refused_not_exhausted() {
        let run = |root: char, types: Vec<CheckedSemanticNodeV2>| {
            let mut graph = types;
            graph.push(parameter_of('a', root));
            graph.push(parameter_of('b', root));
            leaves_defect_metered(
                "filament.op.structural.eq",
                json!([]),
                graph,
                ['a', 'b'],
                None,
                &text_selecting_lock(),
                1000,
            )
        };
        let (result, locus) = run('T', vec![collection_type_node('T', "option", 'T')]);
        assert_eq!(result, leaves_ineligible(locus), "Option of itself");
        let (result, locus) = run('T', vec![collection_type_node('T', "sequence", 'T')]);
        assert_eq!(result, leaves_ineligible(locus), "Sequence of itself");
        let (result, locus) = run(
            'R',
            vec![
                record_type_node('R', &[("x", 'T')]),
                collection_type_node('T', "option", 'T'),
            ],
        );
        assert_eq!(result, leaves_ineligible(locus), "a record holding one");
        let (result, _) = run(
            'R',
            vec![
                record_type_node('R', &[("x", 'o')]),
                collection_type_node('o', "option", 'R'),
            ],
        );
        assert_eq!(result, Ok(None), "R {{ x: Option<R> }}");
    }

    /// `same_type` compares the type node each operand resolves to, not the
    /// operands' own nodes: [`STRUCTURAL_EQ_IDENTITY`] over two distinct
    /// parameters of one record type is admitted, and over parameters of two
    /// different record types is refused at the second operand.
    #[trace("TC-048", "FR-038-AC-86")]
    #[test]
    fn operation_defect_same_type_compares_operand_types_not_operand_nodes() {
        let record = |id_byte: char, field: &str| {
            graph_node(
                id_byte,
                "composite_type",
                "record",
                &node_id(id_byte),
                json!({
                    "term": "aggregate",
                    "members": [{
                        "term": "binding",
                        "name": field,
                        "value": {
                            "term": "reference",
                            "target": node_ref_of('i'),
                        },
                    }],
                }),
            )
        };
        let parameter = |id_byte: char, type_byte: char| {
            graph_node(
                id_byte,
                "value",
                "parameter",
                &node_id(type_byte),
                json!({ "term": "aggregate", "members": [] }),
            )
        };
        let operand = |id_byte: char| {
            json!({
                "term": "reference",
                "target": node_ref_of(id_byte),
            })
        };
        let operation = plain_operation(STRUCTURAL_EQ_IDENTITY);
        let defect = |second: char| {
            let root = custom_application_node(
                "binary",
                operation.clone(),
                vec![operand('a'), operand(second)],
            );
            let graph = vec![
                root,
                record('r', "name"),
                record('s', "label"),
                scalar_type_node('i', "integer"),
                parameter('a', 'r'),
                parameter('b', 'r'),
                parameter('c', 's'),
            ];
            let locus = graph[0].node_id.clone();
            (defect_for_graph(graph), locus)
        };

        let (same, _) = defect('b');
        assert_eq!(
            same,
            Ok(None),
            "distinct parameters of one record type must be admitted, got {same:?}"
        );
        let (different, locus) = defect('c');
        assert_eq!(
            different,
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::IllTyped,
                "/semantic_graph/nodes/0/body/arguments/1",
                Some(CheckedPackageRefusalCause::OperatorIneligible),
                locus,
            ))),
            "parameters of different record types must be refused at the second operand"
        );
    }

    /// `same_type` over terms that are not references: a `literal` resolves
    /// to its declared `type` and a nested `application` to its
    /// `result_type`, so two of either over one type node are admitted and
    /// over two different type nodes are refused at the second operand; an
    /// operand that resolves to no type leaves the constraint undecided, so
    /// it is admitted rather than guessed at.
    #[trace("TC-048", "FR-038-AC-86")]
    #[test]
    fn operation_defect_same_type_resolves_literal_and_application_operands() {
        let option_type = |id_byte: char| collection_type_node(id_byte, "option", 'i');
        let literal = |type_byte: char| {
            json!({
                "term": "literal",
                "type": node_ref_of(type_byte),
                "value_kind": "none",
                "value": null,
            })
        };
        let nested = |type_byte: char| {
            json!({
                "term": "application",
                "operator": "binary",
                "operation": plain_operation(CATALOGUED_IDENTITY),
                "result_type": node_ref_of(type_byte),
                "arguments": [],
            })
        };
        let operation = plain_operation(STRUCTURAL_EQ_IDENTITY);
        let defect = |first: Value, second: Value| {
            let root = custom_application_node("binary", operation.clone(), vec![first, second]);
            let locus = root.node_id.clone();
            (
                defect_for_graph(vec![
                    root,
                    option_type('p'),
                    option_type('q'),
                    scalar_type_node('i', "integer"),
                ]),
                locus,
            )
        };
        let refusal = |locus| {
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::IllTyped,
                "/semantic_graph/nodes/0/body/arguments/1",
                Some(CheckedPackageRefusalCause::OperatorIneligible),
                locus,
            )))
        };

        assert_eq!(defect(literal('p'), literal('p')).0, Ok(None));
        let (result, locus) = defect(literal('p'), literal('q'));
        assert_eq!(result, refusal(locus), "literals of two types");
        assert_eq!(defect(nested('p'), nested('p')).0, Ok(None));
        let (result, locus) = defect(nested('p'), nested('q'));
        assert_eq!(result, refusal(locus), "applications of two result types");
        let untyped = reference_to('z');
        assert_eq!(
            defect(literal('p'), untyped).0,
            Ok(None),
            "an operand that resolves to no type is not decided"
        );
    }

    /// Literal and nested-application operands take part in the family and
    /// mode-pin checks: a literal typed as another family than its operand
    /// position is refused at that argument, a literal whose type pins a
    /// different `rounding` than the operation's mode is refused as
    /// `operation-mode-type-mismatch`, and a clause application has family
    /// `clause`, so it fits no `boolean` position.
    #[trace("TC-048", "FR-038-AC-83", "FR-038-AC-85")]
    #[test]
    fn operation_defect_checks_literal_and_application_operands() {
        let typed_literal = |type_byte: char| {
            let (kind, value) = match type_byte {
                'b' => ("boolean", json!(true)),
                '5' | '4' => ("decimal", json!("1")),
                _ => ("integer", json!("1")),
            };
            json!({
                "term": "literal",
                "type": node_ref_of(type_byte),
                "value_kind": kind,
                "value": value,
            })
        };
        let scalar_node = |id_byte: char, form: &str| {
            graph_node(
                id_byte,
                "scalar_type",
                form,
                &node_id(id_byte),
                json!({ "term": "aggregate", "members": [] }),
            )
        };

        // Wrong family: `integer.add` over a Boolean literal.
        let add = |first: Value| {
            custom_application_node(
                "binary",
                plain_operation(CATALOGUED_IDENTITY),
                vec![first, typed_literal('i')],
            )
        };
        let graph = |root: CheckedSemanticNodeV2| {
            vec![
                root,
                scalar_node('i', "integer"),
                scalar_node('b', "boolean"),
                scalar_node('5', "decimal"),
            ]
        };
        assert_eq!(defect_for_graph(graph(add(typed_literal('i')))), Ok(None));
        let root = add(typed_literal('b'));
        let locus = root.node_id.clone();
        assert_eq!(
            defect_for_graph(graph(root)),
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::IllTyped,
                "/semantic_graph/nodes/0/body/arguments/0",
                Some(CheckedPackageRefusalCause::OperatorIneligible),
                locus,
            ))),
            "a Boolean literal at an integer position"
        );

        // Mode pin: a decimal literal whose type pins `nearest-even` under
        // a `toward-zero` operation mode.
        let pinned = graph_node(
            '4',
            "bounded_domain",
            "decimal_range",
            &node_id('5'),
            json!({
                "term": "aggregate",
                "members": [{
                    "term": "binding",
                    "name": "rounding",
                    "value": { "term": "literal", "value": "nearest-even" },
                }],
            }),
        );
        let mut operation = plain_operation(DECIMAL_ADD_IDENTITY);
        operation["mode"] = json!({ "kind": "rounding", "value": "toward-zero" });
        let root = custom_application_node(
            "binary",
            operation,
            vec![typed_literal('4'), json!({ "term": "literal", "value": 0 })],
        );
        let locus = root.node_id.clone();
        assert_eq!(
            defect_for_graph(vec![root, pinned, scalar_node('5', "decimal")]),
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                "/semantic_graph/nodes/0/body/operation/mode/value",
                Some(CheckedPackageRefusalCause::OperationModeTypeMismatch),
                locus,
            ))),
            "a literal's own type pins the rounding mode"
        );

        // A clause application is `clause`, not its Boolean `result_type`.
        let clause = json!({
            "term": "application",
            "operator": "state_clause",
            "operation": plain_operation("filament.op.state.clause"),
            "result_type": node_ref_of('b'),
            "arguments": [],
        });
        let root = custom_application_node(
            "unary",
            plain_operation("filament.op.boolean.not"),
            vec![clause],
        );
        let locus = root.node_id.clone();
        assert_eq!(
            defect_for_graph(graph(root)),
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::IllTyped,
                "/semantic_graph/nodes/0/body/arguments/0",
                Some(CheckedPackageRefusalCause::OperatorIneligible),
                locus,
            ))),
            "a clause application at a boolean position"
        );
    }

    /// Trace: FSpec-FR-091-AC-56, FSpec-TC-1231.
    /// Provenance: IR-1648.
    #[trace("FSpec-FR-091-AC-56", "FSpec-TC-1231")]
    #[test]
    fn bytes_and_json_object_literals_require_matching_types_and_canonical_payloads() {
        let defect = |type_form: &str, value_kind: &str, payload: Value| {
            let literal = graph_node(
                'l',
                "value",
                "literal",
                &node_id('t'),
                json!({
                    "term": "literal",
                    "type": node_ref_of('t'),
                    "value_kind": value_kind,
                    "value": payload,
                }),
            );
            let scalar = scalar_type_node('t', type_form);
            let nodes = vec![literal, scalar];
            let index: super::GraphIndex<'_> = nodes
                .iter()
                .enumerate()
                .map(|(position, node)| (&node.node_id, position))
                .collect();
            let kinds = kinds_of(&nodes);
            let terms = decoded_terms(&nodes);
            let structural_keys: Vec<_> = nodes
                .iter()
                .map(|node| std::sync::Arc::new(node.node_id.clone()))
                .collect();
            let graph = Graph {
                nodes: &nodes,
                kinds: &kinds,
                index: &index,
                structural_keys: &structural_keys,
                terms: &terms,
            };
            super::literal_defect(
                &nodes[0],
                0,
                &graph,
                &ModelOwners::default(),
                &mut WorkMeter::new(100_000),
            )
        };

        assert_eq!(defect("bytes", "bytes", json!("00ff")), Ok(None));
        assert_eq!(
            defect("json_object", "json_object", json!(r#"{"a":1}"#)),
            Ok(None)
        );

        for (type_form, value_kind, payload) in [
            ("bytes", "json_object", json!(r#"{"a":1}"#)),
            ("json_object", "bytes", json!("00ff")),
        ] {
            let refusal = defect(type_form, value_kind, payload)
                .expect("literal check completes")
                .expect("wrong native literal kind refuses");
            let ValidationFailure::Refused(refusal) = refusal else {
                panic!("wrong native literal kind should refuse")
            };
            assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
            assert_eq!(
                refusal.cause,
                Some(CheckedPackageRefusalCause::OperatorIneligible)
            );
            assert_eq!(
                refusal.primary_path().map(JsonPointer::as_str),
                Some("/semantic_graph/nodes/0/body/type")
            );
        }

        assert!(defect("bytes", "bytes", json!("00FF"))
            .expect("literal check completes")
            .is_some());
        assert!(defect("json_object", "json_object", json!(r#"{"a": 1}"#))
            .expect("literal check completes")
            .is_some());
    }

    /// Trace: FR-322-AC-101, TC-965-RL-06.
    /// Provenance: IR-1559.
    #[trace("TC-965", "FR-322-AC-101")]
    #[test]
    fn reference_literals_refilament_canonical_hex_and_an_object_reference_type() {
        let object_type = graph_node(
            'o',
            "model",
            "object_type",
            &node_id('o'),
            json!({ "term": "aggregate", "members": [] }),
        );
        let reference_type = graph_node(
            'r',
            "composite_type",
            "reference",
            &node_id('r'),
            json!({ "term": "aggregate", "members": [reference_to('o')] }),
        );
        let integer_type = scalar_type_node('i', "integer");
        let literal = |type_id: char, value: Value| {
            graph_node(
                'l',
                "value",
                "literal",
                &node_id(type_id),
                json!({
                    "term": "literal",
                    "type": node_ref_of(type_id),
                    "value_kind": "reference",
                    "value": value,
                }),
            )
        };
        let defect = |literal: CheckedSemanticNodeV2, include_reference_type: bool| {
            let mut nodes = vec![literal];
            if include_reference_type {
                nodes.push(reference_type.clone());
            }
            nodes.push(object_type.clone());
            nodes.push(integer_type.clone());
            let index: GraphIndex<'_> = nodes
                .iter()
                .enumerate()
                .map(|(position, node)| (&node.node_id, position))
                .collect();
            let kinds = kinds_of(&nodes);
            let terms = decoded_terms(&nodes);
            let structural_keys: Vec<_> = nodes
                .iter()
                .map(|node| std::sync::Arc::new(node.node_id.clone()))
                .collect();
            let graph = Graph {
                nodes: &nodes,
                kinds: &kinds,
                index: &index,
                structural_keys: &structural_keys,
                terms: &terms,
            };
            super::literal_defect(
                &nodes[0],
                0,
                &graph,
                &ModelOwners::default(),
                &mut WorkMeter::new(100_000),
            )
        };

        assert_eq!(defect(literal('r', json!("7331")), true), Ok(None));
        for malformed in ["7G31", "733", "73A1", ""] {
            let refusal = defect(literal('r', json!(malformed)), true)
                .expect("literal check completes")
                .expect("malformed identity refuses");
            let ValidationFailure::Refused(refusal) = refusal else {
                panic!("malformed reference identity should refuse")
            };
            assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
            assert_eq!(
                refusal.cause,
                Some(CheckedPackageRefusalCause::InvalidValue)
            );
            assert_eq!(
                refusal.loci[0].path.as_ref().unwrap().as_str(),
                "/semantic_graph/nodes/0/body/value"
            );
        }

        let refusal = defect(literal('i', json!("7331")), false)
            .expect("literal check completes")
            .expect("integer type refuses");
        let ValidationFailure::Refused(refusal) = refusal else {
            panic!("wrong reference literal type should refuse")
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::OperatorIneligible)
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().as_str(),
            "/semantic_graph/nodes/0/body/type"
        );
    }

    /// `invalid_semantic_graph` (malformed wire): agent-ix/filament-contract-ir#171.
    /// `operation` must deserialize as `OperationWire`; a bare string is not
    /// one, so this must be refused before any catalog lookup runs.
    #[trace("TC-048", "FR-038-AC-81")]
    #[test]
    fn operation_defect_refuses_malformed_operation_wire() {
        let node = custom_application_node("binary", json!("not-an-operation-object"), Vec::new());

        let result = defect_for(&node);

        assert_eq!(
            result,
            Ok(Some(ValidationFailure::refused(
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                pointer("/semantic_graph/nodes/0/body/operation"),
            ))),
            "an operation member that does not deserialize as OperationWire must be refused \
             as invalid_semantic_graph, got {result:?}"
        );
    }

    // ---- FR-038-AC-67 through AC-69, AC-96: the catalog words the reader admits.

    const OPERATOR_PATH: &str = "/semantic_graph/nodes/0/body/operator";

    /// Every live catalogued entry of the temporal formula, temporal fairness,
    /// and case operator classes, with its member kind and fixed operand count.
    fn temporal_and_case_entries() -> Vec<(String, &'static str, Option<&'static str>, usize)> {
        let mut entries: Vec<_> = operation_catalog()
            .entries()
            .filter(|entry| {
                matches!(
                    entry.operator,
                    ApplicationOperator::Case
                        | ApplicationOperator::TemporalFormula
                        | ApplicationOperator::TemporalFairness
                )
            })
            .map(|entry| {
                (
                    entry.identity.to_string(),
                    entry.operator.as_wire(),
                    entry.member.map(|member| member.as_wire()),
                    entry.operands.len(),
                )
            })
            .collect();
        entries.sort();
        entries
    }

    /// The member a catalogued temporal entry takes, in its closed shape.
    fn catalogued_member(kind: &str) -> Value {
        match kind {
            "temporal_interval" => json!({
                "kind": "temporal_interval",
                "interval": {"lower": "0", "upper": "3"},
            }),
            _ => json!({
                "kind": "fairness",
                "fairness_kind": "weak",
                "granularity": "whole",
                "target": {"kind":"operation", "declaration": node_ref_of('f'), "name": "Step"},
            }),
        }
    }

    /// FR-038-AC-96 (the operation step of the node): each temporal entry
    /// admits with no law, no mode, no leaves, its catalogued member and its
    /// catalogued operand count, and refuses `operation-law-mismatch`,
    /// `operation-mode-mismatch` and `operation-member-mismatch` where one of
    /// them disagrees with the entry, so no refusal is a refusal of every
    /// application. `filament.op.control.case` is held to the same rules; its
    /// `union_arms` constraint needs a union and is checked through a package.
    #[trace("TC-048", "FR-038-AC-96")]
    #[test]
    fn tc_048_the_temporal_entries_admit_by_their_catalogued_shape() {
        let entries = temporal_and_case_entries();
        let operands = |count: usize| vec![json!({ "term": "literal", "value": 1 }); count];
        for (identity, operator, member, operand_count) in entries {
            let node_with = |edit: &dyn Fn(&mut Value)| {
                let mut operation = plain_operation(&identity);
                if let Some(kind) = member {
                    operation["member"] = catalogued_member(kind);
                }
                edit(&mut operation);
                custom_application_node(operator, operation, operands(operand_count))
            };
            if identity != "filament.op.control.case" {
                assert_eq!(defect_for(&node_with(&|_| {})), Ok(None), "{identity}");
            }
            let law = node_with(&|operation| {
                operation["laws"] = json!([law_json("text_profile", dummy_law_definition('a'))]);
            });
            assert_eq!(
                defect_for(&law),
                Ok(Some(refused_at(
                    CheckedPackageRefusalCode::InvalidPackage,
                    "/semantic_graph/nodes/0/body/operation/laws/0",
                    Some(CheckedPackageRefusalCause::OperationLawMismatch),
                    law.node_id.clone(),
                ))),
                "{identity} law"
            );
            let mode = node_with(&|operation| {
                operation["mode"] = json!({ "kind": "rounding", "value": "nearest-even" });
            });
            assert_eq!(
                defect_for(&mode),
                Ok(Some(refused_at(
                    CheckedPackageRefusalCode::InvalidPackage,
                    "/semantic_graph/nodes/0/body/operation/mode",
                    Some(CheckedPackageRefusalCause::OperationModeMismatch),
                    mode.node_id.clone(),
                ))),
                "{identity} mode"
            );
            let leaf = node_with(&|operation| {
                operation["leaves"] = json!([{
                    "path": ["field:x"],
                    "laws": [law_json("text_profile", dummy_law_definition('b'))],
                    "mode": { "kind": "rounding", "value": "nearest-even" },
                }]);
            });
            assert_eq!(
                defect_for(&leaf),
                Ok(Some(refused_at(
                    CheckedPackageRefusalCode::InvalidPackage,
                    "/semantic_graph/nodes/0/body/operation/leaves/0",
                    Some(CheckedPackageRefusalCause::OperationLawMismatch),
                    leaf.node_id.clone(),
                ))),
                "{identity} leaf"
            );
            let stray_member = node_with(&|operation| {
                operation["member"] = json!({ "kind": "state_clause" });
            });
            assert_eq!(
                defect_for(&stray_member),
                Ok(Some(refused_at(
                    CheckedPackageRefusalCode::InvalidPackage,
                    "/semantic_graph/nodes/0/body/operation/member",
                    Some(CheckedPackageRefusalCause::OperationMemberMismatch),
                    stray_member.node_id.clone(),
                ))),
                "{identity} member"
            );
        }
    }

    /// FR-038-AC-67: an unknown identity and a class mismatch refuse ahead of
    /// every other check of the entry, and of two defective root nodes the
    /// lower structural `node_id` is reported.
    #[trace("TC-048", "FR-038-AC-67")]
    #[test]
    fn tc_048_identity_and_class_refuse_first_and_the_lowest_node_is_reported() {
        let case_under_unary = custom_application_node(
            "unary",
            plain_operation("filament.op.control.case"),
            Vec::new(),
        );
        assert_eq!(
            defect_for(&case_under_unary),
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                OPERATOR_PATH,
                Some(CheckedPackageRefusalCause::OperationClassMismatch),
                case_under_unary.node_id.clone(),
            )))
        );
        let unknown = custom_application_node(
            "case",
            plain_operation("filament.op.control.not-catalogued"),
            Vec::new(),
        );
        assert_eq!(
            defect_for(&unknown),
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                "/semantic_graph/nodes/0/body/operation/identity",
                Some(CheckedPackageRefusalCause::UnknownOperation),
                unknown.node_id.clone(),
            )))
        );

        // Two defective roots, in both structural ID orders: the lower ID wins,
        // whichever of the two operation defects it carries.
        let unknown_identity = |name: char| {
            // Under `unary`: a `case` root in an `expression`/`call` node is
            // the form contradiction, refused ahead of identities.
            let mut node = custom_application_node(
                "unary",
                plain_operation("filament.op.control.not-catalogued"),
                vec![],
            );
            node.node_id = node_id(name);
            node
        };
        let class_mismatch = |name: char| {
            let mut node = custom_application_node(
                "unary",
                plain_operation("filament.op.control.case"),
                Vec::new(),
            );
            node.node_id = node_id(name);
            node
        };
        for (low_is_unknown_identity, expected_cause) in [
            (true, CheckedPackageRefusalCause::UnknownOperation),
            (false, CheckedPackageRefusalCause::OperationClassMismatch),
        ] {
            let (low, high) = if low_is_unknown_identity {
                (unknown_identity('1'), class_mismatch('2'))
            } else {
                (class_mismatch('1'), unknown_identity('2'))
            };
            let nodes = vec![high.clone(), low.clone()];
            let kinds = kinds_of(&nodes);
            let index: GraphIndex<'_> = nodes
                .iter()
                .enumerate()
                .map(|(position, node)| (&node.node_id, position))
                .collect();
            let terms = decoded_terms(&nodes);
            let structural_keys = nodes
                .iter()
                .map(|node| std::sync::Arc::new(node.node_id.clone()))
                .collect::<Vec<_>>();
            let result = super::validate_operations(
                &nodes,
                &kinds,
                super::OperationNodeOrder {
                    catalog: operation_catalog(),
                    wire_index: &index,
                    structural_keys: &structural_keys,
                    opaque_law_definitions: false,
                    allow_unselected_law_definitions: false,
                },
                &terms,
                &empty_lock(),
                &ModelOwners::default(),
                &SuppliedDependencies::default(),
                &mut WorkMeter::new(1_000),
            );
            let Err(ValidationFailure::Refused(refusal)) = result else {
                panic!("a defective graph refuses, got {result:?}");
            };
            assert_eq!(refusal.locus.as_ref(), Some(&low.node_id));
            assert_eq!(refusal.cause, Some(expected_cause));
        }
    }

    /// The `temporal.clause` graph: node 0 is the clause application over its
    /// `arguments`; nodes 1.. are the nodes those arguments name.
    fn clause_nodes(arguments: Vec<Value>, member: Option<Value>) -> Vec<CheckedSemanticNodeV2> {
        let mut operation = plain_operation("filament.op.temporal.clause");
        operation["laws"] = json!([law_json("temporal_profile", dummy_law_definition('p'))]);
        if let Some(member) = member {
            operation["member"] = member;
        }
        let boolean_type = node_id('b');
        vec![
            custom_application_node("temporal", operation, arguments),
            graph_node(
                '1',
                "value",
                "parameter",
                &node_id('2'),
                json!({"term": "aggregate", "members": []}),
            ),
            graph_node(
                '2',
                "composite_type",
                "record",
                &node_id('2'),
                json!({"term": "aggregate", "members": []}),
            ),
            graph_node(
                '3',
                "scalar_type",
                "text",
                &node_id('3'),
                json!({"term": "aggregate", "members": []}),
            ),
            graph_node(
                '4',
                "temporal",
                "formula",
                &boolean_type,
                json!({"term": "aggregate", "members": []}),
            ),
            graph_node(
                'b',
                "scalar_type",
                "boolean",
                &boolean_type,
                json!({"term": "aggregate", "members": []}),
            ),
        ]
    }

    fn node_ref_of(name: char) -> Value {
        json!({ "package": "checked", "path": [name.to_string()], "ordinal": 0 })
    }

    fn clause_arguments(first: Value, sixth: Value) -> Vec<Value> {
        let aggregate = json!({ "term": "aggregate", "members": [] });
        vec![
            first,
            json!({ "term": "literal", "type": node_ref_of('3'),
                    "value_kind": "text", "value": "clause" }),
            aggregate.clone(),
            aggregate.clone(),
            aggregate,
            sixth,
        ]
    }

    fn clause_defect(
        arguments: Vec<Value>,
        member: Option<Value>,
    ) -> (
        CheckedSemanticNodeV2,
        Result<Option<ValidationFailure>, ValidationFailure>,
    ) {
        let nodes = clause_nodes(arguments, member);
        let clause = nodes[0].clone();
        let mut lock = empty_lock();
        let definition: CheckedArtifactRef =
            serde_json::from_value(dummy_law_definition('p')).expect("definition");
        lock.profile_selections = vec![CheckedSelection {
            role: LawRole::TemporalProfile
                .selection_role()
                .expect("a profile role"),
            definition,
        }];
        (clause, defect_for_graph_locked(nodes, &lock))
    }

    /// FR-038-AC-68: the six fixed operands of `filament.op.temporal.clause`.
    #[trace("TC-048", "FR-038-AC-68")]
    #[test]
    fn tc_048_the_temporal_clause_is_checked_as_six_fixed_operands() {
        let good = || clause_arguments(reference_to('1'), reference_to('4'));
        let ineligible = |node: &CheckedSemanticNodeV2, path: &str| {
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::IllTyped,
                path,
                Some(CheckedPackageRefusalCause::OperatorIneligible),
                node.node_id.clone(),
            )))
        };
        let body = "/semantic_graph/nodes/0/body";

        // The one selected law, no member, six arguments: passes, whatever
        // type the parameter has (here a record).
        assert_eq!(clause_defect(good(), None).1, Ok(None));

        // Five and seven arguments.
        let mut five = good();
        five.pop();
        let (node, result) = clause_defect(five, None);
        assert_eq!(result, ineligible(&node, &format!("{body}/arguments")));
        let mut seven = good();
        seven.push(json!({ "term": "aggregate", "members": [] }));
        let (node, result) = clause_defect(seven, None);
        assert_eq!(result, ineligible(&node, &format!("{body}/arguments")));

        // A first argument that is not a `reference` term, and a sixth that
        // references a Boolean node.
        let text_first = clause_arguments(
            json!({ "term": "literal", "type": node_ref_of('3'),
                    "value_kind": "text", "value": "x" }),
            reference_to('4'),
        );
        let (node, result) = clause_defect(text_first, None);
        assert_eq!(result, ineligible(&node, &format!("{body}/arguments/0")));
        let boolean_sixth = clause_arguments(reference_to('1'), reference_to('b'));
        let (node, result) = clause_defect(boolean_sixth, None);
        assert_eq!(result, ineligible(&node, &format!("{body}/arguments/5")));

        // A member of any kind refuses `operation-member-mismatch`.
        for kind in ["profile_operator", "fairness", "temporal_interval"] {
            let (node, result) = clause_defect(good(), Some(json!({ "kind": kind })));
            assert_eq!(
                result,
                Ok(Some(refused_at(
                    CheckedPackageRefusalCode::InvalidPackage,
                    &format!("{body}/operation/member"),
                    Some(CheckedPackageRefusalCause::OperationMemberMismatch),
                    node.node_id.clone(),
                ))),
                "{kind}"
            );
        }

        // A `reference` to a formula node resolves to `temporal`: it fits
        // that operand and an `any_term` position, and no `boolean` or
        // `any_value` one.
        let nodes = clause_nodes(good(), None);
        let kinds = kinds_of(&nodes);
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position))
            .collect();
        let catalog = operation_catalog();
        let reference = super::CheckedTerm::decode_admitted(&reference_to('4'))
            .expect("reference fixture admits");
        let family =
            super::argument_family(&reference, &nodes, &kinds, &index, None, catalog, None);
        assert_eq!(family, Some("temporal"));
        assert!(catalog.family_fits("temporal", "temporal"));
        assert!(catalog.family_fits("temporal", "any_term"));
        assert!(!catalog.family_fits("temporal", "boolean"));
        assert!(!catalog.family_fits("temporal", "any_value"));
    }

    /// Provenance: IR-1083, FSpec STD-526 PR-01 and PR-03..06 node records.
    #[test]
    fn ir1083_published_place_presence_nodes_check_owner_slots_and_refusal_loci() {
        let Ok(root) = std::env::var("FILAMENT_SPECIFICATION_DIR") else {
            return;
        };
        let path = std::path::Path::new(&root)
            .join("proposals/checked-package-v2/timed-slot-selector-vectors.json");
        let bytes = std::fs::read(path).expect("published timed slot vectors");
        let mut vectors: Value = serde_json::from_slice(&bytes).expect("published vector JSON");
        // Each published node holds operand slots beside its operand row, whose
        // entries are graph indexes of the vector's fixture; this table names
        // operands by those indexes.
        fn resolve_rows(value: &mut Value) {
            match value {
                Value::Array(items) => items.iter_mut().for_each(resolve_rows),
                Value::Object(object) => {
                    let rows: Vec<String> = object
                        .keys()
                        .filter(|key| key.ends_with("_operand_row"))
                        .cloned()
                        .collect();
                    for key in rows {
                        let row: Vec<crate::CheckedOperandEntry> =
                            serde_json::from_value(object.remove(&key).expect("row"))
                                .expect("operand row");
                        let name = key.trim_end_matches("_operand_row");
                        if let Some(node) = object.get_mut(name) {
                            resolve_slots(node, &row);
                        }
                    }
                    object.values_mut().for_each(resolve_rows);
                }
                _ => {}
            }
        }
        fn resolve_slots(value: &mut Value, row: &[crate::CheckedOperandEntry]) {
            match value {
                Value::Array(items) => items.iter_mut().for_each(|item| resolve_slots(item, row)),
                Value::Object(object) => {
                    let slot = (object.len() == 1)
                        .then(|| object.get("operand").and_then(Value::as_u64))
                        .flatten();
                    if let Some(slot) = slot {
                        let entry = &row[usize::try_from(slot).expect("slot")];
                        *value = match entry {
                            crate::CheckedOperandEntry::Node(node) => json!({ "node": node }),
                            crate::CheckedOperandEntry::Dependency(operand) => {
                                json!({ "node": operand.node, "package": operand.package })
                            }
                        };
                        return;
                    }
                    object
                        .values_mut()
                        .for_each(|member| resolve_slots(member, row));
                }
                _ => {}
            }
        }
        resolve_rows(&mut vectors);
        let presence = &vectors["presence"];
        let model =
            presence["places"]["v"]["node"]["body"]["members"][0]["value"]["target"].clone();
        let integer = vectors["type_nodes"]["integer"].clone();
        let reference_type = vectors["type_nodes"]["owner_reference_type"].clone();
        let boolean = presence["cases"][0]["node"]["semantic_type"].clone();
        let support = |id: Value, tag: &str, form: &str, ty: Value, body: Value| {
            serde_json::from_value::<CheckedSemanticNodeV2>(json!({
                "node_id": id,
                "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": tag,
                "semantic_form": form,
                "semantic_type": ty,
                "dependencies": [],
                "occurrences": [],
                "body": body,
            }))
            .expect("support node")
        };
        let cases = presence["cases"].as_array().expect("presence cases");
        assert_eq!(
            cases
                .iter()
                .map(|case| case["id"].as_str().expect("published case id"))
                .collect::<Vec<_>>(),
            ["PR-01", "PR-03", "PR-04", "PR-05", "PR-06"]
        );
        for case in cases {
            let id = case["id"].as_str().expect("case id");
            let app: CheckedSemanticNodeV2 =
                serde_json::from_value(case["node"].clone()).expect("published application");
            let model_node: CheckedSemanticNodeV2 =
                serde_json::from_value(vectors["model_join"]["node"].clone())
                    .expect("published selected model node");
            let mut nodes = vec![app, model_node];
            for key in ["v", "q"] {
                nodes.push(
                    serde_json::from_value(presence["places"][key]["node"].clone())
                        .expect("published place node"),
                );
            }
            nodes.push(support(
                reference_type.clone(),
                "composite_type",
                "reference",
                reference_type.clone(),
                json!({"term":"aggregate","members":[{"term":"reference","target":model.clone()}]}),
            ));
            nodes.push(support(
                integer.clone(),
                "scalar_type",
                "integer",
                integer.clone(),
                json!({"term":"aggregate","members":[]}),
            ));
            nodes.push(support(
                boolean.clone(),
                "scalar_type",
                "boolean",
                boolean.clone(),
                json!({"term":"aggregate","members":[]}),
            ));
            for name in ["other", "self"] {
                let owner_id = presence["parameters"][name]["node_id"].clone();
                nodes.push(support(
                    owner_id,
                    "value",
                    "parameter",
                    reference_type.clone(),
                    json!({"term":"aggregate","members":[]}),
                ));
            }
            for name in ["i", "e"] {
                let index_id = presence["parameters"][name]["node_id"].clone();
                nodes.push(support(
                    index_id,
                    "value",
                    "parameter",
                    integer.clone(),
                    json!({"term":"aggregate","members":[]}),
                ));
            }
            let kinds = kinds_of(&nodes);
            let terms = decoded_terms(&nodes);
            let index: GraphIndex<'_> = nodes
                .iter()
                .enumerate()
                .map(|(position, node)| (&node.node_id, position))
                .collect();
            let graph = Graph {
                nodes: &nodes,
                kinds: &kinds,
                terms: &terms,
                index: &index,
                structural_keys: &[],
            };
            let operation: super::OperationWire =
                serde_json::from_value(nodes[0].body.to_value()["operation"].clone())
                    .expect("published present operation");
            let actual = super::check_place_presence(
                super::Application {
                    node: &nodes[0],
                    position: 0,
                },
                &operation,
                &graph,
                &ModelOwners::default(),
                &mut WorkMeter::new(1_000),
            );
            if case["expected"] == "admitted" {
                assert_eq!(actual, Ok(true), "{id}: published admission");
            } else {
                let Err(ValidationFailure::Refused(refusal)) = actual else {
                    panic!("{id}: expected typed refusal, got {actual:?}");
                };
                assert_eq!(case["expected_code"], "ill_typed", "{id}: published code");
                assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped, "{id}");
                let cause = match case["expected_cause"].as_str() {
                    Some("operator-ineligible") => CheckedPackageRefusalCause::OperatorIneligible,
                    Some("type-mismatch") => CheckedPackageRefusalCause::TypeMismatch,
                    other => panic!("{id}: unexpected published cause {other:?}"),
                };
                assert_eq!(refusal.cause, Some(cause), "{id}");
                assert!(
                    refusal.loci[0]
                        .path
                        .clone()
                        .expect("refusal locus")
                        .to_string()
                        .ends_with(case["locus_suffix"].as_str().expect("published locus")),
                    "{id}: refusal locus"
                );
            }
        }
    }

    #[test]
    fn ir1083_option_operand_keeps_the_catalogued_presence_form() {
        let boolean = graph_node(
            '2',
            "scalar_type",
            "boolean",
            &node_id('2'),
            json!({"term":"aggregate","members":[]}),
        );
        let option = graph_node(
            '3',
            "composite_type",
            "option",
            &node_id('3'),
            json!({"term":"aggregate","members":[{"term":"reference","target":node_id('2')}]}),
        );
        let value = graph_node(
            '4',
            "value",
            "option_value",
            &node_id('3'),
            json!({"term":"aggregate","members":[]}),
        );
        let mut application = custom_application_node(
            "present",
            plain_operation("filament.op.option.present"),
            vec![json!({"term":"reference","target":node_id('4')})],
        );
        application.semantic_form = "presence_read".into();
        assert_eq!(
            defect_for_graph(vec![application, boolean, option, value]),
            Ok(None),
            "one Option value still takes the catalogued presence path"
        );
    }

    #[trace("TC-1862", "FR-772-AC-2")]
    #[test]
    fn fr772_option_slots_is_only_a_quantifier_domain() {
        let mut slots =
            custom_application_node("slots", plain_operation("filament.op.option.slots"), vec![]);
        slots.semantic_form = "presence_read".into();
        slots.node_id = node_id('2');
        let quantifier = custom_application_node(
            "forall",
            plain_operation("filament.op.collection.forall"),
            vec![reference_to('2')],
        );
        let other_consumer = custom_application_node(
            "not",
            plain_operation("filament.op.boolean.not"),
            vec![reference_to('2')],
        );
        let mut quantifier = quantifier;
        quantifier.node_id = node_id('1');
        let mut other_consumer = other_consumer;
        other_consumer.node_id = node_id('3');
        let mut nodes = vec![quantifier, slots, other_consumer];
        // The direct reference at operand 0 is the only admitted use.
        let kinds = kinds_of(&nodes);
        let terms = decoded_terms(&nodes);
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position))
            .collect();
        let graph = Graph {
            nodes: &nodes,
            kinds: &kinds,
            terms: &terms,
            index: &index,
            structural_keys: &[],
        };
        let catalog = operation_catalog();
        let operation: super::OperationWire =
            serde_json::from_value(nodes[0].body.to_value()["operation"].clone())
                .expect("quantifier operation");
        let arguments =
            vec![super::CheckedTerm::decode_admitted(&reference_to('2'))
                .expect("slot-domain reference")];
        let result = super::check_quantifier_domain_only_use(
            super::Application {
                node: &nodes[0],
                position: 0,
            },
            &operation,
            &arguments,
            &graph,
            catalog,
            &mut WorkMeter::new(100),
        );
        assert_eq!(result, Ok(None));

        let later_arguments = vec![
            super::CheckedTerm::decode_admitted(&json!({
                "term":"literal", "type":node_id('2'),
                "value_kind":"boolean", "value":true
            }))
            .expect("preceding operand"),
            super::CheckedTerm::decode_admitted(&reference_to('2'))
                .expect("later slot-domain reference"),
        ];
        let later_result = super::check_quantifier_domain_only_use(
            super::Application {
                node: &nodes[0],
                position: 0,
            },
            &operation,
            &later_arguments,
            &graph,
            catalog,
            &mut WorkMeter::new(100),
        );
        assert!(matches!(
            later_result,
            Ok(Some(ValidationFailure::Refused(ref refusal)))
                if refusal.code == CheckedPackageRefusalCode::IllTyped
                    && refusal.cause == Some(CheckedPackageRefusalCause::OperatorIneligible)
                    && refusal.loci[0].path.as_ref().is_some_and(|path| path.to_string().ends_with("/body/arguments/1"))
        ));

        // A normal consumer is refused at the consuming argument.
        nodes.swap(0, 2);
        let kinds = kinds_of(&nodes);
        let terms = decoded_terms(&nodes);
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position))
            .collect();
        let graph = Graph {
            nodes: &nodes,
            kinds: &kinds,
            terms: &terms,
            index: &index,
            structural_keys: &[],
        };
        let operation: super::OperationWire =
            serde_json::from_value(nodes[0].body.to_value()["operation"].clone())
                .expect("ordinary operation");
        let result = super::check_quantifier_domain_only_use(
            super::Application {
                node: &nodes[0],
                position: 0,
            },
            &operation,
            &arguments,
            &graph,
            catalog,
            &mut WorkMeter::new(100),
        );
        assert!(matches!(
            result,
            Ok(Some(ValidationFailure::Refused(ref refusal)))
                if refusal.code == CheckedPackageRefusalCode::IllTyped
                    && refusal.cause == Some(CheckedPackageRefusalCause::OperatorIneligible)
        ));
    }

    #[trace("TC-1862", "FR-772-AC-2")]
    #[test]
    fn fr772_option_slots_rejects_non_presence_read_form() {
        let mut application =
            custom_application_node("slots", plain_operation("filament.op.option.slots"), vec![]);
        application.semantic_form = "call".into();
        let nodes = vec![application];
        let kinds = kinds_of(&nodes);
        let terms = decoded_terms(&nodes);
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position))
            .collect();
        let graph = Graph {
            nodes: &nodes,
            kinds: &kinds,
            terms: &terms,
            index: &index,
            structural_keys: &[],
        };
        let operation: super::OperationWire =
            serde_json::from_value(nodes[0].body.to_value()["operation"].clone())
                .expect("slot-domain operation");
        let Err(ValidationFailure::Refused(refusal)) = super::check_place_slot_domain(
            super::Application {
                node: &nodes[0],
                position: 0,
            },
            &operation.identity,
            &graph,
            &ModelOwners::default(),
            false,
            &mut WorkMeter::new(100),
        ) else {
            panic!("slot domains require the presence_read semantic form");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::OperatorIneligible)
        );
        assert!(refusal.loci[0]
            .path
            .as_ref()
            .is_some_and(|path| path.to_string().ends_with("/semantic_form")));
    }

    #[trace("TC-1862", "FR-772-AC-1", "FR-772-AC-2", "FR-038-AC-616", "TC-048")]
    #[test]
    fn fr772_option_slots_checks_place_owner_and_bounded_domain() {
        fn read_slot_domain(maximum: &str) -> Result<bool, ValidationFailure> {
            let model_id = node_id('3');
            let integer_id = node_id('6');
            let set_id = node_id('7');
            let bounded_id = node_id('8');
            let text_id = node_id('9');
            let text_literal = |value: &str| json!({"term":"literal", "type":text_id, "value_kind":"text", "value":value});
            let integer_literal = |value: u64| json!({"term":"literal", "type":integer_id, "value_kind":"integer", "value":value});
            let slot_step = json!({
                "term":"aggregate", "members":[
                    {"term":"binding", "name":"kind", "value":text_literal("slot")},
                    {"term":"binding", "name":"collection", "value":text_literal("sequence")},
                    {"term":"binding", "name":"selector", "value":{"term":"reference", "target":integer_id}},
                    {"term":"binding", "name":"minimum", "value":integer_literal(0)},
                    {"term":"binding", "name":"maximum", "value":integer_literal(2)}
                ]
            });
            let row = |step: u64,
                       identity: &str,
                       member_type: &str,
                       collection: &str,
                       minimum: &str,
                       maximum: &str| {
                json!({
                    "term":"aggregate", "members":[
                        {"term":"binding", "name":"path_step", "value":integer_literal(step)},
                        {"term":"binding", "name":"declaring_type", "value":text_literal("Order")},
                        {"term":"binding", "name":"member_identity", "value":text_literal(identity)},
                        {"term":"binding", "name":"member_type", "value":text_literal(member_type)},
                        {"term":"binding", "name":"collection_kind", "value":text_literal(collection)},
                        {"term":"binding", "name":"minimum", "value":text_literal(minimum)},
                        {"term":"binding", "name":"maximum", "value":text_literal(maximum)}
                    ]
                })
            };
            // A `field q` + `slot` place carries the collection bounds on the
            // field row and spells `none`, `""`, `""` on the slot row.
            let field_step = json!({
                "term":"aggregate", "members":[
                    {"term":"binding", "name":"kind", "value":text_literal("field")},
                    {"term":"binding", "name":"name", "value":text_literal("q")}
                ]
            });
            let path_steps = vec![field_step, slot_step];
            let resolved_rows = vec![
                row(0, "Order/q", "Sequence<Clock>", "sequence", "0", "2"),
                row(1, "Sequence<Clock>[slot]", "Clock", "none", "", ""),
            ];
            let place_body = json!({
                "term":"aggregate",
                "members":[
                    {"term":"binding", "name":"model", "value":{"term":"reference", "target":model_id}},
                    {"term":"binding", "name":"path", "value":{
                        "term":"aggregate", "members":path_steps
                    }},
                    {"term":"binding", "name":"resolved_path", "value":{
                        "term":"aggregate", "members":resolved_rows
                    }}
                ]
            });
            let mut application = custom_application_node(
                "slots",
                plain_operation("filament.op.option.slots"),
                vec![reference_to('2'), reference_to('5')],
            );
            application.semantic_form = "presence_read".into();
            application.node_id = node_id('1');
            let mut application_body = application.body.to_value();
            application_body["result_type"] = json!(bounded_id);
            application.body = super::super::CheckedJson::from_serializable(&application_body)
                .expect("canonical application body");
            let mut nodes = vec![
                application,
                graph_node('2', "timed_model", "place", &model_id, place_body),
                graph_node(
                    '3',
                    "model",
                    "object_type",
                    &model_id,
                    json!({"term":"aggregate", "members":[]}),
                ),
                graph_node(
                    '4',
                    "composite_type",
                    "reference",
                    &node_id('4'),
                    json!({"term":"aggregate", "members":[{"term":"reference", "target":model_id}]}),
                ),
                graph_node(
                    '5',
                    "value",
                    "parameter",
                    &node_id('4'),
                    json!({"term":"aggregate", "members":[]}),
                ),
                graph_node(
                    '6',
                    "scalar_type",
                    "integer",
                    &integer_id,
                    json!({"term":"aggregate", "members":[]}),
                ),
                graph_node(
                    '7',
                    "composite_type",
                    "set",
                    &set_id,
                    json!({"term":"aggregate", "members":[{"term":"reference", "target":integer_id}]}),
                ),
                graph_node(
                    '8',
                    "bounded_domain",
                    "collection_bounds",
                    &set_id,
                    json!({"term":"aggregate", "members":[
                        {"term":"binding", "name":"min", "value":text_literal("0")},
                        {"term":"binding", "name":"max", "value":text_literal(maximum)}
                    ]}),
                ),
            ];
            let kinds = vec![
                CheckedNodeKind::Expression(ExpressionForm::Call),
                CheckedNodeKind::TimedModel(super::super::TimedModelForm::Place),
                CheckedNodeKind::Model(super::ModelForm::ObjectType),
                CheckedNodeKind::CompositeType(super::CompositeTypeForm::Reference),
                CheckedNodeKind::Value(super::ValueForm::Parameter),
                CheckedNodeKind::ScalarType(super::ScalarTypeForm::Integer),
                CheckedNodeKind::CompositeType(super::CompositeTypeForm::Set),
                CheckedNodeKind::BoundedDomain(super::BoundedDomainForm::CollectionBounds),
            ];
            let terms = decoded_terms(&nodes);
            let index: GraphIndex<'_> = nodes
                .iter()
                .enumerate()
                .map(|(position, node)| (&node.node_id, position))
                .collect();
            let graph = Graph {
                nodes: &nodes,
                kinds: &kinds,
                terms: &terms,
                index: &index,
                structural_keys: &[],
            };
            let operation: super::OperationWire =
                serde_json::from_value(nodes[0].body.to_value()["operation"].clone())
                    .expect("slot-domain operation");
            let result = super::check_place_slot_domain(
                super::Application {
                    node: &nodes[0],
                    position: 0,
                },
                &operation.identity,
                &graph,
                &ModelOwners::default(),
                false,
                &mut WorkMeter::new(1_000),
            );
            nodes.clear();
            result
        }

        assert_eq!(read_slot_domain("2"), Ok(true));
        let Err(ValidationFailure::Refused(refusal)) = read_slot_domain("3") else {
            panic!("a mismatched collection bound must refuse");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::OperatorIneligible)
        );
    }

    fn clock_reference_graph(
        place_map: bool,
        owner_kind: &str,
        wrong_result: bool,
        argument_count: usize,
    ) -> Result<bool, ValidationFailure> {
        let model_id = node_id('c');
        let other_model_id = node_id('i');
        let reference_type_id = node_id('e');
        let clock_reference_id = node_id('h');
        let integer_id = node_id('g');
        let place_path = if place_map {
            json!([{
                "term":"aggregate", "members":[
                    {"term":"binding", "name":"kind", "value":{"term":"literal", "type":integer_id, "value_kind":"text", "value":"slot"}},
                    {"term":"binding", "name":"collection", "value":{"term":"literal", "type":integer_id, "value_kind":"text", "value":"map"}},
                    {"term":"binding", "name":"selector", "value":{"term":"reference", "target":integer_id}},
                    {"term":"binding", "name":"minimum", "value":{"term":"literal", "type":integer_id, "value_kind":"integer", "value":0}},
                    {"term":"binding", "name":"maximum", "value":{"term":"literal", "type":integer_id, "value_kind":"integer", "value":2}}
                ]
            }])
        } else {
            json!([])
        };
        let place_body = json!({"term":"aggregate", "members":[
            {"term":"binding", "name":"model", "value":{"term":"reference", "target":model_id}},
            {"term":"binding", "name":"path", "value":{"term":"aggregate", "members":place_path}},
            {"term":"binding", "name":"resolved_path", "value":{"term":"aggregate", "members":[]}}
        ]});
        let mut args = vec![reference_to('b'), reference_to('f')];
        if place_map {
            args.push(
                json!({"term":"literal", "type":integer_id, "value_kind":"integer", "value":1}),
            );
        }
        args.truncate(argument_count);
        if owner_kind == "not_place" {
            args[0] = reference_to('g');
        }
        let owner = match owner_kind {
            "object" => {
                json!({
                    "term":"application", "operator":"deref", "arguments":[reference_to('f')],
                    "operation":plain_operation("filament.op.model.deref"),
                    "result_type":model_id
                })
            }
            "integer" => json!({"term":"reference", "target":integer_id}),
            "wrong_reference" => reference_to('k'),
            _ => reference_to('f'),
        };
        if args.len() > 1 {
            args[1] = owner;
        }
        let mut application = custom_application_node(
            "place_ref",
            plain_operation("filament.op.clock_reference.ref"),
            args,
        );
        application.semantic_form = "place_reference".into();
        application.semantic_type = clock_reference_id.clone();
        let mut body = application.body.to_value();
        body["result_type"] = if wrong_result {
            json!(reference_type_id)
        } else {
            json!(clock_reference_id)
        };
        application.body = super::super::CheckedJson::from_serializable(&body)
            .expect("clock-reference application body");

        let nodes = vec![
            application,
            graph_node('b', "timed_model", "place", &model_id, place_body),
            graph_node(
                'c',
                "model",
                "object_type",
                &model_id,
                json!({"term":"aggregate", "members":[]}),
            ),
            graph_node(
                'i',
                "model",
                "object_type",
                &other_model_id,
                json!({"term":"aggregate", "members":[]}),
            ),
            graph_node(
                'e',
                "composite_type",
                "reference",
                &reference_type_id,
                json!({"term":"aggregate", "members":[{"term":"reference", "target":model_id}]}),
            ),
            graph_node(
                'f',
                "value",
                "parameter",
                &reference_type_id,
                json!({"term":"aggregate", "members":[]}),
            ),
            graph_node(
                'g',
                "scalar_type",
                "integer",
                &integer_id,
                json!({"term":"aggregate", "members":[]}),
            ),
            graph_node(
                'h',
                "scalar_type",
                "clock_reference",
                &clock_reference_id,
                json!({"term":"aggregate", "members":[]}),
            ),
            graph_node(
                'j',
                "composite_type",
                "reference",
                &node_id('j'),
                json!({"term":"aggregate", "members":[{"term":"reference", "target":other_model_id}]}),
            ),
            graph_node(
                'k',
                "value",
                "parameter",
                &node_id('j'),
                json!({"term":"aggregate", "members":[]}),
            ),
        ];
        let kinds = vec![
            CheckedNodeKind::Expression(ExpressionForm::PlaceReference),
            CheckedNodeKind::TimedModel(super::super::TimedModelForm::Place),
            CheckedNodeKind::Model(super::super::ModelForm::ObjectType),
            CheckedNodeKind::Model(super::super::ModelForm::ObjectType),
            CheckedNodeKind::CompositeType(super::super::CompositeTypeForm::Reference),
            CheckedNodeKind::Value(super::super::ValueForm::Parameter),
            CheckedNodeKind::ScalarType(super::super::ScalarTypeForm::Integer),
            CheckedNodeKind::ScalarType(super::super::ScalarTypeForm::ClockReference),
            CheckedNodeKind::CompositeType(super::super::CompositeTypeForm::Reference),
            CheckedNodeKind::Value(super::super::ValueForm::Parameter),
        ];
        let terms = decoded_terms(&nodes);
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position))
            .collect();
        let graph = Graph {
            nodes: &nodes,
            kinds: &kinds,
            terms: &terms,
            index: &index,
            structural_keys: &[],
        };
        let operation: super::OperationWire =
            serde_json::from_value(nodes[0].body.to_value()["operation"].clone())
                .expect("clock-reference operation");
        super::check_place_reference(
            Application {
                node: &nodes[0],
                position: 0,
            },
            &operation,
            &graph,
            &ModelOwners::default(),
            operation_catalog(),
            &mut WorkMeter::new(10_000),
        )
    }

    #[trace("FR-829-AC-1", "FR-829-AC-5")]
    #[test]
    fn fr829_clock_reference_admits_a_typed_place_id() {
        assert_eq!(
            super::CheckedNodeKind::decode(
                super::super::CheckedNodeTag::ScalarType,
                "clock_reference",
            ),
            Some(CheckedNodeKind::ScalarType(
                super::super::ScalarTypeForm::ClockReference
            ))
        );
        let catalog = operation_catalog();
        assert!(catalog.family_fits("clock_reference", "any_value"));
        for identity in [
            "filament.op.clock_reference.eq",
            "filament.op.clock_reference.ne",
        ] {
            let entry = catalog
                .entry(identity)
                .expect("clock-reference equality entry");
            assert_eq!(entry.operands.len(), 2);
            assert!(entry
                .operands
                .iter()
                .all(|family| &**family == "clock_reference"));
        }
        assert_eq!(
            clock_reference_graph(false, "reference", false, 2),
            Ok(true)
        );
    }

    #[trace("FR-829-AC-6")]
    #[test]
    fn fr829_clock_reference_refuses_malformed_places_and_owners_at_their_loci() {
        let expected = [
            (
                clock_reference_graph(false, "reference", false, 1),
                "/body/arguments",
                CheckedPackageRefusalCause::OperatorIneligible,
            ),
            (
                clock_reference_graph(false, "not_place", false, 2),
                "/body/arguments/0",
                CheckedPackageRefusalCause::OperatorIneligible,
            ),
            (
                clock_reference_graph(false, "integer", false, 2),
                "/body/arguments/1",
                CheckedPackageRefusalCause::TypeMismatch,
            ),
            (
                clock_reference_graph(false, "object", false, 2),
                "/body/arguments/1",
                CheckedPackageRefusalCause::OperatorIneligible,
            ),
            (
                clock_reference_graph(false, "wrong_reference", false, 2),
                "/body/arguments/1",
                CheckedPackageRefusalCause::TypeMismatch,
            ),
            (
                clock_reference_graph(true, "reference", false, 3),
                "/body/arguments/0",
                CheckedPackageRefusalCause::TypeMismatch,
            ),
            (
                clock_reference_graph(false, "reference", true, 2),
                "/body/result_type",
                CheckedPackageRefusalCause::TypeMismatch,
            ),
        ];
        for (result, path, cause) in expected {
            let Err(ValidationFailure::Refused(refusal)) = result else {
                panic!("expected refusal at {path}, got {result:?}");
            };
            assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
            assert_eq!(refusal.cause, Some(cause));
            assert!(refusal.loci[0]
                .path
                .as_ref()
                .is_some_and(|actual| actual.to_string().ends_with(path)));
        }
    }

    #[trace("FR-829-AC-6")]
    #[test]
    fn fr829_clock_reference_is_not_an_object_reference_or_ordered_summand() {
        let clock_reference_id = node_id('h');
        let boolean_id = node_id('j');
        let child = json!({
            "term":"application", "operator":"place_ref", "arguments":[],
            "operation":plain_operation("filament.op.clock_reference.ref"),
            "result_type":clock_reference_id
        });
        for (identity, expected_pointer) in [
            ("filament.op.reference.eq", "/body/arguments/0"),
            ("filament.op.integer.lt", "/body/arguments/0"),
        ] {
            let mut application = custom_application_node(
                "binary",
                plain_operation(identity),
                vec![child.clone(), child.clone()],
            );
            let mut body = application.body.to_value();
            body["result_type"] = json!(boolean_id);
            application.body = super::super::CheckedJson::from_serializable(&body)
                .expect("binary application body");
            let nodes = vec![
                application,
                graph_node(
                    'h',
                    "scalar_type",
                    "clock_reference",
                    &clock_reference_id,
                    json!({"term":"aggregate", "members":[]}),
                ),
                graph_node(
                    'j',
                    "scalar_type",
                    "boolean",
                    &boolean_id,
                    json!({"term":"aggregate", "members":[]}),
                ),
            ];
            let kinds = vec![
                CheckedNodeKind::Expression(ExpressionForm::Binary),
                CheckedNodeKind::ScalarType(super::super::ScalarTypeForm::ClockReference),
                CheckedNodeKind::ScalarType(super::super::ScalarTypeForm::Boolean),
            ];
            let terms = decoded_terms(&nodes);
            let index: GraphIndex<'_> = nodes
                .iter()
                .enumerate()
                .map(|(position, node)| (&node.node_id, position))
                .collect();
            let graph = Graph {
                nodes: &nodes,
                kinds: &kinds,
                terms: &terms,
                index: &index,
                structural_keys: &[],
            };
            let operation: super::OperationWire =
                serde_json::from_value(nodes[0].body.to_value()["operation"].clone())
                    .expect("binary operation");
            let catalog = operation_catalog();
            let entry = catalog.entry(identity).expect("catalogued operation");
            let mut meter = WorkMeter::new(10_000);
            let mut structural = StructuralTypes::default();
            let ValidationFailure::Refused(refusal) = super::check_operands(
                Application {
                    node: &nodes[0],
                    position: 0,
                },
                &operation,
                entry,
                &graph,
                &ModelOwners::default(),
                catalog,
                None,
                &mut super::OperationWork {
                    meter: &mut meter,
                    structural: &mut structural,
                },
            )
            .expect("checked operands")
            .expect("ineligible operand") else {
                panic!("expected {identity} refusal at {expected_pointer}");
            };
            assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
            assert_eq!(
                refusal.cause,
                Some(CheckedPackageRefusalCause::OperatorIneligible)
            );
            assert!(refusal.loci[0]
                .path
                .as_ref()
                .is_some_and(|path| path.to_string().ends_with(expected_pointer)));
        }

        let application = custom_application_node(
            "collection",
            plain_operation("filament.op.collection.sum.integer"),
            vec![
                json!({"term":"literal", "value":1}),
                json!({"term":"binding", "name":"item", "value":reference_to('f')}),
            ],
        );
        let nodes = vec![
            application,
            graph_node(
                'f',
                "value",
                "parameter",
                &clock_reference_id,
                json!({"term":"aggregate", "members":[]}),
            ),
            graph_node(
                'h',
                "scalar_type",
                "clock_reference",
                &clock_reference_id,
                json!({"term":"aggregate", "members":[]}),
            ),
        ];
        let kinds = vec![
            CheckedNodeKind::Expression(ExpressionForm::Collection),
            CheckedNodeKind::Value(super::super::ValueForm::Parameter),
            CheckedNodeKind::ScalarType(super::super::ScalarTypeForm::ClockReference),
        ];
        let terms = decoded_terms(&nodes);
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position))
            .collect();
        let graph = Graph {
            nodes: &nodes,
            kinds: &kinds,
            terms: &terms,
            index: &index,
            structural_keys: &[],
        };
        let operation: super::OperationWire =
            serde_json::from_value(nodes[0].body.to_value()["operation"].clone())
                .expect("sum operation");
        let refusal = super::check_clock_reference_sum(
            Application {
                node: &nodes[0],
                position: 0,
            },
            &operation,
            &graph,
        )
        .expect("clock references are not summands");
        let ValidationFailure::Refused(refusal) = refusal else {
            panic!("expected clock-reference sum refusal");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::OperatorIneligible)
        );
        assert!(refusal.loci[0]
            .path
            .as_ref()
            .is_some_and(|path| path.to_string().ends_with("/body/arguments/1")));
    }

    #[trace("TC-1862", "FR-772-AC-2")]
    #[test]
    fn fr772_quantifier_binder_matches_the_slot_selector_type() {
        fn check_binder(wrong_type: bool) -> Result<Option<ValidationFailure>, ValidationFailure> {
            let selector_type = node_id('4');
            let binder_type = if wrong_type {
                node_id('8')
            } else {
                selector_type.clone()
            };
            let place_body = json!({
                "term":"aggregate", "members":[
                    {"term":"binding", "name":"model", "value":{"term":"reference", "target":node_id('9')}},
                    {"term":"binding", "name":"path", "value":{"term":"aggregate", "members":[{
                        "term":"aggregate", "members":[
                            {"term":"binding", "name":"kind", "value":{"term":"literal", "type":node_id('t'), "value_kind":"text", "value":"slot"}},
                            {"term":"binding", "name":"collection", "value":{"term":"literal", "type":node_id('t'), "value_kind":"text", "value":"sequence"}},
                            {"term":"binding", "name":"selector", "value":{"term":"reference", "target":selector_type}},
                            {"term":"binding", "name":"minimum", "value":{"term":"literal", "type":selector_type, "value_kind":"integer", "value":0}},
                            {"term":"binding", "name":"maximum", "value":{"term":"literal", "type":selector_type, "value_kind":"integer", "value":2}}
                        ]
                    }]}}
                ]
            });
            let mut quantifier = custom_application_node(
                "quantify",
                plain_operation("filament.op.collection.forall"),
                vec![
                    reference_to('2'),
                    json!({"term":"binding", "name":"e", "value":{"term":"reference", "target":node_id('6')}}),
                ],
            );
            quantifier.node_id = node_id('1');
            let mut slots = custom_application_node(
                "slots",
                plain_operation("filament.op.option.slots"),
                vec![reference_to('3')],
            );
            slots.semantic_form = "presence_read".into();
            slots.node_id = node_id('2');
            let nodes = vec![
                quantifier,
                slots,
                graph_node('3', "timed_model", "place", &node_id('9'), place_body),
                graph_node(
                    '4',
                    "scalar_type",
                    "integer",
                    &selector_type,
                    json!({"term":"aggregate", "members":[]}),
                ),
                graph_node(
                    '5',
                    "value",
                    "parameter",
                    &binder_type,
                    json!({"term":"aggregate", "members":[
                        {"term":"binding", "name":"name", "value":{"term":"literal", "type":node_id('t'), "value_kind":"text", "value":"e"}}
                    ]}),
                ),
                graph_node(
                    '6',
                    "expression",
                    "call",
                    &node_id('7'),
                    json!({"term":"reference", "target":node_id('5')}),
                ),
                graph_node(
                    '7',
                    "scalar_type",
                    "boolean",
                    &node_id('7'),
                    json!({"term":"aggregate", "members":[]}),
                ),
                graph_node(
                    '8',
                    "scalar_type",
                    "boolean",
                    &node_id('8'),
                    json!({"term":"aggregate", "members":[]}),
                ),
            ];
            let kinds = vec![
                CheckedNodeKind::Expression(super::ExpressionForm::Quantify),
                CheckedNodeKind::Expression(super::ExpressionForm::PresenceRead),
                CheckedNodeKind::TimedModel(super::super::TimedModelForm::Place),
                CheckedNodeKind::ScalarType(super::ScalarTypeForm::Integer),
                CheckedNodeKind::Value(super::ValueForm::Parameter),
                CheckedNodeKind::Expression(super::ExpressionForm::Call),
                CheckedNodeKind::ScalarType(super::ScalarTypeForm::Boolean),
                CheckedNodeKind::ScalarType(super::ScalarTypeForm::Boolean),
            ];
            let terms = decoded_terms(&nodes);
            let index: GraphIndex<'_> = nodes
                .iter()
                .enumerate()
                .map(|(position, node)| (&node.node_id, position))
                .collect();
            let graph = Graph {
                nodes: &nodes,
                kinds: &kinds,
                terms: &terms,
                index: &index,
                structural_keys: &[],
            };
            let operation: super::OperationWire =
                serde_json::from_value(nodes[0].body.to_value()["operation"].clone())
                    .expect("quantifier operation");
            let arguments = super::admitted_arguments(
                super::Application {
                    node: &nodes[0],
                    position: 0,
                },
                &graph,
            )
            .expect("typed quantifier arguments");
            super::check_quantifier_slot_binder(
                super::Application {
                    node: &nodes[0],
                    position: 0,
                },
                &operation,
                arguments,
                &graph,
                &mut WorkMeter::new(1_000),
            )
        }

        assert_eq!(check_binder(false), Ok(None));
        assert!(matches!(
            check_binder(true),
            Ok(Some(ValidationFailure::Refused(ref refusal)))
                if refusal.code == CheckedPackageRefusalCode::IllTyped
                    && refusal.cause == Some(CheckedPackageRefusalCause::TypeMismatch)
                    && refusal.loci[0].path.as_ref().is_some_and(|path| path.to_string().ends_with("/body/arguments/1"))
        ));
    }

    /// FR-038-AC-69: a `temporal_interval` or `fairness` member on an entry
    /// that catalogues none, `filament.op.boolean.not` or a `temporal_formula`
    /// identity such as `holds`, is a member mismatch at the member, and
    /// FR-038-AC-98's `fairness` member on `filament.op.boolean.not`.
    #[trace("TC-048", "FR-038-AC-69", "FR-038-AC-98")]
    #[test]
    fn tc_048_a_temporal_member_on_another_entry_is_a_member_mismatch() {
        for (identity, operator, kind) in [
            ("filament.op.boolean.not", "unary", "temporal_interval"),
            ("filament.op.boolean.not", "unary", "fairness"),
        ] {
            let mut operation = plain_operation(identity);
            operation["member"] = json!({ "kind": kind });
            let node = custom_application_node(
                operator,
                operation,
                vec![json!({ "term": "literal", "value": true })],
            );
            assert_eq!(
                defect_for(&node),
                Ok(Some(refused_at(
                    CheckedPackageRefusalCode::InvalidPackage,
                    "/semantic_graph/nodes/0/body/operation/member",
                    Some(CheckedPackageRefusalCause::OperationMemberMismatch),
                    node.node_id.clone(),
                ))),
                "{identity} {kind}"
            );
        }
        let mut operation = plain_operation("filament.op.temporal.holds");
        operation["member"] = json!({ "kind": "fairness" });
        let node = custom_application_node(
            "temporal_formula",
            operation,
            vec![json!({ "term": "literal", "value": true })],
        );
        assert_eq!(
            defect_for(&node),
            Ok(Some(refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                "/semantic_graph/nodes/0/body/operation/member",
                Some(CheckedPackageRefusalCause::OperationMemberMismatch),
                node.node_id.clone(),
            )))
        );
    }
}
