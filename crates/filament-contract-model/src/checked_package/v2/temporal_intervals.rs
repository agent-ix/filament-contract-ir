// SPDX-License-Identifier: AGPL-3.0-or-later
//! Explicit authored temporal interval provenance (FSpec FR-322-AC-662..666).

use super::stage_storage::{self, Path, Refusal, Site};
use super::use_location_walk::{self as walk, Charge, CheckedUseLocationLocus as Locus};
use super::{
    CheckedNodeKind, CheckedOccurrenceRole, CheckedPackageRefusalCode, CheckedPackageWireV2,
    CheckedTerm, OperationMemberKind, TemporalForm, WorkMeter,
};
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::CheckedSourceRegion;
use ix_trace_rs::implements;

#[implements("FR-038-AC-678", "FSpec-FR-322-AC-666")]
pub(super) fn source_site(index: usize, at: Path<'static>) -> Site<'static> {
    Site::new(super::PackageReadStage::SourceMap, index, "source_map", at)
}

#[implements("FR-038-AC-677", "FSpec-FR-322-AC-665", "FSpec-FR-322-AC-666")]
pub(super) fn invalid(meter: &mut WorkMeter, index: usize, at: Path<'static>) -> ValidationFailure {
    stage_storage::refuse(
        meter,
        &source_site(index, at),
        Refusal::new(CheckedPackageRefusalCode::InvalidPackage, at)
            .because(super::CheckedPackageRefusalCause::InvalidValue),
    )
}

#[implements("FR-038-AC-677", "FSpec-FR-322-AC-665", "FSpec-FR-322-AC-666")]
fn conflicting(meter: &mut WorkMeter, index: usize, at: Path<'static>) -> ValidationFailure {
    stage_storage::refuse(
        meter,
        &source_site(index, at),
        Refusal::new(CheckedPackageRefusalCode::InvalidPackage, at)
            .because(super::CheckedPackageRefusalCause::ConflictingDefinition),
    )
}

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
        stage_storage::work(meter, &source_site(j, at), 1)?;
        let malformed = |meter: &mut WorkMeter, at| {
            stage_storage::refuse(
                meter,
                &source_site(j, at),
                Refusal::new(CheckedPackageRefusalCode::MalformedWire, at),
            )
        };
        if pairs.is_empty() {
            return Err(malformed(meter, at));
        }
        for (k, pair) in pairs.iter().enumerate() {
            let at = at.index(k);
            stage_storage::work(meter, &source_site(j, at), 1)?;
            if pair.source_ordinal > super::use_locations::MAX_SAFE {
                return Err(malformed(meter, at.key("source_ordinal")));
            }
            for (field, region) in [
                ("operator_region", &pair.operator_region),
                ("region", &pair.region),
            ] {
                stage_storage::work(meter, &source_site(j, at), 3)?;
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

#[cfg(test)]
mod tests {
    use super::super::{
        NativeJoinBudget, NativeJoinChargeKind, NativeJoinLocus, NativeJoinLocusSource,
        PackageReadStage,
    };
    use super::*;
    use ix_trace_rs::trace;
    use serde_json::json;

    #[test]
    #[trace("FR-038-AC-678", "FSpec-FR-322-AC-666")]
    fn interval_shape_native_denials_keep_the_nonzero_source_site_and_paid_prefix() {
        let source = json!({"authority":"test","identity":"original"});
        let region = json!({"source":source,"start":10,"end":30});
        let entry = json!({"node_id":{"package":"test","path":["formula"],"ordinal":0},"role":"expression","ordinal":0,"regions":[region]});
        let mut entries = vec![entry; 8];
        entries[7]["temporal_intervals"] = json!([{"operator_region":region,"region":{"source":source,"start":12,"end":18},"source_ordinal":3}]);
        let definition = json!({"authority":"test","identity":"edition"});
        let wire: CheckedPackageWireV2<serde_json::Value> = serde_json::from_value(json!({
            "accounting_policy": "filament.value.accounting/v2",
            "contract_version":"filament.checked-package/v3","name":"test",
            "lock":{"sources":[source],"edition":{"role":"edition","definition":definition},"profile_selections":[{"role":"execution_accounting","definition":{"authority":"agent-ix","identity":"filament.value.accounting/v2"}}],"definition_selections":[],"required_features":[],"dependency_selections":[]},
            "semantic_graph":{"graph_version":"filament.checked-semantic-graph/v2","nodes":[],"operand_rows":[]},"source_map":entries,"capability_report":[],"diagnostics":{"catalog":definition,"entries":[]}
        })).unwrap();
        for allowance in 0..=8 {
            let mut budget =
                NativeJoinBudget::new(11 + allowance, 0).with_read_storage_limit(u64::MAX);
            budget
                .accounted_charge(
                    NativeJoinChargeKind::Work,
                    11,
                    NativeJoinLocus {
                        source: NativeJoinLocusSource::Package,
                        form: "caller prefix",
                    },
                )
                .unwrap();
            assert!(budget.charge_read_storage(7));
            let result = check_shape(&wire, &mut WorkMeter::over(&mut budget));
            assert_eq!(result.is_ok(), allowance == 8);
            if allowance < 8 {
                assert_eq!(
                    budget.first_unpaid_locus(),
                    Some(NativeJoinLocus {
                        source: NativeJoinLocusSource::PackageRead(PackageReadStage::SourceMap, 7),
                        form: "source_map"
                    })
                );
                assert!(budget.consumed().work >= 11);
                assert!(budget.read_storage_consumed() >= 7);
            } else {
                assert_eq!(budget.consumed().work, 19);
            }
        }
    }
}
