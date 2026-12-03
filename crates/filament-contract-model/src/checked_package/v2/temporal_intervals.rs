// SPDX-License-Identifier: AGPL-3.0-or-later
//! Explicit authored temporal interval provenance (FSpec FR-322-AC-662..666).

use super::dispatch_projection::{conflicting, data_site, invalid};
use super::stage_storage::{self, Path, Refusal};
use super::use_location_walk::{self as walk, Charge, CheckedUseLocationLocus as Locus};
use super::{
    CheckedNodeKind, CheckedOccurrenceRole, CheckedPackageRefusalCode, CheckedPackageWireV2,
    CheckedTerm, OperationMemberKind, TemporalForm, WorkMeter,
};
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::CheckedSourceRegion;
use ix_trace_rs::implements;

#[implements("FR-038-AC-677", "FSpec-FR-322-AC-665", "FSpec-FR-322-AC-666")]
pub(super) fn check_shape<Body>(
    wire: &CheckedPackageWireV2<Body>,
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    for (j, entry) in wire.source_map.iter().enumerate() {
        let Some(pairs) = &entry.temporal_intervals else {
            continue;
        };
        let at = Path::root()
            .key("source_map")
            .index(j)
            .key("temporal_intervals");
        stage_storage::work(meter, &data_site(j, at), 1)?;
        let malformed = |meter: &mut WorkMeter, at| {
            stage_storage::refuse(
                meter,
                &data_site(j, at),
                Refusal::new(CheckedPackageRefusalCode::MalformedWire, at),
            )
        };
        if pairs.is_empty() {
            return Err(malformed(meter, at));
        }
        for (k, pair) in pairs.iter().enumerate() {
            let at = at.index(k);
            stage_storage::work(meter, &data_site(j, at), 1)?;
            if pair.source_ordinal > super::use_locations::MAX_SAFE {
                return Err(malformed(meter, at.key("source_ordinal")));
            }
            for (field, region) in [
                ("operator_region", &pair.operator_region),
                ("region", &pair.region),
            ] {
                stage_storage::work(meter, &data_site(j, at), 3)?;
                if region.end == 0 {
                    return Err(malformed(meter, at.key(field).key("end")));
                }
                if region.source.authority.is_empty() {
                    return Err(malformed(
                        meter,
                        at.key(field).key("source").key("authority"),
                    ));
                }
                if region.source.identity.is_empty() {
                    return Err(malformed(
                        meter,
                        at.key(field).key("source").key("identity"),
                    ));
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
    cost.work(
        at,
        3_u64
            .saturating_add(walk::count(a.source.authority.len()))
            .saturating_add(walk::count(a.source.identity.len()))
            .saturating_add(walk::count(b.source.authority.len()))
            .saturating_add(walk::count(b.source.identity.len())),
    )?;
    Ok(a == b)
}

#[implements("FR-038-AC-677", "FSpec-FR-322-AC-665", "FSpec-FR-322-AC-666")]
pub(super) fn validate_maps<Body>(
    wire: &CheckedPackageWireV2<Body>,
    kinds: &[CheckedNodeKind],
    terms: &[CheckedTerm],
    index: &super::graph_storage::GraphIndex<'_>,
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    let mut cost = super::use_locations::Admission { meter };
    for (j, entry) in wire.source_map.iter().enumerate() {
        cost.work(Locus::Source(j), 1)?;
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
        cost.work(Locus::Source(j), 3)?;
        if entry.role != CheckedOccurrenceRole::Expression
            || !position.is_some_and(|at| {
                kinds[at] == CheckedNodeKind::Temporal(TemporalForm::Formula)
                    && interval(&terms[at]).is_some()
            })
        {
            return Err(invalid(cost.meter, j, root));
        }
        let mut previous = None;
        for (k, pair) in pairs.iter().enumerate() {
            let at = root.index(k);
            cost.work(Locus::Source(j), 1)?;
            let mut selected = None;
            for (r, region) in entry.regions.iter().enumerate() {
                if same(region, &pair.operator_region, Locus::Source(j), &mut cost)? {
                    selected = Some(r);
                    break;
                }
            }
            let Some(selected) = selected else {
                return Err(invalid(cost.meter, j, at.key("operator_region")));
            };
            for earlier in &pairs[..k] {
                if same(
                    &earlier.operator_region,
                    &pair.operator_region,
                    Locus::Source(j),
                    &mut cost,
                )? {
                    return Err(conflicting(cost.meter, j, at));
                }
            }
            if previous.is_some_and(|previous| selected < previous) {
                return Err(invalid(cost.meter, j, at));
            }
            previous = Some(selected);
            // Equality work pays source comparison as well as the scalar bounds below.
            let _ = same(
                &pair.region,
                &pair.operator_region,
                Locus::Source(j),
                &mut cost,
            )?;
            cost.work(Locus::Source(j), 5)?;
            if pair.region.source != pair.operator_region.source
                || pair.region.start >= pair.region.end
                || pair.region.start < pair.operator_region.start
                || pair.region.end > pair.operator_region.end
                || (pair.region.start == pair.operator_region.start
                    && pair.region.end == pair.operator_region.end)
            {
                return Err(invalid(cost.meter, j, at.key("region")));
            }
        }
    }
    Ok(())
}
