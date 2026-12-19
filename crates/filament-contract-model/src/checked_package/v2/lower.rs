//! Exact, independent per-item lowering of an admitted checked package.
//!
//! Each requested key is lowered alone against its own work budget over the
//! closure reachable through `semantic_type`, `dependencies` and body
//! reference targets. A non-lowered record carries no node, and no record
//! depends on a sibling request.
//!
//! One call also assembles a single canonical `ContractPackage` (FR-035,
//! I12): every lowered node of the call plus the admitted nodes they reach.
//! A refused request contributes nothing to it, so the package never holds a
//! substitute for meaning it could not represent.

use super::encode::{elements, encoded};
use super::retained_index::PositionIndex;
use super::{
    BoundedDomainForm, CheckedNodeKind, CheckedNodeTag, CheckedPackageV2, CheckedSemanticNodeV2,
    CheckedTerm, ClaimForm, CompositeTypeForm, CorrespondenceForm, ExpressionForm, FunctionForm,
    LiteralKind, ModelForm, ProtocolForm, RelationForm, ScalarTypeForm, StateForm, TemporalForm,
    ValidationFailure, ValueForm,
};
#[cfg(test)]
use super::{ReferenceMember, Step, Trail};
use crate::checked_package::shared::{
    CheckedNodeId, CheckedPackageIncomplete, CheckedPackageLimit, CheckedPackageRefusal,
    CheckedSelection, CheckedSourceMapEntry,
};
use filament_canonical::{Encode, Error, FixedShape, LimitKind, Limits, Sink, Writer};
use ix_trace_rs::implements;
use serde::{Deserialize, Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[cfg(test)]
thread_local! {
    pub(super) static BODY_WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Schema version of the target-neutral `ContractPackage` wire.
pub const CONTRACT_PACKAGE_VERSION: &str = "filament.contract-package/v1";

/// How an edge of the lowering closure reaches its target.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum EdgeRole {
    /// The target is a type or dependency of the source node.
    Typing,
    /// The target is only a `literal.type` annotation in the source's body.
    Annotation,
}

/// Admission-derived facts in the same graph order as `CheckedPackageV2::kinds`.
/// An edge remains present even when it names the source node: lowering charges
/// that successor, whereas recursion validation may omit a self-typed edge.
#[derive(Clone, Debug)]
pub(super) struct LoweringNodeFacts {
    pub(super) terms: Result<u64, ValidationFailure>,
    pub(super) successors: Vec<(usize, EdgeRole)>,
}

/// The explicit I12 lowering-profile reference, separate from source profiles.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(deny_unknown_fields)]
pub struct LoweringProfileRef {
    /// Authority naming the lowering profile.
    pub authority: Box<str>,
    /// Identity selected by the caller.
    pub identity: Box<str>,
}

/// What a caller's backend can lower.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompleteLoweringProfileV2 {
    /// Explicit selected lowering profile, distinct from source-language selections.
    pub reference: LoweringProfileRef,
    /// Exact source selections required by the resolved lowering profile.
    pub required_source_selections: Vec<CheckedSelection>,
    /// Node families the backend supports.
    pub supported_tags: BTreeSet<CheckedNodeTag>,
    /// Whether unbounded numeric, text and collection types must be bounded.
    pub require_bounds: bool,
    /// Work per request: one for the request, plus for each visited node one
    /// unit, one per body term and one per successor edge followed.
    pub work_limit: u64,
}

/// A Contract IR node lowered exactly from one admitted V2 node.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CompleteContractNodeV2 {
    /// Exact admitted node.
    pub node: CheckedSemanticNodeV2,
    /// Parsed family.
    #[serde(serialize_with = "wire_tag")]
    pub node_tag: CheckedNodeTag,
    /// Exact source correspondence for this node.
    pub source_map: Vec<CheckedSourceMapEntry>,
    /// Semantic type key.
    pub semantic_type: CheckedNodeId,
    /// Every key reachable from the node, excluding itself, ascending.
    pub dependencies: Vec<CheckedNodeId>,
    /// Reachable `bounded_domain` keys, excluding the node itself, ascending.
    pub bounds: Vec<CheckedNodeId>,
    /// Reachable `claim` keys, excluding the node itself, ascending.
    pub claims: Vec<CheckedNodeId>,
}

/// One terminal per-request V2 lowering outcome.
// The required inline typed refusal makes InvalidBody larger than other cases;
// boxing it would change this public variant's field type.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CompleteLoweringRecordV2 {
    /// The node and its closure lowered exactly.
    Lowered {
        /// Lowered node.
        node: Box<CompleteContractNodeV2>,
    },
    /// A reachable node's family is outside the profile.
    Unsupported {
        /// Requested key.
        node_id: CheckedNodeId,
        /// First unsupported reachable key, ascending.
        unsupported_node_id: CheckedNodeId,
        /// Its family.
        node_tag: CheckedNodeTag,
    },
    /// A reachable unbounded type has no reachable bounding domain.
    RequiresBound {
        /// Requested key.
        node_id: CheckedNodeId,
        /// First unbounded reachable type key, ascending.
        unbounded_type: CheckedNodeId,
    },
    /// The requested key is not in the admitted graph.
    InvalidInput {
        /// Requested key.
        node_id: CheckedNodeId,
    },
    /// A reachable node body refused re-validation during the walk. A package
    /// the V2 reader admitted never yields this; it is reported rather than
    /// guessed so the work count and closure stay exact.
    InvalidBody {
        /// Requested key.
        node_id: CheckedNodeId,
        /// Key of the node whose body refused.
        body_node_id: CheckedNodeId,
        /// The term validator's refusal.
        refusal: CheckedPackageRefusal,
    },
    /// A reachable node body stopped at a validation limit during the walk.
    /// Like `InvalidBody`, an admitted package never yields this.
    BodyIncomplete {
        /// Requested key.
        node_id: CheckedNodeId,
        /// Key of the node whose body stopped.
        body_node_id: CheckedNodeId,
        /// The term validator's limit stop.
        incomplete: CheckedPackageIncomplete,
    },
    /// This request exceeded a budget: its work budget, or the byte limit the
    /// package was read under (FR-038 bounded canonical encoding).
    Failed {
        /// Requested key.
        node_id: CheckedNodeId,
        /// The limit that failed: [`CheckedPackageLimit::Work`] or
        /// [`CheckedPackageLimit::Bytes`].
        limit_kind: CheckedPackageLimit,
        /// The ceiling: the caller's work limit, or the retained byte limit.
        limit: u64,
        /// The counter at the failed charge: the work consumed, or the
        /// canonical byte count the encoder needed, which is above `limit`.
        consumed: u64,
    },
}

/// An admitted node a lowered node reaches without itself being requested.
/// It carries no closure of its own: it is represented only as
/// exact meaning some lowered node depends on.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ContractPackageDependencyV2 {
    /// Exact admitted node.
    pub node: CheckedSemanticNodeV2,
    /// Parsed family.
    #[serde(serialize_with = "wire_tag")]
    pub node_tag: CheckedNodeTag,
    /// Exact source correspondence for this node.
    pub source_map: Vec<CheckedSourceMapEntry>,
}

/// The canonical target-neutral package one lowering call emits.
///
/// It holds every `lowered` node of the call once, ascending by key, and the
/// admitted nodes those reach that were not themselves lowered, so every
/// reference inside it resolves inside it. Nodes refer to one another by key
/// only, so the package is cycle-free as a value. Only
/// [`CheckedPackageV2::lower`] builds one; its bytes are fixed at construction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompleteContractPackageV2 {
    source_package_name: Box<str>,
    lowered: Vec<CompleteContractNodeV2>,
    dependencies: Vec<ContractPackageDependencyV2>,
    /// Absent exactly when the package's canonical bytes exceed the byte
    /// limit the lowering ran under.
    encoding: Option<PackageEncoding>,
}

/// The canonical bytes and admitted value of a package.
#[derive(Clone, Debug, Eq, PartialEq)]
struct PackageEncoding {
    canonical_bytes: Box<[u8]>,
    wire: super::contract_package::ContractPackageV1,
}

impl CompleteContractPackageV2 {
    /// Schema version of this package.
    pub const fn version(&self) -> &'static str {
        CONTRACT_PACKAGE_VERSION
    }

    /// Name of the admitted package this was lowered from.
    pub fn source_package_name(&self) -> &str {
        &self.source_package_name
    }

    /// Every lowered node of the call, once each, ascending by key.
    pub fn lowered(&self) -> &[CompleteContractNodeV2] {
        &self.lowered
    }

    /// Reachable admitted nodes that were not lowered, ascending by key.
    pub fn dependencies(&self) -> &[ContractPackageDependencyV2] {
        &self.dependencies
    }

    /// RFC 8785 canonical bytes of the whole package, the encoding the V2
    /// reader requires of the checked package itself; `None` when they exceed
    /// the byte limit the lowering ran under (every record of that call is
    /// then `failed`).
    pub fn canonical_bytes(&self) -> Option<&[u8]> {
        self.encoding
            .as_ref()
            .map(|encoding| encoding.canonical_bytes.as_ref())
    }

    /// The admitted five-field value generated by this lowering call.
    pub fn wire(&self) -> Option<&super::contract_package::ContractPackageV1> {
        self.encoding.as_ref().map(|encoding| &encoding.wire)
    }
}

/// One lowering call's output: the package and its per-item accounting.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompleteLoweringResultV2 {
    /// One record per request, in request order.
    pub records: Vec<CompleteLoweringRecordV2>,
    /// The single canonical package holding every lowered node of the call.
    pub package: CompleteContractPackageV2,
}

/// The `consumed` of a `failed` record for the `bytes` limit. When the refusal
/// is the encoder's canonical-bytes limit it is that refusal's `required`, the
/// canonical output written when it refused, which is above `ceiling`. Every
/// other encoder refusal (the object-buffer limit, an allocation failure, a
/// number the encoder has no encoding for, and any refusal a later
/// `filament-canonical` adds) is `ceiling + 1`, the smallest count above the
/// ceiling, saturating at `u64::MAX`. So every refusal is a `failed` record,
/// none is an error beside the records, and none panics (FR-038-AC-95).
fn required_bytes(error: &Error, ceiling: u64) -> u64 {
    match error {
        Error::Limit(limit) if limit.kind == LimitKind::CanonicalBytes => limit.required,
        _ => ceiling.saturating_add(1),
    }
}

/// Charge the complete typed node's canonical bytes without retaining a
/// partial encoding or constructing a content identity.
fn measure_node(node: &CompleteContractNodeV2, ceiling: u64) -> Result<u64, u64> {
    let mut sink = filament_canonical::WriteSink(std::io::sink());
    filament_canonical::encode(&mut sink, node, Limits::new(ceiling))
        .map_err(|error| required_bytes(&error, ceiling))
}

/// Every requested record `failed` for the `bytes` limit, for a call whose
/// package is over the ceiling: `limit` is the retained byte limit and
/// `consumed` the byte count the encoder needed.
fn failed_records(
    requested: &[CheckedNodeId],
    ceiling: u64,
    required: u64,
) -> Vec<CompleteLoweringRecordV2> {
    requested
        .iter()
        .map(|request| CompleteLoweringRecordV2::Failed {
            node_id: request.clone(),
            limit_kind: CheckedPackageLimit::Bytes,
            limit: ceiling,
            consumed: required,
        })
        .collect()
}

impl Encode for CompleteContractNodeV2 {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        encoded(writer, "node", &self.node)?;
        writer.name("node_tag")?;
        writer.string(self.node_tag.as_wire())?;
        elements(writer, "source_map", &self.source_map)?;
        encoded(writer, "semantic_type", &self.semantic_type)?;
        elements(writer, "dependencies", &self.dependencies)?;
        elements(writer, "bounds", &self.bounds)?;
        elements(writer, "claims", &self.claims)?;
        writer.end_object()
    }
}

impl Encode for ContractPackageDependencyV2 {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        encoded(writer, "node", &self.node)?;
        writer.name("node_tag")?;
        writer.string(self.node_tag.as_wire())?;
        elements(writer, "source_map", &self.source_map)?;
        writer.end_object()
    }
}

/// A node's source-map entries found through the package's retained source
/// index, so a lowering call costs the size of what it reaches, not the size
/// of the whole source map.
pub(super) struct NodeSourceMaps<'a> {
    entries: &'a [CheckedSourceMapEntry],
    index: &'a PositionIndex,
}

impl<'a> NodeSourceMaps<'a> {
    pub(super) fn new(package: &'a CheckedPackageV2) -> Self {
        Self {
            entries: package.source_map(),
            index: &package.source_index,
        }
    }

    /// The entries of `node_id`, in source-map order.
    pub(super) fn of(&self, node_id: &CheckedNodeId) -> Vec<CheckedSourceMapEntry> {
        let mut positions = self.index.node_sources(self.entries, node_id).to_vec();
        positions.sort_unstable();
        positions
            .into_iter()
            .filter_map(|position| self.entries.get(position).cloned())
            .collect()
    }
}

impl CheckedPackageV2 {
    /// Lowers each requested key independently. The walk over the closure of a
    /// request is iterative, so a chain of nodes of any length lowers on the
    /// caller's stack.
    pub fn lower(
        &self,
        requested: &[CheckedNodeId],
        profile: &CompleteLoweringProfileV2,
    ) -> CompleteLoweringResultV2 {
        self.lower_requests(requested, profile, self.bytes)
    }

    /// Lowers each key as a separate one-key request against the package's
    /// retained graph and source-map indexes. The result has no
    /// aggregate package; each record has the same byte ceiling and terminal
    /// outcome as `lower` called with that key alone.
    pub fn lower_independent_records(
        &self,
        requested: &[CheckedNodeId],
        profile: &CompleteLoweringProfileV2,
    ) -> Vec<CompleteLoweringRecordV2> {
        let ceiling = self.bytes;
        let (source_maps, records) = self.lower_record_candidates(requested, profile, ceiling);
        requested
            .iter()
            .zip(records)
            .map(|(request, record)| {
                match self.assemble(
                    profile,
                    std::slice::from_ref(&record),
                    &source_maps,
                    ceiling,
                ) {
                    Ok(_) => record,
                    Err(required) => CompleteLoweringRecordV2::Failed {
                        node_id: request.clone(),
                        limit_kind: CheckedPackageLimit::Bytes,
                        limit: ceiling,
                        consumed: required,
                    },
                }
            })
            .collect()
    }

    fn lower_record_candidates<'a>(
        &'a self,
        requested: &[CheckedNodeId],
        profile: &CompleteLoweringProfileV2,
        ceiling: u64,
    ) -> (NodeSourceMaps<'a>, Vec<CompleteLoweringRecordV2>) {
        let source_maps = NodeSourceMaps::new(self);
        let records = requested
            .iter()
            .map(|request| self.lower_one(request, profile, &source_maps, ceiling))
            .collect::<Vec<_>>();
        (source_maps, records)
    }

    fn lower_requests(
        &self,
        requested: &[CheckedNodeId],
        profile: &CompleteLoweringProfileV2,
        ceiling: u64,
    ) -> CompleteLoweringResultV2 {
        let (source_maps, records) = self.lower_record_candidates(requested, profile, ceiling);
        match self.assemble(profile, &records, &source_maps, ceiling) {
            Ok(package) => CompleteLoweringResultV2 { records, package },
            // The package is over the ceiling: no package exists, so no
            // lowered node, dependency node, bytes or id is returned and every
            // requested record is `failed` for `bytes`.
            Err(required) => CompleteLoweringResultV2 {
                records: failed_records(requested, ceiling, required),
                package: CompleteContractPackageV2 {
                    source_package_name: self.name().into(),
                    lowered: Vec::new(),
                    dependencies: Vec::new(),
                    encoding: None,
                },
            },
        }
    }

    /// Builds the call's package from its `lowered` records alone, encoded
    /// under `ceiling` bytes; the byte count the encoder needed when the
    /// package is over it.
    fn assemble(
        &self,
        profile: &CompleteLoweringProfileV2,
        records: &[CompleteLoweringRecordV2],
        source_maps: &NodeSourceMaps<'_>,
        ceiling: u64,
    ) -> Result<CompleteContractPackageV2, u64> {
        let mut lowered = BTreeMap::new();
        for record in records {
            if let CompleteLoweringRecordV2::Lowered { node } = record {
                lowered
                    .entry(node.node.node_id.clone())
                    .or_insert_with(|| (**node).clone());
            }
        }
        let reached = lowered
            .values()
            .flat_map(|node| node.dependencies.iter())
            .filter(|key| !lowered.contains_key(*key))
            .collect::<BTreeSet<_>>();
        let nodes = &self.resolved_graph().nodes;
        let kinds = self.node_kinds();
        let dependencies = reached
            .into_iter()
            .filter_map(|key| {
                let position = self.node_position(key)?;
                let node = nodes.get(position)?;
                Some(ContractPackageDependencyV2 {
                    node: node.clone(),
                    node_tag: kinds.get(position)?.tag(),
                    source_map: source_maps.of(&node.node_id),
                })
            })
            .collect::<Vec<_>>();
        let lowered = lowered.into_values().collect::<Vec<_>>();
        let (wire, canonical_bytes) =
            super::contract_package::ContractPackageWireV1::from_lowering(
                self,
                profile,
                records,
                &lowered,
                &dependencies,
                source_maps,
                ceiling,
            )?;
        let encoding = PackageEncoding {
            canonical_bytes,
            wire,
        };
        Ok(CompleteContractPackageV2 {
            source_package_name: self.name().into(),
            encoding: Some(encoding),
            lowered,
            dependencies,
        })
    }

    // Hand-built internal test packages use the same facts shape the admitted
    // reader retains. No production lower call needs to revisit a node body.
    #[cfg(test)]
    fn scan_lowering_facts(
        &self,
        index: &BTreeMap<&CheckedNodeId, usize>,
    ) -> Vec<LoweringNodeFacts> {
        self.resolved_graph()
            .nodes
            .iter()
            .zip(self.node_kinds())
            .enumerate()
            .map(|(position, (node, kind))| {
                let mut successors = Vec::new();
                if let Some(&target) = index.get(&node.semantic_type) {
                    successors.push((target, EdgeRole::Typing));
                }
                for dependency in &node.dependencies {
                    if let Some(&target) = index.get(dependency) {
                        let endpoint_type = *kind
                            == CheckedNodeKind::ScalarType(ScalarTypeForm::BoundedQuantity)
                            && self.node_kinds().get(target)
                                == Some(&CheckedNodeKind::ScalarType(ScalarTypeForm::Rational));
                        successors.push((
                            target,
                            if endpoint_type {
                                EdgeRole::Annotation
                            } else {
                                EdgeRole::Typing
                            },
                        ));
                    }
                }
                let body_steps = [
                    Step::Key("semantic_graph"),
                    Step::Key("nodes"),
                    Step::Index(position),
                    Step::Key("body"),
                ];
                let body = serde_json::to_value(&node.body).expect("typed test body");
                let terms = super::validate_value_body(
                    *kind,
                    &body,
                    &Trail::Base(&body_steps),
                    &mut |target, site, _at, _sink, _charge_site| {
                        if let Some(&resolved) = index.get(&target) {
                            let role = match site.member {
                                ReferenceMember::Type => EdgeRole::Annotation,
                                ReferenceMember::Target | ReferenceMember::ResultType => {
                                    EdgeRole::Typing
                                }
                            };
                            successors.push((resolved, role));
                        }
                        Ok(())
                    },
                );
                LoweringNodeFacts { terms, successors }
            })
            .collect()
    }

    #[implements("FR-035-AC-1")]
    fn lower_one(
        &self,
        request: &CheckedNodeId,
        profile: &CompleteLoweringProfileV2,
        source_maps: &NodeSourceMaps<'_>,
        ceiling: u64,
    ) -> CompleteLoweringRecordV2 {
        let failed = |consumed| CompleteLoweringRecordV2::Failed {
            node_id: request.clone(),
            limit_kind: CheckedPackageLimit::Work,
            limit: profile.work_limit,
            consumed,
        };
        let mut work = 1_u64;
        if work > profile.work_limit {
            return failed(work);
        }
        let facts = &self.lowering_facts;
        let Some(start) = self.node_position(request) else {
            return CompleteLoweringRecordV2::InvalidInput {
                node_id: request.clone(),
            };
        };
        for required in &profile.required_source_selections {
            work = work.saturating_add(1);
            if work > profile.work_limit {
                return failed(work);
            }
            let mut matched = false;
            for selected in &self.lock().profile_selections {
                work = work.saturating_add(1);
                if work > profile.work_limit {
                    return failed(work);
                }
                if selected == required {
                    matched = true;
                    break;
                }
            }
            if !matched {
                return CompleteLoweringRecordV2::InvalidInput {
                    node_id: request.clone(),
                };
            }
        }
        let nodes = &self.resolved_graph().nodes;
        let kinds = self.node_kinds();
        let mut visited = BTreeSet::from([start]);
        // Implements: FR-038. The types a value or expression is typed at. A node joins
        // this set when another reachable node names it through
        // `semantic_type`, `dependencies` or any body reference other than a
        // `literal.type` annotation; the requested node is always in it.
        let mut typed = BTreeSet::from([request.clone()]);
        // FR-038: the types named at a position: a `composite_type` node's
        // element or field types and a parameter's own type. A position is
        // covered only by a type that needs no bound, never by a
        // `bounded_domain` over the same shared type node elsewhere in the
        // closure.
        let mut positions = BTreeSet::new();
        let mut queue = VecDeque::from([start]);
        while let Some(position) = queue.pop_front() {
            work = work.saturating_add(1);
            if work > profile.work_limit {
                return failed(work);
            }
            let Some((node, kind)) = nodes.get(position).zip(kinds.get(position).copied()) else {
                continue;
            };
            let Some(fact) = facts.get(position) else {
                continue;
            };
            let terms = match &fact.terms {
                Ok(terms) => *terms,
                Err(ValidationFailure::Refused(refusal)) => {
                    return CompleteLoweringRecordV2::InvalidBody {
                        node_id: request.clone(),
                        body_node_id: node.node_id.clone(),
                        refusal: (**refusal).clone(),
                    };
                }
                Err(ValidationFailure::Incomplete(incomplete)) => {
                    return CompleteLoweringRecordV2::BodyIncomplete {
                        node_id: request.clone(),
                        body_node_id: node.node_id.clone(),
                        incomplete: incomplete.clone(),
                    };
                }
                Err(ValidationFailure::Budget(stop)) => {
                    return CompleteLoweringRecordV2::BodyIncomplete {
                        node_id: request.clone(),
                        body_node_id: node.node_id.clone(),
                        incomplete: stop.clone().without_budget(),
                    };
                }
                // Production facts retain only successful admission's term
                // counts. Failed body facts are internal test fixtures.
                Err(ValidationFailure::HostAllocation(_) | ValidationFailure::Stopped(_)) => {
                    unreachable!("a stopped read cannot be an admitted lowering fact")
                }
            };
            let edges = u64::try_from(fact.successors.len()).unwrap_or(u64::MAX);
            work = work.saturating_add(terms).saturating_add(edges);
            if work > profile.work_limit {
                return failed(work);
            }
            let composite = kind.tag() == CheckedNodeTag::CompositeType;
            let parameter = matches!(kind, CheckedNodeKind::Value(ValueForm::Parameter));
            let integer_literal = matches!(kind, CheckedNodeKind::Value(ValueForm::Literal))
                && matches!(
                    &node.body,
                    CheckedTerm::Literal {
                        type_id,
                        value_kind: LiteralKind::Integer,
                        ..
                    } if *type_id == node.semantic_type
                );
            for (edge, &(next, role)) in fact.successors.iter().enumerate() {
                if let Some(successor) = nodes.get(next).map(|target| &target.node_id) {
                    // The admitted body-root Integer literal is a constant, so
                    // its own semantic type is an annotation, not a value position.
                    let literal_type_edge = edge == 0
                        && integer_literal
                        && kinds.get(next)
                            == Some(&CheckedNodeKind::ScalarType(ScalarTypeForm::Integer));
                    if role == EdgeRole::Typing && next != position && !literal_type_edge {
                        // Edge 0 is the node's own `semantic_type`.
                        if composite || (parameter && edge == 0) {
                            positions.insert(successor.clone());
                        }
                        typed.insert(successor.clone());
                    }
                    if visited.insert(next) {
                        queue.push_back(next);
                    }
                }
            }
        }
        if facts.get(start).is_none() {
            return CompleteLoweringRecordV2::InvalidInput {
                node_id: request.clone(),
            };
        }
        // The completed walk visited exactly the closure reachable from `start`.
        let mut ordered = visited
            .iter()
            .filter_map(|position| Some((nodes.get(*position)?, *kinds.get(*position)?)))
            .collect::<Vec<_>>();
        ordered.sort_by(|left, right| left.0.node_id.cmp(&right.0.node_id));
        if let Some((node, kind)) = ordered
            .iter()
            .find(|(_, kind)| !profile.supported_tags.contains(&kind.tag()))
        {
            return CompleteLoweringRecordV2::Unsupported {
                node_id: request.clone(),
                unsupported_node_id: node.node_id.clone(),
                node_tag: kind.tag(),
            };
        }
        let Some((node, kind)) = nodes.get(start).zip(kinds.get(start).copied()) else {
            return CompleteLoweringRecordV2::InvalidInput {
                node_id: request.clone(),
            };
        };
        // Implements: FR-038. `bounds` and `claims` are filtered views of the same
        // reachable-excluding-self set that `dependencies` is drawn from, so
        // every key in `bounds` and every key in `claims` also appears in
        // `dependencies` — the requested node is never its own bound or claim.
        let (bounds, claims) = classify_reached_keys(
            &node.node_id,
            ordered
                .iter()
                .map(|(candidate, kind)| (&candidate.node_id, kind.tag())),
        );
        if profile.require_bounds {
            let bounded_types = ordered
                .iter()
                .filter(|(_, kind)| kind.tag() == CheckedNodeTag::BoundedDomain)
                .map(|(domain, _)| &domain.semantic_type)
                .collect::<BTreeSet<_>>();
            let quantities = quantity_position_ends(&positions, &ordered);
            if let Some((node, _)) = ordered.iter().find(|(node, kind)| {
                is_recursive_type(node, *kind)
                    || quantities.contains(&node.node_id)
                    || (requires_bound(*kind)
                        && (positions.contains(&node.node_id)
                            || (typed.contains(&node.node_id)
                                && !bounded_types.contains(&node.node_id))))
            }) {
                return CompleteLoweringRecordV2::RequiresBound {
                    node_id: request.clone(),
                    unbounded_type: node.node_id.clone(),
                };
            }
        }
        let dependencies = ordered
            .iter()
            .filter(|(candidate, _)| candidate.node_id != node.node_id)
            .map(|(candidate, _)| candidate.node_id.clone())
            .collect::<Vec<_>>();
        let lowered = CompleteContractNodeV2 {
            node: node.clone(),
            node_tag: kind.tag(),
            source_map: source_maps.of(&node.node_id),
            semantic_type: node.semantic_type.clone(),
            dependencies,
            bounds,
            claims,
        };
        // A complete typed node over the ceiling is terminal for this request
        // alone; independent sibling requests retain their own outcomes.
        match measure_node(&lowered, ceiling) {
            Ok(_) => {}
            Err(required) => {
                return CompleteLoweringRecordV2::Failed {
                    node_id: request.clone(),
                    limit_kind: CheckedPackageLimit::Bytes,
                    limit: ceiling,
                    consumed: required,
                };
            }
        };
        CompleteLoweringRecordV2::Lowered {
            node: Box::new(lowered),
        }
    }
}

/// The two typed subsets of one reached closure, shared by lowering and the
/// admitted package view. Input is in typed-key order.
pub(super) fn classify_reached_keys<'a>(
    root: &CheckedNodeId,
    reached: impl IntoIterator<Item = (&'a CheckedNodeId, CheckedNodeTag)>,
) -> (Vec<CheckedNodeId>, Vec<CheckedNodeId>) {
    let mut bounds = Vec::new();
    let mut claims = Vec::new();
    for (key, tag) in reached {
        if key == root {
            continue;
        }
        match tag {
            CheckedNodeTag::BoundedDomain => bounds.push(key.clone()),
            CheckedNodeTag::Claim => claims.push(key.clone()),
            CheckedNodeTag::ScalarType
            | CheckedNodeTag::CompositeType
            | CheckedNodeTag::Value
            | CheckedNodeTag::Expression
            | CheckedNodeTag::Function
            | CheckedNodeTag::Model
            | CheckedNodeTag::Relation
            | CheckedNodeTag::State
            | CheckedNodeTag::Temporal
            | CheckedNodeTag::Protocol
            | CheckedNodeTag::Correspondence => {}
            CheckedNodeTag::Extension
            | CheckedNodeTag::Hybrid
            | CheckedNodeTag::TimedModel
            | CheckedNodeTag::Probabilistic => {}
        }
    }
    (bounds, claims)
}

fn wire_tag<S: Serializer>(tag: &CheckedNodeTag, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(tag.as_wire())
}

/// Whether a node is a scalar or composite type declared as a member of a
/// `recursion_group`. A recursive type has unbounded depth and no
/// `bounded_domain` form bounds depth, so no domain in the closure covers it.
fn is_recursive_type(node: &CheckedSemanticNodeV2, kind: CheckedNodeKind) -> bool {
    matches!(
        kind.tag(),
        CheckedNodeTag::ScalarType | CheckedNodeTag::CompositeType
    ) && node.recursion_group.is_some()
}

/// How a type node continues a quantity chain walk (FR-038-AC-73).
enum QuantityChain {
    /// A `unit` or `compound_unit`: the chain ends here, at a quantity.
    Quantity,
    /// A `bounded_domain` other than `model_population`: the chain continues
    /// through its own `semantic_type`, its base type.
    Base,
    /// Any other node, including an already bounded carried quantity: the
    /// chain ends without a bare quantity to refuse.
    Other,
}

/// Exhaustive over every form, so a new form must decide whether it is a
/// quantity or forwards to one.
fn quantity_chain(kind: CheckedNodeKind) -> QuantityChain {
    use CheckedNodeKind as K;
    match kind {
        K::Extension(_) | K::Hybrid(_) | K::TimedModel(_) | K::Probabilistic(_) => {
            QuantityChain::Other
        }
        K::ScalarType(ScalarTypeForm::Unit | ScalarTypeForm::CompoundUnit) => {
            QuantityChain::Quantity
        }
        K::ScalarType(
            ScalarTypeForm::Integer
            | ScalarTypeForm::Rational
            | ScalarTypeForm::Decimal
            | ScalarTypeForm::Text
            | ScalarTypeForm::String
            | ScalarTypeForm::Bytes
            | ScalarTypeForm::JsonObject
            | ScalarTypeForm::Uuid
            | ScalarTypeForm::Timestamp
            | ScalarTypeForm::Boolean
            | ScalarTypeForm::Float32
            | ScalarTypeForm::Float64
            | ScalarTypeForm::Dimension
            | ScalarTypeForm::DimensionEquivalence
            | ScalarTypeForm::CarriedQuantity
            | ScalarTypeForm::BoundedQuantity
            | ScalarTypeForm::ClockReference
            | ScalarTypeForm::Enum,
        ) => QuantityChain::Other,
        K::BoundedDomain(
            BoundedDomainForm::ModelPopulation | BoundedDomainForm::FiniteTracePopulation,
        ) => QuantityChain::Other,
        K::BoundedDomain(
            BoundedDomainForm::IntegerRange
            | BoundedDomainForm::RationalRange
            | BoundedDomainForm::DecimalRange
            | BoundedDomainForm::FloatRounding
            | BoundedDomainForm::TextBounds
            | BoundedDomainForm::CollectionBounds,
        ) => QuantityChain::Base,
        K::CompositeType(_)
        | K::Value(_)
        | K::Expression(_)
        | K::Function(_)
        | K::Model(_)
        | K::Relation(_)
        | K::State(_)
        | K::Temporal(_)
        | K::Protocol(_)
        | K::Claim(_)
        | K::Correspondence(_) => QuantityChain::Other,
    }
}

/// The `unit` or `compound_unit` nodes that a position is typed at, directly
/// or through a `bounded_domain` base chain (FR-038-AC-73). A quantity is its
/// own class, tested by this position predicate and never by
/// [`requires_bound`], so a requested unit, a compound unit's `dependencies`
/// and a `literal.type` annotation never raise. The walk is iterative and
/// bounded by the closure's size, so a cyclic chain ends without a quantity.
fn quantity_position_ends(
    positions: &BTreeSet<CheckedNodeId>,
    closure: &[(&CheckedSemanticNodeV2, CheckedNodeKind)],
) -> BTreeSet<CheckedNodeId> {
    let by_key = closure
        .iter()
        .map(|(node, kind)| (&node.node_id, (*node, *kind)))
        .collect::<BTreeMap<_, _>>();
    let mut ends = BTreeSet::new();
    for position in positions {
        let mut current = position;
        for _ in 0..=closure.len() {
            let Some(&(node, kind)) = by_key.get(current) else {
                break;
            };
            match quantity_chain(kind) {
                QuantityChain::Quantity => {
                    ends.insert(node.node_id.clone());
                    break;
                }
                QuantityChain::Base => current = &node.semantic_type,
                QuantityChain::Other => break,
            }
        }
    }
    ends
}

/// Whether a node of this kind is an unbounded numeric, text or collection
/// type that `require_bounds` needs a reachable bounding domain for.
/// Unit and compound-unit quantities are not decided here: see
/// [`quantity_position_ends`].
/// Exhaustive over every form.
#[implements("FR-038-AC-683")]
fn requires_bound(kind: CheckedNodeKind) -> bool {
    use CheckedNodeKind as K;
    match kind {
        K::Extension(_) | K::Hybrid(_) | K::TimedModel(_) | K::Probabilistic(_) => false,
        K::ScalarType(
            ScalarTypeForm::Integer
            | ScalarTypeForm::Rational
            | ScalarTypeForm::Decimal
            | ScalarTypeForm::Float32
            | ScalarTypeForm::Float64
            | ScalarTypeForm::Text,
        ) => true,
        K::ScalarType(
            ScalarTypeForm::Boolean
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
        ) => false,
        K::CompositeType(
            CompositeTypeForm::Sequence
            | CompositeTypeForm::Set
            | CompositeTypeForm::Bag
            | CompositeTypeForm::OrderedSet,
        ) => true,
        K::CompositeType(CompositeTypeForm::Map) => true,
        K::CompositeType(
            CompositeTypeForm::Option
            | CompositeTypeForm::Record
            | CompositeTypeForm::Tuple
            | CompositeTypeForm::Union
            | CompositeTypeForm::Alias
            | CompositeTypeForm::Reference,
        ) => false,
        K::BoundedDomain(
            BoundedDomainForm::IntegerRange
            | BoundedDomainForm::RationalRange
            | BoundedDomainForm::DecimalRange
            | BoundedDomainForm::FloatRounding
            | BoundedDomainForm::TextBounds
            | BoundedDomainForm::CollectionBounds
            | BoundedDomainForm::ModelPopulation
            | BoundedDomainForm::FiniteTracePopulation,
        ) => false,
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
        K::Expression(
            ExpressionForm::Reference
            | ExpressionForm::Call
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
        ) => false,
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
        ) => false,
        K::State(
            StateForm::StateClause
            | StateForm::Frame
            | StateForm::Transition
            | StateForm::OperationAnchor
            | StateForm::Snapshot,
        ) => false,
        K::Temporal(
            TemporalForm::TemporalClause
            | TemporalForm::Formula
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
            | ProtocolForm::StepRead
            | ProtocolForm::StepIdentityType
            | ProtocolForm::Role
            | ProtocolForm::Channel
            | ProtocolForm::Queue
            | ProtocolForm::Control
            | ProtocolForm::Obligation
            | ProtocolForm::Compensation,
        ) => false,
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

#[cfg(test)]
mod ceiling_tests;
