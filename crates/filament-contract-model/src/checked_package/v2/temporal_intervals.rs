// SPDX-License-Identifier: AGPL-3.0-or-later
//! Explicit authored temporal interval provenance (FSpec FR-322-AC-662..666).

use super::stage_storage::{self, Path, Refusal, Site};
use super::use_location_walk::{self as walk, Charge, CheckedUseLocationLocus as Locus};
use super::{
    CheckedNodeKind, CheckedOccurrenceRole, CheckedPackageRefusalCode, CheckedPackageWireV2,
    CheckedTerm, OperationMemberKind, ReadContext, TemporalForm,
};
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::CheckedSourceRegion;
use ix_trace_rs::implements;

#[implements("FR-038-AC-678", "FSpec-FR-322-AC-666")]
pub(super) fn source_site(index: usize, at: Path<'static>) -> Site<'static> {
    Site::new(super::PackageReadStage::SourceMap, index, "source_map", at)
}
#[implements("FR-038-AC-677", "FSpec-FR-322-AC-665", "FSpec-FR-322-AC-666")]
pub(super) fn invalid(cx: &mut ReadContext, index: usize, at: Path<'static>) -> ValidationFailure {
    stage_storage::refuse(
        cx,
        &source_site(index, at),
        Refusal::new(CheckedPackageRefusalCode::InvalidPackage, at)
            .because(super::CheckedPackageRefusalCause::InvalidValue),
    )
}

#[implements("FR-038-AC-677", "FSpec-FR-322-AC-665", "FSpec-FR-322-AC-666")]
fn conflicting(cx: &mut ReadContext, index: usize, at: Path<'static>) -> ValidationFailure {
    stage_storage::refuse(
        cx,
        &source_site(index, at),
        Refusal::new(CheckedPackageRefusalCode::InvalidPackage, at)
            .because(super::CheckedPackageRefusalCause::ConflictingDefinition),
    )
}

#[implements("FR-038-AC-677", "FSpec-FR-322-AC-665", "FSpec-FR-322-AC-666")]
pub(super) fn check_shape<Body>(
    wire: &CheckedPackageWireV2<Body>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    for (j, entry) in wire.source_map.iter().enumerate() {
        let Some(pairs) = &entry.temporal_intervals else {
            continue;
        };
        let at = Path::root()
            .key("source_map")
            .index(j)
            .key("temporal_intervals");
        stage_storage::work(cx, &source_site(j, at), 1)?;
        let malformed = |cx: &mut ReadContext, at| {
            stage_storage::refuse(
                cx,
                &source_site(j, at),
                Refusal::new(CheckedPackageRefusalCode::MalformedWire, at),
            )
        };
        if pairs.is_empty() {
            return Err(malformed(cx, at));
        }
        for (k, pair) in pairs.iter().enumerate() {
            let at = at.index(k);
            stage_storage::work(cx, &source_site(j, at), 1)?;
            if pair.source_ordinal > super::use_locations::MAX_SAFE {
                return Err(malformed(cx, at.key("source_ordinal")));
            }
            for (field, region) in [
                ("operator_region", &pair.operator_region),
                ("region", &pair.region),
            ] {
                stage_storage::work(cx, &source_site(j, at), 3)?;
                if region.end == 0 {
                    return Err(malformed(cx, at.key(field).key("end")));
                }
                if region.source.authority.is_empty() {
                    return Err(malformed(cx, at.key(field).key("source").key("authority")));
                }
                if region.source.identity.is_empty() {
                    return Err(malformed(cx, at.key(field).key("source").key("identity")));
                }
            }
        }
    }
    Ok(())
}
/// Whether this admitted temporal operator has an interval, and whether it is nonnull.
#[implements("FR-038-AC-677", "FSpec-FR-322-AC-662")]
pub(super) fn interval(term: &CheckedTerm) -> Option<bool> {
    let CheckedTerm::Application { operation, .. } = term else {
        return None;
    };
    if operation.member_kind() != Some(OperationMemberKind::TemporalInterval) {
        return None;
    }
    operation
        .member_node()?
        .get("interval")
        .map(|value| !value.is_null())
}

#[implements("FR-038-AC-677", "FSpec-FR-322-AC-665", "FSpec-FR-322-AC-666")]
pub(super) fn same<C: Charge>(
    a: &CheckedSourceRegion,
    b: &CheckedSourceRegion,
    at: Locus,
    cost: &mut C,
) -> Result<bool, C::Error> {
    cost.visit(at, 1)?;
    Ok(a == b)
}

#[implements("FR-038-AC-677", "FSpec-FR-322-AC-665", "FSpec-FR-322-AC-666")]
pub(super) fn validate_maps<Body>(
    wire: &CheckedPackageWireV2<Body>,
    kinds: &[CheckedNodeKind],
    terms: &[CheckedTerm],
    index: &super::graph_storage::GraphIndex<'_>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let bounds = cx.bounds().clone();
    let storage = cx.storage().clone();
    let mut cost = super::use_locations::Admission::new(&bounds, &storage)?;
    for (j, entry) in wire.source_map.iter().enumerate() {
        cost.visit(Locus::Source(j), 1)?;
        let Some(pairs) = &entry.temporal_intervals else {
            continue;
        };
        let root = Path::root()
            .key("source_map")
            .index(j)
            .key("temporal_intervals");
        let position = index.find_using(&entry.node_id, |_, a, b| {
            walk::cmp_ids(a, b, Locus::Source(j), &mut cost)
        })?;
        cost.visit(Locus::Source(j), 3)?;
        if entry.role != CheckedOccurrenceRole::Expression
            || !position.is_some_and(|at| {
                kinds[at] == CheckedNodeKind::Temporal(TemporalForm::Formula)
                    && interval(&terms[at]).is_some()
            })
        {
            return Err(cost.invalid(root));
        }
        let mut previous = None;
        for (k, pair) in pairs.iter().enumerate() {
            let at = root.index(k);
            cost.visit(Locus::Source(j), 1)?;
            let mut selected = None;
            for (r, region) in entry.regions.iter().enumerate() {
                if same(region, &pair.operator_region, Locus::Source(j), &mut cost)? {
                    selected = Some(r);
                    break;
                }
            }
            let Some(selected) = selected else {
                return Err(cost.invalid(at.key("operator_region")));
            };
            for earlier in &pairs[..k] {
                if same(
                    &earlier.operator_region,
                    &pair.operator_region,
                    Locus::Source(j),
                    &mut cost,
                )? {
                    return Err(cost.conflicting(at));
                }
            }
            if previous.is_some_and(|previous| selected < previous) {
                return Err(cost.invalid(at));
            }
            previous = Some(selected);
            cost.visit(Locus::Source(j), 1)?;
            if pair.region.source != pair.operator_region.source
                || pair.region.start >= pair.region.end
                || pair.region.start < pair.operator_region.start
                || pair.region.end > pair.operator_region.end
                || (pair.region.start == pair.operator_region.start
                    && pair.region.end == pair.operator_region.end)
            {
                return Err(cost.invalid(at.key("region")));
            }
        }
    }
    Ok(())
}
