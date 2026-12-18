//! Typed destination end of an admitted relationship navigation or reachability application.

use super::model_members::SelectedEnds;
use super::{CheckedNodeId, CheckedPackageV2};
use ix_trace_rs::implements;
#[cfg(test)]
use serde_json::Value;
use thiserror::Error;

/// The relationship end a navigate or reaches application names, as the reader resolved it.
///
/// `destination_type` is the structural ID supplied by the admitted operation
/// member; the graph need not hold that node.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedRelationshipEnd {
    /// The application node that was read.
    pub application: CheckedNodeId,
    /// The relationship declaration node the application names.
    pub relationship: CheckedNodeId,
    /// The destination end's authored role; `None` when it carries none.
    pub role: Option<Box<str>>,
    /// The supplied structural ID of the destination end's type.
    pub destination_type: CheckedNodeId,
    /// The destination end's declared lower bound.
    pub lower: u64,
    /// The destination end's declared upper bound; `None` when unbounded.
    pub upper: Option<u64>,
    /// Whether the destination end is declared ordered.
    pub ordered: bool,
    /// Whether the destination end is declared unique.
    pub unique: bool,
    /// Whether the application names the source end's role (destination is
    /// the target end) rather than the target end's role.
    pub forward: bool,
}

/// Direction and destination uniqueness for a consumer that needs no owned identifiers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CheckedRelationshipEndFlags {
    /// Whether the application names the source role and traverses to the target end.
    pub forward: bool,
    /// Whether the destination multiplicity requires unique values.
    pub unique: bool,
}

struct ResolvedEnd<'a> {
    relationship: &'a CheckedNodeId,
    destination_type: &'a CheckedNodeId,
    ends: SelectedEnds<'a>,
}

/// Why an application's relationship end cannot be read.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum CheckedRelationshipEndError {
    /// The requested node is absent or outside the accessor's identity domain.
    #[error("unknown checked node")]
    UnknownNode,
    /// The body root is neither a relationship navigation nor a relationship reach.
    #[error("checked node is not a navigate or reaches application")]
    NotReachesApplication,
    /// The application's member no longer resolves to a retained relationship
    /// end as admission resolved it.
    #[error("application's relationship end is unresolved")]
    UnresolvedEnd,
}

/// Why a node did not resolve to the requested application kind.
pub(super) enum ReachesLookup {
    /// The id is absent from the graph.
    Unknown,
    /// The node's body root is outside the requested operation set.
    NotReaches,
}

impl CheckedPackageV2 {
    /// The node `id` when its body root is a `filament.op.model.reaches` or
    /// `filament.op.model.reaches_field` application.
    pub(super) fn reaches_or_field_application(
        &self,
        id: &CheckedNodeId,
    ) -> Result<&super::typed_terms::CheckedApplicationOperation, ReachesLookup> {
        self.application_of_operations(
            id,
            &[
                "filament.op.model.reaches",
                "filament.op.model.reaches_field",
            ],
        )
    }

    fn application_of_operations(
        &self,
        id: &CheckedNodeId,
        identities: &[&str],
    ) -> Result<&super::typed_terms::CheckedApplicationOperation, ReachesLookup> {
        self.node(id).ok_or(ReachesLookup::Unknown)?;
        let Some(super::CheckedTerm::Application { operation, .. }) = self.term(id) else {
            return Err(ReachesLookup::NotReaches);
        };
        operation
            .identity()
            .is_some_and(|identity| identities.contains(&identity))
            .then_some(operation)
            .ok_or(ReachesLookup::NotReaches)
    }

    /// Reads the destination end of an admitted `filament.op.model.reaches` or
    /// `filament.op.model.navigate` application from the retained relationship.
    ///
    /// `application` is the node whose body root is the application. The
    /// accessor charges no work and recomputes no identity. On failure this
    /// returns one typed error and no partial end.
    #[implements("FR-038-AC-264", "FR-038-AC-265")]
    pub fn relationship_end(
        &self,
        application: &CheckedNodeId,
    ) -> Result<CheckedRelationshipEnd, CheckedRelationshipEndError> {
        let ResolvedEnd {
            relationship,
            destination_type,
            ends:
                SelectedEnds {
                    destination,
                    forward,
                    ..
                },
        } = self.resolve_end(application)?;
        Ok(CheckedRelationshipEnd {
            application: application.clone(),
            relationship: relationship.clone(),
            role: destination.role.clone(),
            destination_type: destination_type.clone(),
            lower: destination.multiplicity.lower,
            upper: destination.multiplicity.upper,
            ordered: destination.multiplicity.ordered,
            unique: destination.multiplicity.unique,
            forward,
        })
    }

    /// Reads the same direction and uniqueness as [`Self::relationship_end`]
    /// without allocating or copying the application, declaration or role.
    /// Supply an id from [`Self::resolved_graph`]. A raw operand slot yields
    /// [`CheckedRelationshipEndError::UnknownNode`] without building a slot view.
    #[implements("FR-038-AC-264", "FR-038-AC-265")]
    pub fn relationship_end_flags(
        &self,
        application: &CheckedNodeId,
    ) -> Result<CheckedRelationshipEndFlags, CheckedRelationshipEndError> {
        if super::node_index::holds_slot(application) {
            return Err(CheckedRelationshipEndError::UnknownNode);
        }
        let ends = self.resolve_end(application)?.ends;
        Ok(CheckedRelationshipEndFlags {
            forward: ends.forward,
            unique: ends.destination.multiplicity.unique,
        })
    }

    #[implements("FR-038-AC-264", "FR-038-AC-265")]
    fn resolve_end(
        &self,
        application: &CheckedNodeId,
    ) -> Result<ResolvedEnd<'_>, CheckedRelationshipEndError> {
        use CheckedRelationshipEndError as Error;

        let node_at = |id: &CheckedNodeId| self.node(id);
        let operation = self
            .application_of_operations(
                application,
                &["filament.op.model.reaches", "filament.op.model.navigate"],
            )
            .map_err(|lookup| match lookup {
                ReachesLookup::Unknown => Error::UnknownNode,
                ReachesLookup::NotReaches => Error::NotReachesApplication,
            })?;
        if operation.member_text("kind") != Some("relationship_end") {
            return Err(Error::UnresolvedEnd);
        }
        let relationship = operation
            .member_key("declaration")
            .ok_or(Error::UnresolvedEnd)?;
        let destination_type = operation
            .member_key("destination_type")
            .ok_or(Error::UnresolvedEnd)?;
        let name = operation.member_name().ok_or(Error::UnresolvedEnd)?;
        let retained = node_at(relationship)
            .and_then(|declaration| {
                self.term(&declaration.node_id)
                    .and_then(|term| self.models.relationship(declaration, term))
            })
            .ok_or(Error::UnresolvedEnd)?;
        let ends = retained
            .declaration
            .select_ends(name)
            .map_err(|_| Error::UnresolvedEnd)?;
        Ok(ResolvedEnd {
            relationship,
            destination_type,
            ends,
        })
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::checked_package::v2::test_support::node_id;
    use crate::checked_package::v2::CheckedTerm;
    use crate::checked_package::v2::RetainedModels;
    use crate::{CheckedPackageEvidence, CheckedPackageReadLimits, CheckedPackageV2ReadResult};
    use ix_trace_rs::trace;
    use serde_json::json;
    use std::collections::BTreeMap;

    type Mutation = Box<dyn Fn(&mut CheckedPackageV2, &BTreeMap<char, CheckedNodeId>)>;

    const IDENTITY: &str = "acme/orders";
    const ORDER: &str = "ix://acme/orders/Order";
    const LINKS: &str = "ix://acme/orders/relationship/Order-links-Order";
    const SAME: &str = "ix://acme/orders/relationship/Order-same-Order";

    pub(in crate::checked_package::v2) fn raw_id(digit: char) -> Value {
        json!({"package":"placeholder", "path":[digit.to_string()], "ordinal":0})
    }

    fn end(role: &str, lower: u64, upper: u64, unique: bool) -> Value {
        json!({"type": ORDER, "role": role, "multiplicity":
            {"lower": lower, "upper": upper, "ordered": false, "unique": unique}})
    }

    fn relationship(identity: &str, source: Value, target: Value) -> Value {
        json!({"identity": identity, "category": "structural", "composite": false,
            "direction": "bidirectional", "sourceEnd": source, "targetEnd": target,
            "origin": {"source": {"sourceIdentity": ORDER, "path": "models/Order.md",
                "startLine": 1, "startColumn": 1}}})
    }

    /// The selected domain package: `Order` with a relationship of unequal
    /// ends (`links` -> `peer`) and one whose ends share the role `same`,
    /// which no application can name and be admitted.
    fn document() -> Value {
        json!({
            "contractVersion": "2.0.0",
            "package": {"identity": IDENTITY, "version": "1.0.0"},
            "constructs": [{
                "kind": {"module": "acme/orders", "name": "entity"},
                "construct": {"meaning": "filament.meaning.model.object-type/v1"},
            }],
            "types": [{
                "identity": ORDER, "displayName": "Order",
                "kind": {"module": "acme/orders", "name": "entity"},
                "roles": [], "constraints": [], "extensions": [], "unknownPolicy": "reject",
                "supertypes": [], "fields": [], "operations": [],
                "relationships": [
                    relationship(LINKS, end("links", 1, 1, false), end("peer", 2, 3, true)),
                    relationship(SAME, end("same", 1, 1, true), end("same", 1, 1, true)),
                ],
            }],
        })
    }

    fn replace_id(value: &mut Value, old: &Value, new: &Value) {
        if value == old {
            *value = new.clone();
            return;
        }
        match value {
            Value::Array(members) => {
                for member in members {
                    replace_id(member, old, new);
                }
            }
            Value::Object(members) => {
                for member in members.values_mut() {
                    replace_id(member, old, new);
                }
            }
            _ => {}
        }
    }

    /// A package admitted by the reader, with a model declaration node for
    /// `Order`, relation nodes for both relationships, and the reaches
    /// application `7` over `LINKS` naming role `links`. Structural node
    /// IDs are assigned in dependency order. Returns the admitted package
    /// and the placeholder-to-ID map.
    pub(in crate::checked_package::v2) fn admitted(
    ) -> (CheckedPackageV2, BTreeMap<char, CheckedNodeId>) {
        admitted_application(Application::Reaches)
    }

    enum Application {
        Reaches,
        Navigate,
    }

    fn admitted_application(
        kind: Application,
    ) -> (CheckedPackageV2, BTreeMap<char, CheckedNodeId>) {
        let mut arguments = vec![json!({"term":"reference", "target":raw_id('5')})];
        let (form, operator, identity, name, result) = match kind {
            Application::Reaches => {
                arguments.push(json!({"term":"reference", "target":raw_id('8')}));
                (
                    "reachability",
                    "reaches",
                    "filament.op.model.reaches",
                    "links",
                    '1',
                )
            }
            // Inverse navigation to the single-valued source end.
            Application::Navigate => ("query", "query", "filament.op.model.navigate", "peer", 'b'),
        };
        let empty = json!({"term": "aggregate", "members": []});
        let owner = |node: &str| json!({"kind": "model", "identity": IDENTITY, "node": node});
        let node = |digit, tag, form, ty, role, body: Value| {
            json!({"node_id": raw_id(digit), "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": tag, "semantic_form": form, "semantic_type": raw_id(ty),
                "dependencies": [], "occurrences": [{"role": role, "ordinal": 0}], "body": body})
        };
        let parameter = |name: &str| {
            json!({"term": "aggregate", "members": [
                {"term": "binding", "name": "name", "value":
                    {"term": "literal", "type": raw_id('3'), "value_kind": "text", "value": name}},
                {"term": "binding", "name": "level", "value":
                    {"term": "literal", "type": raw_id('2'), "value_kind": "integer", "value": "0"}},
            ]})
        };
        let mut nodes = vec![
            node('1', "scalar_type", "boolean", '1', "type", empty.clone()),
            node('2', "scalar_type", "integer", '2', "type", empty.clone()),
            node('3', "scalar_type", "text", '3', "type", empty.clone()),
            node('a', "model", "object_type", 'a', "type", empty.clone()),
            node(
                'b',
                "composite_type",
                "reference",
                'b',
                "type",
                json!({"term": "aggregate",
                "members": [{"term": "reference", "target": raw_id('a')}]}),
            ),
            node(
                '5',
                "value",
                "parameter",
                'b',
                "expression",
                parameter("left"),
            ),
            node(
                '8',
                "value",
                "parameter",
                'b',
                "expression",
                parameter("right"),
            ),
            node('c', "relation", "relationship", 'c', "type", empty.clone()),
            node('d', "relation", "relationship", 'd', "type", empty),
            node(
                '7',
                "expression",
                form,
                result,
                "expression",
                json!({
                    "term": "application", "operator": operator,
                    "operation": {"identity": identity, "laws": [], "mode": null,
                        "leaves": [], "member": {"kind": "relationship_end",
                            "declaration": raw_id('c'), "name": name,
                            "destination_type":raw_id('a')}},
                    "result_type": raw_id(result),
                    "arguments": arguments,
                }),
            ),
        ];
        for (digit, node_name) in [('a', ORDER), ('c', LINKS), ('d', SAME)] {
            let at = nodes
                .iter()
                .position(|n| n["node_id"] == raw_id(digit))
                .expect("node");
            nodes[at]["owner"] = owner(node_name);
            nodes[at]["occurrences"] = json!([{"role": "generated", "ordinal": 0}]);
        }
        let mut ids: BTreeMap<char, CheckedNodeId> = BTreeMap::new();
        for digit in ['1', '2', '3', 'a', 'b', '5', '8', 'c', 'd', '7'] {
            let fresh = match digit {
                '1' => {
                    json!({"package":"relationship-end", "path":["scalar_type","boolean"],"ordinal":0})
                }
                '2' => {
                    json!({"package":"relationship-end", "path":["scalar_type","integer"],"ordinal":0})
                }
                '3' => {
                    json!({"package":"relationship-end", "path":["scalar_type","text"],"ordinal":0})
                }
                'a' => {
                    json!({"package":IDENTITY, "path":["model","object_type",ORDER],"ordinal":0})
                }
                'b' => {
                    let target = nodes
                        .iter()
                        .position(|node| node["node_id"] == json!(ids[&'a']))
                        .expect("reference target is in this graph");
                    json!({"package":"relationship-end", "path":["composite_type","reference",{"node":target}],"ordinal":0})
                }
                'c' => {
                    json!({"package":IDENTITY, "path":["relation","relationship",LINKS],"ordinal":0})
                }
                'd' => {
                    json!({"package":IDENTITY, "path":["relation","relationship",SAME],"ordinal":0})
                }
                _ => {
                    json!({"package":"relationship-end", "path":["authored",digit.to_string()],"ordinal":0})
                }
            };
            for other in &mut nodes {
                replace_id(other, &raw_id(digit), &fresh);
            }
            ids.insert(digit, serde_json::from_value(fresh).expect("node id"));
        }
        let by_id = |digit: char| json!(ids[&digit]);
        fn position(nodes: &[Value], id: &Value) -> usize {
            nodes
                .iter()
                .position(|n| n["node_id"] == *id)
                .expect("node")
        }
        let at = position(&nodes, &by_id('b'));
        nodes[at]["dependencies"] = json!([by_id('a')]);
        let mut application_dependencies = vec![ids[&'5'].clone(), ids[&'c'].clone()];
        if matches!(kind, Application::Reaches) {
            application_dependencies.push(ids[&'8'].clone());
        }
        application_dependencies.sort();
        let at = position(&nodes, &by_id('7'));
        nodes[at]["dependencies"] = json!(application_dependencies);

        let document = document();
        let edition =
            json!({"role": "edition", "definition": {"authority": "test", "identity": "edition"}});
        let root_owner = json!({
            "kind": "model_root", "identity": IDENTITY,
        });
        let root_body = json!({"term": "aggregate", "members": []});
        let root_id =
            json!({"package":IDENTITY,"path":["model","model_root",IDENTITY],"ordinal":0});
        nodes.push(json!({
            "node_id": root_id, "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "model", "semantic_form": "model_root", "semantic_type": root_id,
            "dependencies": [], "occurrences": [{"role": "generated", "ordinal": 0}],
            "owner": root_owner, "body": root_body,
        }));
        let source = json!({"authority": "test", "identity": "relationship-end"});
        // FR-322 stage 5: every model declaration node (a model or relation
        // node with a model owner) has one `generated` ordinal-zero entry
        // carrying exactly its model root's regions.
        let root_at = nodes.len() - 1;
        let root_regions = json!([{"source": source, "start": root_at, "end": root_at + 1}]);
        let source_map: Vec<Value> = nodes
            .iter()
            .enumerate()
            .map(|(at, n)| {
                let regions = if n["owner"]["kind"] == "model" {
                    root_regions.clone()
                } else {
                    json!([{"source": source, "start": at, "end": at + 1}])
                };
                json!({"node_id": n["node_id"], "role": n["occurrences"][0]["role"], "ordinal": 0,
                    "regions": regions})
            })
            .collect();
        let wire = json!({
            "accounting_policy": "filament.value.accounting/v2",
            "contract_version": "filament.checked-package/v3", "name": "relationship-end",
            "lock": {"sources": [source], "edition": edition, "profile_selections": [{"role":"execution_accounting","definition":{"authority":"agent-ix","identity":"filament.value.accounting/v2"}}],
                "definition_selections": [], "required_features": [], "dependency_selections": []},
            "semantic_graph": {"graph_version": "filament.checked-semantic-graph/v2", "nodes": nodes},
            "source_map": source_map, "capability_report": [],
            "diagnostics": {"catalog": {"authority": "test", "identity": "diagnostics"},
                "entries": []},
        });
        let mut evidence = CheckedPackageEvidence::new();
        evidence
            .insert_domain_package_document(
                IDENTITY,
                serde_json::to_vec(&document).expect("document bytes"),
            )
            .expect("evidence");
        match CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &evidence,
        ) {
            CheckedPackageV2ReadResult::Admitted(package) => (*package, ids),
            other => panic!("the fixture must be reader-admitted before mutation: {other:?}"),
        }
    }

    /// The graph position of `id`.
    fn at(package: &CheckedPackageV2, id: &CheckedNodeId) -> usize {
        package.node_position(id).expect("indexed node")
    }

    fn operation<'a>(
        package: &'a mut CheckedPackageV2,
        ids: &BTreeMap<char, CheckedNodeId>,
    ) -> super::super::typed_terms::OperationRecordEdit<'a> {
        let position = at(package, &ids[&'7']);
        let super::super::CheckedTerm::Application { operation, .. } =
            &mut std::sync::Arc::make_mut(&mut package.wire)
                .semantic_graph
                .nodes[position]
                .body
        else {
            panic!("admitted reaches application term");
        };
        operation.record_mut()
    }

    /// The admitted application resolves to the retained destination end, and
    /// the retained record is outside package equality.
    #[trace("TC-048", "FR-038-AC-266")]
    #[test]
    fn tc_048_admitted_retention_is_read_and_outside_package_equality() {
        let (package, ids) = admitted();
        let forward = package.relationship_end(&ids[&'7']).expect("forward");
        assert_eq!(forward.relationship, ids[&'c']);
        assert_eq!(forward.destination_type, ids[&'a']);
        assert_eq!((forward.lower, forward.upper), (2, Some(3)));
        assert_eq!(forward.role.as_deref(), Some("peer"));
        assert!(forward.forward);
        assert_eq!(
            package.relationship_end_flags(&ids[&'7']),
            Ok(CheckedRelationshipEndFlags {
                forward: true,
                unique: true
            })
        );

        let mut inverse = package.clone();
        operation(&mut inverse, &ids)["member"]["name"] = json!("peer");
        let inverse = inverse.relationship_end(&ids[&'7']).expect("inverse");
        assert_eq!(
            (inverse.lower, inverse.upper, inverse.forward),
            (1, Some(1), false)
        );
        assert_eq!(inverse.role.as_deref(), Some("links"));
        assert_eq!(inverse.destination_type, ids[&'a']);

        let mut without_record = package.clone();
        without_record.models = RetainedModels::default().into();
        assert_eq!(package, without_record);
        assert_eq!(
            without_record.relationship_end(&ids[&'7']),
            Err(CheckedRelationshipEndError::UnresolvedEnd)
        );
    }

    #[trace("TC-048", "FR-038-AC-264")]
    #[test]
    fn tc_048_relationship_end_flags_allocate_nothing_on_first_successful_read() {
        let (reaches, reaches_ids) = admitted_application(Application::Reaches);
        let (navigate, navigate_ids) = admitted_application(Application::Navigate);
        for (package, application, expected) in [
            (
                &reaches,
                &reaches_ids[&'7'],
                CheckedRelationshipEndFlags {
                    forward: true,
                    unique: true,
                },
            ),
            (
                &navigate,
                &navigate_ids[&'7'],
                CheckedRelationshipEndFlags {
                    forward: false,
                    unique: false,
                },
            ),
        ] {
            let mut result = None;
            let allocations = allocation_counter::measure(|| {
                result = Some(package.relationship_end_flags(application));
            });
            assert_eq!(result, Some(Ok(expected)));
            assert_eq!(allocations.count_total, 0, "{expected:?}");
        }
    }

    #[trace("TC-048", "FR-038-AC-264")]
    #[test]
    fn tc_048_relationship_end_flags_refuse_raw_operand_slots_without_building_a_view() {
        let (package, ids) = admitted_application(Application::Navigate);
        let mut raw = ids[&'7'].clone();
        raw.path
            .push(super::super::CheckedNodePathSegment::Operand(0));
        assert_eq!(
            package.relationship_end_flags(&raw),
            Err(CheckedRelationshipEndError::UnknownNode)
        );
        assert!(package.slot_view.get().is_none());
    }

    #[trace("TC-048", "FR-038-AC-265")]
    #[test]
    fn tc_048_relationship_end_navigation_requires_the_retained_relationship() {
        let (mut package, ids) = admitted_application(Application::Navigate);
        let application = &ids[&'7'];
        let end = package
            .relationship_end(application)
            .expect("inverse navigation");
        assert!(!end.forward);
        assert_eq!(end.role.as_deref(), Some("links"));
        package.models = RetainedModels::default().into();
        assert_eq!(
            package.relationship_end_flags(application),
            Err(CheckedRelationshipEndError::UnresolvedEnd)
        );
        assert_eq!(
            package.relationship_end(application),
            Err(CheckedRelationshipEndError::UnresolvedEnd)
        );
    }

    /// Each state below mutates a reader-admitted application (or the
    /// relation node it names) after admission, so the lookup from
    /// `RetainedModels::new` through `RetainedModels::relationship` is run on
    /// the record admission built.
    #[trace("TC-048", "FR-038-AC-265")]
    #[test]
    fn tc_048_post_admission_mutations_of_an_admitted_application_refuse_unresolved_end() {
        let mutations: [(&str, Mutation); 11] = [
            (
                "member removed",
                Box::new(|p, ids| {
                    operation(p, ids)
                        .as_object_mut()
                        .expect("operation")
                        .remove("member");
                }),
            ),
            (
                "member null",
                Box::new(|p, ids| operation(p, ids)["member"] = Value::Null),
            ),
            (
                "member kind is not relationship_end",
                Box::new(|p, ids| operation(p, ids)["member"]["kind"] = json!("field")),
            ),
            (
                "declaration is not a node id",
                Box::new(|p, ids| operation(p, ids)["member"]["declaration"] = json!(7)),
            ),
            (
                "declaration names a node outside the declaration index",
                Box::new(|p, ids| operation(p, ids)["member"]["declaration"] = json!(ids[&'1'])),
            ),
            (
                "declaration names an indexed declaration of another form",
                Box::new(|p, ids| operation(p, ids)["member"]["declaration"] = json!(ids[&'a'])),
            ),
            (
                "declaration node no longer has the declaration shape",
                Box::new(|p, ids| {
                    let position = at(p, &ids[&'c']);
                    std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[position].body =
                        CheckedTerm::Aggregate {
                            members: vec![CheckedTerm::Reference {
                                target: ids[&'1'].clone(),
                            }],
                            temporal_profile: None,
                        };
                }),
            ),
            (
                "name is not text",
                Box::new(|p, ids| operation(p, ids)["member"]["name"] = json!(3)),
            ),
            (
                "name matches neither role",
                Box::new(|p, ids| operation(p, ids)["member"]["name"] = json!("other")),
            ),
            (
                "name matches both roles of the named relationship",
                Box::new(|p, ids| {
                    operation(p, ids)["member"]["declaration"] = json!(ids[&'d']);
                    operation(p, ids)["member"]["name"] = json!("same");
                }),
            ),
            (
                "name matches a role of another relationship",
                Box::new(|p, ids| {
                    operation(p, ids)["member"]["declaration"] = json!(ids[&'d']);
                }),
            ),
        ];
        for (label, mutate) in mutations {
            let (mut package, ids) = admitted();
            mutate(&mut package, &ids);
            assert_eq!(
                package.relationship_end(&ids[&'7']),
                Err(CheckedRelationshipEndError::UnresolvedEnd),
                "{label}"
            );
        }
    }

    /// Unknown ids and unrelated nodes refuse by their own variants.
    #[test]
    fn tc_048_unknown_and_non_reaches_nodes_refuse_by_variant() {
        let (package, ids) = admitted();
        assert_eq!(
            package.relationship_end(&node_id('f')),
            Err(CheckedRelationshipEndError::UnknownNode)
        );
        for other in ['1', 'a', 'c', '5'] {
            assert_eq!(
                package.relationship_end(&ids[&other]),
                Err(CheckedRelationshipEndError::NotReachesApplication),
                "{other}"
            );
        }
    }
}
