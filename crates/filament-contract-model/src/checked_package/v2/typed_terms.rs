//! Typed admitted V2 body vocabulary.
//!
//! The wire reader validates the flat FSpec grammar and each body before
//! decoding this representation for admitted graph joins. The flat grammar
//! has bounded term depth, so serde's recursion here is independent of input
//! byte length.

use super::checked_json::{CheckedJson, PayloadVisit};
use super::read_charge;
#[cfg(test)]
use super::BodyTerm;
use super::ReadContext;
use super::{
    ApplicationOperator, LawRole, LiteralKind, OperationConstraintKind, OperationMemberKind,
    OperationModeKind, StateClauseKind, StepIdentityField, StepIdentityKind,
};
use super::{
    CheckedComponentClause, CheckedCompositionComponent, CheckedCompositionPremise,
    CheckedEnvironmentEntry, CheckedFairnessSupply, CheckedGuaranteeProgress,
};
use super::{
    RefinementAssume, RefinementEnsure, RefinementHistory, RefinementKey, RefinementObject,
    RefinementPopulation, RefinementStep, RefinementStepArgument, RefinementStepTarget,
};
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::{CheckedArtifactRef, CheckedNodeId, CheckedNodePathSegment};
use crate::identity::ExecutionPoint;
use filament_canonical::{Encode, Error, FixedShape, Sink, Writer};
use filament_exact::{Bounds, DecimalText, Integer, Stop, StorageBox, StorageBudget};
use ix_trace_rs::implements;
#[cfg(test)]
use serde::de::DeserializeOwned;
use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::error::Category;
use std::sync::Arc;
#[cfg(test)]
use serde_json::Value;

/// Authenticated membership of a checked imported model-operation clause.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedImportedOperationClause {
    /// Zero-based authored position among this operation's clauses of one kind.
    pub position: u64,
}

/// An application operation whose state-clause point has a typed carrier.
/// Equality compares the represented record and point; admission views are
/// private provenance and do not affect represented-body equality.
#[derive(Clone, Debug)]
pub struct CheckedApplicationOperation {
    record: Box<CheckedApplicationOperationRecord>,
    execution_point: Option<ExecutionPoint>,
    views: Option<CheckedOperationViews>,
    #[cfg(feature = "test-support")]
    test_fixture: bool,
}

impl PartialEq for CheckedApplicationOperation {
    fn eq(&self, other: &Self) -> bool {
        self.record.identity == other.record.identity
            && self.record.laws == other.record.laws
            && self.record.mode == other.record.mode
            && self.record.member_equal(&other.record)
            && self.record.leaves == other.record.leaves
            && self.record.malformed == other.record.malformed
            && self.execution_point == other.execution_point
    }
}

impl Eq for CheckedApplicationOperation {}

/// The typed wire record retained before operation-catalog admission.
/// Its member is a view into the caller-charged package document: malformed
/// member shapes keep the operation step's semantic refusal precedence.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CheckedApplicationOperationRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) identity: Option<Box<str>>,
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub(super) laws: Vec<CheckedOperationLawWire>,
    #[serde(deserialize_with = "super::required_nullable")]
    pub(super) mode: Option<CheckedOperationModeWire>,
    #[serde(deserialize_with = "super::required_nullable")]
    pub(super) member: Option<CheckedJson>,
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub(super) leaves: Vec<CheckedOperationLeafWire>,
    #[serde(skip)]
    pub(super) member_ids: CheckedOperationMemberIds,
    #[serde(skip)]
    pub(super) malformed: Option<CheckedJson>,
}

/// Node-valued member fields decoded with the operation's operand row.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct CheckedOperationMemberIds {
    pub(super) declaration: Option<CheckedNodeId>,
    pub(super) context: Option<CheckedNodeId>,
    pub(super) destination_type: Option<CheckedNodeId>,
    pub(super) population: Option<CheckedNodeId>,
    pub(super) target_declaration: Option<CheckedNodeId>,
    pub(super) target_node: Option<CheckedNodeId>,
    pub(super) target_parallel: Option<CheckedNodeId>,
}

/// Canonical member content with node-valued fields borrowed from the typed
/// IDs decoded with the operation's operand row. Other fields remain exact.
#[derive(Clone, Copy)]
struct MemberProjection<'a> {
    node: filament_canonical::NodeRef<'a>,
    ids: &'a CheckedOperationMemberIds,
    scope: MemberScope,
    /// Replacements keyed by the document slot they replace, so equal old
    /// IDs in different slots each take their own replacement.
    remapped: Option<&'a [(filament_canonical::NodeId, CheckedNodeId)]>,
}
#[derive(Clone, Copy)]
enum MemberScope {
    Root,
    Target,
    Raw,
}
impl<'a> MemberProjection<'a> {
    fn mapped(&self, slot: filament_canonical::NodeId, id: &'a CheckedNodeId) -> &'a CheckedNodeId {
        self.remapped
            .and_then(|rows| {
                rows.iter()
                    .find(|(old, _)| *old == slot)
                    .map(|(_, new)| new)
            })
            .unwrap_or(id)
    }

    fn id(&self, name: &str) -> Option<&'a CheckedNodeId> {
        match (self.scope, name) {
            (MemberScope::Root, "declaration") => self.ids.declaration.as_ref(),
            (MemberScope::Root, "context") => self.ids.context.as_ref(),
            (MemberScope::Root, "destination_type") => self.ids.destination_type.as_ref(),
            (MemberScope::Root, "population") => self.ids.population.as_ref(),
            (MemberScope::Target, "declaration") => self.ids.target_declaration.as_ref(),
            (MemberScope::Target, "node") => self.ids.target_node.as_ref(),
            (MemberScope::Target, "parallel") => self.ids.target_parallel.as_ref(),
            _ => None,
        }
    }
    #[ix_trace_rs::string_edge]
    fn child(self, name: &str, node: filament_canonical::NodeRef<'a>) -> Self {
        Self {
            node,
            ids: self.ids,
            remapped: self.remapped,
            scope: if matches!(self.scope, MemberScope::Root) && name == "target" {
                MemberScope::Target
            } else {
                MemberScope::Raw
            },
        }
    }
}
impl Serialize for MemberProjection<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if let Some(remapped) = self.remapped {
            let slot = self.node.id();
            if let Some((_, mapped)) = remapped.iter().find(|(old, _)| *old == slot) {
                return mapped.serialize(serializer);
            }
        }
        if matches!(self.scope, MemberScope::Raw) && self.remapped.is_none() {
            return super::checked_json::serialize_node(self.node, serializer);
        }
        let filament_canonical::Node::Object(members) = self.node.node() else {
            return super::checked_json::serialize_node(self.node, serializer);
        };
        let mut map = serializer.serialize_map(Some(members.len()))?;
        for (name, node) in members {
            if let Some(id) = self.id(name) {
                map.serialize_entry(name, self.mapped(node.id(), id))?;
            } else {
                map.serialize_entry(name, &self.child(name, node))?;
            }
        }
        map.end()
    }
}
impl Encode for MemberProjection<'_> {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        if matches!(self.scope, MemberScope::Raw) {
            return super::checked_json::encode_node(self.node, writer);
        }
        let filament_canonical::Node::Object(members) = self.node.node() else {
            return super::checked_json::encode_node(self.node, writer);
        };
        writer.begin_object()?;
        for (name, node) in members {
            writer.name(name)?;
            if let Some(id) = self.id(name) {
                self.mapped(node.id(), id).encode_into(writer)?;
            } else {
                self.child(name, node).encode_into(writer)?;
            }
        }
        writer.end_object()
    }
}

/// Closed member shapes fit this inline stack. Arbitrary outside-reader
/// payloads spill safely rather than recursing with their document depth.
struct MemberPairs<'a, 'b> {
    inline: [Option<(MemberProjection<'a>, MemberProjection<'b>)>; 16],
    used: usize,
    spill: Vec<(MemberProjection<'a>, MemberProjection<'b>)>,
}
impl<'a, 'b> MemberPairs<'a, 'b> {
    fn new() -> Self {
        Self {
            inline: [None; 16],
            used: 0,
            spill: Vec::new(),
        }
    }
    fn push(&mut self, pair: (MemberProjection<'a>, MemberProjection<'b>)) {
        if self.used < self.inline.len() && self.spill.is_empty() {
            self.inline[self.used] = Some(pair);
            self.used += 1;
        } else {
            self.spill.push(pair);
        }
    }
    fn pop(&mut self) -> Option<(MemberProjection<'a>, MemberProjection<'b>)> {
        if let Some(pair) = self.spill.pop() {
            return Some(pair);
        }
        self.used = self.used.checked_sub(1)?;
        self.inline[self.used].take()
    }
}
fn projected_members_equal(left: MemberProjection<'_>, right: MemberProjection<'_>) -> bool {
    use filament_canonical::Node;
    let mut pending = MemberPairs::new();
    pending.push((left, right));
    while let Some((left, right)) = pending.pop() {
        match (left.node.node(), right.node.node()) {
            (Node::Null, Node::Null) => {}
            (Node::Bool(a), Node::Bool(b)) if a == b => {}
            (Node::String(a), Node::String(b)) if a == b => {}
            (Node::Number(a), Node::Number(b)) if a.text() == b.text() => {}
            (Node::Array(a), Node::Array(b)) if a.len() == b.len() => {
                for (a, b) in a.zip(b) {
                    pending.push((left.child("", a), right.child("", b)));
                }
            }
            (Node::Object(a), Node::Object(b)) if a.len() == b.len() => {
                for ((name, a), (other, b)) in a.zip(b) {
                    if name != other {
                        return false;
                    }
                    match (left.id(name), right.id(name)) {
                        (Some(a), Some(b)) if a == b => {}
                        (None, None) => pending.push((left.child(name, a), right.child(name, b))),
                        _ => return false,
                    }
                }
            }
            _ => return false,
        }
    }
    true
}

impl CheckedApplicationOperationRecord {
    fn visit_json_payloads(
        &mut self,
        budget: &mut ReadContext<'_>,
        visit: &mut PayloadVisit<'_>,
    ) -> Result<(), ValidationFailure> {
        if let Some(member) = &mut self.member {
            visit(budget, member)?;
        }
        if let Some(malformed) = &mut self.malformed {
            visit(budget, malformed)?;
        }
        Ok(())
    }

    fn projected_member(&self) -> Option<MemberProjection<'_>> {
        self.member.as_ref().map(|member| MemberProjection {
            node: member.node(),
            ids: &self.member_ids,
            scope: MemberScope::Root,
            remapped: None,
        })
    }
    fn member_equal(&self, other: &Self) -> bool {
        match (self.projected_member(), other.projected_member()) {
            (Some(left), Some(right)) => projected_members_equal(left, right),
            (None, None) => true,
            _ => false,
        }
    }

    pub(super) fn malformed(raw: CheckedJson) -> Self {
        Self {
            identity: None,
            laws: Vec::new(),
            mode: None,
            member: None,
            leaves: Vec::new(),
            member_ids: CheckedOperationMemberIds::default(),
            malformed: Some(raw),
        }
    }

    /// Check wire shape by borrowing the retained document, before decoding fields.
    #[ix_trace_rs::string_edge]
    pub(super) fn wire_shape(node: super::TermNode<'_>) -> bool {
        fn text(node: Option<super::TermNode<'_>>) -> bool {
            node.and_then(super::TermNode::as_str).is_some()
        }
        fn mode(node: super::TermNode<'_>) -> bool {
            node.is_null()
                || (node.exact_members(&["kind", "value"])
                    && text(node.get("kind"))
                    && text(node.get("value")))
        }
        fn laws(node: super::TermNode<'_>) -> bool {
            node.items().is_some_and(|mut items| {
                items.all(|law| {
                    law.exact_members(&["role", "definition"])
                        && text(law.get("role"))
                        && law.get("definition").is_some_and(|definition| {
                            definition.exact_members(&["authority", "identity"])
                                && text(definition.get("authority"))
                                && text(definition.get("identity"))
                        })
                })
            })
        }
        node.members().is_some_and(|mut fields| {
            fields
                .all(|(name, _)| matches!(name, "identity" | "laws" | "mode" | "member" | "leaves"))
        }) && node
            .get("identity")
            .is_none_or(|identity| identity.as_str().is_some())
            && node.get("laws").is_some_and(laws)
            && node.get("mode").is_some_and(mode)
            && node.get("member").is_some()
            && node
                .get("leaves")
                .and_then(super::TermNode::items)
                .is_some_and(|mut leaves| {
                    leaves.all(|leaf| {
                        leaf.members().is_some_and(|mut fields| {
                            fields.all(|(name, _)| matches!(name, "path" | "laws" | "mode"))
                        }) && leaf
                            .get("path")
                            .and_then(super::TermNode::items)
                            .is_some_and(|mut path| path.all(|part| part.as_str().is_some()))
                            && leaf.get("laws").is_some_and(laws)
                            && leaf.get("mode").is_none_or(mode)
                    })
                })
    }

    /// The first position, below `at`, where an operation record departs
    /// from the closed shape [`Self::wire_shape`] accepts. A member the shape
    /// does not allow is named by itself, a value of the wrong kind by that
    /// value, and a member the object lacks by the object.
    #[ix_trace_rs::string_edge]
    pub(super) fn wire_fault(
        node: super::TermNode<'_>,
        at: crate::checked_package::shared::JsonPointer,
    ) -> Option<crate::checked_package::shared::JsonPointer> {
        type Pointer = crate::checked_package::shared::JsonPointer;
        fn text(node: Option<super::TermNode<'_>>, at: &Pointer) -> Option<Pointer> {
            node.and_then(super::TermNode::as_str)
                .is_none()
                .then(|| at.clone())
        }
        fn extra(node: super::TermNode<'_>, allowed: &[&str], at: &Pointer) -> Option<Pointer> {
            let mut fields = node.members()?;
            fields
                .find(|(name, _)| !allowed.contains(name))
                .map(|(name, _)| at.clone().key(name))
        }
        fn object(node: super::TermNode<'_>, members: &[&str], at: &Pointer) -> Option<Pointer> {
            if node.members().is_none() {
                return Some(at.clone());
            }
            extra(node, members, at).or_else(|| {
                members
                    .iter()
                    .any(|name| node.get(name).is_none())
                    .then(|| at.clone())
            })
        }
        fn mode(node: super::TermNode<'_>, at: &Pointer) -> Option<Pointer> {
            if node.is_null() {
                return None;
            }
            object(node, &["kind", "value"], at)
                .or_else(|| text(node.get("kind"), &at.clone().key("kind")))
                .or_else(|| text(node.get("value"), &at.clone().key("value")))
        }
        fn laws(node: super::TermNode<'_>, at: &Pointer) -> Option<Pointer> {
            let Some(items) = node.items() else {
                return Some(at.clone());
            };
            for (index, law) in items.enumerate() {
                let at = at.clone().index(index);
                if let Some(fault) = object(law, &["role", "definition"], &at)
                    .or_else(|| text(law.get("role"), &at.clone().key("role")))
                    .or_else(|| {
                        let definition = at.clone().key("definition");
                        let value = law.get("definition")?;
                        object(value, &["authority", "identity"], &definition)
                            .or_else(|| {
                                text(value.get("authority"), &definition.clone().key("authority"))
                            })
                            .or_else(|| {
                                text(value.get("identity"), &definition.clone().key("identity"))
                            })
                    })
                {
                    return Some(fault);
                }
            }
            None
        }
        if node.members().is_none() {
            return Some(at);
        }
        if let Some(fault) = extra(node, &["identity", "laws", "mode", "member", "leaves"], &at) {
            return Some(fault);
        }
        if let Some(identity) = node.get("identity") {
            if identity.as_str().is_none() {
                return Some(at.key("identity"));
            }
        }
        for name in ["laws", "mode", "member", "leaves"] {
            if node.get(name).is_none() {
                return Some(at);
            }
        }
        if let Some(fault) = node
            .get("laws")
            .and_then(|value| laws(value, &at.clone().key("laws")))
        {
            return Some(fault);
        }
        if let Some(fault) = node
            .get("mode")
            .and_then(|value| mode(value, &at.clone().key("mode")))
        {
            return Some(fault);
        }
        let leaves_at = at.clone().key("leaves");
        let Some(leaves) = node.get("leaves").and_then(super::TermNode::items) else {
            return Some(leaves_at);
        };
        for (index, leaf) in leaves.enumerate() {
            let at = leaves_at.clone().index(index);
            if leaf.members().is_none() {
                return Some(at);
            }
            if let Some(fault) = extra(leaf, &["path", "laws", "mode"], &at) {
                return Some(fault);
            }
            let path_at = at.clone().key("path");
            let Some(path_value) = leaf.get("path") else {
                return Some(at);
            };
            let Some(path) = path_value.items() else {
                return Some(path_at);
            };
            for (part_index, part) in path.enumerate() {
                if part.as_str().is_none() {
                    return Some(path_at.clone().index(part_index));
                }
            }
            let Some(leaf_laws) = leaf.get("laws") else {
                return Some(at);
            };
            if let Some(fault) = laws(leaf_laws, &at.clone().key("laws")) {
                return Some(fault);
            }
            if let Some(fault) = leaf
                .get("mode")
                .and_then(|value| mode(value, &at.clone().key("mode")))
            {
                return Some(fault);
            }
        }
        None
    }

    pub(super) fn decode_member_ids(
        &mut self,
        context: &super::document_de::DecodeContext<'_, '_>,
    ) -> Result<(), super::document_de::Error> {
        let Some(member) = self.member.as_ref().map(super::TermNode::of) else {
            return Ok(());
        };
        let decode = |value: Option<super::TermNode<'_>>| {
            let Some(value) = value.and_then(|value| context.value_by_id(value.node_ref().id()))
            else {
                return Ok(None);
            };
            match CheckedNodeId::deserialize(value) {
                Ok(id) if id.is_well_formed() => Ok(Some(id)),
                Ok(_)
                | Err(
                    super::document_de::Error::Invalid
                    | super::document_de::Error::UnknownMember
                    | super::document_de::Error::MissingMember(_),
                ) => Ok(None),
                Err(error @ super::document_de::Error::Denied) => Err(error),
            }
        };
        self.member_ids = CheckedOperationMemberIds {
            declaration: decode(member.get("declaration"))?,
            context: decode(member.get("context"))?,
            destination_type: decode(member.get("destination_type"))?,
            population: decode(member.get("population"))?,
            target_declaration: decode(
                member
                    .get("target")
                    .and_then(|target| target.get("declaration")),
            )?,
            target_node: decode(member.get("target").and_then(|target| target.get("node")))?,
            target_parallel: decode(
                member
                    .get("target")
                    .and_then(|target| target.get("parallel")),
            )?,
        };
        Ok(())
    }

    pub(super) fn copy_member_context(
        &self,
        cx: &mut super::ReadContext,
    ) -> Result<Option<CheckedNodeId>, crate::checked_package::common::ValidationFailure> {
        self.member_ids
            .context
            .as_ref()
            .map(|id| cx.clone_id(id))
            .transpose()
    }
    pub(super) fn copy_member_declaration(
        &self,
        cx: &mut super::ReadContext,
    ) -> Result<Option<CheckedNodeId>, crate::checked_package::common::ValidationFailure> {
        self.member_ids
            .declaration
            .as_ref()
            .map(|id| cx.clone_id(id))
            .transpose()
    }

    #[ix_trace_rs::string_edge]
    pub(super) fn member_id(&self, field: &str) -> Option<&CheckedNodeId> {
        match field {
            "declaration" => self.member_ids.declaration.as_ref(),
            "context" => self.member_ids.context.as_ref(),
            "destination_type" => self.member_ids.destination_type.as_ref(),
            "population" => self.member_ids.population.as_ref(),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(deny_unknown_fields)]
pub(super) struct CheckedOperationLawWire {
    pub(super) role: Box<str>,
    pub(super) definition: CheckedArtifactRef,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(deny_unknown_fields)]
pub(super) struct CheckedOperationModeWire {
    pub(super) kind: Box<str>,
    pub(super) value: Box<str>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(deny_unknown_fields)]
pub(super) struct CheckedOperationLeafWire {
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub(super) path: Vec<Box<str>>,
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub(super) laws: Vec<CheckedOperationLawWire>,
    pub(super) mode: Option<CheckedOperationModeWire>,
}

impl Encode for CheckedApplicationOperationRecord {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        if let Some(raw) = &self.malformed {
            return raw.encode_into(writer);
        }
        writer.begin_object()?;
        super::encode::present(writer, "identity", &self.identity)?;
        super::encode::member(writer, "laws", &self.laws)?;
        super::encode::member(writer, "leaves", &self.leaves)?;
        writer.name("member")?;
        match self.projected_member() {
            Some(member) => member.encode_into(writer)?,
            None => writer.null()?,
        }
        super::encode::member(writer, "mode", &self.mode)?;
        writer.end_object()
    }
}

impl Serialize for CheckedApplicationOperationRecord {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if let Some(raw) = &self.malformed {
            return raw.serialize(serializer);
        }
        let mut map = serializer.serialize_map(None)?;
        if let Some(identity) = &self.identity {
            map.serialize_entry("identity", identity)?;
        }
        map.serialize_entry("laws", &self.laws)?;
        map.serialize_entry("mode", &self.mode)?;
        map.serialize_entry("member", &self.projected_member())?;
        map.serialize_entry("leaves", &self.leaves)?;
        map.end()
    }
}

#[cfg(test)]
impl TryFrom<Value> for CheckedApplicationOperationRecord {
    type Error = serde_json::Error;
    fn try_from(value: Value) -> Result<Self, Self::Error> {
        let raw = CheckedJson::from_serializable(&value).map_err(serde::de::Error::custom)?;
        CheckedApplicationOperation::outside_read_raw(raw)
            .map(|operation| *operation.record)
            .map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
impl TryFrom<Value> for Box<CheckedApplicationOperationRecord> {
    type Error = serde_json::Error;
    fn try_from(value: Value) -> Result<Self, Self::Error> {
        CheckedApplicationOperationRecord::try_from(value).map(Box::new)
    }
}

/// Read a closed execution point without serde's internally-tagged scratch map.
#[ix_trace_rs::string_edge]
pub(super) fn point_from_node(
    value: super::TermNode<'_>,
    context: &super::document_de::DecodeContext<'_, '_>,
) -> Option<ExecutionPoint> {
    use crate::identity::ExecutionPointName;
    let kind = value.get("kind")?.as_str()?;
    let field = match kind {
        "initialization" | "handler" => "name",
        "pre" | "post" => "operation",
        _ => return None,
    };
    if !value.exact_members(&["kind", field]) {
        return None;
    }
    let text = value.get(field)?.as_str()?;
    if text.is_empty() || !context.charge_bytes(text.len()) {
        return None;
    }
    let name = ExecutionPointName::new(Box::<str>::from(text)).ok()?;
    Some(match kind {
        "initialization" => ExecutionPoint::Initialization { name },
        "handler" => ExecutionPoint::Handler { name },
        "pre" => ExecutionPoint::Pre { operation: name },
        "post" => ExecutionPoint::Post { operation: name },
        _ => return None,
    })
}

/// The document deserializer offers a typed record with its charged point.
pub(super) const OPERATION_TOKEN: &str = "$filament::ApplicationOperation";
thread_local! {
    static OFFERED_OPERATION: std::cell::RefCell<Option<CheckedApplicationOperation>> = const { std::cell::RefCell::new(None) };
}

/// An operation view was requested without reader admission.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum CheckedOperationViewError {
    /// The operation was decoded directly or read from unauthenticated V1 bytes.
    #[error("operation views are not admitted")]
    NotAdmitted,
}

/// Typed, validated input for a test-only application operation.
#[cfg(feature = "test-support")]
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CheckedApplicationOperationFixture {
    /// Optional operation identity, including intentional absence.
    pub identity: Option<Box<str>>,
    /// Optional closed mode kind and its value.
    pub mode: Option<(OperationModeKind, Box<str>)>,
    /// Ordered definitions with the fixed `integer_division` law role.
    pub law_definitions: Vec<CheckedArtifactRef>,
    /// Optional member declaration key.
    pub member_declaration: Option<CheckedNodeId>,
}

/// A malformed typed test operation input.
#[cfg(feature = "test-support")]
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum CheckedApplicationOperationFixtureError {
    /// A present operation identity was empty.
    #[error("operation identity is empty")]
    EmptyIdentity,
    /// A present mode value was empty.
    #[error("operation mode value is empty")]
    EmptyModeValue,
    /// A law definition had an empty authority.
    #[error("law definition authority is empty")]
    EmptyLawAuthority,
    /// A law definition had an empty identity.
    #[error("law definition identity is empty")]
    EmptyLawIdentity,
    /// The member declaration has an empty package or path, or an ordinal
    /// outside the exact JSON integer range.
    #[error("member declaration node id is invalid")]
    InvalidMemberNodeId,
}

/// The admitted kind and value of an operation's mode.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CheckedOperationModeView<'a> {
    /// The catalogued mode kind.
    pub kind: OperationModeKind,
    /// The admitted mode value.
    pub value: &'a str,
}

/// One selected operation law, in wire order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedOperationLaw {
    /// Closed law role.
    pub role: LawRole,
    /// Selected definition.
    pub definition: CheckedArtifactRef,
}

/// One catalogued cross-operand constraint.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedOperationConstraint {
    /// Closed constraint choice.
    pub kind: OperationConstraintKind,
    /// Operand positions, in catalog order.
    pub operands: Vec<u64>,
    /// Required family or group when the constraint names one.
    pub family: Option<Box<str>>,
}

/// The original declaration key `{package, node}` of the type alias a
/// `type_argument` member's source wrote (FSpec FR-322 "Named type arguments").
/// It is a printing label: every check of the application reads `declaration`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedTypeArgumentAlias {
    /// The identity of the package that declares the alias.
    pub package: Box<str>,
    /// The alias declaration's key, `ix://<package>/<path>`.
    pub node: Box<str>,
}

/// The closed shape of an admitted operation member.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckedOperationMember {
    /// A named field of a declaration.
    Field {
        /// Declaring type node.
        declaration: CheckedNodeId,
        /// Admitted field name.
        name: Box<str>,
        /// Source read form for a model-object projection; absent for record fields.
        read_form: Option<CheckedFieldReadForm>,
        /// Population node, when the read names one.
        population: Option<CheckedNodeId>,
    },
    /// A declared tuple position.
    Position {
        /// Declaring tuple node.
        declaration: CheckedNodeId,
        /// Exact position, including beyond the JSON safe integer range.
        position: StorageBox<CheckedOperationInteger>,
    },
    /// An element type of a collection.
    Element {
        /// Declaring collection node.
        declaration: CheckedNodeId,
    },
    /// A named relationship end.
    RelationshipEnd {
        /// Declaring relationship node.
        declaration: CheckedNodeId,
        /// Named end role.
        name: Box<str>,
        /// Producer supplied destination type node.
        destination_type: CheckedNodeId,
        /// Population node, when the operation links one.
        population: Option<CheckedNodeId>,
    },
    /// A named dispatched operation.
    Operation {
        /// Declaring model node.
        declaration: CheckedNodeId,
        /// Admitted operation name.
        name: Box<str>,
    },
    /// A refinement-local history field.
    History {
        /// Declaring concrete model type node.
        declaration: CheckedNodeId,
        /// History field name.
        name: Box<str>,
    },
    /// An explicit type argument.
    TypeArgument {
        /// Type argument declaration node.
        declaration: CheckedNodeId,
        /// The declaration key of the type alias the source wrote, a printing
        /// label no check reads (FSpec FR-322 "Named type arguments").
        alias: Option<CheckedTypeArgumentAlias>,
    },
    /// An operator selected by a profile.
    ProfileOperator {
        /// Explicit operator, when present in the admitted record.
        operator: Option<Box<str>>,
    },
    /// A state clause.
    StateClause {
        /// Closed clause kind.
        clause: StateClauseKind,
        /// Imported-model membership and authored position, when present.
        imported_operation: Option<CheckedImportedOperationClause>,
    },
    /// An optional temporal interval.
    TemporalInterval {
        /// Interval, or an unbounded interval when absent.
        interval: Option<CheckedOperationInterval>,
    },
    /// A fairness clause.
    Fairness {
        /// Weak or strong fairness.
        fairness_kind: CheckedFairnessKind,
        /// Whole or per participant granularity.
        granularity: CheckedFairnessGranularity,
        /// Exact producer-selected fairness subject.
        target: CheckedFairnessTarget,
    },
    /// A component of a `delivery` step identity (FSpec FR-322 "Delivery
    /// shape"): `message` or `index`.
    StepIdentityComponent {
        /// The component name as written on the wire.
        name: Box<str>,
    },
}

/// A closed fairness subject carrying its admitted structural identity.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CheckedFairnessTarget {
    /// An effective model operation.
    Operation {
        /// Declaring model node.
        declaration: CheckedNodeId,
        /// Original operation name.
        name: Box<str>,
    },
    /// The owning protocol clause.
    ProtocolRoot {
        /// Protocol clause node.
        node: CheckedNodeId,
    },
    /// An attempt control in the owning protocol.
    AttemptNode {
        /// Attempt control node.
        node: CheckedNodeId,
    },
    /// One named branch of a parallel control.
    ParallelBranch {
        /// Exact parallel control node.
        parallel: CheckedNodeId,
        /// Authored branch label.
        branch: Box<str>,
    },
    /// An owning protocol's compensation template.
    CompensationTemplate {
        /// Compensation node.
        node: CheckedNodeId,
    },
    /// A transition of a hybrid model or mode.
    HybridTransition {
        /// Declaring hybrid model or mode.
        declaration: CheckedNodeId,
        /// Original transition name.
        name: Box<str>,
    },
}

impl<'de> Deserialize<'de> for CheckedFairnessTarget {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TargetVisitor;
        impl<'de> serde::de::Visitor<'de> for TargetVisitor {
            type Value = CheckedFairnessTarget;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("one closed typed fairness target")
            }
            #[ix_trace_rs::string_edge]
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                mut map: M,
            ) -> Result<Self::Value, M::Error> {
                use serde::de::Error as _;
                let (mut kind, mut declaration, mut node, mut parallel, mut name, mut branch) = (
                    None::<Box<str>>,
                    None::<CheckedNodeId>,
                    None::<CheckedNodeId>,
                    None::<CheckedNodeId>,
                    None::<Box<str>>,
                    None::<Box<str>>,
                );
                while let Some(key) = map.next_key::<Box<str>>()? {
                    match key.as_ref() {
                        "kind" if kind.is_none() => kind = Some(map.next_value()?),
                        "declaration" if declaration.is_none() => {
                            declaration = Some(map.next_value()?)
                        }
                        "node" if node.is_none() => node = Some(map.next_value()?),
                        "parallel" if parallel.is_none() => parallel = Some(map.next_value()?),
                        "name" if name.is_none() => name = Some(map.next_value()?),
                        "branch" if branch.is_none() => branch = Some(map.next_value()?),
                        _ => {
                            return Err(M::Error::custom(
                                "unknown or duplicate fairness target member",
                            ));
                        }
                    }
                }
                match (kind.as_deref(), declaration, node, parallel, name, branch) {
                    (Some("operation"), Some(declaration), None, None, Some(name), None) => {
                        Ok(CheckedFairnessTarget::Operation { declaration, name })
                    }
                    (
                        Some("hybrid_transition"),
                        Some(declaration),
                        None,
                        None,
                        Some(name),
                        None,
                    ) => Ok(CheckedFairnessTarget::HybridTransition { declaration, name }),
                    (Some("protocol_root"), None, Some(node), None, None, None) => {
                        Ok(CheckedFairnessTarget::ProtocolRoot { node })
                    }
                    (Some("attempt_node"), None, Some(node), None, None, None) => {
                        Ok(CheckedFairnessTarget::AttemptNode { node })
                    }
                    (Some("compensation_template"), None, Some(node), None, None, None) => {
                        Ok(CheckedFairnessTarget::CompensationTemplate { node })
                    }
                    (Some("parallel_branch"), None, None, Some(parallel), None, Some(branch)) => {
                        Ok(CheckedFairnessTarget::ParallelBranch { parallel, branch })
                    }
                    _ => Err(M::Error::custom("invalid fairness target shape")),
                }
            }
        }
        deserializer.deserialize_map(TargetVisitor)
    }
}

impl CheckedFairnessTarget {
    #[ix_trace_rs::string_edge]
    pub(super) fn from_validated_node(
        value: super::TermNode<'_>,
        ids: &CheckedOperationMemberIds,
        cx: &mut super::ReadContext,
    ) -> Result<Option<Self>, crate::checked_package::common::ValidationFailure> {
        use super::TermNode;
        macro_rules! need {
            ($value:expr) => {
                match $value {
                    Some(value) => value,
                    None => return Ok(None),
                }
            };
        }
        let kind = need!(value.get("kind").and_then(TermNode::as_str));
        Ok(Some(match kind {
            "operation" | "hybrid_transition" => {
                let declaration = cx.clone_id(need!(ids.target_declaration.as_ref()))?;
                let name = cx.boxed_str(need!(value.get("name").and_then(TermNode::as_str)))?;
                if kind == "operation" {
                    Self::Operation { declaration, name }
                } else {
                    Self::HybridTransition { declaration, name }
                }
            }
            "protocol_root" => Self::ProtocolRoot {
                node: cx.clone_id(need!(ids.target_node.as_ref()))?,
            },
            "attempt_node" => Self::AttemptNode {
                node: cx.clone_id(need!(ids.target_node.as_ref()))?,
            },
            "compensation_template" => Self::CompensationTemplate {
                node: cx.clone_id(need!(ids.target_node.as_ref()))?,
            },
            "parallel_branch" => Self::ParallelBranch {
                parallel: cx.clone_id(need!(ids.target_parallel.as_ref()))?,
                branch: cx.boxed_str(need!(value.get("branch").and_then(TermNode::as_str)))?,
            },
            _ => return Ok(None),
        }))
    }

    #[cfg(test)]
    #[ix_trace_rs::string_edge]
    #[cfg(test)]
    fn from_validated_value(value: &Value) -> Option<Self> {
        let kind = value.get("kind")?.as_str()?;
        let declaration = || structural_member_id_value(value.get("declaration")?);
        let node = || structural_member_id_value(value.get("node")?);
        let name = || Some(Box::<str>::from(value.get("name")?.as_str()?));
        Some(match kind {
            "operation" => Self::Operation {
                declaration: declaration()?,
                name: name()?,
            },
            "hybrid_transition" => Self::HybridTransition {
                declaration: declaration()?,
                name: name()?,
            },
            "protocol_root" => Self::ProtocolRoot { node: node()? },
            "attempt_node" => Self::AttemptNode { node: node()? },
            "compensation_template" => Self::CompensationTemplate { node: node()? },
            "parallel_branch" => Self::ParallelBranch {
                parallel: structural_member_id_value(value.get("parallel")?)?,
                branch: value.get("branch")?.as_str()?.into(),
            },
            _ => return None,
        })
    }

    /// The member name that holds `node_mut` in the target's wire form.
    fn slot_name(&self) -> &'static str {
        match self {
            Self::Operation { .. } | Self::HybridTransition { .. } => "declaration",
            Self::ProtocolRoot { .. }
            | Self::AttemptNode { .. }
            | Self::CompensationTemplate { .. } => "node",
            Self::ParallelBranch { .. } => "parallel",
        }
    }

    pub(super) fn node_mut(&mut self) -> &mut CheckedNodeId {
        match self {
            Self::Operation { declaration, .. } | Self::HybridTransition { declaration, .. } => {
                declaration
            }
            Self::ProtocolRoot { node }
            | Self::AttemptNode { node }
            | Self::CompensationTemplate { node } => node,
            Self::ParallelBranch { parallel, .. } => parallel,
        }
    }
}

/// Source syntax retained for a model-object field read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedFieldReadForm {
    /// A direct source field read, such as `view.total`.
    Bare,
    /// A source field read with explicit dereference, such as `deref(view).total`.
    ExplicitDeref,
}

impl CheckedFieldReadForm {
    #[ix_trace_rs::string_edge]
    pub(super) fn from_wire(value: &str) -> Option<Self> {
        match value {
            "bare" => Some(Self::Bare),
            "explicit_deref" => Some(Self::ExplicitDeref),
            _ => None,
        }
    }
}

/// A closed temporal interval shape.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum CheckedOperationInterval {
    /// Integer positions, including an unbounded upper end.
    Integer {
        /// Inclusive lower position.
        #[serde(deserialize_with = "decode_decimal_integer")]
        lower: StorageBox<CheckedOperationInteger>,
        /// Inclusive upper position, or no upper limit.
        #[serde(deserialize_with = "decode_optional_decimal_integer")]
        upper: Option<StorageBox<CheckedOperationInteger>>,
    },
    /// Time magnitudes with explicit open or closed ends.
    Timed {
        /// Lower time magnitude.
        lower: CheckedOperationRational,
        /// Upper time magnitude, when bounded.
        upper: Option<CheckedOperationRational>,
        /// Lower endpoint inclusion.
        lower_end: CheckedIntervalEnd,
        /// Upper endpoint inclusion.
        upper_end: CheckedIntervalEnd,
    },
}

/// An exact nonnegative rational interval bound.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedOperationRational {
    /// Decimal numerator.
    #[serde(deserialize_with = "decode_decimal_integer")]
    pub numerator: StorageBox<CheckedOperationInteger>,
    /// Decimal denominator.
    #[serde(deserialize_with = "decode_decimal_integer")]
    pub denominator: StorageBox<CheckedOperationInteger>,
}

/// A checked operation's integer together with its bounded canonical spelling.
/// The spelling is retained at admission so serialization needs no new
/// arbitrary-precision arithmetic or execution context.
#[derive(Debug)]
pub struct CheckedOperationInteger {
    value: Integer,
    decimal: DecimalText,
}

impl CheckedOperationInteger {
    /// Admit an integer for the operation wire under the original caller's bounds.
    pub fn new(value: Integer, bounds: &Bounds, storage: &StorageBudget) -> Result<Self, Stop> {
        let decimal = value.to_decimal_text(bounds, storage)?;
        Ok(Self { value, decimal })
    }

    /// Exact native value.
    pub fn value(&self) -> &Integer {
        &self.value
    }

    /// Borrow the original canonical decimal spelling.
    pub fn as_str(&self) -> &str {
        self.decimal.as_str()
    }
}

impl std::ops::Deref for CheckedOperationInteger {
    type Target = Integer;

    fn deref(&self) -> &Integer {
        &self.value
    }
}

impl PartialEq for CheckedOperationInteger {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl Eq for CheckedOperationInteger {}

impl std::fmt::Display for CheckedOperationInteger {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Whether an interval includes its endpoint.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckedIntervalEnd {
    /// Includes the endpoint.
    Closed,
    /// Excludes the endpoint.
    Open,
}

/// The strength of a fairness clause.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckedFairnessKind {
    /// Weak fairness.
    Weak,
    /// Strong fairness.
    Strong,
}

/// Whether fairness applies to the whole or each participant.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckedFairnessGranularity {
    /// Whole transition.
    Whole,
    /// Each participant.
    Each,
}

/// A leaf's selected mode.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedOperationMode {
    /// Closed mode kind.
    pub kind: OperationModeKind,
    /// Catalogued mode value.
    pub value: Box<str>,
}

/// One structural leaf, in the checked operation's order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedOperationLeaf {
    /// Structural path segments.
    pub path: Vec<Box<str>>,
    /// Selected laws in order.
    pub laws: Vec<CheckedOperationLaw>,
    /// Mode selected for this leaf.
    pub mode: Option<CheckedOperationMode>,
}

/// Complete owned admission data retained behind the borrowed read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct CheckedOperationRecord {
    pub(super) identity: Box<str>,
    pub(super) mode: Option<CheckedOperationMode>,
    pub(super) laws: Vec<CheckedOperationLaw>,
    pub(super) member: Option<CheckedOperationMember>,
    pub(super) constraints: Vec<CheckedOperationConstraint>,
    pub(super) leaves: Vec<CheckedOperationLeaf>,
}

/// One borrowed read of a reader-admitted operation and its catalog rules.
#[derive(Clone, Copy, Debug)]
pub struct CheckedOperationRead<'a> {
    /// Catalogued identity.
    pub identity: &'a str,
    /// Admitted mode, when present.
    pub mode: Option<CheckedOperationModeView<'a>>,
    /// Ordered selected laws.
    pub laws: &'a [CheckedOperationLaw],
    /// Closed typed member.
    pub member: Option<&'a CheckedOperationMember>,
    /// State-clause execution point, when the member carries one.
    pub execution_point: Option<&'a ExecutionPoint>,
    /// Catalogued constraints in order.
    pub constraints: &'a [CheckedOperationConstraint],
    /// Ordered structural leaves.
    pub leaves: &'a [CheckedOperationLeaf],
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct CheckedOperationViews {
    pub(super) record: Option<Box<CheckedOperationRecord>>,
    pub(super) state_clause_kind: Option<StateClauseKind>,
    pub(super) projection_field: Option<(CheckedNodeId, Box<str>)>,
    pub(super) member_declaration: Option<CheckedNodeId>,
    pub(super) mode: Option<(OperationModeKind, Box<str>)>,
    pub(super) law_definitions: Vec<CheckedArtifactRef>,
}

impl CheckedOperationViews {
    fn replace_node_id(&mut self, old: &CheckedNodeId, new: &CheckedNodeId) {
        if let Some(record) = &mut self.record {
            if let Some(member) = &mut record.member {
                member.replace_node_id(old, new);
            }
        }
        if let Some((declaration, _)) = &mut self.projection_field {
            if declaration == old {
                *declaration = new.clone();
            }
        }
        if let Some(declaration) = &mut self.member_declaration {
            if declaration == old {
                *declaration = new.clone();
            }
        }
    }
}

impl CheckedOperationMember {
    pub(super) fn map_node_ids(
        &mut self,
        mut map: impl FnMut(&CheckedNodeId) -> Option<CheckedNodeId>,
    ) -> Option<()> {
        let mut replace = |id: &mut CheckedNodeId| {
            *id = map(id)?;
            Some(())
        };
        match self {
            Self::Field {
                declaration,
                population,
                ..
            } => {
                replace(declaration)?;
                if let Some(population) = population {
                    replace(population)?;
                }
            }
            Self::Position { declaration, .. }
            | Self::Element { declaration }
            | Self::Operation { declaration, .. }
            | Self::History { declaration, .. }
            | Self::TypeArgument { declaration, .. } => replace(declaration)?,
            Self::Fairness { target, .. } => replace(target.node_mut())?,
            Self::RelationshipEnd {
                declaration,
                destination_type,
                population,
                ..
            } => {
                replace(declaration)?;
                replace(destination_type)?;
                if let Some(population) = population {
                    replace(population)?;
                }
            }
            Self::ProfileOperator { .. }
            | Self::StateClause { .. }
            | Self::StepIdentityComponent { .. }
            | Self::TemporalInterval { .. } => {}
        }
        Some(())
    }

    #[implements("FR-038-AC-644", "FR-322-AC-482")]
    #[implements("FSpec-FR-341-AC-21")]
    pub(super) fn from_validated_node(
        value: super::TermNode<'_>,
        ids: &CheckedOperationMemberIds,
        cx: &mut super::ReadContext,
    ) -> Result<Option<Self>, crate::checked_package::common::ValidationFailure> {
        use super::TermNode;
        use crate::checked_package::common::ValidationFailure;
        macro_rules! need {
            ($value:expr) => {
                match $value {
                    Some(value) => value,
                    None => return Ok(None),
                }
            };
        }
        fn integer(
            value: TermNode<'_>,
            cx: &mut super::ReadContext,
        ) -> Result<Option<StorageBox<CheckedOperationInteger>>, ValidationFailure> {
            let text = match value.node_ref().node() {
                filament_canonical::Node::String(text) => text,
                filament_canonical::Node::Number(number) => number.text(),
                _ => return Ok(None),
            };
            let Some(value) = cx.exact_integer(text)? else {
                return Ok(None);
            };
            let value =
                CheckedOperationInteger::new(value, &cx.execution.bounds, &cx.execution.storage)
                    .map_err(ValidationFailure::Stopped)?;
            StorageBox::admitted(value, &cx.execution.bounds, &cx.execution.storage)
                .map(Some)
                .map_err(ValidationFailure::Stopped)
        }
        fn rational(
            value: TermNode<'_>,
            cx: &mut super::ReadContext,
        ) -> Result<Option<CheckedOperationRational>, ValidationFailure> {
            let numerator = need!(integer(need!(value.get("numerator")), cx)?);
            let denominator = need!(integer(need!(value.get("denominator")), cx)?);
            Ok(Some(CheckedOperationRational {
                numerator,
                denominator,
            }))
        }
        fn interval(
            value: TermNode<'_>,
            cx: &mut super::ReadContext,
        ) -> Result<Option<CheckedOperationInterval>, ValidationFailure> {
            let lower = need!(value.get("lower"));
            let upper = need!(value.get("upper"));
            if value.exact_members(&["lower", "upper"]) {
                return Ok(Some(CheckedOperationInterval::Integer {
                    lower: need!(integer(lower, cx)?),
                    upper: if upper.is_null() {
                        None
                    } else {
                        Some(need!(integer(upper, cx)?))
                    },
                }));
            }
            if !value.exact_members(&["lower", "upper", "lower_end", "upper_end"]) {
                return Ok(None);
            }
            let end = |value: Option<TermNode<'_>>| match value.and_then(TermNode::as_str) {
                Some("open") => Some(CheckedIntervalEnd::Open),
                Some("closed") => Some(CheckedIntervalEnd::Closed),
                _ => None,
            };
            Ok(Some(CheckedOperationInterval::Timed {
                lower: need!(rational(lower, cx)?),
                upper: if upper.is_null() {
                    None
                } else {
                    Some(need!(rational(upper, cx)?))
                },
                lower_end: need!(end(value.get("lower_end"))),
                upper_end: need!(end(value.get("upper_end"))),
            }))
        }
        let kind = need!(value
            .get("kind")
            .and_then(TermNode::as_str)
            .and_then(OperationMemberKind::from_wire));
        let declaration = ids.declaration.as_ref();
        let name = value.get("name").and_then(TermNode::as_str);
        Ok(Some(match kind {
            OperationMemberKind::Field => Self::Field {
                declaration: cx.clone_id(need!(declaration))?,
                name: cx.boxed_str(need!(name))?,
                read_form: match value.get("read_form") {
                    Some(value) => Some(need!(value
                        .as_str()
                        .and_then(CheckedFieldReadForm::from_wire))),
                    None => None,
                },
                population: if value.get("population").is_some() {
                    Some(cx.clone_id(need!(ids.population.as_ref()))?)
                } else {
                    None
                },
            },
            OperationMemberKind::Position => Self::Position {
                declaration: cx.clone_id(need!(declaration))?,
                position: need!(integer(need!(value.get("position")), cx)?),
            },
            OperationMemberKind::Element => Self::Element {
                declaration: cx.clone_id(need!(declaration))?,
            },
            OperationMemberKind::RelationshipEnd => Self::RelationshipEnd {
                declaration: cx.clone_id(need!(declaration))?,
                name: cx.boxed_str(need!(name))?,
                destination_type: cx.clone_id(need!(ids.destination_type.as_ref()))?,
                population: if value.get("population").is_some() {
                    Some(cx.clone_id(need!(ids.population.as_ref()))?)
                } else {
                    None
                },
            },
            OperationMemberKind::Operation => Self::Operation {
                declaration: cx.clone_id(need!(declaration))?,
                name: cx.boxed_str(need!(name))?,
            },
            OperationMemberKind::History => Self::History {
                declaration: cx.clone_id(need!(declaration))?,
                name: cx.boxed_str(need!(name))?,
            },
            OperationMemberKind::TypeArgument => Self::TypeArgument {
                declaration: cx.clone_id(need!(declaration))?,
                alias: match value.get("alias") {
                    Some(alias) => Some(CheckedTypeArgumentAlias {
                        package: cx
                            .boxed_str(need!(alias.get("package").and_then(TermNode::as_str)))?,
                        node: cx.boxed_str(need!(alias.get("node").and_then(TermNode::as_str)))?,
                    }),
                    None => None,
                },
            },
            OperationMemberKind::ProfileOperator => Self::ProfileOperator {
                operator: value
                    .get("operator")
                    .and_then(TermNode::as_str)
                    .map(|text| cx.boxed_str(text))
                    .transpose()?,
            },
            OperationMemberKind::StateClause => Self::StateClause {
                clause: need!(value
                    .get("clause")
                    .and_then(TermNode::as_str)
                    .and_then(StateClauseKind::from_wire)),
                imported_operation: match value.get("imported_operation") {
                    Some(imported) => Some(CheckedImportedOperationClause {
                        position: need!(imported.get("position").and_then(TermNode::as_u64)),
                    }),
                    None => None,
                },
            },
            OperationMemberKind::TemporalInterval => Self::TemporalInterval {
                interval: {
                    let value = need!(value.get("interval"));
                    if value.is_null() {
                        None
                    } else {
                        Some(need!(interval(value, cx)?))
                    }
                },
            },
            OperationMemberKind::Fairness => Self::Fairness {
                fairness_kind: match value.get("fairness_kind").and_then(TermNode::as_str) {
                    Some("weak") => CheckedFairnessKind::Weak,
                    Some("strong") => CheckedFairnessKind::Strong,
                    _ => return Ok(None),
                },
                granularity: match value.get("granularity").and_then(TermNode::as_str) {
                    Some("whole") => CheckedFairnessGranularity::Whole,
                    Some("each") => CheckedFairnessGranularity::Each,
                    _ => return Ok(None),
                },
                target: need!(CheckedFairnessTarget::from_validated_node(
                    need!(value.get("target")),
                    ids,
                    cx
                )?),
            },
            OperationMemberKind::StepIdentityComponent => Self::StepIdentityComponent {
                name: cx.boxed_str(need!(name))?,
            },
        }))
    }

    #[cfg(test)]
    #[cfg(test)]
    #[implements("FSpec-FR-341-AC-21")]
    pub(super) fn from_validated_value(value: &Value) -> Option<Self> {
        let kind = OperationMemberKind::from_wire(value.get("kind")?.as_str()?)?;
        let declaration = || structural_member_id_value(value.get("declaration")?);
        let name = || Some(Box::<str>::from(value.get("name")?.as_str()?));
        let node = |key| structural_member_id_value(value.get(key)?);
        Some(match kind {
            OperationMemberKind::Field => Self::Field {
                declaration: declaration()?,
                name: name()?,
                read_form: match value.get("read_form") {
                    Some(value) => Some(CheckedFieldReadForm::from_wire(value.as_str()?)?),
                    None => None,
                },
                population: match value.get("population") {
                    Some(_) => Some(node("population")?),
                    None => None,
                },
            },
            OperationMemberKind::Position => {
                let position = value.get("position")?;
                let text = match position {
                    Value::Number(number) => number.to_string(),
                    Value::String(text) => text.clone(),
                    _ => return None,
                };
                Self::Position {
                    declaration: declaration()?,
                    position: decode_standalone_integer(&text).ok()?,
                }
            }
            OperationMemberKind::Element => Self::Element {
                declaration: declaration()?,
            },
            OperationMemberKind::RelationshipEnd => Self::RelationshipEnd {
                declaration: declaration()?,
                name: name()?,
                destination_type: node("destination_type")?,
                population: match value.get("population") {
                    Some(_) => Some(node("population")?),
                    None => None,
                },
            },
            OperationMemberKind::Operation => Self::Operation {
                declaration: declaration()?,
                name: name()?,
            },
            OperationMemberKind::History => Self::History {
                declaration: declaration()?,
                name: name()?,
            },
            OperationMemberKind::TypeArgument => Self::TypeArgument {
                declaration: declaration()?,
                alias: match value.get("alias") {
                    Some(alias) => Some(CheckedTypeArgumentAlias {
                        package: alias.get("package")?.as_str()?.into(),
                        node: alias.get("node")?.as_str()?.into(),
                    }),
                    None => None,
                },
            },
            OperationMemberKind::ProfileOperator => Self::ProfileOperator {
                operator: value
                    .get("operator")
                    .and_then(Value::as_str)
                    .map(Into::into),
            },
            OperationMemberKind::StateClause => Self::StateClause {
                clause: StateClauseKind::from_wire(value.get("clause")?.as_str()?)?,
                imported_operation: value
                    .get("imported_operation")
                    .map(|value| serde_json::from_value(value.clone()))
                    .transpose()
                    .ok()?,
            },
            OperationMemberKind::TemporalInterval => Self::TemporalInterval {
                interval: match value.get("interval")? {
                    Value::Null => None,
                    interval => Some(serde_json::from_value(interval.clone()).ok()?),
                },
            },
            OperationMemberKind::Fairness => Self::Fairness {
                fairness_kind: serde_json::from_value(value.get("fairness_kind")?.clone()).ok()?,
                granularity: serde_json::from_value(value.get("granularity")?.clone()).ok()?,
                target: CheckedFairnessTarget::from_validated_value(value.get("target")?)?,
            },
            OperationMemberKind::StepIdentityComponent => Self::StepIdentityComponent {
                name: value.get("name")?.as_str()?.into(),
            },
        })
    }

    fn replace_node_id(&mut self, old: &CheckedNodeId, new: &CheckedNodeId) {
        let replace = |id: &mut CheckedNodeId| {
            if id == old {
                *id = new.clone();
            }
        };
        match self {
            Self::Field {
                declaration,
                population,
                ..
            } => {
                replace(declaration);
                if let Some(population) = population {
                    replace(population);
                }
            }
            Self::Position { declaration, .. }
            | Self::Element { declaration }
            | Self::Operation { declaration, .. }
            | Self::History { declaration, .. }
            | Self::TypeArgument { declaration, .. } => replace(declaration),
            Self::Fairness { target, .. } => replace(target.node_mut()),
            Self::RelationshipEnd {
                declaration,
                destination_type,
                population,
                ..
            } => {
                replace(declaration);
                replace(destination_type);
                if let Some(population) = population {
                    replace(population);
                }
            }
            Self::ProfileOperator { .. }
            | Self::StateClause { .. }
            | Self::StepIdentityComponent { .. }
            | Self::TemporalInterval { .. } => {}
        }
    }
}

// Direct serde decoding uses the finite local read defaults. The admitted
// package reader instead calls from_validated_node with its caller context.
fn decode_standalone_integer(
    text: &str,
) -> Result<StorageBox<CheckedOperationInteger>, filament_exact::Stop> {
    let execution = super::native_join_budget::JoinExecution::for_reader(
        super::CheckedPackageReadLimits::bounded(),
    );
    let value = Integer::parse_canonical(text, &execution.bounds, &execution.storage)?;
    let value = CheckedOperationInteger::new(value, &execution.bounds, &execution.storage)?;
    StorageBox::admitted(value, &execution.bounds, &execution.storage)
}

fn decode_decimal_integer<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<StorageBox<CheckedOperationInteger>, D::Error> {
    let text = Box::<str>::deserialize(deserializer)?;
    decode_standalone_integer(&text)
        .map_err(|_| serde::de::Error::custom("expected a canonical decimal integer"))
}

fn decode_optional_decimal_integer<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<StorageBox<CheckedOperationInteger>>, D::Error> {
    let text = Option::<Box<str>>::deserialize(deserializer)?;
    text.map(|text| {
        decode_standalone_integer(&text)
            .map_err(|_| serde::de::Error::custom("expected a canonical decimal integer"))
    })
    .transpose()
}

impl CheckedApplicationOperation {
    fn visit_json_payloads(
        &mut self,
        budget: &mut ReadContext<'_>,
        visit: &mut PayloadVisit<'_>,
    ) -> Result<(), ValidationFailure> {
        self.record.visit_json_payloads(budget, visit)
    }

    /// Construct the catalogued state-clause operation without a JSON payload.
    pub fn state_clause(clause: StateClauseKind, execution_point: Option<ExecutionPoint>) -> Self {
        #[derive(Serialize)]
        struct Member<'a> {
            kind: &'static str,
            clause: StateClauseKind,
            #[serde(skip_serializing_if = "Option::is_none")]
            execution_point: Option<&'a ExecutionPoint>,
        }
        let member = CheckedJson::from_serializable(&Member {
            kind: "state_clause",
            clause,
            execution_point: execution_point.as_ref(),
        })
        .expect("closed state-clause member");
        Self {
            record: Box::new(CheckedApplicationOperationRecord {
                identity: Some("filament.op.state.clause".into()),
                laws: Vec::new(),
                mode: None,
                member: Some(member),
                leaves: Vec::new(),
                member_ids: CheckedOperationMemberIds::default(),
                malformed: None,
            }),
            execution_point,
            views: Some(CheckedOperationViews {
                state_clause_kind: Some(clause),
                ..CheckedOperationViews::default()
            }),
            #[cfg(feature = "test-support")]
            test_fixture: false,
        }
    }

    /// Construct a test operation without admitting a package or accepting a JSON view.
    #[cfg(feature = "test-support")]
    #[ix_trace_rs::string_edge]
    pub fn from_test_fixture(
        fixture: CheckedApplicationOperationFixture,
    ) -> Result<Self, CheckedApplicationOperationFixtureError> {
        use CheckedApplicationOperationFixtureError as FixtureError;

        if fixture.identity.as_deref() == Some("") {
            return Err(FixtureError::EmptyIdentity);
        }
        if fixture
            .mode
            .as_ref()
            .is_some_and(|(_, value)| value.is_empty())
        {
            return Err(FixtureError::EmptyModeValue);
        }
        for definition in &fixture.law_definitions {
            if definition.authority.is_empty() {
                return Err(FixtureError::EmptyLawAuthority);
            }
            if definition.identity.is_empty() {
                return Err(FixtureError::EmptyLawIdentity);
            }
        }
        if fixture
            .member_declaration
            .as_ref()
            .is_some_and(|key| !key.is_well_formed())
        {
            return Err(FixtureError::InvalidMemberNodeId);
        }

        #[derive(Serialize)]
        struct Member<'a> {
            kind: &'static str,
            declaration: &'a CheckedNodeId,
        }
        let member = fixture.member_declaration.as_ref().map(|declaration| {
            CheckedJson::from_serializable(&Member {
                kind: "type_argument",
                declaration,
            })
            .expect("validated fixture member")
        });
        let laws = fixture
            .law_definitions
            .iter()
            .map(|definition| CheckedOperationLawWire {
                role: "integer_division".into(),
                definition: definition.clone(),
            })
            .collect();

        Ok(Self {
            record: Box::new(CheckedApplicationOperationRecord {
                identity: fixture.identity,
                laws,
                mode: fixture
                    .mode
                    .as_ref()
                    .map(|(kind, value)| CheckedOperationModeWire {
                        kind: kind.as_wire().into(),
                        value: value.clone(),
                    }),
                member,
                leaves: Vec::new(),
                member_ids: CheckedOperationMemberIds::default(),
                malformed: None,
            }),
            execution_point: None,
            views: Some(CheckedOperationViews {
                member_declaration: fixture.member_declaration,
                mode: fixture.mode,
                law_definitions: fixture.law_definitions,
                ..CheckedOperationViews::default()
            }),
            test_fixture: true,
        })
    }

    /// Whether this value came from the feature-gated fixture constructor.
    #[cfg(feature = "test-support")]
    pub fn is_test_fixture(&self) -> bool {
        self.test_fixture
    }

    /// The retained point of a state-clause application, if present.
    pub fn execution_point(&self) -> Option<&ExecutionPoint> {
        self.execution_point.as_ref()
    }

    /// The catalogued identity of this application operation.
    pub fn identity(&self) -> Option<&str> {
        self.record.identity.as_deref().or_else(|| {
            super::TermNode::of(self.record.malformed.as_ref()?)
                .get("identity")?
                .as_str()
        })
    }

    /// The admitted state-clause kind, or `None` for another member shape.
    /// Returns `NotAdmitted` when validated views were not installed.
    pub fn state_clause_kind(&self) -> Result<Option<StateClauseKind>, CheckedOperationViewError> {
        Ok(self.admitted_views()?.state_clause_kind)
    }

    /// The admitted imported-operation membership, or `None` for an ordinary clause.
    /// Returns `NotAdmitted` when operation admission has not installed its views.
    #[implements("FSpec-FR-341-AC-21")]
    pub fn imported_operation_clause(
        &self,
    ) -> Result<Option<CheckedImportedOperationClause>, CheckedOperationViewError> {
        Ok(match self.read()?.member {
            Some(CheckedOperationMember::StateClause {
                imported_operation, ..
            }) => *imported_operation,
            _ => None,
        })
    }

    /// The admitted field declaration and name, or `None` for another member shape.
    /// Returns `NotAdmitted` when validated views were not installed.
    pub fn projection_field(
        &self,
    ) -> Result<Option<(&CheckedNodeId, &str)>, CheckedOperationViewError> {
        Ok(self
            .admitted_views()?
            .projection_field
            .as_ref()
            .map(|(declaration, name)| (declaration, name.as_ref())))
    }

    /// The admitted member declaration, when the member carries one.
    /// Returns `NotAdmitted` when validated views were not installed.
    pub fn member_declaration(&self) -> Result<Option<&CheckedNodeId>, CheckedOperationViewError> {
        Ok(self.admitted_views()?.member_declaration.as_ref())
    }

    /// The admitted operation mode kind and value, when present.
    /// Returns `NotAdmitted` when validated views were not installed.
    pub fn mode(&self) -> Result<Option<CheckedOperationModeView<'_>>, CheckedOperationViewError> {
        Ok(self
            .admitted_views()?
            .mode
            .as_ref()
            .map(|(kind, value)| CheckedOperationModeView { kind: *kind, value }))
    }

    /// The admitted law definitions in operation order.
    /// Returns `NotAdmitted` when validated views were not installed.
    pub fn law_definitions(&self) -> Result<&[CheckedArtifactRef], CheckedOperationViewError> {
        Ok(&self.admitted_views()?.law_definitions)
    }

    /// Borrow the complete reader-admitted operation and catalog decisions.
    /// Direct decoding and test fixtures return `NotAdmitted`.
    pub fn read(&self) -> Result<CheckedOperationRead<'_>, CheckedOperationViewError> {
        let record = self
            .admitted_views()?
            .record
            .as_ref()
            .ok_or(CheckedOperationViewError::NotAdmitted)?;
        Ok(CheckedOperationRead {
            identity: &record.identity,
            mode: record.mode.as_ref().map(|mode| CheckedOperationModeView {
                kind: mode.kind,
                value: &mode.value,
            }),
            laws: &record.laws,
            member: record.member.as_ref(),
            execution_point: self.execution_point.as_ref(),
            constraints: &record.constraints,
            leaves: &record.leaves,
        })
    }

    pub(super) fn admitted_views(
        &self,
    ) -> Result<&CheckedOperationViews, CheckedOperationViewError> {
        self.views
            .as_ref()
            .ok_or(CheckedOperationViewError::NotAdmitted)
    }

    pub(super) fn install_admitted_views(&mut self, views: CheckedOperationViews) {
        self.views = Some(views);
    }

    pub(super) fn record(&self) -> &CheckedApplicationOperationRecord {
        &self.record
    }

    /// The unadmitted member, borrowed from the retained document.
    pub(super) fn member_node(&self) -> Option<super::TermNode<'_>> {
        self.record.member.as_ref().map(super::TermNode::of)
    }

    /// One member spelling, without allocation or semantic admission.
    pub(super) fn member_text(&self, field: &str) -> Option<&str> {
        self.member_node()?.get(field)?.as_str()
    }

    pub(super) fn member_kind(&self) -> Option<OperationMemberKind> {
        OperationMemberKind::from_wire(self.member_text("kind")?)
    }

    pub(super) fn member_operator(&self) -> Option<&str> {
        self.member_text("operator")
    }
    pub(super) fn member_name(&self) -> Option<&str> {
        self.member_text("name")
    }

    pub(super) fn member_key(&self, field: &str) -> Option<&CheckedNodeId> {
        self.record.member_id(field)
    }

    #[cfg(test)]
    pub(super) fn record_mut(&mut self) -> OperationRecordEdit<'_> {
        let value = serde_json::to_value(&self.record).expect("typed fixture record serializes");
        OperationRecordEdit {
            operation: self,
            value,
        }
    }

    #[ix_trace_rs::string_edge]
    pub(super) fn fairness_target_syntax(
        &self,
        cx: &mut super::ReadContext,
    ) -> Result<Option<CheckedFairnessTarget>, crate::checked_package::common::ValidationFailure>
    {
        let Some(member) = self.member_node() else {
            return Ok(None);
        };
        if !super::temporal::member_is_well_formed_node(
            OperationMemberKind::Fairness,
            member,
            &self.record.member_ids,
        ) {
            return Ok(None);
        }
        let Some(target) = member.get("target") else {
            return Ok(None);
        };
        CheckedFairnessTarget::from_validated_node(target, &self.record.member_ids, cx)
    }

    #[ix_trace_rs::string_edge]
    pub(super) fn hybrid_target_for_join(
        &self,
        cx: &mut super::ReadContext,
    ) -> Result<Option<CheckedFairnessTarget>, crate::checked_package::common::ValidationFailure>
    {
        let Some(target) = self.member_node().and_then(|member| member.get("target")) else {
            return Ok(None);
        };
        if target.get("kind").and_then(super::TermNode::as_str) != Some("hybrid_transition") {
            return Ok(None);
        }
        let Some(declaration) = self.record.member_ids.target_declaration.as_ref() else {
            return Ok(None);
        };
        Ok(Some(CheckedFairnessTarget::HybridTransition {
            declaration: cx.clone_id(declaration)?,
            name: cx.boxed_str(
                target
                    .get("name")
                    .and_then(super::TermNode::as_str)
                    .unwrap_or_default(),
            )?,
        }))
    }

    pub(super) fn from_typed_record(
        record: CheckedApplicationOperationRecord,
        execution_point: Option<ExecutionPoint>,
    ) -> Self {
        Self {
            record: Box::new(record),
            execution_point,
            views: None,
            #[cfg(feature = "test-support")]
            test_fixture: false,
        }
    }

    pub(super) fn offer(operation: Self) {
        OFFERED_OPERATION.with(|offered| *offered.borrow_mut() = Some(operation));
    }

    fn outside_read_raw(raw: CheckedJson) -> Result<Self, super::document_de::Error> {
        let record = if CheckedApplicationOperationRecord::wire_shape(super::TermNode::of(&raw)) {
            let bounds = crate::checked_package::common::permissive_bounds();
            let storage = filament_exact::StorageBudget::new(
                filament_exact::StorageClass::Workspace,
                u64::MAX,
            );
            let mut budget = super::ReadContext::bounded(&bounds, &storage);
            let context = super::document_de::DecodeContext::new(raw.document(), &mut budget);
            CheckedApplicationOperationRecord::deserialize(
                context.value_by_id(raw.node().id()).expect("retained node"),
            )?
        } else {
            CheckedApplicationOperationRecord::malformed(raw)
        };
        Ok(Self::outside_read(record))
    }

    fn outside_read(mut record: CheckedApplicationOperationRecord) -> Self {
        let execution_point = if let Some(member) = record.member.clone() {
            let bounds = crate::checked_package::common::permissive_bounds();
            let storage = filament_exact::StorageBudget::new(
                filament_exact::StorageClass::Workspace,
                u64::MAX,
            );
            let mut budget = super::ReadContext::bounded(&bounds, &storage);
            let context = super::document_de::DecodeContext::new(member.document(), &mut budget);
            record
                .decode_member_ids(&context)
                .expect("unlimited member-ID decode cannot be denied");
            if record.identity.as_deref() == Some("filament.op.state.clause") {
                super::TermNode::of(&member)
                    .get("execution_point")
                    .and_then(|point| point_from_node(point, &context))
            } else {
                None
            }
        } else {
            None
        };
        Self::from_typed_record(record, execution_point)
    }
}

#[cfg(test)]
pub(super) struct OperationRecordEdit<'a> {
    operation: &'a mut CheckedApplicationOperation,
    value: Value,
}
#[cfg(test)]
impl std::ops::Deref for OperationRecordEdit<'_> {
    type Target = Value;
    fn deref(&self) -> &Value {
        &self.value
    }
}
#[cfg(test)]
impl std::ops::DerefMut for OperationRecordEdit<'_> {
    fn deref_mut(&mut self) -> &mut Value {
        &mut self.value
    }
}
#[cfg(test)]
impl Drop for OperationRecordEdit<'_> {
    fn drop(&mut self) {
        self.operation.record = self
            .value
            .take()
            .try_into()
            .expect("edited fixture retains operation record shape");
    }
}

impl Serialize for CheckedApplicationOperation {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.record.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for CheckedApplicationOperation {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OperationVisitor;
        impl<'de> serde::de::Visitor<'de> for OperationVisitor {
            type Value = CheckedApplicationOperation;
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("an application operation record")
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                OFFERED_OPERATION
                    .with(|offered| offered.borrow_mut().take())
                    .ok_or_else(|| E::custom("missing decoded operation record"))
            }
            fn visit_newtype_struct<D: Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> Result<Self::Value, D::Error> {
                let raw = CheckedJson::deserialize(deserializer)?;
                CheckedApplicationOperation::outside_read_raw(raw).map_err(serde::de::Error::custom)
            }
        }
        deserializer.deserialize_newtype_struct(OPERATION_TOKEN, OperationVisitor)
    }
}

impl Encode for CheckedApplicationOperation {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        self.record.encode_into(writer)
    }
}

/// An admitted operation anchor body with three expression bindings and an
/// optional bare point binding. The point itself is not an expression term.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedOperationAnchorBody {
    /// Context, operation and frame bindings, in wire order.
    pub members: [CheckedTerm; 3],
    /// The optional closed fourth binding's bare value.
    pub execution_point: Option<ExecutionPoint>,
}

impl Serialize for CheckedOperationAnchorBody {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        struct Members<'a>(&'a CheckedOperationAnchorBody);
        impl Serialize for Members<'_> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                #[derive(Serialize)]
                struct PointBinding<'a> {
                    term: &'static str,
                    name: &'static str,
                    value: &'a ExecutionPoint,
                }
                let mut sequence = serializer.serialize_seq(Some(
                    self.0.members.len() + usize::from(self.0.execution_point.is_some()),
                ))?;
                for member in &self.0.members {
                    sequence.serialize_element(member)?;
                }
                if let Some(point) = &self.0.execution_point {
                    sequence.serialize_element(&PointBinding {
                        term: "binding",
                        name: "execution_point",
                        value: point,
                    })?;
                }
                sequence.end()
            }
        }
        let mut object = serializer.serialize_map(Some(2))?;
        object.serialize_entry("term", "aggregate")?;
        object.serialize_entry("members", &Members(self))?;
        object.end()
    }
}

/// An admitted binding name with the closed contextual names decoded once.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedBindingName {
    raw: Box<str>,
    kind: super::TermBindingName,
}

/// The contextual meaning of an admitted binding name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedBindingNameKind<'a> {
    /// The `parameters` binding.
    Parameters,
    /// The `body` binding.
    Body,
    /// The `optional` binding.
    Optional,
    /// The `clause` binding.
    Clause,
    /// Any other name, retained verbatim.
    Other(&'a str),
}

impl CheckedBindingName {
    pub(super) fn internal_kind(&self) -> super::TermBindingName {
        self.kind
    }

    /// Read the contextual name without losing an unrecognized exact name.
    pub fn kind(&self) -> CheckedBindingNameKind<'_> {
        match self.kind {
            super::TermBindingName::Parameters => CheckedBindingNameKind::Parameters,
            super::TermBindingName::Body => CheckedBindingNameKind::Body,
            super::TermBindingName::Optional => CheckedBindingNameKind::Optional,
            super::TermBindingName::Clause => CheckedBindingNameKind::Clause,
            super::TermBindingName::Name
            | super::TermBindingName::Level
            | super::TermBindingName::PointAnchor
            | super::TermBindingName::Other => CheckedBindingNameKind::Other(&self.raw),
        }
    }
}

impl From<Box<str>> for CheckedBindingName {
    fn from(raw: Box<str>) -> Self {
        let kind = super::TermBindingName::from_wire(&raw);
        Self { raw, kind }
    }
}

impl From<&str> for CheckedBindingName {
    fn from(raw: &str) -> Self {
        Box::<str>::from(raw).into()
    }
}

impl From<String> for CheckedBindingName {
    fn from(raw: String) -> Self {
        raw.into_boxed_str().into()
    }
}

impl AsRef<str> for CheckedBindingName {
    fn as_ref(&self) -> &str {
        &self.raw
    }
}

impl std::fmt::Display for CheckedBindingName {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.raw.fmt(formatter)
    }
}

impl std::ops::Deref for CheckedBindingName {
    type Target = str;
    fn deref(&self) -> &str {
        &self.raw
    }
}

impl Serialize for CheckedBindingName {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.raw.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for CheckedBindingName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Box::<str>::deserialize(deserializer).map(Self::from)
    }
}

/// A literal's decoded value. Exact numbers are retained without floating point conversion.
#[implements("FR-038-AC-668", "FSpec-FR-091-AC-56")]
#[derive(Debug, Eq, PartialEq)]
pub enum CheckedLiteralValue<'a> {
    /// Boolean value.
    Boolean(bool),
    /// Arbitrary precision signed integer.
    Integer(Integer),
    /// Reduced rational or quantity magnitude.
    Rational {
        numerator: Integer,
        denominator: Integer,
    },
    /// Decimal coefficient and the exact written scale.
    Decimal { coefficient: Integer, scale: usize },
    /// IEEE binary32 bits, including signed zero and NaN payloads.
    Float32Bits(u32),
    /// IEEE binary64 bits, including signed zero and NaN payloads.
    Float64Bits(u64),
    /// Text value.
    Text(&'a str),
    /// Native string value.
    String(&'a str),
    /// Byte sequence decoded from the canonical lowercase hexadecimal wire text.
    Bytes(CheckedLiteralBytes),
    /// Canonical JCS text for one JSON value.
    JsonObject(&'a str),
    /// Canonical UUID spelling.
    Uuid(&'a str),
    /// Signed nanoseconds from the POSIX epoch.
    Timestamp(i128),
    /// Exact enumeration value.
    Enum(&'a str),
    /// Absent option value.
    None,
    /// Canonical target identity for a typed object reference literal.
    Reference(&'a str),
}

/// A borrowed read of one literal's type, kind, and decoded value.
#[derive(Debug, Eq, PartialEq)]
pub struct CheckedLiteralRead<'a> {
    /// The literal's declared type node.
    pub type_id: &'a CheckedNodeId,
    /// The admitted literal kind.
    pub kind: LiteralKind,
    /// The decoded value.
    pub value: CheckedLiteralValue<'a>,
}

/// One compact literal row in a model-correspondence body.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedModelCorrespondenceMember {
    /// Index into the body's `literal_types` table.
    pub type_ref: u32,
    /// Scalar literal payload, whose kind is determined by the referenced type.
    pub value: CheckedJson,
}

/// A borrowed compact model-correspondence member for streaming canonical
/// encoding. The value is encoded directly through [`Encode`], without
/// materializing an owned JSON value.
#[derive(Clone, Copy, Debug)]
pub struct CheckedCompactModelCorrespondenceMember<'a, V: ?Sized> {
    /// Index into the body's `literal_types` table.
    pub type_ref: u32,
    /// Scalar literal payload to encode as one canonical JSON value.
    pub value: &'a V,
}

impl<V: Encode + ?Sized> Encode for CheckedCompactModelCorrespondenceMember<'_, V> {
    #[implements("FSpec-FR-322-AC-553")]
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        writer.name("type_ref")?;
        writer.serialize(&self.type_ref)?;
        writer.name("value")?;
        self.value.encode_into(writer)?;
        writer.end_object()
    }
}

impl Encode for CheckedModelCorrespondenceMember {
    #[implements("FSpec-FR-322-AC-553")]
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        CheckedCompactModelCorrespondenceMember {
            type_ref: self.type_ref,
            value: &self.value,
        }
        .encode_into(writer)
    }
}

mod reference_targets;
pub use reference_targets::{CheckedReferenceTraversalError, CheckedReferenceTraversalErrorCode};

mod literal_read;
pub(super) use literal_read::decode as decode_literal;
pub use literal_read::CheckedLiteralBytes;

/// Storage retained by a standalone checked term copied by a bounded reader.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct CheckedTermStorage(Option<Arc<filament_exact::StorageLease>>);

impl CheckedTermStorage {
    pub(super) fn retain(lease: filament_exact::StorageLease) -> Self {
        Self(Some(Arc::new(lease)))
    }
}

impl std::fmt::Debug for CheckedTermStorage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("CheckedTermStorage")
            .field(&self.0.as_ref().map(|storage| storage.bytes()))
            .finish()
    }
}

impl PartialEq for CheckedTermStorage {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for CheckedTermStorage {}

/// A body term in an admitted checked-package V2 node.
///
/// Destruction releases nested terms iteratively. To extract an owned field,
/// match a mutable reference and use `std::mem::take` or `std::mem::replace`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "term", rename_all = "snake_case", deny_unknown_fields)]
pub enum CheckedTerm {
    /// A typed scalar literal.
    Literal {
        /// The scalar type node.
        #[serde(rename = "type")]
        type_id: CheckedNodeId,
        /// The closed literal kind.
        value_kind: LiteralKind,
        /// The literal payload; its shape depends on `value_kind`.
        value: CheckedJson,
    },
    /// A reference to another graph node.
    Reference {
        /// The referenced node.
        target: CheckedNodeId,
    },
    /// An operation application at a node body root.
    Application {
        /// The closed operator class.
        operator: ApplicationOperator,
        /// The catalogued operation's closed wire record.
        operation: CheckedApplicationOperation,
        /// The declared result type node.
        result_type: CheckedNodeId,
        /// Typed argument terms in source order.
        arguments: Vec<CheckedTerm>,
        /// Exact governing temporal selection of a compensate or await body.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        temporal_profile: Option<CheckedArtifactRef>,
    },
    /// An ordered aggregate.
    Aggregate {
        /// Typed members in source order.
        members: Vec<CheckedTerm>,
        /// The source-chosen profile of a hyperproperty or probabilistic claim,
        /// carried only by its root body aggregate.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        temporal_profile: Option<CheckedArtifactRef>,
    },
    /// A named aggregate member.
    Binding {
        /// The member name.
        name: CheckedBindingName,
        /// The binder's `value`/`parameter` node: carried by the binding
        /// term of a `filament.op.control.let` application (FR-322 "The
        /// binder link"), never by any other binding.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        binder: Option<CheckedNodeId>,
        /// The member value.
        value: Box<CheckedTerm>,
    },
    /// A reference to a selected dependency package node.
    DependencyReference {
        /// Dependency package identity.
        package: Box<str>,
        /// The dependency's node key.
        node: CheckedNodeId,
    },
    /// The closed state frame body.
    Frame {
        /// Write grants.
        modifies: Vec<CheckedFrameModification>,
        /// Created nodes.
        creates: Vec<CheckedNodeId>,
        /// Deleted nodes.
        deletes: Vec<CheckedNodeId>,
        /// Scoped deletion grants.
        deletes_scoped: Vec<CheckedScopedDeletion>,
        /// Live reservation for a frame term copied by a bounded read.
        #[serde(skip)]
        #[doc(hidden)]
        storage: CheckedTermStorage,
    },
    /// The closed abstraction relation body.
    AbstractionRelation {
        /// Object mappings.
        objects: Vec<CheckedAbstractionObject>,
        /// Population mappings.
        populations: Vec<CheckedAbstractionPopulation>,
        /// Frame mappings.
        frames: Vec<CheckedAbstractionFrame>,
        /// Relationship extent mappings. Empty for packages written before
        /// this optional checked-package/v2 member was introduced.
        #[serde(
            default,
            skip_serializing_if = "Vec::is_empty",
            deserialize_with = "super::document_de::exact_vec"
        )]
        relationships: Vec<CheckedAbstractionRelationship>,
    },
    /// The closed model correspondence body with a shared literal type table.
    ModelCorrespondence {
        /// Distinct target types in canonical encoded-NodeRef order.
        #[serde(deserialize_with = "super::document_de::exact_vec")]
        literal_types: Vec<CheckedNodeId>,
        /// Values refer to the table by `type_ref`.
        #[serde(deserialize_with = "super::document_de::exact_vec")]
        members: Vec<CheckedModelCorrespondenceMember>,
    },
    /// The step identity read carrier body (FR-828).
    #[serde(rename = "step-read")]
    StepRead {
        /// The step identity read.
        field: StepIdentityField,
        /// The protocol control node whose steps carry the identity.
        target: CheckedNodeId,
    },
    /// An intrinsic step identity type body (FR-828).
    #[serde(rename = "step-identity-type")]
    StepIdentityType {
        /// Which identity type the node stands for.
        kind: StepIdentityKind,
    },
    /// The closed implementation guarantee body (FSpec FR-490).
    ImplementationGuarantee {
        /// The temporal clause node.
        clause: CheckedNodeId,
        /// The abstraction relation node.
        relation: CheckedNodeId,
        /// The Rust path of the initial-state function.
        initial: Vec<Box<str>>,
        /// No-divergence premises.
        progress: Vec<CheckedGuaranteeProgress>,
        /// Environment premises.
        environment: Vec<CheckedEnvironmentEntry>,
    },
    /// The closed component composition body (FSpec FR-491).
    ComponentComposition {
        /// The composition rule spelling.
        rule: Box<str>,
        /// The exact selected composition profile, or null when none is selected.
        composition_profile: Option<CheckedArtifactRef>,
        /// The component subjects.
        components: Vec<CheckedCompositionComponent>,
        /// The component guarantees.
        guarantees: Vec<CheckedComponentClause>,
        /// Safety premises.
        relies: Vec<CheckedCompositionPremise>,
        /// Liveness premises.
        liveness_dependencies: Vec<CheckedCompositionPremise>,
        /// Supplied scheduling constraints.
        supplies: Vec<CheckedFairnessSupply>,
        /// Environment premises.
        environment: Vec<CheckedEnvironmentEntry>,
    },
    /// A closed model or protocol refinement declaration.
    Refinement {
        /// The declared identifier the source writes (FR-322-AC-200).
        name: Box<str>,
        /// Abstract model declaration.
        #[serde(rename = "abstract")]
        abstract_key: Box<RefinementKey>,
        /// Selected infinite-trace profile.
        profile: CheckedArtifactRef,
        /// Population mappings.
        populations: Vec<RefinementPopulation>,
        /// Object mappings.
        objects: Vec<RefinementObject>,
        /// Step mappings.
        steps: Vec<RefinementStep>,
        /// History fields.
        histories: Vec<RefinementHistory>,
        /// Concrete fairness assumptions.
        assume: Vec<RefinementAssume>,
        /// Abstract fairness guarantees.
        ensure: Vec<RefinementEnsure>,
        /// Abstract protocol clause, when selected.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        protocol: Option<Box<RefinementKey>>,
        /// Nonempty alias-free internal list, when supplied.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        abstract_internal: Option<Vec<Box<str>>>,
        /// Identity-bound checked classes of the selected subjects.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class_catalog: Option<super::refinement::RefinementClassCatalog>,
    },
    /// The closed extension declaration body.
    ExtensionForm {
        /// Selected definition.
        definition: CheckedArtifactRef,
        /// Definition-owned node kind.
        node_kind: Box<str>,
        /// Ordered clause bindings.
        clauses: Vec<CheckedTerm>,
    },
    /// Closed source-authored enum, dimension, unit or equivalence body.
    #[serde(untagged, skip_deserializing)]
    NominalBody(Box<super::identity::NominalBody>),
    /// A dedicated operation anchor body; its bare point is not a term.
    #[serde(untagged, skip_deserializing)]
    OperationAnchorBody(Box<CheckedOperationAnchorBody>),
}

mod release;

#[cfg(test)]
mod drop_tests;

enum NodeMapWork<'a> {
    Term(&'a mut CheckedTerm),
    Id(&'a mut CheckedNodeId),
    Operation(&'a mut CheckedApplicationOperation),
    Nominal(&'a mut super::identity::NominalBody),
}

fn push_refinement_key<'a>(work: &mut Vec<NodeMapWork<'a>>, key: &'a mut RefinementKey) {
    match key {
        RefinementKey::Local(node) => work.push(NodeMapWork::Id(node)),
        RefinementKey::External(external) => work.push(NodeMapWork::Id(&mut external.node)),
    }
}

// Operation records retain their authored JSON, including structural IDs whose
// path operands are whole node IDs. The wire decoder intentionally accepts only
// flat IDs, so decode these retained member slots without recursive descent.
fn structural_member_id(value: super::TermNode<'_>) -> Option<CheckedNodeId> {
    enum Task<'a> {
        Node(super::TermNode<'a>),
        Segment(super::TermNode<'a>),
        Finish {
            package: &'a str,
            ordinal: u64,
            len: usize,
        },
    }

    let mut pending = vec![Task::Node(value)];
    let mut segments = Vec::new();
    let mut root = None;
    while let Some(task) = pending.pop() {
        match task {
            Task::Node(value) => {
                if !value.exact_members(&["package", "path", "ordinal"]) {
                    return None;
                }
                let package = value.get("package")?.as_str()?;
                let path = value.get("path")?.items()?;
                let ordinal = value.get("ordinal")?.as_u64()?;
                if package.is_empty() || ordinal > 9_007_199_254_740_991 {
                    return None;
                }
                let path: Vec<_> = path.collect();
                if path.is_empty() {
                    return None;
                }
                pending.push(Task::Finish {
                    package,
                    ordinal,
                    len: path.len(),
                });
                for segment in path.iter().rev() {
                    pending.push(Task::Segment(*segment));
                }
            }
            Task::Segment(segment) if segment.as_str().is_some() => {
                segments.push(CheckedNodePathSegment::Name(segment.as_str()?.into()));
            }
            Task::Segment(segment) if segment.exact_members(&["node"]) => {
                let index = segment.get("node")?.as_u64()?;
                if index > 9_007_199_254_740_991 {
                    return None;
                }
                segments.push(CheckedNodePathSegment::Index(index));
            }
            Task::Segment(segment) if segment.exact_members(&["operand"]) => {
                let slot = segment.get("operand")?.as_u64()?;
                if slot > 9_007_199_254_740_991 {
                    return None;
                }
                segments.push(CheckedNodePathSegment::Operand(slot));
            }
            Task::Segment(value) if value.exact_members(&["package", "path", "ordinal"]) => {
                pending.push(Task::Node(value));
            }
            Task::Segment(_) => return None,
            Task::Finish {
                package,
                ordinal,
                len,
            } => {
                let path = segments.split_off(segments.len().checked_sub(len)?);
                let node = CheckedNodeId {
                    package: package.into(),
                    path,
                    ordinal,
                };
                if pending.is_empty() {
                    root = Some(node);
                } else {
                    segments.push(CheckedNodePathSegment::Node(std::sync::Arc::new(node)));
                }
            }
        }
    }
    root
}

#[cfg(test)]
fn structural_member_id_value(value: &Value) -> Option<CheckedNodeId> {
    let checked = CheckedJson::from_serializable(value).ok()?;
    structural_member_id(super::TermNode::of(&checked))
}

struct RemapNode<'a> {
    node: super::TermNode<'a>,
    remapped: &'a [(CheckedNodeId, CheckedNodeId)],
}

impl Serialize for RemapNode<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if let Some(id) = structural_member_id(self.node) {
            if let Some((_, replacement)) = self.remapped.iter().find(|(old, _)| *old == id) {
                return replacement.serialize(serializer);
            }
        }
        match self.node.node_ref().node() {
            filament_canonical::Node::Null => serializer.serialize_unit(),
            filament_canonical::Node::Bool(value) => serializer.serialize_bool(value),
            filament_canonical::Node::Number(number) => {
                if let Ok(value) = number.text().parse::<i64>() {
                    serializer.serialize_i64(value)
                } else if let Ok(value) = number.text().parse::<u64>() {
                    serializer.serialize_u64(value)
                } else {
                    serializer.serialize_f64(number.value())
                }
            }
            filament_canonical::Node::String(value) => serializer.serialize_str(value),
            filament_canonical::Node::Array(_) => {
                let items = self.node.items().expect("array node has items");
                let mut sequence = serializer.serialize_seq(None)?;
                for node in items {
                    sequence.serialize_element(&Self {
                        node,
                        remapped: self.remapped,
                    })?;
                }
                sequence.end()
            }
            filament_canonical::Node::Object(_) => {
                let members = self.node.members().expect("object node has members");
                let mut map = serializer.serialize_map(None)?;
                for (name, node) in members {
                    map.serialize_entry(
                        name,
                        &Self {
                            node,
                            remapped: self.remapped,
                        },
                    )?;
                }
                map.end()
            }
        }
    }
}

#[ix_trace_rs::string_edge]
fn map_operation_ids(
    operation: &mut CheckedApplicationOperation,
    map: &mut impl FnMut(&CheckedNodeId) -> Option<CheckedNodeId>,
) {
    let Some(member_handle) = operation.record.member.clone() else {
        return;
    };
    let root = MemberProjection {
        node: member_handle.node(),
        ids: &operation.record.member_ids,
        scope: MemberScope::Root,
        remapped: None,
    };
    let mut remapped_ids = Vec::new();
    let mut pending = vec![(root, None)];
    while let Some((node, typed_id)) = pending.pop() {
        if let Some(id) = typed_id {
            if let Some(replacement) = map(id) {
                remapped_ids.push((node.node.id(), replacement));
            }
            continue;
        }
        if let Some(id) = structural_member_id(super::TermNode::from_ref(node.node)) {
            if let Some(replacement) = map(&id) {
                remapped_ids.push((node.node.id(), replacement));
                continue;
            }
        }
        match node.node.node() {
            // The stack pops last-in first, so push children reversed to
            // call `map` in document order.
            filament_canonical::Node::Array(items) => {
                let start = pending.len();
                pending.extend(items.map(|item| (node.child("", item), None)));
                pending[start..].reverse();
            }
            filament_canonical::Node::Object(members) => {
                let start = pending.len();
                pending
                    .extend(members.map(|(name, value)| (node.child(name, value), node.id(name))));
                pending[start..].reverse();
            }
            _ => {}
        }
    }
    operation.record.member = Some(
        CheckedJson::from_serializable(&MemberProjection {
            remapped: Some(&remapped_ids),
            ..root
        })
        .expect("remapped member remains canonical"),
    );

    if let Some(member) = operation.record.member.clone() {
        let bounds = crate::checked_package::common::permissive_bounds();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        let mut budget = super::ReadContext::bounded(&bounds, &storage);
        let context = super::document_de::DecodeContext::new(member.document(), &mut budget);
        operation
            .record
            .decode_member_ids(&context)
            .expect("unlimited member-ID decode cannot be denied");
    }
    let Some(views) = &mut operation.views else {
        return;
    };
    // Apply the simultaneous map once per original field. Sequential old/new
    // substitution can otherwise remap a destination again when IDs permute.
    // Each view slot takes the replacement recorded for its own document slot,
    // not the first one recorded for an equal old ID.
    let slot_new = |path: &[&str]| -> Option<&CheckedNodeId> {
        let mut node = member_handle.node();
        for step in path {
            let filament_canonical::Node::Object(mut members) = node.node() else {
                return None;
            };
            node = members.find(|(name, _)| name == step)?.1;
        }
        let slot = node.id();
        remapped_ids
            .iter()
            .find(|(old, _)| *old == slot)
            .map(|(_, new)| new)
    };
    let replace = |id: &mut CheckedNodeId, path: &[&str]| {
        if let Some(new) = slot_new(path) {
            *id = new.clone();
        }
    };
    if let Some(member) = views
        .record
        .as_mut()
        .and_then(|record| record.member.as_mut())
    {
        match member {
            CheckedOperationMember::Field { declaration, .. }
            | CheckedOperationMember::Position { declaration, .. }
            | CheckedOperationMember::Element { declaration }
            | CheckedOperationMember::Operation { declaration, .. }
            | CheckedOperationMember::TypeArgument { declaration, .. }
            | CheckedOperationMember::History { declaration, .. } => {
                replace(declaration, &["declaration"])
            }
            CheckedOperationMember::Fairness { target, .. } => {
                let slot = target.slot_name();
                replace(target.node_mut(), &["target", slot])
            }
            CheckedOperationMember::RelationshipEnd {
                declaration,
                destination_type,
                population,
                ..
            } => {
                replace(declaration, &["declaration"]);
                replace(destination_type, &["destination_type"]);
                if let Some(population) = population {
                    replace(population, &["population"]);
                }
            }
            CheckedOperationMember::ProfileOperator { .. }
            | CheckedOperationMember::StateClause { .. }
            | CheckedOperationMember::StepIdentityComponent { .. }
            | CheckedOperationMember::TemporalInterval { .. } => {}
        }
    }
    if let Some((declaration, _)) = &mut views.projection_field {
        replace(declaration, &["declaration"]);
    }
    if let Some(declaration) = &mut views.member_declaration {
        // A fairness member's declaring identity is its target's.
        if let Some(new) =
            slot_new(&["target", "declaration"]).or_else(|| slot_new(&["declaration"]))
        {
            *declaration = new.clone();
        }
    }
}

/// Borrowed, one-level decoding for early family wire checks. Children are
/// checked in their original order, with their own refusal pointers, before
/// the complete admitted tree is constructed.
#[cfg(test)]
pub(in crate::checked_package) enum CheckedTermView<'a> {
    Application { arguments: &'a [Value] },
    Aggregate { members: &'a [Value] },
    Binding { _value: &'a Value },
    Reference,
    Literal,
}

/// An edge exposed by the bounded selected ordinary-term visitor.
#[allow(dead_code)] // The complete selected closure reader will use this visitor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SelectedTermEdge<'a> {
    Reference,
    Type,
    OperationMember,
    Dependency(&'a str),
    Unsupported,
}

/// One step of a borrowed ordinary-term walk.
#[allow(dead_code)] // The complete selected closure reader will use this visitor.
pub(super) enum SelectedTermVisit<'a> {
    Term,
    Edge(SelectedTermEdge<'a>, &'a CheckedNodeId),
}

impl CheckedTerm {
    /// Visits every JSON payload handle the terms retain, in one fixed order.
    /// The one worklist is charged at `site` before each growth.
    pub(super) fn visit_json_payloads(
        terms: &mut [Self],
        budget: &mut ReadContext<'_>,
        site: read_charge::Site,
        visit: &mut PayloadVisit<'_>,
    ) -> Result<(), ValidationFailure> {
        let mut pending: super::stage_storage::ScratchVec<&mut Self> =
            super::stage_storage::ScratchVec::default();
        for root in terms {
            read_charge::push_on(budget, site, &mut pending, root)?;
            while let Some(term) = pending.pop() {
                match term {
                    Self::Literal { value, .. } => visit(budget, value)?,
                    Self::Application {
                        operation,
                        arguments,
                        ..
                    } => {
                        operation.visit_json_payloads(budget, visit)?;
                        read_charge::reserve_on(budget, site, &mut pending, arguments.len())?;
                        pending.extend(arguments);
                    }
                    Self::Aggregate { members, .. } => {
                        read_charge::reserve_on(budget, site, &mut pending, members.len())?;
                        pending.extend(members);
                    }
                    Self::Binding { value, .. } => {
                        read_charge::push_on(budget, site, &mut pending, value)?;
                    }
                    Self::ExtensionForm { clauses, .. } => {
                        read_charge::reserve_on(budget, site, &mut pending, clauses.len())?;
                        pending.extend(clauses);
                    }
                    Self::ModelCorrespondence { members, .. } => {
                        for member in members {
                            visit(budget, &mut member.value)?;
                        }
                    }
                    Self::Reference { .. }
                    | Self::StepRead { .. }
                    | Self::StepIdentityType { .. }
                    | Self::DependencyReference { .. }
                    | Self::Frame { .. }
                    | Self::AbstractionRelation { .. }
                    | Self::ImplementationGuarantee { .. }
                    | Self::ComponentComposition { .. }
                    | Self::Refinement { .. }
                    | Self::NominalBody(_)
                    | Self::OperationAnchorBody(_) => {}
                }
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(in crate::checked_package) fn view(value: &Value) -> Option<CheckedTermView<'_>> {
        Self::view_from_wire(crate::checked_package::common::WireTerm::decode(value))
    }

    #[cfg(test)]
    pub(in crate::checked_package) fn view_from_wire(
        wire: crate::checked_package::common::WireTerm<'_>,
    ) -> Option<CheckedTermView<'_>> {
        use crate::checked_package::common::{exact_members, TermField, TermTag};
        let object = wire.object()?;
        match wire.tag() {
            TermTag::Known(BodyTerm::Application)
                if exact_members(
                    object,
                    &["term", "operator", "operation", "result_type", "arguments"],
                ) && wire.operator().is_some() =>
            {
                Some(CheckedTermView::Application {
                    arguments: wire.array(TermField::Arguments)?,
                })
            }
            TermTag::Known(BodyTerm::Aggregate) if exact_members(object, &["term", "members"]) => {
                Some(CheckedTermView::Aggregate {
                    members: wire.array(TermField::Members)?,
                })
            }
            TermTag::Known(BodyTerm::Binding)
                if (exact_members(object, &["term", "name", "value"])
                    || exact_members(object, &["term", "name", "value", "binder"]))
                    && wire
                        .field(TermField::Name)
                        .and_then(Value::as_str)
                        .is_some() =>
            {
                Some(CheckedTermView::Binding {
                    _value: wire.field(TermField::Value)?,
                })
            }
            TermTag::Known(BodyTerm::Reference) if exact_members(object, &["term", "target"]) => {
                Some(CheckedTermView::Reference)
            }
            TermTag::Known(BodyTerm::Literal)
                if exact_members(object, &["term", "type", "value_kind", "value"])
                    && wire.literal_kind().is_some() =>
            {
                Some(CheckedTermView::Literal)
            }
            _ => None,
        }
    }
}

/// Why a validated wire body could not become its retained typed term.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::checked_package) enum TermConversionCause {
    MissingTerm,
    UnknownTerm,
    MissingMember {
        member: &'static str,
    },
    MalformedMember {
        member: &'static str,
        category: Category,
    },
}

impl CheckedTerm {
    /// Inspect ordinary typed-term IDs without recursing through nested terms.
    /// Specialized bodies are reported instead of silently losing their IDs.
    #[cfg(test)]
    pub(super) fn visit_selected_edges<'a, E>(
        &'a self,
        at: &'a CheckedNodeId,
        visit: impl FnMut(SelectedTermVisit<'a>) -> Result<(), E>,
    ) -> Result<(), E> {
        reference_targets::selected(self, at, visit)
    }

    pub(super) fn visit_selected_edges_bounded<'a, E: From<Stop>>(
        &'a self,
        at: &'a CheckedNodeId,
        bounds: &Bounds,
        storage: &StorageBudget,
        visit: impl FnMut(SelectedTermVisit<'a>) -> Result<(), E>,
    ) -> Result<(), E> {
        reference_targets::selected_bounded(self, at, bounds, storage, visit)
    }

    /// Return nested reference targets in term order, excluding type IDs and
    /// other node identities.
    pub fn reference_targets(&self) -> Vec<&CheckedNodeId> {
        let mut targets = Vec::new();
        self.visit_reference_targets(&mut |target| targets.push(target));
        targets
    }

    #[implements("FR-038-AC-667")]
    pub(super) fn visit_reference_targets<'a>(
        &'a self,
        visitor: &mut impl FnMut(&'a CheckedNodeId),
    ) {
        reference_targets::legacy(self, visitor);
    }

    /// Visits borrowed references with each worklist allocation bounded by the
    /// strict reader before growth, stopping at the original caller's denial.
    #[implements("FR-038-AC-511", "FR-038-AC-667", "FR-358-AC-13")]
    pub(super) fn visit_reference_targets_in<'a, 'b>(
        &'a self,
        cx: &mut super::ReadContext<'b>,
        visitor: impl FnMut(
            &'a CheckedNodeId,
            &mut super::ReadContext<'b>,
        ) -> Result<(), crate::checked_package::common::ValidationFailure>,
    ) -> Result<(), crate::checked_package::common::ValidationFailure> {
        reference_targets::read_owned(self, cx, visitor)
    }

    /// Substitute an exact node identity in this term's typed fields and
    /// closed operation payloads without changing ordinary strings.
    pub fn replace_node_id(&mut self, old: &CheckedNodeId, new: &CheckedNodeId) {
        fn replace(id: &mut CheckedNodeId, old: &CheckedNodeId, new: &CheckedNodeId) {
            if id == old {
                *id = new.clone();
            }
        }
        match self {
            // A literal's payload is a scalar and holds no node id.
            Self::Literal { type_id, .. } => replace(type_id, old, new),
            Self::Reference { target } | Self::StepRead { target, .. } => replace(target, old, new),
            Self::StepIdentityType { .. } => {}
            Self::Application {
                operation,
                result_type,
                arguments,
                ..
            } => {
                let record = CheckedJson::from_serializable(&operation.record)
                    .expect("typed operation serializes");
                let root = super::TermNode::of(&record);
                let mut ids = Vec::new();
                let mut pending = vec![root];
                while let Some(node) = pending.pop() {
                    if structural_member_id(node).as_ref() == Some(old) {
                        ids.push((old.clone(), new.clone()));
                        continue;
                    }
                    if let Some(items) = node.items() {
                        pending.extend(items);
                    } else if let Some(members) = node.members() {
                        pending.extend(members.map(|(_, value)| value));
                    }
                }
                let remapped = CheckedJson::from_serializable(&RemapNode {
                    node: root,
                    remapped: &ids,
                })
                .expect("remapped operation is valid");
                operation.record = CheckedApplicationOperation::outside_read_raw(remapped)
                    .expect("remapped operation shape")
                    .record;
                if let Some(views) = &mut operation.views {
                    views.replace_node_id(old, new);
                }
                replace(result_type, old, new);
                for argument in arguments {
                    argument.replace_node_id(old, new);
                }
            }
            Self::Aggregate { members, .. } => {
                for member in members {
                    member.replace_node_id(old, new);
                }
            }
            Self::OperationAnchorBody(body) => {
                for member in &mut body.members {
                    member.replace_node_id(old, new);
                }
            }
            Self::NominalBody(body) => body.replace_node_id(old, new),
            Self::Binding { binder, value, .. } => {
                if let Some(binder) = binder {
                    replace(binder, old, new);
                }
                value.replace_node_id(old, new);
            }
            Self::DependencyReference { node, .. } => replace(node, old, new),
            Self::Frame {
                modifies,
                creates,
                deletes,
                ..
            } => {
                for modification in modifies {
                    match modification {
                        CheckedFrameModification::Relationship { declaration }
                        | CheckedFrameModification::Field { declaration, .. } => {
                            replace(declaration, old, new)
                        }
                    }
                }
                for id in creates.iter_mut().chain(deletes) {
                    replace(id, old, new);
                }
            }
            Self::AbstractionRelation {
                objects,
                populations,
                frames,
                relationships,
            } => {
                for object in objects {
                    for field in &mut object.fields {
                        map_value_view_ids(&mut field.view, &mut |id| {
                            (id == old).then(|| new.clone())
                        });
                    }
                    replace(&mut object.type_id, old, new);
                }
                for population in populations {
                    replace(&mut population.population, old, new);
                }
                for frame in frames {
                    for parameter in &mut frame.parameters {
                        map_value_view_ids(&mut parameter.view, &mut |id| {
                            (id == old).then(|| new.clone())
                        });
                    }
                    if let Some(view) = &mut frame.result_view {
                        map_value_view_ids(view, &mut |id| (id == old).then(|| new.clone()));
                    }
                    replace(&mut frame.context, old, new);
                }
                for relationship in relationships {
                    replace(&mut relationship.relationship, old, new);
                }
            }
            Self::ModelCorrespondence { literal_types, .. } => {
                for type_id in literal_types {
                    replace(type_id, old, new);
                }
            }
            Self::ImplementationGuarantee { .. } | Self::ComponentComposition { .. } => {
                super::guarantee_terms::replace_node_ids(self, old, new);
            }
            Self::ExtensionForm { clauses, .. } => {
                for clause in clauses {
                    clause.replace_node_id(old, new);
                }
            }
            Self::Refinement { .. } => {
                super::refinement::replace_node_ids(self, old, new);
            }
        }
    }

    /// Rewrite each logical typed node identity slot once, in term preorder.
    ///
    /// The walk uses an explicit stack so term nesting does not consume the
    /// call stack. Replacements are applied only at their original slots and
    /// are not passed through the callback again.
    pub fn map_node_ids(&mut self, mut map: impl FnMut(&CheckedNodeId) -> Option<CheckedNodeId>) {
        let mut work = vec![NodeMapWork::Term(self)];
        while let Some(item) = work.pop() {
            match item {
                NodeMapWork::Id(id) => {
                    if let Some(replacement) = map(id) {
                        *id = replacement;
                    }
                }
                NodeMapWork::Operation(operation) => map_operation_ids(operation, &mut map),
                NodeMapWork::Nominal(body) => body.map_node_ids(&mut map),
                NodeMapWork::Term(term) => match term {
                    Self::Literal { type_id, .. } => work.push(NodeMapWork::Id(type_id)),
                    Self::Reference { target } | Self::StepRead { target, .. } => {
                        work.push(NodeMapWork::Id(target))
                    }
                    Self::StepIdentityType { .. } => {}
                    Self::Application {
                        operation,
                        result_type,
                        arguments,
                        ..
                    } => {
                        work.extend(arguments.iter_mut().rev().map(NodeMapWork::Term));
                        work.push(NodeMapWork::Id(result_type));
                        work.push(NodeMapWork::Operation(operation));
                    }
                    Self::Aggregate { members, .. } => {
                        work.extend(members.iter_mut().rev().map(NodeMapWork::Term));
                    }
                    Self::Binding { binder, value, .. } => {
                        work.push(NodeMapWork::Term(value));
                        if let Some(binder) = binder {
                            work.push(NodeMapWork::Id(binder));
                        }
                    }
                    Self::DependencyReference { node, .. } => work.push(NodeMapWork::Id(node)),
                    Self::Frame {
                        modifies,
                        creates,
                        deletes,
                        ..
                    } => {
                        work.extend(deletes.iter_mut().rev().map(NodeMapWork::Id));
                        work.extend(creates.iter_mut().rev().map(NodeMapWork::Id));
                        for modification in modifies.iter_mut().rev() {
                            let declaration = match modification {
                                CheckedFrameModification::Relationship { declaration }
                                | CheckedFrameModification::Field { declaration, .. } => {
                                    declaration
                                }
                            };
                            work.push(NodeMapWork::Id(declaration));
                        }
                    }
                    Self::ImplementationGuarantee { .. } | Self::ComponentComposition { .. } => {
                        for id in super::guarantee_terms::ids_mut(term).into_iter().rev() {
                            work.push(NodeMapWork::Id(id));
                        }
                    }
                    Self::AbstractionRelation {
                        objects,
                        populations,
                        frames,
                        relationships,
                    } => {
                        for frame in frames.iter_mut().rev() {
                            if let Some(view) = &mut frame.result_view {
                                map_value_view_ids(view, &mut map);
                            }
                            for parameter in frame.parameters.iter_mut().rev() {
                                map_value_view_ids(&mut parameter.view, &mut map);
                            }
                            work.push(NodeMapWork::Id(&mut frame.context));
                        }
                        for population in populations.iter_mut().rev() {
                            work.push(NodeMapWork::Id(&mut population.population));
                        }
                        for object in objects.iter_mut().rev() {
                            for field in object.fields.iter_mut().rev() {
                                map_value_view_ids(&mut field.view, &mut map);
                            }
                            work.push(NodeMapWork::Id(&mut object.type_id));
                        }
                        for relationship in relationships.iter_mut().rev() {
                            work.push(NodeMapWork::Id(&mut relationship.relationship));
                        }
                    }
                    Self::ModelCorrespondence { literal_types, .. } => {
                        work.extend(literal_types.iter_mut().rev().map(NodeMapWork::Id));
                    }
                    Self::ExtensionForm { clauses, .. } => {
                        work.extend(clauses.iter_mut().rev().map(NodeMapWork::Term));
                    }
                    Self::OperationAnchorBody(body) => {
                        work.extend(body.members.iter_mut().rev().map(NodeMapWork::Term));
                    }
                    Self::NominalBody(body) => work.push(NodeMapWork::Nominal(body)),
                    Self::Refinement {
                        abstract_key,
                        populations,
                        objects,
                        steps,
                        histories,
                        assume,
                        ensure,
                        protocol,
                        class_catalog,
                        ..
                    } => {
                        if let Some(catalog) = class_catalog {
                            for entry in catalog.r#abstract.iter_mut().rev() {
                                if let super::refinement::RefinementAbstractClass::Declared {
                                    node,
                                    binder_types,
                                    ..
                                } = entry
                                {
                                    for binder in binder_types.iter_mut().rev() {
                                        push_refinement_key(&mut work, binder);
                                    }
                                    push_refinement_key(&mut work, node);
                                }
                            }
                            for entry in catalog.concrete.iter_mut().rev() {
                                if let super::refinement::RefinementConcreteClass::Declared {
                                    node,
                                    binder_types,
                                    ..
                                } = entry
                                {
                                    work.extend(binder_types.iter_mut().rev().map(NodeMapWork::Id));
                                    work.push(NodeMapWork::Id(node));
                                }
                            }
                        }
                        if let Some(key) = protocol {
                            push_refinement_key(&mut work, key);
                        }
                        for row in ensure.iter_mut().rev() {
                            push_refinement_key(&mut work, &mut row.operation);
                        }
                        for row in assume.iter_mut().rev() {
                            work.push(NodeMapWork::Id(&mut row.operation));
                        }
                        for row in histories.iter_mut().rev() {
                            for update in row.updates.iter_mut().rev() {
                                work.push(NodeMapWork::Term(&mut update.expression));
                                work.push(NodeMapWork::Id(&mut update.operation));
                            }
                            work.push(NodeMapWork::Term(&mut row.initial));
                            work.push(NodeMapWork::Id(&mut row.type_id));
                            work.push(NodeMapWork::Id(&mut row.concrete_type));
                        }
                        for row in steps.iter_mut().rev() {
                            match &mut row.target {
                                RefinementStepTarget::Operation {
                                    operation,
                                    target_type,
                                    receiver,
                                    arguments,
                                } => {
                                    for argument in arguments.iter_mut().rev() {
                                        if let RefinementStepArgument::Term(term) = argument {
                                            work.push(NodeMapWork::Term(term));
                                        }
                                    }
                                    work.push(NodeMapWork::Term(receiver));
                                    push_refinement_key(&mut work, target_type);
                                    push_refinement_key(&mut work, operation);
                                }
                                RefinementStepTarget::ProtocolStep {
                                    node, arguments, ..
                                } => {
                                    for argument in arguments.iter_mut().rev() {
                                        if let RefinementStepArgument::Term(term) = argument {
                                            work.push(NodeMapWork::Term(term));
                                        }
                                    }
                                    if let Some(key) = node {
                                        push_refinement_key(&mut work, key);
                                    }
                                }
                                RefinementStepTarget::Stutter | RefinementStepTarget::Any => {}
                            }
                            if let Some(node) = &mut row.source_node {
                                work.push(NodeMapWork::Id(node));
                            }
                        }
                        for row in objects.iter_mut().rev() {
                            work.extend(
                                row.fields
                                    .iter_mut()
                                    .rev()
                                    .map(|field| NodeMapWork::Term(&mut field.expression)),
                            );
                            work.push(NodeMapWork::Id(&mut row.concrete_type));
                            push_refinement_key(&mut work, &mut row.abstract_type);
                        }
                        for row in populations.iter_mut().rev() {
                            work.push(NodeMapWork::Id(&mut row.concrete));
                            push_refinement_key(&mut work, &mut row.r#abstract);
                        }
                        push_refinement_key(&mut work, abstract_key);
                    }
                },
            }
        }
    }
    /// Construct a checked reference body without an untyped JSON intermediate.
    pub fn reference(target: CheckedNodeId) -> Self {
        Self::Reference { target }
    }

    /// Construct an ordered checked aggregate body.
    pub fn aggregate(members: Vec<Self>) -> Self {
        Self::Aggregate {
            members,
            temporal_profile: None,
        }
    }

    /// Construct one named aggregate member.
    pub fn binding(name: impl Into<Box<str>>, value: Self) -> Self {
        Self::Binding {
            name: name.into().into(),
            binder: None,
            value: Box::new(value),
        }
    }

    /// Construct the binding term of a `let`, carrying its binder node
    /// (FR-322 "The binder link").
    pub fn binding_with_binder(
        name: impl Into<Box<str>>,
        binder: CheckedNodeId,
        value: Self,
    ) -> Self {
        Self::Binding {
            name: name.into().into(),
            binder: Some(binder),
            value: Box::new(value),
        }
    }

    /// Construct a text literal; the wire payload is a JSON string.
    pub fn literal_text(type_id: CheckedNodeId, value: impl Into<Box<str>>) -> Self {
        Self::Literal {
            type_id,
            value_kind: LiteralKind::Text,
            value: CheckedJson::scalar(&value.into()),
        }
    }

    /// Construct a Bytes literal whose wire payload is lowercase hexadecimal.
    #[implements("FR-019-AC-5", "FSpec-FR-091-AC-56")]
    pub fn literal_bytes(type_id: CheckedNodeId, lowercase_hex: impl Into<Box<str>>) -> Self {
        Self::Literal {
            type_id,
            value_kind: LiteralKind::Bytes,
            value: CheckedJson::scalar(&lowercase_hex.into()),
        }
    }

    /// Construct a JsonObject literal whose wire payload is canonical JCS text.
    #[implements("FR-019-AC-5", "FSpec-FR-091-AC-56")]
    pub fn literal_json_object(
        type_id: CheckedNodeId,
        canonical_json: impl Into<Box<str>>,
    ) -> Self {
        Self::Literal {
            type_id,
            value_kind: LiteralKind::JsonObject,
            value: CheckedJson::scalar(&canonical_json.into()),
        }
    }

    /// Construct a rational literal; the wire payload is a JSON string.
    pub fn literal_rational(type_id: CheckedNodeId, value: impl Into<Box<str>>) -> Self {
        Self::Literal {
            type_id,
            value_kind: LiteralKind::Rational,
            value: CheckedJson::scalar(&value.into()),
        }
    }

    /// Construct a quantity literal; the wire payload is a JSON string.
    pub fn literal_quantity(type_id: CheckedNodeId, value: impl Into<Box<str>>) -> Self {
        Self::Literal {
            type_id,
            value_kind: LiteralKind::Quantity,
            value: CheckedJson::scalar(&value.into()),
        }
    }

    /// Construct a nonnegative integer literal; the wire payload is a JSON number.
    pub fn literal_integer(type_id: CheckedNodeId, value: u64) -> Self {
        Self::Literal {
            type_id,
            value_kind: LiteralKind::Integer,
            value: CheckedJson::scalar(&value),
        }
    }

    /// Decodes only a body that the reader's flat and closed-shape checks
    /// already accepted. Public serde decoding does not provide that bound.
    #[cfg(test)]
    pub(super) fn decode_admitted(value: &Value) -> Result<Self, TermConversionCause> {
        if value.get("term").and_then(Value::as_str) == Some("refinement") {
            return super::refinement::decode_body(
                value,
                &crate::checked_package::common::Trail::Base(&[]),
            )
            .map_err(|_| TermConversionCause::MalformedMember {
                member: "refinement",
                category: Category::Data,
            });
        }
        fn field<T: DeserializeOwned>(
            wire: crate::checked_package::common::WireTerm<'_>,
            name: crate::checked_package::common::TermField,
        ) -> Result<T, TermConversionCause> {
            let member = wire.field(name).ok_or(TermConversionCause::MissingMember {
                member: name.as_wire(),
            })?;
            serde_json::from_value(member.clone()).map_err(|error| {
                TermConversionCause::MalformedMember {
                    member: name.as_wire(),
                    category: error.classify(),
                }
            })
        }

        fn children(
            wire: crate::checked_package::common::WireTerm<'_>,
            name: crate::checked_package::common::TermField,
        ) -> Result<Vec<CheckedTerm>, TermConversionCause> {
            wire.field(name)
                .ok_or(TermConversionCause::MissingMember {
                    member: name.as_wire(),
                })?
                .as_array()
                .ok_or(TermConversionCause::MalformedMember {
                    member: name.as_wire(),
                    category: Category::Data,
                })?
                .iter()
                .map(CheckedTerm::decode_admitted)
                .collect()
        }

        use crate::checked_package::common::{TermField, TermTag, WireTerm};
        let wire = WireTerm::decode(value);
        match wire.tag() {
            TermTag::Known(BodyTerm::Literal) => Ok(Self::Literal {
                type_id: field(wire, TermField::Type)?,
                value_kind: field(wire, TermField::ValueKind)?,
                value: field(wire, TermField::Value)?,
            }),
            TermTag::Known(BodyTerm::Reference) => {
                let target = field(wire, TermField::Target)?;
                if wire.object().is_some_and(|object| {
                    !crate::checked_package::common::exact_members(object, &["term", "target"])
                }) {
                    return Err(TermConversionCause::MalformedMember {
                        member: "members",
                        category: Category::Data,
                    });
                }
                Ok(Self::Reference { target })
            }
            TermTag::Known(BodyTerm::StepRead) => Ok(Self::StepRead {
                field: field(wire, TermField::Field)?,
                target: field(wire, TermField::Target)?,
            }),
            TermTag::Known(BodyTerm::StepIdentityType) => Ok(Self::StepIdentityType {
                kind: field(wire, TermField::Kind)?,
            }),
            TermTag::Known(BodyTerm::Application) => Ok(Self::Application {
                operator: field(wire, TermField::Operator)?,
                operation: field(wire, TermField::Operation)?,
                result_type: field(wire, TermField::ResultType)?,
                arguments: children(wire, TermField::Arguments)?,
                temporal_profile: match wire.field(TermField::TemporalProfile) {
                    None => None,
                    Some(_) => Some(field(wire, TermField::TemporalProfile)?),
                },
            }),
            TermTag::Known(BodyTerm::Aggregate) => Ok(Self::Aggregate {
                members: children(wire, TermField::Members)?,
                temporal_profile: match wire.field(TermField::TemporalProfile) {
                    None => None,
                    Some(_) => Some(field(wire, TermField::TemporalProfile)?),
                },
            }),
            TermTag::Known(BodyTerm::Binding) => Ok(Self::Binding {
                name: field(wire, TermField::Name)?,
                binder: match wire.field(TermField::Binder) {
                    None => None,
                    Some(_) => Some(field(wire, TermField::Binder)?),
                },
                value: Box::new(Self::decode_admitted(
                    wire.field(TermField::Value)
                        .ok_or(TermConversionCause::MissingMember { member: "value" })?,
                )?),
            }),
            TermTag::Known(BodyTerm::DependencyReference) => Ok(Self::DependencyReference {
                package: field(wire, TermField::Package)?,
                node: field(wire, TermField::Node)?,
            }),
            TermTag::Known(BodyTerm::Frame) => Ok(Self::Frame {
                modifies: field(wire, TermField::Modifies)?,
                creates: field(wire, TermField::Creates)?,
                deletes: field(wire, TermField::Deletes)?,
                deletes_scoped: field(wire, TermField::DeletesScoped)?,
                storage: CheckedTermStorage::default(),
            }),
            TermTag::Known(BodyTerm::AbstractionRelation) => Ok(Self::AbstractionRelation {
                objects: field(wire, TermField::Objects)?,
                populations: field(wire, TermField::Populations)?,
                frames: field(wire, TermField::Frames)?,
                relationships: wire
                    .field(TermField::Relationships)
                    .map(|_| field(wire, TermField::Relationships))
                    .transpose()?
                    .unwrap_or_default(),
            }),
            TermTag::Known(BodyTerm::ModelCorrespondence) => Ok(Self::ModelCorrespondence {
                literal_types: field(wire, TermField::LiteralTypes)?,
                members: field(wire, TermField::Members)?,
            }),
            TermTag::Known(BodyTerm::ImplementationGuarantee) => {
                Ok(Self::ImplementationGuarantee {
                    clause: field(wire, TermField::Clause)?,
                    relation: field(wire, TermField::Relation)?,
                    initial: field(wire, TermField::Initial)?,
                    progress: field(wire, TermField::Progress)?,
                    environment: field(wire, TermField::Environment)?,
                })
            }
            TermTag::Known(BodyTerm::ComponentComposition) => Ok(Self::ComponentComposition {
                rule: field(wire, TermField::Rule)?,
                composition_profile: field(wire, TermField::CompositionProfile)?,
                components: field(wire, TermField::Components)?,
                guarantees: field(wire, TermField::Guarantees)?,
                relies: field(wire, TermField::Relies)?,
                liveness_dependencies: field(wire, TermField::LivenessDependencies)?,
                supplies: field(wire, TermField::Supplies)?,
                environment: field(wire, TermField::Environment)?,
            }),
            TermTag::ExtensionForm => Ok(Self::ExtensionForm {
                definition: field(wire, TermField::Definition)?,
                node_kind: field(wire, TermField::NodeKind)?,
                clauses: children(wire, TermField::Clauses)?,
            }),
            TermTag::Missing => Err(TermConversionCause::MissingTerm),
            TermTag::NonString => Err(TermConversionCause::MalformedMember {
                member: "term",
                category: Category::Data,
            }),
            TermTag::Unknown => Err(TermConversionCause::UnknownTerm),
        }
    }
}

#[implements("FR-346-AC-10")]
fn map_value_view_ids(
    root: &mut CheckedValueView,
    map: &mut impl FnMut(&CheckedNodeId) -> Option<CheckedNodeId>,
) {
    let mut pending = vec![root];
    while let Some(view) = pending.pop() {
        if let Some(replacement) = map(&view.type_id) {
            view.type_id = replacement;
        }
        pending.extend(
            view.members
                .iter_mut()
                .rev()
                .map(|member| member.view.as_mut()),
        );
    }
}

impl Encode for CheckedTerm {
    #[implements("FSpec-FR-322-AC-673")]
    #[implements("FR-051-AC-4")]
    #[implements("FR-038-AC-672")]
    #[implements("FSpec-FR-322-AC-553")]
    #[implements("FSpec-FR-322-AC-660")]
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        enum Action<'a> {
            Term(&'a CheckedTerm),
            EndArray,
            EndObject,
            TemporalProfile(&'a CheckedArtifactRef),
            ExecutionPoint(&'a ExecutionPoint),
        }

        fn encode_rational<S: Sink + ?Sized>(
            value: &super::identity::CheckedRational,
            writer: &mut Writer<'_, S>,
        ) -> Result<(), Error> {
            writer.begin_object()?;
            writer.name("numerator")?;
            writer.string(&value.numerator)?;
            writer.name("denominator")?;
            writer.string(&value.denominator)?;
            writer.end_object()
        }

        // The worklist is asked of the writer's reservation, so a bounded
        // caller is charged for it.
        let mut actions = Vec::new();
        writer.reserve_list(&mut actions, 1)?;
        actions.push(Action::Term(self));
        while let Some(action) = actions.pop() {
            match action {
                Action::EndArray => writer.end_array()?,
                Action::EndObject => writer.end_object()?,
                Action::TemporalProfile(profile) => {
                    writer.name("temporal_profile")?;
                    profile.encode_into(writer)?;
                }
                Action::ExecutionPoint(point) => {
                    writer.begin_object()?;
                    writer.name("term")?;
                    writer.string("binding")?;
                    writer.name("name")?;
                    writer.string("execution_point")?;
                    writer.name("value")?;
                    writer.serialize(point)?;
                    writer.end_object()?;
                }
                Action::Term(term) => {
                    writer.begin_object()?;
                    writer.reserve_list(&mut actions, 1)?;
                    actions.push(Action::EndObject);
                    match term {
                        Self::Literal {
                            type_id,
                            value_kind,
                            value,
                        } => {
                            writer.name("term")?;
                            writer.string("literal")?;
                            writer.name("type")?;
                            type_id.encode_into(writer)?;
                            writer.name("value_kind")?;
                            writer.serialize(value_kind)?;
                            writer.name("value")?;
                            value.encode_into(writer)?;
                        }
                        Self::Reference { target } => {
                            writer.name("term")?;
                            writer.string("reference")?;
                            writer.name("target")?;
                            target.encode_into(writer)?;
                        }
                        Self::StepRead { field, target } => {
                            writer.name("term")?;
                            writer.string("step-read")?;
                            writer.name("field")?;
                            writer.serialize(field)?;
                            writer.name("target")?;
                            target.encode_into(writer)?;
                        }
                        Self::StepIdentityType { kind } => {
                            writer.name("term")?;
                            writer.string("step-identity-type")?;
                            writer.name("kind")?;
                            writer.serialize(kind)?;
                        }
                        Self::Application {
                            operator,
                            operation,
                            result_type,
                            arguments,
                            temporal_profile,
                        } => {
                            writer.name("term")?;
                            writer.string("application")?;
                            writer.name("operator")?;
                            writer.serialize(operator)?;
                            writer.name("operation")?;
                            operation.encode_into(writer)?;
                            writer.name("result_type")?;
                            result_type.encode_into(writer)?;
                            writer.name("arguments")?;
                            writer.begin_array()?;
                            if let Some(profile) = temporal_profile {
                                writer.reserve_list(&mut actions, 1)?;
                                actions.push(Action::TemporalProfile(profile));
                            }
                            writer.reserve_list(&mut actions, 1)?;
                            actions.push(Action::EndArray);
                            for argument in arguments.iter().rev() {
                                writer.reserve_list(&mut actions, 1)?;
                                actions.push(Action::Term(argument));
                            }
                        }
                        Self::Aggregate {
                            members,
                            temporal_profile,
                        } => {
                            writer.name("term")?;
                            writer.string("aggregate")?;
                            writer.name("members")?;
                            writer.begin_array()?;
                            if let Some(profile) = temporal_profile {
                                writer.reserve_list(&mut actions, 1)?;
                                actions.push(Action::TemporalProfile(profile));
                            }
                            writer.reserve_list(&mut actions, 1)?;
                            actions.push(Action::EndArray);
                            for member in members.iter().rev() {
                                writer.reserve_list(&mut actions, 1)?;
                                actions.push(Action::Term(member));
                            }
                        }
                        Self::Binding {
                            name,
                            binder,
                            value,
                        } => {
                            writer.name("term")?;
                            writer.string("binding")?;
                            writer.name("name")?;
                            writer.string(name)?;
                            if let Some(binder) = binder {
                                writer.name("binder")?;
                                binder.encode_into(writer)?;
                            }
                            writer.name("value")?;
                            writer.reserve_list(&mut actions, 1)?;
                            actions.push(Action::Term(value));
                        }
                        Self::DependencyReference { package, node } => {
                            writer.name("term")?;
                            writer.string("dependency_reference")?;
                            writer.name("package")?;
                            writer.serialize(package)?;
                            writer.name("node")?;
                            node.encode_into(writer)?;
                        }
                        Self::Frame {
                            modifies,
                            creates,
                            deletes,
                            deletes_scoped,
                            ..
                        } => {
                            writer.name("term")?;
                            writer.string("frame")?;
                            writer.name("modifies")?;
                            super::refinement::encode_rows(modifies, writer)?;
                            writer.name("creates")?;
                            super::refinement::encode_rows(creates, writer)?;
                            writer.name("deletes")?;
                            super::refinement::encode_rows(deletes, writer)?;
                            writer.name("deletes_scoped")?;
                            writer.serialize(deletes_scoped)?;
                        }
                        Self::AbstractionRelation {
                            objects,
                            populations,
                            frames,
                            relationships,
                        } => {
                            writer.name("term")?;
                            writer.string("abstraction_relation")?;
                            writer.name("objects")?;
                            super::refinement::encode_rows(objects, writer)?;
                            writer.name("populations")?;
                            super::refinement::encode_rows(populations, writer)?;
                            writer.name("frames")?;
                            super::refinement::encode_rows(frames, writer)?;
                            if !relationships.is_empty() {
                                writer.name("relationships")?;
                                super::refinement::encode_rows(relationships, writer)?;
                            }
                        }
                        Self::ModelCorrespondence {
                            literal_types,
                            members,
                        } => {
                            writer.name("term")?;
                            writer.string("model_correspondence")?;
                            writer.name("literal_types")?;
                            writer.begin_array()?;
                            for type_id in literal_types {
                                type_id.encode_into(writer)?;
                            }
                            writer.end_array()?;
                            writer.name("members")?;
                            writer.begin_array()?;
                            for member in members {
                                writer.begin_object()?;
                                writer.name("type_ref")?;
                                writer.integer(i128::from(member.type_ref))?;
                                writer.name("value")?;
                                member.value.encode_into(writer)?;
                                writer.end_object()?;
                            }
                            writer.end_array()?;
                        }
                        Self::ImplementationGuarantee {
                            clause,
                            relation,
                            initial,
                            progress,
                            environment,
                        } => {
                            writer.name("term")?;
                            writer.string("implementation_guarantee")?;
                            writer.name("clause")?;
                            clause.encode_into(writer)?;
                            writer.name("relation")?;
                            relation.encode_into(writer)?;
                            writer.name("initial")?;
                            writer.serialize(initial)?;
                            writer.name("progress")?;
                            super::guarantee_terms::encode_all(progress, writer)?;
                            writer.name("environment")?;
                            super::guarantee_terms::encode_all(environment, writer)?;
                        }
                        Self::ComponentComposition {
                            rule,
                            composition_profile,
                            components,
                            guarantees,
                            relies,
                            liveness_dependencies,
                            supplies,
                            environment,
                        } => {
                            writer.name("term")?;
                            writer.string("component_composition")?;
                            writer.name("rule")?;
                            writer.serialize(rule)?;
                            writer.name("composition_profile")?;
                            writer.serialize(composition_profile)?;
                            writer.name("components")?;
                            super::guarantee_terms::encode_all(components, writer)?;
                            writer.name("guarantees")?;
                            super::guarantee_terms::encode_all(guarantees, writer)?;
                            writer.name("relies")?;
                            super::guarantee_terms::encode_all(relies, writer)?;
                            writer.name("liveness_dependencies")?;
                            super::guarantee_terms::encode_all(liveness_dependencies, writer)?;
                            writer.name("supplies")?;
                            super::guarantee_terms::encode_all(supplies, writer)?;
                            writer.name("environment")?;
                            super::guarantee_terms::encode_all(environment, writer)?;
                        }
                        Self::Refinement {
                            name,
                            abstract_key,
                            profile,
                            populations,
                            objects,
                            steps,
                            histories,
                            assume,
                            ensure,
                            protocol,
                            abstract_internal,
                            class_catalog,
                        } => {
                            writer.name("term")?;
                            writer.string("refinement")?;
                            writer.name("name")?;
                            writer.string(name)?;
                            writer.name("abstract")?;
                            abstract_key.encode_into(writer)?;
                            writer.name("profile")?;
                            writer.serialize(profile)?;
                            writer.name("populations")?;
                            super::refinement::encode_rows(populations, writer)?;
                            writer.name("objects")?;
                            super::refinement::encode_rows(objects, writer)?;
                            writer.name("steps")?;
                            super::refinement::encode_rows(steps, writer)?;
                            writer.name("histories")?;
                            super::refinement::encode_rows(histories, writer)?;
                            writer.name("assume")?;
                            super::refinement::encode_rows(assume, writer)?;
                            writer.name("ensure")?;
                            super::refinement::encode_rows(ensure, writer)?;
                            if let Some(protocol) = protocol {
                                writer.name("protocol")?;
                                protocol.encode_into(writer)?;
                            }
                            if let Some(internal) = abstract_internal {
                                writer.name("abstract_internal")?;
                                writer.serialize(internal)?;
                            }
                            if let Some(catalog) = class_catalog {
                                writer.name("class_catalog")?;
                                catalog.encode_into(writer)?;
                            }
                        }
                        Self::ExtensionForm {
                            definition,
                            node_kind,
                            clauses,
                        } => {
                            writer.name("term")?;
                            writer.string("extension_form")?;
                            writer.name("definition")?;
                            writer.serialize(definition)?;
                            writer.name("node_kind")?;
                            writer.string(node_kind)?;
                            writer.name("clauses")?;
                            writer.begin_array()?;
                            writer.reserve_list(&mut actions, 1)?;
                            actions.push(Action::EndArray);
                            for clause in clauses.iter().rev() {
                                writer.reserve_list(&mut actions, 1)?;
                                actions.push(Action::Term(clause));
                            }
                        }
                        Self::NominalBody(body) => match body.kind() {
                            super::identity::NominalBodyKind::Enum { ordered, members } => {
                                writer.name("term")?;
                                writer.string("enum")?;
                                writer.name("ordered")?;
                                writer.serialize(ordered)?;
                                writer.name("members")?;
                                writer.serialize(members)?;
                            }
                            super::identity::NominalBodyKind::Dimension { base, terms } => {
                                writer.name("term")?;
                                writer.string("dimension")?;
                                writer.name("base")?;
                                writer.serialize(base)?;
                                writer.name("terms")?;
                                writer.begin_array()?;
                                for term in terms {
                                    writer.begin_object()?;
                                    writer.name("dimension_node_id")?;
                                    term.dimension_node_id.encode_into(writer)?;
                                    writer.name("exponent")?;
                                    writer.string(&term.exponent)?;
                                    writer.end_object()?;
                                }
                                writer.end_array()?;
                            }
                            super::identity::NominalBodyKind::Unit {
                                dimension_node_id,
                                target_unit_node_id,
                                scale,
                                offset,
                            } => {
                                writer.name("term")?;
                                writer.string("unit")?;
                                writer.name("dimension_node_id")?;
                                dimension_node_id.encode_into(writer)?;
                                writer.name("target_unit_node_id")?;
                                if let Some(target) = target_unit_node_id {
                                    target.encode_into(writer)?;
                                } else {
                                    writer.serialize(&Option::<u8>::None)?;
                                }
                                writer.name("scale")?;
                                encode_rational(scale, writer)?;
                                writer.name("offset")?;
                                encode_rational(offset, writer)?;
                            }
                            super::identity::NominalBodyKind::DimensionEquivalence {
                                dimension_node_ids,
                                root_scale,
                            } => {
                                writer.name("term")?;
                                writer.string("dimension_equivalence")?;
                                writer.name("dimension_node_ids")?;
                                writer.begin_array()?;
                                for operand in dimension_node_ids {
                                    match operand {
                                        super::identity::CheckedDimensionOperand::Local(id) => {
                                            id.encode_into(writer)?;
                                        }
                                        super::identity::CheckedDimensionOperand::Package(
                                            reference,
                                        ) => {
                                            writer.begin_object()?;
                                            writer.name("package")?;
                                            writer.string(&reference.package)?;
                                            writer.name("node")?;
                                            reference.node.node_id().encode_into(writer)?;
                                            writer.end_object()?;
                                        }
                                    }
                                }
                                writer.end_array()?;
                                writer.name("root_scale")?;
                                encode_rational(root_scale, writer)?;
                            }
                        },
                        Self::OperationAnchorBody(body) => {
                            writer.name("term")?;
                            writer.string("aggregate")?;
                            writer.name("members")?;
                            writer.begin_array()?;
                            writer.reserve_list(&mut actions, 1)?;
                            actions.push(Action::EndArray);
                            if let Some(point) = &body.execution_point {
                                writer.reserve_list(&mut actions, 1)?;
                                actions.push(Action::ExecutionPoint(point));
                            }
                            for member in body.members.iter().rev() {
                                writer.reserve_list(&mut actions, 1)?;
                                actions.push(Action::Term(member));
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// One frame write grant.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CheckedFrameModification {
    /// A relationship declaration.
    Relationship {
        /// The relationship node.
        declaration: CheckedNodeId,
    },
    /// A field declaration and its scope.
    Field {
        /// The field declaration node.
        declaration: CheckedNodeId,
        /// Field name.
        name: Box<str>,
        /// The write scope.
        scope: CheckedFieldScope,
    },
}

// Read as a plain struct: a derived tagged enum buffers its members, which
// copies a node ID's names out of the read's shared blocks. The kind is
// checked inside the map visit, so a refusal is located at the grant.
impl<'de> Deserialize<'de> for CheckedFrameModification {
    #[implements("FR-038-AC-651")]
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Kind {
            Relationship,
            Field,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Grant {
            kind: Kind,
            declaration: CheckedNodeId,
            #[serde(default, deserialize_with = "present")]
            name: Option<Box<str>>,
            #[serde(default, deserialize_with = "present")]
            scope: Option<CheckedFieldScope>,
        }
        // A member that is written holds a value: `null` is refused.
        fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
            deserializer: D,
        ) -> Result<Option<T>, D::Error> {
            T::deserialize(deserializer).map(Some)
        }
        struct GrantVisitor;
        impl<'de> serde::de::Visitor<'de> for GrantVisitor {
            type Value = CheckedFrameModification;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("one closed frame grant")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                map: A,
            ) -> Result<CheckedFrameModification, A::Error> {
                // A member the grant's kind does not declare is unknown.
                const RELATIONSHIP: &[&str] = &["kind", "declaration"];
                let Grant {
                    kind,
                    declaration,
                    name,
                    scope,
                } = Grant::deserialize(serde::de::value::MapAccessDeserializer::new(map))?;
                match (kind, name, scope) {
                    (Kind::Relationship, None, None) => {
                        Ok(CheckedFrameModification::Relationship { declaration })
                    }
                    (Kind::Relationship, Some(_), _) => {
                        Err(serde::de::Error::unknown_field("name", RELATIONSHIP))
                    }
                    (Kind::Relationship, None, Some(_)) => {
                        Err(serde::de::Error::unknown_field("scope", RELATIONSHIP))
                    }
                    (Kind::Field, Some(name), Some(scope)) => Ok(CheckedFrameModification::Field {
                        declaration,
                        name,
                        scope,
                    }),
                    (Kind::Field, ..) => {
                        Err(serde::de::Error::custom("a field grant lacks a member"))
                    }
                }
            }
        }
        deserializer.deserialize_map(GrantVisitor)
    }
}

/// The scope of one frame field grant.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(rename_all = "kebab-case")]
pub enum CheckedFieldScope {
    /// Every object in the frame.
    EveryObject,
    /// The receiver only.
    Receiver,
}

/// One scoped deletion grant.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CheckedScopedDeletion {
    /// Delete the receiver.
    Receiver,
    /// Delete a named parameter.
    Parameter {
        /// Parameter name.
        name: Box<str>,
    },
}

/// One abstraction object mapping.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedAbstractionObject {
    /// Model type node.
    #[serde(rename = "type")]
    pub type_id: CheckedNodeId,
    /// Rust type path.
    #[serde(rename = "rust_type")]
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub type_path: Vec<Box<str>>,
    /// Authored stable object identity field, when the source binding has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<CheckedAbstractionIdentity>,
    /// Authored constructor and model field arguments in call order.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub constructor: Option<CheckedAbstractionConstructor>,
    /// Field mappings.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub fields: Vec<CheckedAbstractionField>,
}

/// The direct Rust field that supplies the FR-204 object key.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedAbstractionIdentity {
    /// Authored Rust field spelling.
    pub field: Box<str>,
}

/// The constructor selected for an abstraction object.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedAbstractionConstructor {
    /// Rust constructor path.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub path: Vec<Box<str>>,
    /// Model fields in constructor argument order.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub arguments: Vec<Box<str>>,
}

/// Bidirectional Rust conversion selected for an abstraction field.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedAbstractionConversion {
    /// Conversion from the Rust observation to the model representation.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub forward: Vec<Box<str>>,
    /// Conversion from the model representation to the Rust value.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub inverse: Vec<Box<str>>,
}

fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// One abstraction field mapping.
#[implements("FR-346-AC-10")]
#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(try_from = "AbstractionFieldWire")]
pub struct CheckedAbstractionField {
    /// Model field.
    pub name: Box<str>,
    /// The single selected Rust observation for the field.
    pub selector: CheckedAbstractionFieldSelector,
    /// Authored forward and inverse conversions.
    pub conversion: Option<CheckedAbstractionConversion>,
    /// The FSL type and recursive Rust-member mapping for this value.
    pub view: CheckedValueView,
}

/// A direct field or getter selection in an admitted abstraction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckedAbstractionFieldSelector {
    /// Direct Rust field spelling.
    Field(Box<str>),
    /// The Rust method path of a getter.
    Getter(Vec<Box<str>>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AbstractionFieldWire {
    name: Box<str>,
    #[serde(default, deserialize_with = "present")]
    rust_field: Option<Box<str>>,
    #[serde(
        default,
        deserialize_with = "super::document_de::exact_nonnull_optional_vec"
    )]
    getter: Option<Vec<Box<str>>>,
    #[serde(default, deserialize_with = "present")]
    conversion: Option<CheckedAbstractionConversion>,
    view: CheckedValueView,
}

impl TryFrom<AbstractionFieldWire> for CheckedAbstractionField {
    type Error = &'static str;

    fn try_from(wire: AbstractionFieldWire) -> Result<Self, Self::Error> {
        let selector = match (wire.rust_field, wire.getter) {
            (Some(field), None) => CheckedAbstractionFieldSelector::Field(field),
            (None, Some(getter)) => CheckedAbstractionFieldSelector::Getter(getter),
            _ => return Err("exactly one of rust_field and getter is required"),
        };
        Ok(Self {
            name: wire.name,
            selector,
            conversion: wire.conversion,
            view: wire.view,
        })
    }
}

impl Serialize for CheckedAbstractionField {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(3 + usize::from(self.conversion.is_some())))?;
        if let Some(conversion) = &self.conversion {
            map.serialize_entry("conversion", conversion)?;
        }
        if let CheckedAbstractionFieldSelector::Getter(getter) = &self.selector {
            map.serialize_entry("getter", getter)?;
        }
        map.serialize_entry("name", &self.name)?;
        if let CheckedAbstractionFieldSelector::Field(field) = &self.selector {
            map.serialize_entry("rust_field", field)?;
        }
        map.serialize_entry("view", &self.view)?;
        map.end()
    }
}

/// The admitted FSL type view of one Rust value, with recursive member mappings.
#[implements("FR-346-AC-10", "FR-451-AC-1")]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedValueView {
    /// Rust members mapped to members of this FSL type.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub members: Vec<CheckedValueViewMember>,
    /// The effective FSL value type or declaration.
    #[serde(rename = "type")]
    pub type_id: CheckedNodeId,
}

impl CheckedValueView {
    /// The checked mapping from Rust member names to FSL member names.
    #[implements("FR-346-AC-10")]
    pub fn member_map(&self) -> &[CheckedValueViewMember] {
        &self.members
    }
}

/// One recursive mapping inside a [`CheckedValueView`].
#[implements("FR-346-AC-10")]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedValueViewMember {
    /// The FSL member name.
    pub name: Box<str>,
    /// The Rust member name.
    pub rust_name: Box<str>,
    /// The nested member's value view.
    pub view: Box<CheckedValueView>,
}

/// One abstraction population mapping.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedAbstractionPopulation {
    /// Population node.
    pub population: CheckedNodeId,
    /// Rust collection path.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub collection: Vec<Box<str>>,
}

/// One checked relationship extent mapping.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedAbstractionRelationship {
    /// Selected FR-322 relationship declaration node.
    pub relationship: CheckedNodeId,
    /// Rust collection path from the implementation state root.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub collection: Vec<Box<str>>,
    /// Direct Rust field containing the source endpoint reference.
    pub source: Box<str>,
    /// Direct Rust field containing the target endpoint reference.
    pub target: Box<str>,
    /// Direct Rust position field for an ordered source end, otherwise null.
    #[serde(deserialize_with = "super::required_nullable")]
    pub source_position: Option<Box<str>>,
    /// Direct Rust position field for an ordered target end, otherwise null.
    #[serde(deserialize_with = "super::required_nullable")]
    pub target_position: Option<Box<str>>,
}

/// One abstraction frame mapping.
#[implements("FR-346-AC-10")]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedAbstractionFrame {
    /// Context node.
    pub context: CheckedNodeId,
    /// Operation name.
    pub operation: Box<str>,
    /// Rust function path.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub function: Vec<Box<str>>,
    /// Rust receiver name.
    pub receiver: Box<str>,
    /// Parameter mappings.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub parameters: Vec<CheckedAbstractionParameter>,
    /// The result value view, or `None` for a unit result.
    #[serde(deserialize_with = "super::required_nullable")]
    pub result_view: Option<CheckedValueView>,
    /// Rust constructor outcomes and their selected result union tags.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "super::document_de::exact_nonnull_optional_vec"
    )]
    pub outcomes: Option<Vec<CheckedAbstractionOutcome>>,
    /// Receiver and method type arguments in declaration order.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "super::document_de::exact_nonnull_optional_vec"
    )]
    pub type_arguments: Option<Vec<Vec<Box<str>>>>,
    /// Permitted model writes, including an explicit empty allowlist.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "super::document_de::exact_nonnull_optional_vec"
    )]
    pub effects: Option<Vec<Box<str>>>,
    /// Authored controlled executor path.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "super::document_de::exact_nonnull_optional_vec"
    )]
    pub executor: Option<Vec<Box<str>>>,
}

/// One Rust constructor path and its result union tag.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedAbstractionOutcome {
    /// Rust constructor path, including nested variants.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub path: Vec<Box<str>>,
    /// Tag declared by the result union.
    pub tag: Box<str>,
}

/// One abstraction parameter mapping.
#[implements("FR-346-AC-10")]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedAbstractionParameter {
    /// Model parameter.
    pub name: Box<str>,
    /// Rust parameter.
    #[serde(rename = "rust_parameter")]
    pub parameter_ident: Box<str>,
    /// The FSL type and recursive Rust-member mapping for this value.
    pub view: CheckedValueView,
}

impl Encode for CheckedFrameModification {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        match self {
            Self::Relationship { declaration } => {
                writer.name("kind")?;
                writer.string("relationship")?;
                writer.name("declaration")?;
                declaration.encode_into(writer)?;
            }
            Self::Field {
                declaration,
                name,
                scope,
            } => {
                writer.name("kind")?;
                writer.string("field")?;
                writer.name("declaration")?;
                declaration.encode_into(writer)?;
                writer.name("name")?;
                writer.serialize(name)?;
                writer.name("scope")?;
                writer.serialize(scope)?;
            }
        }
        writer.end_object()
    }
}

impl Encode for CheckedAbstractionObject {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        if let Some(constructor) = &self.constructor {
            writer.name("constructor")?;
            writer.begin_object()?;
            writer.name("arguments")?;
            writer.serialize(&constructor.arguments)?;
            writer.name("path")?;
            writer.serialize(&constructor.path)?;
            writer.end_object()?;
        }
        writer.name("fields")?;
        writer.begin_array()?;
        for field in &self.fields {
            field.encode_into(writer)?;
        }
        writer.end_array()?;
        if let Some(identity) = &self.identity {
            writer.name("identity")?;
            identity.encode_into(writer)?;
        }
        writer.name("rust_type")?;
        writer.serialize(&self.type_path)?;
        writer.name("type")?;
        self.type_id.encode_into(writer)?;
        writer.end_object()
    }
}

impl Encode for CheckedAbstractionIdentity {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        writer.name("field")?;
        writer.serialize(&self.field)?;
        writer.end_object()
    }
}

impl Encode for CheckedAbstractionField {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        if let Some(conversion) = &self.conversion {
            writer.name("conversion")?;
            writer.begin_object()?;
            writer.name("forward")?;
            writer.serialize(&conversion.forward)?;
            writer.name("inverse")?;
            writer.serialize(&conversion.inverse)?;
            writer.end_object()?;
        }
        if let CheckedAbstractionFieldSelector::Getter(getter) = &self.selector {
            writer.name("getter")?;
            writer.serialize(getter)?;
        }
        writer.name("name")?;
        writer.serialize(&self.name)?;
        if let CheckedAbstractionFieldSelector::Field(field) = &self.selector {
            writer.name("rust_field")?;
            writer.serialize(field)?;
        }
        writer.name("view")?;
        self.view.encode_into(writer)?;
        writer.end_object()
    }
}

impl Encode for CheckedValueView {
    #[implements("FR-346-AC-10")]
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        writer.name("members")?;
        writer.begin_array()?;
        for member in &self.members {
            member.encode_into(writer)?;
        }
        writer.end_array()?;
        writer.name("type")?;
        self.type_id.encode_into(writer)?;
        writer.end_object()
    }
}

impl Encode for CheckedValueViewMember {
    #[implements("FR-346-AC-10")]
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        writer.name("name")?;
        writer.serialize(&self.name)?;
        writer.name("rust_name")?;
        writer.serialize(&self.rust_name)?;
        writer.name("view")?;
        self.view.encode_into(writer)?;
        writer.end_object()
    }
}

impl Encode for CheckedAbstractionPopulation {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        writer.name("collection")?;
        writer.serialize(&self.collection)?;
        writer.name("population")?;
        self.population.encode_into(writer)?;
        writer.end_object()
    }
}

impl Encode for CheckedAbstractionRelationship {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        writer.name("collection")?;
        writer.serialize(&self.collection)?;
        writer.name("relationship")?;
        self.relationship.encode_into(writer)?;
        writer.name("source")?;
        writer.serialize(&self.source)?;
        writer.name("source_position")?;
        if let Some(field) = &self.source_position {
            writer.serialize(field)?;
        } else {
            writer.null()?;
        }
        writer.name("target")?;
        writer.serialize(&self.target)?;
        writer.name("target_position")?;
        if let Some(field) = &self.target_position {
            writer.serialize(field)?;
        } else {
            writer.null()?;
        }
        writer.end_object()
    }
}

impl Encode for CheckedAbstractionFrame {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        writer.name("context")?;
        self.context.encode_into(writer)?;
        if let Some(effects) = &self.effects {
            writer.name("effects")?;
            writer.serialize(effects)?;
        }
        if let Some(executor) = &self.executor {
            writer.name("executor")?;
            writer.serialize(executor)?;
        }
        writer.name("function")?;
        writer.serialize(&self.function)?;
        writer.name("operation")?;
        writer.serialize(&self.operation)?;
        if let Some(outcomes) = &self.outcomes {
            writer.name("outcomes")?;
            writer.begin_array()?;
            for outcome in outcomes {
                writer.begin_object()?;
                writer.name("path")?;
                writer.serialize(&outcome.path)?;
                writer.name("tag")?;
                writer.serialize(&outcome.tag)?;
                writer.end_object()?;
            }
            writer.end_array()?;
        }
        writer.name("parameters")?;
        writer.begin_array()?;
        for parameter in &self.parameters {
            parameter.encode_into(writer)?;
        }
        writer.end_array()?;
        writer.name("receiver")?;
        writer.serialize(&self.receiver)?;
        writer.name("result_view")?;
        if let Some(result_view) = &self.result_view {
            result_view.encode_into(writer)?;
        } else {
            writer.null()?;
        }
        if let Some(arguments) = &self.type_arguments {
            writer.name("type_arguments")?;
            writer.serialize(arguments)?;
        }
        writer.end_object()
    }
}

impl Encode for CheckedAbstractionParameter {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        writer.name("name")?;
        writer.serialize(&self.name)?;
        writer.name("rust_parameter")?;
        writer.serialize(&self.parameter_ident)?;
        writer.name("view")?;
        self.view.encode_into(writer)?;
        writer.end_object()
    }
}

/// The wire shape of a member's decimal-integer slots: a JSON number inside
/// the safe integer range, the exact decimal string beyond it.
struct IntegerSlot<'a>(&'a CheckedOperationInteger);

impl Serialize for IntegerSlot<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0.to_u64() {
            Some(small) if small < (1_u64 << 53) => serializer.serialize_u64(small),
            _ => serializer.serialize_str(self.0.as_str()),
        }
    }
}

impl Serialize for CheckedOperationRational {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(2))?;
        map.serialize_entry("numerator", self.numerator.as_str())?;
        map.serialize_entry("denominator", self.denominator.as_str())?;
        map.end()
    }
}

impl Serialize for CheckedOperationInterval {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Integer { lower, upper } => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("lower", lower.as_str())?;
                map.serialize_entry("upper", &upper.as_ref().map(|upper| upper.as_str()))?;
                map.end()
            }
            Self::Timed {
                lower,
                upper,
                lower_end,
                upper_end,
            } => {
                let mut map = serializer.serialize_map(Some(4))?;
                map.serialize_entry("lower", lower)?;
                map.serialize_entry("lower_end", lower_end)?;
                map.serialize_entry("upper", upper)?;
                map.serialize_entry("upper_end", upper_end)?;
                map.end()
            }
        }
    }
}

/// The closed wire member of an operation, written from the typed member
/// (FR-038-AC-644). It is private and has no public `Serialize` on
/// [`CheckedOperationMember`]: a `state_clause` member's `execution_point`
/// lives beside the member in the operation, so the member alone is not a
/// complete wire member and only [`CheckedApplicationOperationForm`], which
/// carries both, writes it.
struct MemberWrite<'a> {
    member: &'a CheckedOperationMember,
    execution_point: Option<&'a ExecutionPoint>,
}

impl Serialize for MemberWrite<'_> {
    #[implements("FR-038-AC-644", "FR-322-AC-482")]
    #[implements("FSpec-FR-341-AC-21")]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        match self.member {
            CheckedOperationMember::Field {
                declaration,
                name,
                read_form,
                population,
            } => {
                map.serialize_entry("kind", "field")?;
                map.serialize_entry("declaration", declaration)?;
                map.serialize_entry("name", name)?;
                if let Some(population) = population {
                    map.serialize_entry("population", population)?;
                }
                if let Some(read_form) = read_form {
                    map.serialize_entry(
                        "read_form",
                        match read_form {
                            CheckedFieldReadForm::Bare => "bare",
                            CheckedFieldReadForm::ExplicitDeref => "explicit_deref",
                        },
                    )?;
                }
            }
            CheckedOperationMember::Position {
                declaration,
                position,
            } => {
                map.serialize_entry("kind", "position")?;
                map.serialize_entry("declaration", declaration)?;
                map.serialize_entry("position", &IntegerSlot(position))?;
            }
            CheckedOperationMember::Element { declaration } => {
                map.serialize_entry("kind", "element")?;
                map.serialize_entry("declaration", declaration)?;
            }
            CheckedOperationMember::RelationshipEnd {
                declaration,
                name,
                destination_type,
                population,
            } => {
                map.serialize_entry("kind", "relationship_end")?;
                map.serialize_entry("declaration", declaration)?;
                map.serialize_entry("name", name)?;
                map.serialize_entry("destination_type", destination_type)?;
                if let Some(population) = population {
                    map.serialize_entry("population", population)?;
                }
            }
            CheckedOperationMember::Operation { declaration, name } => {
                map.serialize_entry("kind", "operation")?;
                map.serialize_entry("declaration", declaration)?;
                map.serialize_entry("name", name)?;
            }
            CheckedOperationMember::History { declaration, name } => {
                map.serialize_entry("kind", "history")?;
                map.serialize_entry("declaration", declaration)?;
                map.serialize_entry("name", name)?;
            }
            CheckedOperationMember::TypeArgument { declaration, alias } => {
                map.serialize_entry("kind", "type_argument")?;
                map.serialize_entry("declaration", declaration)?;
                if let Some(alias) = alias {
                    map.serialize_entry(
                        "alias",
                        &serde_json::json!({"package": alias.package, "node": alias.node}),
                    )?;
                }
            }
            CheckedOperationMember::ProfileOperator { operator } => {
                map.serialize_entry("kind", "profile_operator")?;
                if let Some(operator) = operator {
                    map.serialize_entry("operator", operator)?;
                }
            }
            CheckedOperationMember::StepIdentityComponent { name } => {
                map.serialize_entry("kind", "step_identity_component")?;
                map.serialize_entry("name", name)?;
            }
            CheckedOperationMember::StateClause {
                clause,
                imported_operation,
            } => {
                map.serialize_entry("kind", "state_clause")?;
                map.serialize_entry("clause", clause)?;
                if let Some(imported) = imported_operation {
                    map.serialize_entry("imported_operation", imported)?;
                }
                if let Some(point) = self.execution_point {
                    map.serialize_entry("execution_point", point)?;
                }
            }
            CheckedOperationMember::TemporalInterval { interval } => {
                map.serialize_entry("kind", "temporal_interval")?;
                map.serialize_entry("interval", interval)?;
            }
            CheckedOperationMember::Fairness {
                fairness_kind,
                granularity,
                target,
            } => {
                map.serialize_entry("kind", "fairness")?;
                map.serialize_entry("fairness_kind", fairness_kind)?;
                map.serialize_entry("granularity", granularity)?;
                map.serialize_entry("target", target)?;
            }
        }
        map.end()
    }
}

/// The typed record a producer writes an application operation from.
/// `identity` is the catalogued identity; the rest is the operation's law,
/// mode, member and leaf selection in wire order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedApplicationOperationForm {
    /// Catalogued operation identity.
    pub identity: Box<str>,
    /// Selected laws in order.
    pub laws: Vec<CheckedOperationLaw>,
    /// Selected mode, when present.
    pub mode: Option<CheckedOperationMode>,
    /// Closed typed member, when the operation has one.
    pub member: Option<CheckedOperationMember>,
    /// The state-clause execution point; written inside a `state_clause` member.
    pub execution_point: Option<ExecutionPoint>,
    /// Ordered structural leaves.
    pub leaves: Vec<CheckedOperationLeaf>,
}

/// A refused write of a [`CheckedApplicationOperationForm`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedOperationFormError {
    reason: Box<str>,
}

impl std::fmt::Display for CheckedOperationFormError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "operation form refused: {}", self.reason)
    }
}

impl std::error::Error for CheckedOperationFormError {}

impl CheckedApplicationOperation {
    /// Write the typed operation form and read it back through the strict
    /// reader, so the value is exactly what a reader admitting the written
    /// bytes returns (FR-038-AC-644).
    #[implements("FR-038-AC-644", "FR-038-AC-646")]
    pub fn from_form(
        form: &CheckedApplicationOperationForm,
    ) -> Result<Self, CheckedOperationFormError> {
        let carries_point = matches!(
            form.member,
            Some(CheckedOperationMember::StateClause { .. })
        );
        if form.execution_point.is_some() && !carries_point {
            return Err(CheckedOperationFormError {
                reason: "an execution point belongs to a state_clause member".into(),
            });
        }
        let law = |law: &CheckedOperationLaw| CheckedOperationLawWire {
            role: law.role.as_wire().into(),
            definition: law.definition.clone(),
        };
        let mode = |mode: &CheckedOperationMode| CheckedOperationModeWire {
            kind: mode.kind.as_wire().into(),
            value: mode.value.clone(),
        };
        let fail = |error: &dyn std::fmt::Display| CheckedOperationFormError {
            reason: error.to_string().into(),
        };
        // The reader's own record and wire types are the written shape.
        let member = form
            .member
            .as_ref()
            .map(|member| {
                CheckedJson::from_serializable(&MemberWrite {
                    member,
                    execution_point: form.execution_point.as_ref(),
                })
            })
            .transpose()
            .map_err(|error| fail(&error))?;
        let record = CheckedApplicationOperationRecord {
            identity: Some(form.identity.clone()),
            laws: form.laws.iter().map(law).collect(),
            mode: form.mode.as_ref().map(mode),
            member,
            leaves: form
                .leaves
                .iter()
                .map(|leaf| CheckedOperationLeafWire {
                    path: leaf.path.clone(),
                    laws: leaf.laws.iter().map(law).collect(),
                    mode: leaf.mode.as_ref().map(mode),
                })
                .collect(),
            member_ids: CheckedOperationMemberIds::default(),
            malformed: None,
        };
        let raw = CheckedJson::from_serializable(&record).map_err(|error| fail(&error))?;
        Self::outside_read_raw(raw).map_err(|error| CheckedOperationFormError {
            reason: error.to_string().into(),
        })
    }
}

/// The one function that assigns `term_ordinal`: the n-th row of an
/// `(application, occurrence)` key takes ordinal n, counted from zero across
/// every function that carries the key (FSpec FR-322-AC-291). `keys` are the
/// rows' keys in row order; the result has one ordinal per key.
#[implements("FR-322-AC-291", "FR-038-AC-645")]
pub fn term_ordinals<'a>(
    keys: impl IntoIterator<
        Item = (
            &'a CheckedNodeId,
            &'a crate::checked_package::shared::CheckedOccurrence,
        ),
    >,
) -> Vec<u64> {
    let mut next = std::collections::BTreeMap::new();
    keys.into_iter()
        .map(|key| {
            let count = next.entry(key).or_insert(0_u64);
            let ordinal = *count;
            *count += 1;
            ordinal
        })
        .collect()
}

#[cfg(test)]
mod tests {
    /// Trace: FSpec-FR-091-AC-56, FSpec-TC-1231.
    /// Provenance: IR-1648.
    #[trace("FSpec-FR-091-AC-56", "FSpec-TC-1231")]
    #[test]
    fn bytes_and_json_object_literals_round_trip_and_reject_bad_payloads() {
        let type_id = CheckedNodeId {
            package: "literal-test".into(),
            path: vec![CheckedNodePathSegment::Name("type".into())],
            ordinal: 0,
        };
        let cases = [
            (
                CheckedTerm::literal_bytes(type_id.clone(), ""),
                serde_json::json!({
                    "term": "literal",
                    "type": type_id.clone(),
                    "value_kind": "bytes",
                    "value": ""
                }),
                Some(&[][..]),
            ),
            (
                CheckedTerm::literal_bytes(type_id.clone(), "00ff"),
                serde_json::json!({
                    "term": "literal",
                    "type": type_id.clone(),
                    "value_kind": "bytes",
                    "value": "00ff"
                }),
                Some(&[0x00, 0xff][..]),
            ),
            (
                CheckedTerm::literal_json_object(type_id.clone(), r#"{"a":1}"#),
                serde_json::json!({
                    "term": "literal",
                    "type": type_id.clone(),
                    "value_kind": "json_object",
                    "value": r#"{"a":1}"#
                }),
                None,
            ),
        ];

        for (term, expected_wire, expected_value) in cases {
            let encoded = filament_canonical::to_vec(&term, filament_canonical::Limits::new(512))
                .expect("encode typed literal");
            assert_eq!(
                encoded,
                filament_canonical::to_vec(&expected_wire, filament_canonical::Limits::new(512))
                    .expect("encode expected wire")
            );
            let decoded: CheckedTerm = serde_json::from_slice(&encoded).expect("decode literal");
            let read = decoded
                .literal_read(
                    &crate::exact_fixture::bounds(),
                    &crate::exact_fixture::storage(),
                )
                .unwrap()
                .expect("typed literal")
                .value;
            match (read, expected_value) {
                (CheckedLiteralValue::Bytes(actual), Some(bytes)) => {
                    assert_eq!(actual.as_ref(), bytes)
                }
                (CheckedLiteralValue::JsonObject(actual), None) => assert_eq!(actual, r#"{"a":1}"#),
                (other, _) => panic!("unexpected literal carrier {other:?}"),
            }
        }

        for malformed in ["0", "0x00", "00 ff", "00FF", "gg"] {
            assert!(
                CheckedTerm::literal_bytes(type_id.clone(), malformed)
                    .literal_read(
                        &crate::exact_fixture::bounds(),
                        &crate::exact_fixture::storage()
                    )
                    .unwrap()
                    .is_none(),
                "malformed Bytes payload {malformed:?}"
            );
        }
        for malformed in [r#"{"a": 1}"#, r#"{"b":1,"a":1}"#, "", "{"] {
            assert!(
                CheckedTerm::literal_json_object(type_id.clone(), malformed)
                    .literal_read(
                        &crate::exact_fixture::bounds(),
                        &crate::exact_fixture::storage()
                    )
                    .unwrap()
                    .is_none(),
                "malformed JsonObject payload {malformed:?}"
            );
        }

        let wrong_wire_kind = serde_json::from_str::<CheckedTerm>(
            r#"{"term":"literal","type":{"package":"p","path":[],"ordinal":0},"value_kind":"future_kind","value":"00"}"#,
        );
        assert!(wrong_wire_kind.is_err(), "unknown literal kind is refused");
        let unknown_field = serde_json::from_str::<CheckedTerm>(
            r#"{"term":"literal","type":{"package":"p","path":[],"ordinal":0},"value_kind":"bytes","value":"00","extra":true}"#,
        );
        assert!(unknown_field.is_err(), "unknown literal field is refused");
    }

    #[trace("FSpec-FR-322-AC-553")]
    #[test]
    fn model_correspondence_members_encode_canonically_from_owned_and_borrowed_values() {
        let borrowed_value = String::from("literal");
        let borrowed = CheckedCompactModelCorrespondenceMember {
            type_ref: 7,
            value: borrowed_value.as_str(),
        };
        assert_eq!(
            filament_canonical::to_vec(&borrowed, filament_canonical::Limits::new(256))
                .expect("encode borrowed compact member"),
            br#"{"type_ref":7,"value":"literal"}"#
        );

        let owned = CheckedModelCorrespondenceMember {
            type_ref: 7,
            value: serde_json::from_str("\"literal\"").expect("checked JSON value"),
        };
        assert_eq!(
            filament_canonical::to_vec(&owned, filament_canonical::Limits::new(256))
                .expect("encode checked member"),
            br#"{"type_ref":7,"value":"literal"}"#
        );

        let type_id = CheckedNodeId {
            package: "types".into(),
            path: vec![CheckedNodePathSegment::Name("Text".into())],
            ordinal: 0,
        };
        let term = CheckedTerm::ModelCorrespondence {
            literal_types: vec![type_id.clone()],
            members: vec![CheckedModelCorrespondenceMember {
                type_ref: 0,
                value: serde_json::from_str("\"literal\"").expect("checked JSON value"),
            }],
        };
        let read = term
            .model_correspondence_member_read(
                0,
                LiteralKind::Text,
                &crate::exact_fixture::bounds(),
                &crate::exact_fixture::storage(),
            )
            .unwrap()
            .expect("read typed correspondence member");
        assert_eq!(read.type_id, &type_id);
        assert_eq!(read.kind, LiteralKind::Text);
        assert_eq!(read.value, CheckedLiteralValue::Text("literal"));
        assert!(term
            .model_correspondence_member_read(
                0,
                LiteralKind::Boolean,
                &crate::exact_fixture::bounds(),
                &crate::exact_fixture::storage()
            )
            .unwrap()
            .is_none());
        assert!(term
            .model_correspondence_member_read(
                1,
                LiteralKind::Text,
                &crate::exact_fixture::bounds(),
                &crate::exact_fixture::storage()
            )
            .unwrap()
            .is_none());
    }

    fn form_id(name: &str) -> CheckedNodeId {
        CheckedNodeId {
            package: "form".into(),
            path: vec![CheckedNodePathSegment::Name(name.into())],
            ordinal: 0,
        }
    }

    fn form_of(
        member: CheckedOperationMember,
        execution_point: Option<ExecutionPoint>,
    ) -> CheckedApplicationOperationForm {
        CheckedApplicationOperationForm {
            identity: "filament.op.test.member".into(),
            laws: Vec::new(),
            mode: None,
            member: Some(member),
            execution_point,
            leaves: Vec::new(),
        }
    }

    /// FR-038-AC-644: every member kind writes the closed wire member, and the
    /// strict read of that write is the same operation and the same typed member.
    #[trace("FR-038-AC-644", "FR-038-AC-646")]
    #[test]
    fn typed_member_write_then_strict_read_round_trips_every_kind() {
        use super::decode_standalone_integer;
        use crate::identity::ExecutionPointName;
        let declaration = form_id("decl");
        let big = decode_standalone_integer("18446744073709551616").unwrap();
        let timed = |n: u64| CheckedOperationRational {
            numerator: decode_standalone_integer(&n.to_string()).unwrap(),
            denominator: decode_standalone_integer("2").unwrap(),
        };
        let cases: Vec<(CheckedOperationMember, Option<ExecutionPoint>, Value)> = vec![
            (
                CheckedOperationMember::Field {
                    declaration: declaration.clone(),
                    name: "f".into(),
                    read_form: Some(CheckedFieldReadForm::ExplicitDeref),
                    population: Some(form_id("pop")),
                },
                None,
                json!({"kind":"field","declaration":declaration,"name":"f",
                    "population":form_id("pop"),"read_form":"explicit_deref"}),
            ),
            (
                CheckedOperationMember::Field {
                    declaration: declaration.clone(),
                    name: "f".into(),
                    read_form: None,
                    population: None,
                },
                None,
                json!({"kind":"field","declaration":declaration,"name":"f"}),
            ),
            (
                CheckedOperationMember::Position {
                    declaration: declaration.clone(),
                    position: decode_standalone_integer("2").unwrap(),
                },
                None,
                json!({"kind":"position","declaration":declaration,"position":2}),
            ),
            (
                CheckedOperationMember::Position {
                    declaration: declaration.clone(),
                    position: decode_standalone_integer("9007199254740991").unwrap(),
                },
                None,
                json!({"kind":"position","declaration":declaration,
                    "position":9007199254740991_u64}),
            ),
            (
                CheckedOperationMember::Position {
                    declaration: declaration.clone(),
                    position: decode_standalone_integer("9007199254740992").unwrap(),
                },
                None,
                json!({"kind":"position","declaration":declaration,
                    "position":"9007199254740992"}),
            ),
            (
                CheckedOperationMember::Position {
                    declaration: declaration.clone(),
                    position: big.clone(),
                },
                None,
                json!({"kind":"position","declaration":declaration,
                    "position":"18446744073709551616"}),
            ),
            (
                CheckedOperationMember::Element {
                    declaration: declaration.clone(),
                },
                None,
                json!({"kind":"element","declaration":declaration}),
            ),
            (
                CheckedOperationMember::RelationshipEnd {
                    declaration: declaration.clone(),
                    name: "end".into(),
                    destination_type: form_id("dest"),
                    population: Some(form_id("pop")),
                },
                None,
                json!({"kind":"relationship_end","declaration":declaration,"name":"end",
                    "destination_type":form_id("dest"),"population":form_id("pop")}),
            ),
            (
                CheckedOperationMember::Operation {
                    declaration: declaration.clone(),
                    name: "op".into(),
                },
                None,
                json!({"kind":"operation","declaration":declaration,"name":"op"}),
            ),
            (
                CheckedOperationMember::History {
                    declaration: declaration.clone(),
                    name: "h".into(),
                },
                None,
                json!({"kind":"history","declaration":declaration,"name":"h"}),
            ),
            (
                CheckedOperationMember::TypeArgument {
                    declaration: declaration.clone(),
                    alias: Some(CheckedTypeArgumentAlias {
                        package: "p".into(),
                        node: "ix://p/a".into(),
                    }),
                },
                None,
                json!({"kind":"type_argument","declaration":declaration,
                    "alias":{"package":"p","node":"ix://p/a"}}),
            ),
            (
                CheckedOperationMember::ProfileOperator {
                    operator: Some("add".into()),
                },
                None,
                json!({"kind":"profile_operator","operator":"add"}),
            ),
            (
                CheckedOperationMember::StepIdentityComponent {
                    name: "index".into(),
                },
                None,
                json!({"kind":"step_identity_component","name":"index"}),
            ),
            (
                CheckedOperationMember::StateClause {
                    clause: StateClauseKind::Precondition,
                    imported_operation: None,
                },
                Some(ExecutionPoint::Pre {
                    operation: ExecutionPointName::new("go").expect("name"),
                }),
                json!({"kind":"state_clause","clause":"precondition",
                    "execution_point":{"kind":"pre","operation":"go"}}),
            ),
            (
                CheckedOperationMember::TemporalInterval {
                    interval: Some(CheckedOperationInterval::Integer {
                        lower: decode_standalone_integer("1").unwrap(),
                        upper: None,
                    }),
                },
                None,
                json!({"kind":"temporal_interval","interval":{"lower":"1","upper":null}}),
            ),
            (
                CheckedOperationMember::TemporalInterval {
                    interval: Some(CheckedOperationInterval::Timed {
                        lower: timed(1),
                        upper: Some(timed(3)),
                        lower_end: CheckedIntervalEnd::Closed,
                        upper_end: CheckedIntervalEnd::Open,
                    }),
                },
                None,
                json!({"kind":"temporal_interval","interval":{
                    "lower":{"numerator":"1","denominator":"2"},"lower_end":"closed",
                    "upper":{"numerator":"3","denominator":"2"},"upper_end":"open"}}),
            ),
            (
                CheckedOperationMember::Fairness {
                    fairness_kind: CheckedFairnessKind::Strong,
                    granularity: CheckedFairnessGranularity::Each,
                    target: CheckedFairnessTarget::ParallelBranch {
                        parallel: form_id("par"),
                        branch: "left".into(),
                    },
                },
                None,
                json!({"kind":"fairness","fairness_kind":"strong","granularity":"each",
                    "target":{"kind":"parallel_branch","parallel":form_id("par"),"branch":"left"}}),
            ),
        ];
        for (member, point, wire) in cases {
            let operation = CheckedApplicationOperation::from_form(&form_of(member.clone(), point))
                .expect("typed form writes");
            let written = serde_json::to_value(&operation).expect("operation wire");
            assert_eq!(written["member"], wire, "wire bytes of {member:?}");
            let read: CheckedApplicationOperation =
                serde_json::from_value(written).expect("strict read of the write");
            assert_eq!(read, operation, "operation of {member:?}");
            // The typed member through the production strict typed reader.
            let record = &read.record;
            let node = super::super::TermNode::of(record.member.as_ref().expect("member"));
            let bounds = crate::exact_fixture::bounds();
            let storage = filament_exact::StorageBudget::new(
                filament_exact::StorageClass::Workspace,
                u64::MAX,
            );
            let typed = CheckedOperationMember::from_validated_node(
                node,
                &record.member_ids,
                &mut super::super::ReadContext::bounded(&bounds, &storage),
            )
            .expect("unmetered read")
            .expect("admitted typed member");
            assert_eq!(typed, member, "typed member read back by the reader");
            assert_eq!(
                CheckedOperationMember::from_validated_value(&wire),
                Some(member),
                "the test-only value reader agrees"
            );
        }
    }

    /// FR-038-AC-644: a point with no state clause to carry it is refused, and
    /// a typed member rewrites through the one node-id mapping.
    #[trace("FR-038-AC-647")]
    #[test]
    fn typed_member_form_refuses_a_stray_point_and_maps_population() {
        use crate::identity::ExecutionPointName;
        let stray = form_of(
            CheckedOperationMember::Element {
                declaration: form_id("decl"),
            },
            Some(ExecutionPoint::Pre {
                operation: ExecutionPointName::new("go").expect("name"),
            }),
        );
        assert!(CheckedApplicationOperation::from_form(&stray).is_err());
        let mut member = CheckedOperationMember::Field {
            declaration: form_id("decl"),
            name: "f".into(),
            read_form: None,
            population: Some(form_id("pop")),
        };
        let mut seen = Vec::new();
        member
            .map_node_ids(|id| {
                seen.push(id.clone());
                Some(form_id("new"))
            })
            .expect("mapped");
        assert_eq!(seen, vec![form_id("decl"), form_id("pop")]);
        assert_eq!(
            member,
            CheckedOperationMember::Field {
                declaration: form_id("new"),
                name: "f".into(),
                read_form: None,
                population: Some(form_id("new")),
            }
        );
    }

    /// FR-322-AC-291: ordinals count per application and occurrence, across rows.
    #[trace("FR-322-AC-291", "FR-038-AC-645")]
    #[test]
    fn term_ordinals_count_per_application_and_occurrence() {
        use crate::checked_package::shared::{CheckedOccurrence, CheckedOccurrenceRole};
        let (a, b) = (form_id("a"), form_id("b"));
        let expression = CheckedOccurrence {
            role: CheckedOccurrenceRole::Expression,
            ordinal: 0,
        };
        let other = CheckedOccurrence {
            ordinal: 1,
            ..expression.clone()
        };
        let keys = [
            (&a, &expression),
            (&a, &expression),
            (&b, &expression),
            (&a, &other),
            (&a, &expression),
        ];
        assert_eq!(term_ordinals(keys), vec![0, 1, 0, 0, 2]);
        assert_eq!(term_ordinals(std::iter::empty()), Vec::<u64>::new());
    }

    use super::{
        term_ordinals, CheckedApplicationOperationForm, CheckedCompactModelCorrespondenceMember,
        CheckedFieldReadForm, CheckedIntervalEnd, CheckedLiteralValue,
        CheckedModelCorrespondenceMember, CheckedOperationInterval, CheckedOperationRational,
        CheckedTypeArgumentAlias, LiteralKind, StateClauseKind,
    };
    use super::{
        ApplicationOperator, CheckedApplicationOperation, CheckedBindingName,
        CheckedBindingNameKind, CheckedFairnessGranularity, CheckedFairnessKind,
        CheckedFairnessTarget, CheckedOperationMember, CheckedOperationRecord,
        CheckedOperationViews, CheckedTerm, ExecutionPoint, TermConversionCause,
    };
    use crate::checked_package::shared::{CheckedNodeId, CheckedNodePathSegment};
    use filament_canonical::{to_vec, Limits};
    use ix_trace_rs::trace;
    use serde_json::Value;
    use serde_json::{error::Category, json};

    /// The record and its member keys are decoded from retained views; every
    /// requested string and vector block is reserved before allocation.
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn operation_document_decode_allocates_only_reserved_storage() {
        use super::super::read_charge::Site;
        use super::super::{CheckedJson, PackageReadStage, ReadContext, TermNode};
        let id = json!({"package":"record-test", "path":["decl", {"operand":0}], "ordinal":0});
        for (identity, member, has_point) in [
            (
                "test.operation",
                json!({"kind":"field", "declaration":id, "name":"count"}),
                false,
            ),
            (
                "filament.op.state.clause",
                json!({"kind":"state_clause", "clause":"invariant", "execution_point":{"kind":"initialization", "name":"Start"}}),
                true,
            ),
        ] {
            let value = json!({"term":"application", "operator":"unary", "operation":{
                "identity":identity, "laws":[{"role":"text_profile", "definition":{"authority":"test", "identity":"profile"}}],
                "mode":{"kind":"text_profile", "value":"nfc"}, "member":member, "leaves":[]
            }, "result_type":id, "arguments":[]});
            let json = CheckedJson::from_serializable(&value).expect("canonical application");
            let run = |limit| {
                let bounds = crate::exact_fixture::bounds();
                let storage = filament_exact::StorageBudget::new(
                    filament_exact::StorageClass::Workspace,
                    limit,
                );
                let mut budget = ReadContext::bounded(&bounds, &storage);
                let mut result = None;
                let allocated = allocation_counter::measure(|| {
                    result = Some(TermNode::of(&json).decode_in(
                        json.document(),
                        &mut budget,
                        Site::new(PackageReadStage::Graph, 7, "application"),
                        &[crate::CheckedOperandEntry::Node(9)],
                    ));
                })
                .bytes_total;
                (
                    result.expect("decode ran"),
                    allocated,
                    budget.read_allocation_mark(),
                )
            };
            let (result, allocated, charged) = run(u64::MAX);
            let term = result.expect("sufficient budget").expect("closed term");
            let CheckedTerm::Application { operation, .. } = &term else {
                panic!("application");
            };
            assert_eq!(operation.identity(), Some(identity));
            assert_eq!(operation.execution_point().is_some(), has_point);
            assert_eq!(operation.member_key("declaration").is_some(), !has_point);
            if let Some(key) = operation.member_key("declaration") {
                assert!(
                    matches!(key.path.last(), Some(CheckedNodePathSegment::Index(9))),
                    "member operand slot resolves through its application's row: {key:?}"
                );
            }
            assert!(charged > 0);
            assert_eq!(
                allocated, charged,
                "{identity}: every owned record field was reserved"
            );
            assert!(matches!(run(charged).0, Ok(Ok(_))));
            assert!(
                run(charged - 1).0.is_err(),
                "one byte short cannot complete the decode"
            );
        }
    }

    #[trace("FR-048-AC-7")]
    #[test]
    fn application_member_rewrite_keeps_wire_and_admitted_views_in_step() {
        let original = CheckedNodeId {
            package: "operation-map".into(),
            path: vec![CheckedNodePathSegment::Name("old".into())],
            ordinal: 0,
        };
        let replacement = CheckedNodeId {
            package: original.package.clone(),
            path: vec![CheckedNodePathSegment::Name("new".into())],
            ordinal: original.ordinal,
        };
        let member = CheckedOperationMember::Field {
            declaration: original.clone(),
            name: "field".into(),
            read_form: None,
            population: None,
        };
        let operation = CheckedApplicationOperation {
            record: json!({
                "identity": "filament.op.field.read", "laws": [], "mode": null,
                "member": {"kind": "field", "declaration": original, "name": "field"},
                "leaves": []
            })
            .try_into()
            .expect("closed operation fixture"),
            execution_point: None,
            views: Some(CheckedOperationViews {
                record: Some(Box::new(CheckedOperationRecord {
                    identity: "filament.op.field.read".into(),
                    mode: None,
                    laws: Vec::new(),
                    member: Some(member),
                    constraints: Vec::new(),
                    leaves: Vec::new(),
                })),
                projection_field: Some((original.clone(), "field".into())),
                member_declaration: Some(original.clone()),
                ..CheckedOperationViews::default()
            }),
            #[cfg(feature = "test-support")]
            test_fixture: false,
        };
        let mut term = CheckedTerm::Application {
            operator: ApplicationOperator::Call,
            operation,
            result_type: original.clone(),
            arguments: Vec::new(),
            temporal_profile: None,
        };
        let mut visits = 0;
        term.map_node_ids(|id| {
            assert_eq!(id, &original);
            visits += 1;
            Some(replacement.clone())
        });
        assert_eq!(visits, 2, "member and result are distinct logical slots");
        let CheckedTerm::Application {
            operation,
            result_type,
            ..
        } = &term
        else {
            panic!("application changed form");
        };
        assert_eq!(result_type, &replacement);
        assert_eq!(operation.member_declaration(), Ok(Some(&replacement)));
        assert_eq!(
            operation.projection_field(),
            Ok(Some((&replacement, "field")))
        );
        assert!(matches!(operation.read().expect("admitted view").member,
            Some(CheckedOperationMember::Field { declaration, .. }) if declaration == &replacement));
        assert_eq!(
            serde_json::to_value(operation).expect("operation wire")["member"]["declaration"],
            serde_json::to_value(&replacement).expect("node ID wire")
        );
    }

    #[trace("FR-048-AC-7")]
    #[test]
    fn relationship_end_uses_one_callback_per_member_slot() {
        let original = CheckedNodeId {
            package: "operation-map".into(),
            path: vec![
                CheckedNodePathSegment::Name("shared".into()),
                CheckedNodePathSegment::Node(std::sync::Arc::new(CheckedNodeId {
                    package: "operation-map".into(),
                    path: vec![CheckedNodePathSegment::Name("nested".into())],
                    ordinal: 0,
                })),
            ],
            ordinal: 0,
        };
        let member = CheckedOperationMember::RelationshipEnd {
            declaration: original.clone(),
            name: "original".into(),
            destination_type: original.clone(),
            population: Some(original.clone()),
        };
        let operation = CheckedApplicationOperation {
            record: json!({
                "identity": "filament.op.relationship.read", "laws": [], "mode": null,
                "member": {"kind": "relationship_end", "declaration": original,
                    "name": "original", "destination_type": original, "population": original},
                "leaves": []
            })
            .try_into()
            .expect("closed operation fixture"),
            execution_point: None,
            views: Some(CheckedOperationViews {
                record: Some(Box::new(CheckedOperationRecord {
                    identity: "filament.op.relationship.read".into(),
                    mode: None,
                    laws: Vec::new(),
                    member: Some(member),
                    constraints: Vec::new(),
                    leaves: Vec::new(),
                })),
                member_declaration: Some(original.clone()),
                ..CheckedOperationViews::default()
            }),
            #[cfg(feature = "test-support")]
            test_fixture: false,
        };
        let mut term = CheckedTerm::Application {
            operator: ApplicationOperator::Call,
            operation,
            result_type: original.clone(),
            arguments: Vec::new(),
            temporal_profile: None,
        };
        let mut visits = 0;
        term.map_node_ids(|seen| {
            assert_eq!(seen, &original);
            visits += 1;
            Some(CheckedNodeId {
                package: original.package.clone(),
                path: original.path.clone(),
                ordinal: visits,
            })
        });
        assert_eq!(visits, 4, "three member slots and the result type");
        let CheckedTerm::Application {
            operation,
            result_type,
            ..
        } = &term
        else {
            panic!("application changed form");
        };
        let read = operation.read().expect("admitted operation view");
        let Some(CheckedOperationMember::RelationshipEnd {
            declaration,
            destination_type,
            population: Some(population),
            name,
        }) = read.member
        else {
            panic!("relationship member changed form");
        };
        assert_eq!(
            (
                declaration.ordinal,
                destination_type.ordinal,
                population.ordinal
            ),
            (1, 2, 3)
        );
        assert_eq!(result_type.ordinal, 4);
        let wire = serde_json::to_value(operation.record()).expect("operation record");
        assert_eq!(
            [
                &wire["member"]["declaration"]["ordinal"],
                &wire["member"]["destination_type"]["ordinal"],
                &wire["member"]["population"]["ordinal"],
            ],
            [&json!(1), &json!(2), &json!(3)],
            "the retained wire takes each slot's own replacement"
        );
        assert_eq!(operation.member_declaration(), Ok(Some(declaration)));
        assert_eq!(name.as_ref(), "original");
        let wire = serde_json::to_value(operation).expect("operation wire");
        for (field, id) in [
            ("declaration", declaration),
            ("destination_type", destination_type),
            ("population", population),
        ] {
            assert_eq!(
                wire["member"][field],
                serde_json::to_value(id).expect("node ID wire")
            );
        }
    }

    #[trace("FR-048-AC-7")]
    #[test]
    fn validated_member_views_retain_nested_structural_ids() {
        let nested = CheckedNodeId {
            package: "operation-map".into(),
            path: vec![
                CheckedNodePathSegment::Name("outer".into()),
                CheckedNodePathSegment::Node(std::sync::Arc::new(CheckedNodeId {
                    package: "operation-map".into(),
                    path: vec![CheckedNodePathSegment::Name("inner".into())],
                    ordinal: 0,
                })),
            ],
            ordinal: 1,
        };
        let relationship = json!({
            "kind": "relationship_end", "declaration": nested,
            "destination_type": nested, "population": nested, "name": "end"
        });
        assert!(
            matches!(CheckedOperationMember::from_validated_value(&relationship),
            Some(CheckedOperationMember::RelationshipEnd {
                declaration, destination_type, population: Some(population), name
            }) if declaration == nested && destination_type == nested
                && population == nested && name.as_ref() == "end")
        );
        let fairness = json!({
            "kind": "fairness", "fairness_kind": "weak", "granularity": "whole",
            "target": {"kind": "parallel_branch", "parallel": nested, "branch": "left"}
        });
        assert!(
            matches!(CheckedOperationMember::from_validated_value(&fairness),
            Some(CheckedOperationMember::Fairness {
                target: CheckedFairnessTarget::ParallelBranch { parallel, branch }, ..
            }) if parallel == nested && branch.as_ref() == "left")
        );
    }

    #[trace("FR-048-AC-7")]
    #[test]
    fn single_declaration_member_variants_map_nested_ids_once() {
        let original = CheckedNodeId {
            package: "member-map".into(),
            path: vec![
                CheckedNodePathSegment::Name("outer".into()),
                CheckedNodePathSegment::Node(std::sync::Arc::new(CheckedNodeId {
                    package: "member-map".into(),
                    path: vec![CheckedNodePathSegment::Name("inner".into())],
                    ordinal: 0,
                })),
            ],
            ordinal: 0,
        };
        let replacement = CheckedNodeId {
            package: "member-map".into(),
            path: vec![CheckedNodePathSegment::Name("replacement".into())],
            ordinal: 0,
        };
        for member_wire in [
            json!({"kind":"field", "declaration":original, "name":"named"}),
            json!({"kind":"position", "declaration":original, "position":"0"}),
            json!({"kind":"element", "declaration":original}),
            json!({"kind":"operation", "declaration":original, "name":"named"}),
            json!({"kind":"type_argument", "declaration":original}),
        ] {
            let member = CheckedOperationMember::from_validated_value(&member_wire)
                .expect("validated structural member");
            let mut operation = CheckedApplicationOperation {
                record: json!({"identity":"test", "laws":[], "mode":null,
                    "member":member_wire, "leaves":[]})
                .try_into()
                .expect("closed operation fixture"),
                execution_point: None,
                views: Some(CheckedOperationViews {
                    record: Some(Box::new(CheckedOperationRecord {
                        identity: "test".into(),
                        mode: None,
                        laws: Vec::new(),
                        member: Some(member),
                        constraints: Vec::new(),
                        leaves: Vec::new(),
                    })),
                    member_declaration: Some(original.clone()),
                    ..CheckedOperationViews::default()
                }),
                #[cfg(feature = "test-support")]
                test_fixture: false,
            };
            let mut visits = 0;
            super::map_operation_ids(&mut operation, &mut |seen| {
                assert_eq!(seen, &original);
                visits += 1;
                Some(replacement.clone())
            });
            assert_eq!(visits, 1);
            assert_eq!(operation.member_declaration(), Ok(Some(&replacement)));
            assert_eq!(
                serde_json::to_value(operation.record()).expect("operation record")["member"]
                    ["declaration"],
                json!(replacement)
            );
            let Some(mapped) = operation.read().unwrap().member else {
                panic!("mapped member view");
            };
            let declaration = match mapped {
                CheckedOperationMember::Field { declaration, .. }
                | CheckedOperationMember::Position { declaration, .. }
                | CheckedOperationMember::Element { declaration }
                | CheckedOperationMember::Operation { declaration, .. }
                | CheckedOperationMember::TypeArgument { declaration, .. } => declaration,
                _ => panic!("single-declaration member changed kind"),
            };
            assert_eq!(declaration, &replacement);
            assert_eq!(
                serde_json::to_value(operation.record()).expect("operation record")["member"]
                    ["name"],
                member_wire["name"]
            );
        }
    }

    #[trace("FR-040-AC-31", "FR-040-AC-32", "FR-040-AC-36")]
    #[test]
    fn anchor_point_is_a_closed_bare_typed_object() {
        for wire in [
            json!({"kind": "pre", "operation": "scaled"}),
            json!({"kind": "post", "operation": "scaled"}),
        ] {
            let point = ExecutionPoint::from_wire(&wire).expect("closed point");
            assert!(CheckedTerm::decode_admitted(&wire).is_err());
            assert_eq!(serde_json::to_value(&point).expect("serialize point"), wire);
            assert_eq!(
                to_vec(&point, Limits::new(u64::MAX)).expect("encode point"),
                to_vec(&wire, Limits::new(u64::MAX)).expect("encode wire")
            );
        }
        for malformed in [
            json!({"kind": "pre", "operation": ""}),
            json!({"kind": "pre", "operation": "scaled", "extra": true}),
            json!({"kind": "unknown", "operation": "scaled"}),
        ] {
            assert!(ExecutionPoint::from_wire(&malformed).is_none());
            assert!(CheckedTerm::decode_admitted(&malformed).is_err());
        }
    }
    #[trace("TC-460")]
    #[test]
    fn admitted_binding_name_retains_its_class_without_changing_wire_text() {
        let known: CheckedBindingName = serde_json::from_value(json!("parameters")).unwrap();
        assert_eq!(known.kind(), CheckedBindingNameKind::Parameters);
        assert_eq!(serde_json::to_value(&known).unwrap(), json!("parameters"));
        let open: CheckedBindingName = serde_json::from_value(json!("user-field")).unwrap();
        assert_eq!(open.kind(), CheckedBindingNameKind::Other("user-field"));
        assert_eq!(open.as_ref(), "user-field");
    }

    #[trace("TC-048")]
    #[test]
    fn checked_term_conversion_causes_distinguish_invalid_inputs() {
        let missing = CheckedTerm::decode_admitted(&json!({})).expect_err("missing term");
        let unknown =
            CheckedTerm::decode_admitted(&json!({"term":"not_a_term"})).expect_err("unknown term");
        assert_ne!(missing, unknown, "missing and unknown term causes differ");
        assert_eq!(missing, TermConversionCause::MissingTerm);
        assert_eq!(unknown, TermConversionCause::UnknownTerm);
        for (body, expected) in [
            (
                json!({"term":false}),
                TermConversionCause::MalformedMember {
                    member: "term",
                    category: Category::Data,
                },
            ),
            (
                json!({"term":"reference"}),
                TermConversionCause::MissingMember { member: "target" },
            ),
            (
                json!({"term":"reference","target":0}),
                TermConversionCause::MalformedMember {
                    member: "target",
                    category: Category::Data,
                },
            ),
            (
                json!({
                    "term":"reference",
                    "target":{"package":"p","path":["n"],"ordinal":0},
                    "members":[]
                }),
                TermConversionCause::MalformedMember {
                    member: "members",
                    category: Category::Data,
                },
            ),
            (
                json!({"term":"aggregate"}),
                TermConversionCause::MissingMember { member: "members" },
            ),
            (
                json!({"term":"aggregate","members":false}),
                TermConversionCause::MalformedMember {
                    member: "members",
                    category: Category::Data,
                },
            ),
            (
                json!({"term":"binding","name":"x"}),
                TermConversionCause::MissingMember { member: "value" },
            ),
        ] {
            assert_eq!(CheckedTerm::decode_admitted(&body), Err(expected), "{body}");
        }
    }

    #[trace("TC-048")]
    #[test]
    fn checked_term_conversion_keeps_member_and_child_failure_order() {
        assert_eq!(
            CheckedTerm::decode_admitted(&json!({"term":"binding","name":0,"value":{}})),
            Err(TermConversionCause::MalformedMember {
                member: "name",
                category: Category::Data,
            }),
            "the binding name is decoded before its value"
        );
        assert_eq!(
            CheckedTerm::decode_admitted(&json!({"term":"literal","type":false})),
            Err(TermConversionCause::MalformedMember {
                member: "type",
                category: Category::Data,
            }),
            "the malformed type precedes the absent literal kind"
        );
        for (members, expected) in [
            (
                json!([{"term":"unknown"}, {}]),
                TermConversionCause::UnknownTerm,
            ),
            (
                json!([{}, {"term":"unknown"}]),
                TermConversionCause::MissingTerm,
            ),
        ] {
            let aggregate = json!({"term":"aggregate","members":members});
            assert_eq!(CheckedTerm::decode_admitted(&aggregate), Err(expected));
            assert_eq!(
                CheckedTerm::decode_admitted(
                    &json!({"term":"binding","name":"x","value":aggregate})
                ),
                Err(expected),
                "a recursive binding preserves the first child's exact cause"
            );
        }
    }

    /// Deep typed terms use the existing canonical body vocabulary at arbitrary depth.
    /// Provenance: QSL-3310.
    #[ix_trace_rs::trace("FR-051-AC-4")]
    #[test]
    fn deeply_nested_checked_term_encodes_on_a_small_stack() {
        const NESTING: usize = 50_000;
        let node = CheckedNodeId {
            package: "deep-term".into(),
            path: Vec::new(),
            ordinal: 0,
        };
        let mut term = CheckedTerm::Reference { target: node };
        for _ in 0..NESTING {
            term = CheckedTerm::Aggregate {
                members: vec![term],
                temporal_profile: None,
            };
        }

        let encoded = std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(512 * 1024)
                .spawn_scoped(scope, || {
                    to_vec(&term, Limits::new(u64::MAX)).expect("deep term encodes")
                })
                .expect("small-stack thread starts")
                .join()
                .expect("deep encoding does not overflow the thread stack")
        });

        let aggregate_tag = b"\"term\":\"aggregate\"";
        assert_eq!(
            encoded
                .windows(aggregate_tag.len())
                .filter(|window| *window == aggregate_tag)
                .count(),
            NESTING,
            "every nested aggregate is present in the encoded bytes"
        );
    }

    #[trace("FR-349-AC-1")]
    #[test]
    fn checked_term_variants_round_trip_the_closed_wire_arms() {
        let node = json!({
            "package": "test-package", "path": ["node-a"], "ordinal": 0
        });
        let package = "dependency-package";
        let literal = json!({"term":"literal","type":node,"value_kind":"integer","value":"1"});
        let reference = json!({"term":"reference","target":node});
        let dependency = json!({"term":"dependency_reference","package":package,"node":node});
        let binding = json!({"term":"binding","name":"x","value":literal});
        let aggregate = json!({"term":"aggregate","members":[binding,reference,dependency]});
        let application = json!({
            "term":"application","operator":"binary",
            "operation":{"identity":"filament.op.test","laws":[],"mode":null,"member":null,"leaves":[]},
            "result_type":node,"arguments":[aggregate]
        });
        let frame = json!({
            "term":"frame","modifies":[],"creates":[],"deletes":[],"deletes_scoped":[]
        });
        let abstraction = json!({
            "term":"abstraction_relation","objects":[],"populations":[],"frames":[]
        });
        let refinement = json!({
            "term":"refinement", "name":"Refine", "abstract":node,
            "profile":{"authority":"test","identity":"trace"},
            "populations":[{"abstract":node,"concrete":node}],
            "objects":[{"abstract_type":node,"concrete_type":node,
                "fields":[{"name":"history","expression":reference}]}],
            "steps":[
                {"source_class":"finish","source_node":node,"target":{
                    "kind":"operation","operation":node,"target_type":node,"receiver":reference,
                    "arguments":[{"term":"open"},reference]}},
                {"source_class":"memory flush","target":{
                    "kind":"protocol_step","class":"memory flush",
                    "arguments":[{"term":"open"}]}},
                {"source_class":"memory read","target":{"kind":"stutter"}},
                {"source_class":"memory write","target":{"kind":"any"}}
            ],
            "histories":[{"concrete_type":node,"name":"history","type":node,
                "initial":literal,"updates":[{"operation":node,"expression":reference}]}],
            "assume":[{"operation":node,"kind":"weak","granularity":"each"}],
            "ensure":[{"operation":node,"kind":"strong","granularity":"whole"}],
            "protocol":node,"abstract_internal":["history"],
            "class_catalog":{"concrete":[{"class":"finish","node":node,
                "binder_types":[node]},{"class":"memory flush","memory_model":"tso"}],
                "abstract":[{"class":"finish","node":node,"binder_types":[node]}]}
        });
        let extension = json!({
            "term":"extension_form",
            "definition":{"authority":"test","identity":"extension"},
            "node_kind":"retention","clauses":[]
        });

        for (body, expected) in [
            (literal, "literal"),
            (reference, "reference"),
            (dependency, "dependency_reference"),
            (binding, "binding"),
            (aggregate, "aggregate"),
            (application, "application"),
            (frame, "frame"),
            (abstraction, "abstraction_relation"),
            (refinement, "refinement"),
            (extension, "extension_form"),
        ] {
            let term = CheckedTerm::decode_admitted(&body).expect("closed term");
            let actual = match &term {
                CheckedTerm::Literal { .. } => "literal",
                CheckedTerm::Reference { .. } => "reference",
                CheckedTerm::DependencyReference { .. } => "dependency_reference",
                CheckedTerm::Binding { .. } => "binding",
                CheckedTerm::Aggregate { .. } => "aggregate",
                CheckedTerm::Application { .. } => "application",
                CheckedTerm::Frame { .. } => "frame",
                CheckedTerm::AbstractionRelation { .. } => "abstraction_relation",
                CheckedTerm::ImplementationGuarantee { .. } => "implementation_guarantee",
                CheckedTerm::ComponentComposition { .. } => "component_composition",
                CheckedTerm::ModelCorrespondence { .. } => "model_correspondence",
                CheckedTerm::StepRead { .. } => "step-read",
                CheckedTerm::StepIdentityType { .. } => "step-identity-type",
                CheckedTerm::Refinement { .. } => "refinement",
                CheckedTerm::ExtensionForm { .. } => "extension_form",
                CheckedTerm::OperationAnchorBody(_) => "operation_anchor_body",
                CheckedTerm::NominalBody(_) => "nominal_body",
            };
            assert_eq!(actual, expected);
            if let CheckedTerm::Application { arguments, .. } = &term {
                let [CheckedTerm::Aggregate { members, .. }] = arguments.as_slice() else {
                    panic!("application argument must be a typed aggregate");
                };
                assert!(matches!(members[0], CheckedTerm::Binding { .. }));
                assert!(matches!(members[1], CheckedTerm::Reference { .. }));
                assert!(matches!(
                    members[2],
                    CheckedTerm::DependencyReference { .. }
                ));
            }
            assert_eq!(serde_json::to_value(&term).expect("term serializes"), body);
            assert_eq!(
                to_vec(&term, Limits::new(u64::MAX)).expect("term encodes"),
                to_vec(&body, Limits::new(u64::MAX)).expect("wire encodes"),
                "typed {expected} canonical bytes"
            );
        }
        assert!(
            CheckedTerm::decode_admitted(&json!({"term":"group_reference","ordinal":0})).is_err(),
            "an internal group reference cannot become a wire term"
        );
    }

    #[trace("FR-349-AC-1", "FR-349-AC-3")]
    #[test]
    fn public_producer_helpers_build_typed_terms_and_visit_reference_targets() {
        let node = serde_json::from_value(json!({
            "package": "test-package", "path": ["node-a"], "ordinal": 0
        }))
        .expect("node identity");
        let replacement: crate::checked_package::shared::CheckedNodeId =
            serde_json::from_value(json!({
                "package": "test-package", "path": ["node-b"], "ordinal": 0
            }))
            .expect("replacement identity");
        let mut body = CheckedTerm::aggregate(vec![
            CheckedTerm::binding("member", CheckedTerm::reference(node)),
            CheckedTerm::literal_text(replacement.clone(), "plain text"),
        ]);
        let targets = body.reference_targets();
        assert_eq!(targets.len(), 1);
        let old = targets[0].clone();
        body.replace_node_id(&old, &replacement);
        assert_eq!(body.reference_targets(), [&replacement]);
        let wire = serde_json::to_value(&body).expect("producer term serializes");
        assert_eq!(
            wire["members"][0]["value"]["target"]["path"],
            json!(["node-b"])
        );
        assert_eq!(wire["members"][1]["value"], "plain text");

        let refinement_wire = json!({
            "term":"refinement", "name":"Refine", "abstract":old,
            "profile":{"authority":"test","identity":"trace"},
            "populations":[],"objects":[],
            "steps":[{"source_class":"finish","source_node":old,
                "target":{"kind":"stutter"}}],
            "histories":[],"assume":[],"ensure":[],
            "class_catalog":{"concrete":[{"class":"finish","node":old,
                "binder_types":[old]}],"abstract":[]}
        });
        let mut refinement = CheckedTerm::decode_admitted(&refinement_wire)
            .expect("typed refinement through the admitted decoder");
        refinement.replace_node_id(&old, &replacement);
        let wire = serde_json::to_value(&refinement).expect("refinement serializes");
        let replacement_wire = serde_json::to_value(&replacement).expect("node serializes");
        assert_eq!(wire["abstract"], replacement_wire);
        assert_eq!(wire["steps"][0]["source_node"], replacement_wire);
        assert_eq!(
            wire["class_catalog"]["concrete"][0]["node"],
            replacement_wire
        );
        assert_eq!(
            wire["class_catalog"]["concrete"][0]["binder_types"][0],
            replacement_wire
        );
        assert_eq!(wire["steps"][0]["source_class"], "finish");
    }
    #[trace("TC-048", "FR-048-AC-7", "FR-038-AC-98", "FR-349-AC-9")]
    #[test]
    fn fairness_targets_map_one_identity_and_keep_all_views_in_sync() {
        let original = CheckedNodeId {
            package: "fair-map".into(),
            path: vec![
                CheckedNodePathSegment::Name("before".into()),
                CheckedNodePathSegment::Node(std::sync::Arc::new(CheckedNodeId {
                    package: "fair-map".into(),
                    path: vec![CheckedNodePathSegment::Name("nested".into())],
                    ordinal: 0,
                })),
            ],
            ordinal: 0,
        };
        let replacement = CheckedNodeId {
            package: original.package.clone(),
            path: vec![CheckedNodePathSegment::Name("after".into())],
            ordinal: 0,
        };
        let targets = [
            CheckedFairnessTarget::Operation {
                declaration: original.clone(),
                name: "step".into(),
            },
            CheckedFairnessTarget::ProtocolRoot {
                node: original.clone(),
            },
            CheckedFairnessTarget::AttemptNode {
                node: original.clone(),
            },
            CheckedFairnessTarget::ParallelBranch {
                parallel: original.clone(),
                branch: "left".into(),
            },
            CheckedFairnessTarget::CompensationTemplate {
                node: original.clone(),
            },
            CheckedFairnessTarget::HybridTransition {
                declaration: original.clone(),
                name: "Stopped".into(),
            },
        ];
        for target in targets {
            let declares = matches!(
                target,
                CheckedFairnessTarget::Operation { .. }
                    | CheckedFairnessTarget::HybridTransition { .. }
            );
            let operation = CheckedApplicationOperation {
                record: json!({"identity":"filament.op.temporal.fair", "laws":[], "mode":null, "member":{"kind":"fairness", "fairness_kind":"weak", "granularity":"whole", "target":target}, "leaves":[]}).try_into().expect("closed operation fixture"),
                execution_point: None,
                views: Some(CheckedOperationViews {
                    record: Some(Box::new(CheckedOperationRecord {
                        identity: "filament.op.temporal.fair".into(),
                        mode: None,
                        laws: Vec::new(),
                        member: Some(CheckedOperationMember::Fairness {
                            fairness_kind: CheckedFairnessKind::Weak,
                            granularity: CheckedFairnessGranularity::Whole,
                            target: target.clone(),
                        }),
                        constraints: Vec::new(),
                        leaves: Vec::new(),
                    })),
                    member_declaration: declares.then(|| original.clone()),
                    ..CheckedOperationViews::default()
                }),
                #[cfg(feature = "test-support")]
                test_fixture: false,
            };
            let mut term = CheckedTerm::Application {
                operator: ApplicationOperator::TemporalFairness,
                operation,
                result_type: original.clone(),
                arguments: Vec::new(),
                temporal_profile: None,
            };
            let mut visits = 0;
            term.map_node_ids(|id| {
                assert_eq!(id, &original);
                visits += 1;
                Some(replacement.clone())
            });
            assert_eq!(visits, 2, "one target slot and one result slot");
            let CheckedTerm::Application {
                operation,
                result_type,
                ..
            } = &term
            else {
                panic!("application")
            };
            assert_eq!(result_type, &replacement);
            assert_eq!(
                operation.member_declaration().unwrap(),
                declares.then_some(&replacement)
            );
            let Some(CheckedOperationMember::Fairness { target: mapped, .. }) =
                operation.read().unwrap().member
            else {
                panic!("fairness")
            };
            let mut expected = target;
            *expected.node_mut() = replacement.clone();
            assert_eq!(mapped, &expected);
            assert_eq!(
                serde_json::to_value(mapped).unwrap(),
                serde_json::to_value(operation.record()).expect("operation record")["member"]
                    ["target"]
            );
        }
    }
}

#[cfg(test)]
mod selected_edge_budget_tests {
    use super::{CheckedTerm, SelectedTermVisit};
    use crate::checked_package::v2::{CheckedNodeId, CheckedNodePathSegment};

    /// A deeply nested aggregate is walked on an explicit worklist: every
    /// nested term and the reference at its centre are visited in order.
    #[ix_trace_rs::trace("TC-470", "FR-360-AC-2", "FR-360-AC-3")]
    #[test]
    fn selected_edge_walk_visits_every_nested_term_without_recursion() {
        let id = CheckedNodeId {
            package: "test/package".into(),
            path: vec![CheckedNodePathSegment::Name("nested".into())],
            ordinal: 0,
        };
        let mut term = CheckedTerm::reference(id.clone());
        for _ in 0..64 {
            term = CheckedTerm::aggregate(vec![term]);
        }
        let mut terms = 0;
        term.visit_selected_edges(&id, |event| {
            if matches!(event, SelectedTermVisit::Term) {
                terms += 1;
            }
            Ok::<_, ()>(())
        })
        .unwrap();
        assert_eq!(terms, 65);
    }
}

#[cfg(test)]
mod member_projection_tests {
    use super::*;
    use ix_trace_rs::trace;
    fn id(index: u64) -> CheckedNodeId {
        CheckedNodeId {
            package: "p".into(),
            path: vec![CheckedNodePathSegment::Index(index)],
            ordinal: 0,
        }
    }
    fn operation(path: serde_json::Value) -> CheckedApplicationOperation {
        serde_json::from_value(serde_json::json!({"identity":"filament.op.numeric.convert","laws":[],"mode":null,"member":{"kind":"type_argument","declaration":{"package":"p","path":[path],"ordinal":0}},"leaves":[]})).expect("operation")
    }
    #[test]
    #[trace("TC-472", "FR-038-AC-512")]
    fn operation_member_equality_and_encoding_use_typed_row_resolved_ids() {
        let mut wire = operation(serde_json::json!({"operand":0}));
        wire.record.member_ids.declaration = Some(id(2));
        let indexed = operation(serde_json::json!({"node":2}));
        assert!(wire.views.is_none() && indexed.views.is_none());
        let measured = allocation_counter::measure(|| assert_eq!(wire, indexed));
        assert_eq!(measured.bytes_total, 0);
        let expected = serde_json::to_value(&indexed).expect("serialize indexed");
        assert_eq!(
            serde_json::to_value(&wire).expect("serialize wire"),
            expected
        );
        assert_eq!(
            filament_canonical::to_vec(&wire, filament_canonical::Limits::new(4096))
                .expect("encode"),
            filament_canonical::to_vec(&indexed, filament_canonical::Limits::new(4096))
                .expect("encode indexed")
        );
        let other = operation(serde_json::json!({"node":3}));
        assert_ne!(wire, other);
        let mut other_mode = indexed.clone();
        other_mode.record.mode = Some(CheckedOperationModeWire {
            kind: "rounding".into(),
            value: "exact".into(),
        });
        assert_ne!(wire, other_mode);
        map_operation_ids(&mut wire, &mut |old| (old == &id(2)).then(|| id(7)));
        let projected = operation(serde_json::json!({"node":7}));
        assert_eq!(wire, projected);
        assert_eq!(
            serde_json::to_value(&wire).expect("serialize mapped"),
            serde_json::to_value(&projected).expect("serialize projected")
        );
    }
}
