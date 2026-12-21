// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Package-private reached-graph prerequisite for selected type closure.
//! These IDs are not declaration or Exact facts and cannot build an environment.

use super::*;
use crate::checked_package::v2::typed_terms::{SelectedTermEdge, SelectedTermVisit};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum EdgeRole {
    Dependency,
    SemanticType,
    TermReference,
    TermType,
    TermOperationMember,
    TermDependency,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct SelectedGraphWalk {
    pub(super) nodes: storage::LeasedVec<CheckedNodeId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SelectedGraphWalkErrorCode {
    UnknownNode,
    ForeignDependency,
    UnsupportedTerm,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct SelectedGraphWalkError {
    pub(super) code: SelectedGraphWalkErrorCode,
    pub(super) at: super::super::DiagnosticNode,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum BoundedRuntimeWalkError {
    Semantic(SelectedGraphWalkError),
    Stopped(filament_exact::Stop),
}

impl From<filament_exact::Stop> for BoundedRuntimeWalkError {
    fn from(stop: filament_exact::Stop) -> Self {
        Self::Stopped(stop)
    }
}

impl<'a> CheckedMonitorPlanRef<'a> {
    /// Internal prerequisite only: reached graph IDs are not a type closure.
    pub(super) fn selected_graph_walk_bounded(
        &self,
        bounds: &filament_exact::Bounds,
        storage_budget: &filament_exact::StorageBudget,
    ) -> Result<SelectedGraphWalk, BoundedRuntimeWalkError> {
        let mut pending: storage::LeasedVec<&'a CheckedNodeId> =
            storage::LeasedVec::with_capacity(storage_budget, 0)
            .map_err(BoundedRuntimeWalkError::Stopped)?;
        let mut seen_nodes: storage::LeasedVec<&'a CheckedNodeId> =
            storage::LeasedVec::with_capacity(storage_budget, 0)
            .map_err(BoundedRuntimeWalkError::Stopped)?;
        let mut seen_edges: storage::LeasedVec<(&'a CheckedNodeId, EdgeRole, &'a CheckedNodeId)> =
            storage::LeasedVec::with_capacity(storage_budget, 0)
            .map_err(BoundedRuntimeWalkError::Stopped)?;
        let mut nodes = storage::LeasedVec::with_capacity(storage_budget, 0)
            .map_err(BoundedRuntimeWalkError::Stopped)?;
        let poll = || bounds.poll().map_err(BoundedRuntimeWalkError::Stopped);
        let mut seed = |id: &'a CheckedNodeId| -> Result<(), BoundedRuntimeWalkError> {
            poll()?;
            pending.push(id).map_err(BoundedRuntimeWalkError::Stopped)
        };
        for id in [
            self.state(),
            self.inputs(),
            self.scope(),
            self.results(),
            self.init().node_id(),
            self.on_event().node_id(),
            self.on_watermark().node_id(),
            self.on_gap().node_id(),
        ] {
            seed(id)?;
        }
        for entry in [
            self.init(),
            self.on_event(),
            self.on_watermark(),
            self.on_gap(),
        ] {
            for ty in entry.parameter_types() {
                seed(ty)?;
            }
            seed(entry.result_type())?;
        }
        seed(self.tick_unit())?;
        drop(seed);

        while let Some(id) = pending.pop() {
            poll()?;
            if !seen_nodes
                .insert_unique(id)
                .map_err(BoundedRuntimeWalkError::Stopped)?
            {
                continue;
            }
            let Some((_, node)) = self.package.node_with_position(id) else {
                let code = if id.package.as_ref() == self.package.name() {
                    SelectedGraphWalkErrorCode::UnknownNode
                } else {
                    SelectedGraphWalkErrorCode::ForeignDependency
                };
                let at = super::super::DiagnosticNode::copy(id, bounds, storage_budget)
                    .map_err(BoundedRuntimeWalkError::Stopped)?;
                return Err(BoundedRuntimeWalkError::Semantic(SelectedGraphWalkError {
                    code,
                    at,
                }));
            };
            let (id_copy, lease) =
                storage::copy_node(id, storage_budget).map_err(BoundedRuntimeWalkError::Stopped)?;
            nodes
                .push(id_copy)
                .map_err(BoundedRuntimeWalkError::Stopped)?;
            nodes.retain_payload(lease);
            let canonical: &'a CheckedNodeId = &node.node_id;
            let mut follow =
                |role: EdgeRole,
                 target: &'a CheckedNodeId|
                 -> Result<(), BoundedRuntimeWalkError> {
                    poll()?;
                    let edge = (canonical, role, target);
                    if seen_edges.binary_search(&edge).is_ok() {
                        return Ok(());
                    }
                    seen_edges
                        .insert_unique(edge)
                        .map_err(BoundedRuntimeWalkError::Stopped)?;
                    pending
                        .push(target)
                        .map_err(BoundedRuntimeWalkError::Stopped)
                };
            for dependency in &node.dependencies {
                follow(EdgeRole::Dependency, dependency)?;
            }
            follow(EdgeRole::SemanticType, &node.semantic_type)?;
            let term = self
                .package
                .term(id)
                .expect("admitted graph node has a retained typed term");
            term.visit_selected_edges_bounded(canonical, bounds, storage_budget, |event| {
                poll()?;
                match event {
                    SelectedTermVisit::Term => Ok(()),
                    SelectedTermVisit::Edge(kind, target) => {
                        let role = match kind {
                            SelectedTermEdge::Reference => EdgeRole::TermReference,
                            SelectedTermEdge::Type => EdgeRole::TermType,
                            SelectedTermEdge::OperationMember => EdgeRole::TermOperationMember,
                            SelectedTermEdge::Dependency(package) => {
                                if package != self.package.name() {
                                    let at = super::super::DiagnosticNode::copy(
                                        target,
                                        bounds,
                                        storage_budget,
                                    )
                                    .map_err(BoundedRuntimeWalkError::Stopped)?;
                                    return Err(BoundedRuntimeWalkError::Semantic(
                                        SelectedGraphWalkError {
                                            code: SelectedGraphWalkErrorCode::ForeignDependency,
                                            at,
                                        },
                                    ));
                                }
                                EdgeRole::TermDependency
                            }
                            SelectedTermEdge::Unsupported => {
                                let at = super::super::DiagnosticNode::copy(
                                    target,
                                    bounds,
                                    storage_budget,
                                )
                                .map_err(BoundedRuntimeWalkError::Stopped)?;
                                return Err(BoundedRuntimeWalkError::Semantic(
                                    SelectedGraphWalkError {
                                        code: SelectedGraphWalkErrorCode::UnsupportedTerm,
                                        at,
                                    },
                                ));
                            }
                        };
                        follow(role, target)
                    }
                }
            })?;
        }
        Ok(SelectedGraphWalk { nodes })
    }
}

#[cfg(all(test, feature = "fspec-conformance"))]
#[allow(unused_imports)] // The shared fixture module serves several test binaries.
#[path = "../../../../../../tests/it/support/checked_package.rs"]
mod fixture_support;

#[cfg(all(test, feature = "fspec-conformance"))]
fn fixture_read(
    bytes: &[u8],
    limits: crate::CheckedPackageReadLimits,
    evidence: &crate::CheckedPackageEvidence,
) -> crate::CheckedPackageV2ReadResult {
    crate::CheckedPackageV2::read(bytes, limits, evidence)
}

#[cfg(all(test, feature = "fspec-conformance"))]
fn fixtures_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("FILAMENT_SPECIFICATION_DIR").expect("FSpec checkout"))
        .join("proposals/checked-package-v2/fixtures")
}

#[cfg(all(test, feature = "fspec-conformance"))]
fn proposal_dir_of(fixtures: &std::path::Path) -> std::path::PathBuf {
    fixtures.join("..")
}

#[cfg(all(test, feature = "fspec-conformance"))]
fn read_json(path: &std::path::Path) -> Result<serde_json::Value, String> {
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    serde_json::from_slice(&bytes).map_err(|error| error.to_string())
}

#[cfg(all(test, feature = "fspec-conformance"))]
#[path = "../../../../../../tests/it/support/monitor_plan.rs"]
mod monitor_plan_fixtures;

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "fspec-conformance")]
    use crate::checked_package::v2::{CheckedPackageReadLimits, CheckedPackageV2ReadResult};
    use ix_trace_rs::trace;

    #[cfg(feature = "fspec-conformance")]
    fn admitted_seeded_package(extra: bool) -> CheckedPackageV2 {
        let (mut wire, _) =
            monitor_plan_fixtures::materialize(&monitor_plan_fixtures::recipes()["base"]);
        if extra {
            let integer = monitor_plan_fixtures::find(&wire, "integer");
            monitor_plan_fixtures::constant(&mut wire, &integer, "unrelated");
            monitor_plan_fixtures::finish(&mut wire);
        }
        let document =
            read_json(&proposal_dir_of(&fixtures_dir()).join("domain-package-acme-orders.json"))
                .expect("selected FSpec domain document");
        let mut evidence = fixture_support::evidence_with_document(&wire, "acme/orders", &document);
        evidence
            .insert_extension_definition(
                crate::CheckedArtifactRef {
                    authority: "example".into(),
                    identity: "retention".into(),
                },
                fixture_support::retention_definition(),
            )
            .expect("selected FSpec extension definition");
        let result = CheckedPackageV2::read(
            &fixture_support::canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &evidence,
        );
        let CheckedPackageV2ReadResult::Admitted(package) = result else {
            panic!("FSpec monitor recipe admits: {result:?}")
        };
        *package
    }

    #[cfg(feature = "fspec-conformance")]
    fn id_for(package: &CheckedPackageV2, tag: &str, form: &str) -> CheckedNodeId {
        package
            .resolved_graph()
            .nodes
            .iter()
            .find(|node| node.node_tag.as_ref() == tag && node.semantic_form.as_ref() == form)
            .expect("fixture node")
            .node_id
            .clone()
    }

    /// Trace: FR-357-AC-12.
    #[cfg(feature = "fspec-conformance")]
    #[test]
    #[ignore = "requires FILAMENT_SPECIFICATION_DIR checkout; run in FSpec conformance lane"]
    fn selected_walk_is_bounded_deduplicated_and_clone_stable() {
        let package = admitted_seeded_package(false);
        let plan = package.monitor_plans().next().expect("internal seed plan");
        let bounds = crate::exact_fixture::bounds();
        let storage = crate::exact_fixture::storage();
        let complete = plan
            .selected_graph_walk_bounded(&bounds, &storage)
            .expect("selected walk");
        let application = plan.init().node_id().clone();
        let frame = id_for(&package, "state", "frame");
        assert!(complete.nodes.contains(&application));
        assert!(!complete.nodes.contains(&frame));
        assert_eq!(
            &plan
                .selected_graph_walk_bounded(&bounds, &crate::exact_fixture::storage())
                .unwrap(),
            &complete
        );
        assert_eq!(
            package
                .clone()
                .monitor_plans()
                .next()
                .unwrap()
                .selected_graph_walk_bounded(&bounds, &crate::exact_fixture::storage()),
            Ok(complete)
        );
        let extra = admitted_seeded_package(true);
        assert_eq!(
            extra
                .monitor_plans()
                .next()
                .unwrap()
                .selected_graph_walk_bounded(&bounds, &crate::exact_fixture::storage()),
            package
                .monitor_plans()
                .next()
                .unwrap()
                .selected_graph_walk_bounded(&bounds, &crate::exact_fixture::storage())
        );
    }

    /// Trace: FR-357-AC-12. Corrupt a reached typed term after strict admission
    /// to exercise the walk's foreign-reference guard at its native locus.
    #[cfg(feature = "fspec-conformance")]
    #[test]
    #[ignore = "requires FILAMENT_SPECIFICATION_DIR checkout; run in FSpec conformance lane"]
    fn selected_walk_refuses_reached_foreign_typed_dependency() {
        let mut package = admitted_seeded_package(false);
        let entry = package
            .monitor_plans()
            .next()
            .unwrap()
            .init()
            .node_id()
            .clone();
        let position = package
            .resolved_graph()
            .nodes
            .iter()
            .position(|node| node.node_id == entry)
            .unwrap();
        let mut foreign = entry;
        foreign.package = "other/package".into();
        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[position]
            .body = CheckedTerm::DependencyReference {
            package: "other/package".into(),
            node: foreign.clone(),
        };
        let bounds = crate::exact_fixture::bounds();
        let error = package
            .monitor_plans()
            .next()
            .unwrap()
            .selected_graph_walk_bounded(&bounds, &crate::exact_fixture::storage())
            .unwrap_err();
        let BoundedRuntimeWalkError::Semantic(error) = error else {
            panic!("expected semantic refusal")
        };
        assert_eq!(error.code, SelectedGraphWalkErrorCode::ForeignDependency);
        assert_eq!(*error.at, foreign);
    }

    /// Trace: FR-357-AC-12. Specialized frames remain a typed stop for this
    /// prerequisite even when a caller reaches one from a selected entry.
    #[cfg(feature = "fspec-conformance")]
    #[test]
    #[ignore = "requires FILAMENT_SPECIFICATION_DIR checkout; run in FSpec conformance lane"]
    fn selected_walk_refuses_specialized_frame() {
        let mut package = admitted_seeded_package(false);
        let entry = package
            .monitor_plans()
            .next()
            .unwrap()
            .init()
            .node_id()
            .clone();
        let position = package
            .resolved_graph()
            .nodes
            .iter()
            .position(|node| node.node_id == entry)
            .unwrap();
        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[position]
            .body = CheckedTerm::Frame {
            modifies: Vec::new(),
            creates: Vec::new(),
            deletes: Vec::new(),
            deletes_scoped: Vec::new(),
        };
        let bounds = crate::exact_fixture::bounds();
        let error = package
            .monitor_plans()
            .next()
            .unwrap()
            .selected_graph_walk_bounded(&bounds, &crate::exact_fixture::storage())
            .unwrap_err();
        let BoundedRuntimeWalkError::Semantic(error) = error else {
            panic!("expected semantic refusal")
        };
        assert_eq!(error.code, SelectedGraphWalkErrorCode::UnsupportedTerm);
        assert_eq!(*error.at, entry);
    }

    /// Trace: FR-357-AC-12. A wide ordinary body stops on its first
    /// uncharged child; the visitor does not need a worklist entry per child.
    #[trace("TC-470", "FR-357-AC-3")]
    #[test]
    fn wide_ordinary_term_stops_at_low_limit() {
        let id = CheckedNodeId {
            package: "test/package".into(),
            path: vec![crate::CheckedNodePathSegment::Name("wide".into())],
            ordinal: 0,
        };
        let term = CheckedTerm::aggregate(
            (0..100_000)
                .map(|_| CheckedTerm::reference(id.clone()))
                .collect(),
        );
        let mut work = 0;
        let result = term.visit_selected_edges(&id, |_| {
            if work == 2 {
                return Err(());
            }
            work += 1;
            Ok(())
        });
        assert_eq!(result, Err(()));
        assert_eq!(work, 2);
    }

    /// Trace: FR-357-AC-12. Flat nominal IDs also stop at the first refused
    /// edge without collecting the other IDs.
    #[test]
    fn wide_nominal_term_stops_at_first_edge() {
        let id = CheckedNodeId {
            package: "test/package".into(),
            path: vec![crate::CheckedNodePathSegment::Name("dimension".into())],
            ordinal: 0,
        };
        let body = crate::NominalBody::try_dimension(
            false,
            (0..10_000)
                .map(|ordinal| {
                    let mut dimension_node_id = id.clone();
                    dimension_node_id.ordinal = ordinal;
                    crate::DimensionTerm {
                        dimension_node_id,
                        exponent: "1".into(),
                    }
                })
                .collect(),
        )
        .unwrap();
        let term = CheckedTerm::NominalBody(Box::new(body));
        let mut edges = 0;
        let result = term.visit_selected_edges(&id, |event| match event {
            SelectedTermVisit::Term => Ok(()),
            SelectedTermVisit::Edge(SelectedTermEdge::Reference, _) => {
                edges += 1;
                Err(())
            }
            SelectedTermVisit::Edge(_, _) => panic!("unexpected nominal edge"),
        });
        assert_eq!(result, Err(()));
        assert_eq!(edges, 1);
    }

    /// Trace: FR-357-AC-12.
    #[trace("TC-470", "FR-357-AC-3")]
    #[test]
    fn ordinary_typed_term_walk_uses_an_iterative_stack() {
        let id = CheckedNodeId {
            package: "test/package".into(),
            path: vec![crate::CheckedNodePathSegment::Name("deep".into())],
            ordinal: 0,
        };
        let mut term = CheckedTerm::reference(id.clone());
        for _ in 0..4096 {
            term = CheckedTerm::aggregate(vec![term]);
        }
        let mut terms = 0;
        let mut edges = 0;
        term.visit_selected_edges(&id, |event| {
            match event {
                SelectedTermVisit::Term => terms += 1,
                SelectedTermVisit::Edge(SelectedTermEdge::Reference, target) => {
                    assert_eq!(target, &id);
                    edges += 1;
                }
                SelectedTermVisit::Edge(_, _) => panic!("unexpected typed edge"),
            }
            Ok::<_, ()>(())
        })
        .unwrap();
        assert_eq!(terms, 4097);
        assert_eq!(edges, 1);
        // The visit is iterative; dismantle the artificial term iteratively too.
        while let CheckedTerm::Aggregate { mut members, .. } = term {
            term = members.pop().unwrap();
        }
    }
}
