// SPDX-License-Identifier: AGPL-3.0-or-later
//! The source-map check: the map is exactly the graph's occurrence set, over
//! locked, current, non-overlapping half-open regions.
//!
//! Implements: FR-038 "Budget-charged strict read" (stage `SourceMap`).
//!
//! Every table is a sorted exact-capacity slice charged to the caller's budget
//! at `PackageRead(SourceMap, entry)` before it is requested.

use super::native_join_budget::PackageReadStage;
use super::stage_storage::{self, Path, Refusal, Site};
use super::ReadContext;
use crate::checked_package::common::{exceeds, ValidationFailure};
use crate::checked_package::shared::{
    CheckedNodeId, CheckedOccurrence, CheckedOccurrenceRole, CheckedPackageLimit,
    CheckedPackageReadLimits, CheckedPackageRefusalCode, CheckedSourceMapEntry, CheckedSourceRef,
};
use ix_trace_rs::implements;
use std::cmp::Ordering;

/// One occurrence key: node, role and ordinal.
type Key<'a> = (&'a CheckedNodeId, &'a CheckedOccurrenceRole, u64);

/// The original source-occurrence table, retained from its successful check.
pub(super) struct ValidatedSources<'a> {
    entries: stage_storage::ScratchVec<(Key<'a>, usize)>,
}

impl ValidatedSources<'_> {
    /// Lends the ordered suffix beginning at the caller-bounded lower bound.
    #[implements("FR-038-AC-612", "FR-038-AC-663")]
    pub(super) fn at_or_after_using<E>(
        &self,
        mut compare: impl FnMut(Key<'_>, usize) -> Result<Ordering, E>,
    ) -> Result<&[(Key<'_>, usize)], E> {
        let (mut low, mut high) = (0, self.entries.len());
        while low < high {
            let middle = low + (high - low) / 2;
            let (key, original) = self.entries[middle];
            if compare(key, original)? == Ordering::Less {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        Ok(&self.entries[low..])
    }

    /// Searches the reserved table; the caller bounds each comparison it reaches.
    #[implements("FR-038-AC-612", "FR-038-AC-663")]
    pub(super) fn find_using<E>(
        &self,
        mut compare: impl FnMut(Key<'_>, usize) -> Result<Ordering, E>,
    ) -> Result<Option<usize>, E> {
        let (mut low, mut high) = (0, self.entries.len());
        while low < high {
            let middle = low + (high - low) / 2;
            let (key, original) = self.entries[middle];
            match compare(key, original)? {
                Ordering::Less => low = middle + 1,
                Ordering::Greater => high = middle,
                Ordering::Equal => return Ok(Some(original)),
            }
        }
        Ok(None)
    }
}

/// Requires the source map to be exactly the graph's occurrence set, with
/// nonempty, locked, current, non-overlapping half-open regions.
#[implements("FR-038-AC-612", "FR-038-AC-663")]
pub(super) fn validate_source_map_entries<'a, N>(
    nodes: N,
    source_map: &'a [CheckedSourceMapEntry],
    locked_sources: &[CheckedSourceRef],
    limits: CheckedPackageReadLimits,
    cx: &mut ReadContext,
) -> Result<ValidatedSources<'a>, ValidationFailure>
where
    N: Iterator<Item = (&'a CheckedNodeId, &'a [CheckedOccurrence])> + Clone,
{
    let root = Path::root().key("source_map");
    let site = |index: usize, at: Path<'static>| {
        Site::new(PackageReadStage::SourceMap, index, "source_map", at)
    };
    let invalid = CheckedPackageRefusalCode::InvalidSourceMap;
    let occurrences = nodes
        .clone()
        .fold(0_usize, |total, (_, held)| total.saturating_add(held.len()));
    // Every occurrence the graph holds, ascending and without repeats.
    let mut expected: stage_storage::ScratchVec<Key<'_>> =
        stage_storage::scratch_vec(cx, &site(0, root), occurrences)?;
    expected.extend(nodes.flat_map(|(node, held)| {
        held.iter()
            .map(move |occurrence| (node, &occurrence.role, occurrence.ordinal))
    }));
    expected.sort_unstable();
    expected.dedup();
    // Every entry's key and position, ascending.
    let mut actual: stage_storage::ScratchVec<(Key<'_>, usize)> =
        stage_storage::scratch_vec(cx, &site(0, root), source_map.len())?;
    actual.extend(
        source_map
            .iter()
            .enumerate()
            .map(|(position, entry)| ((&entry.node_id, &entry.role, entry.ordinal), position)),
    );
    actual.sort_unstable();
    // The first entry that repeats an earlier entry's key.
    let first_repeat = actual
        .windows(2)
        .filter(|pair| pair[0].0 == pair[1].0)
        .map(|pair| pair[1].1)
        .min();
    let mut locked: stage_storage::ScratchVec<&CheckedSourceRef> =
        stage_storage::scratch_vec(cx, &site(0, root), locked_sources.len())?;
    locked.extend(locked_sources.iter());
    locked.sort_unstable();
    let mut count = 0_u64;
    for (entry_index, entry) in source_map.iter().enumerate() {
        let entry_at = root.index(entry_index);
        let regions_at = entry_at.key("regions");
        count = count.saturating_add(1);
        if exceeds(count, limits.occurrences) {
            return Err(stage_storage::incomplete(
                cx,
                &site(entry_index, entry_at),
                CheckedPackageLimit::Occurrences,
                limits.occurrences,
                count,
                entry_at,
            ));
        }
        if entry.regions.is_empty() {
            return Err(stage_storage::refuse(
                cx,
                &site(entry_index, regions_at),
                Refusal::new(invalid, regions_at),
            ));
        }
        if first_repeat == Some(entry_index) {
            return Err(stage_storage::refuse(
                cx,
                &site(entry_index, entry_at),
                Refusal::new(invalid, entry_at),
            ));
        }
        let before_regions = count;
        count = count.saturating_add(u64::try_from(entry.regions.len()).unwrap_or(u64::MAX));
        if exceeds(count, limits.occurrences) {
            // `before_regions` was admitted, so the first region whose
            // charge failed is the one that took the counter one past the
            // limit.
            let first_over = limits.occurrences.saturating_sub(before_regions);
            let first_over = usize::try_from(first_over).unwrap_or(usize::MAX);
            return Err(stage_storage::incomplete(
                cx,
                &site(entry_index, regions_at),
                CheckedPackageLimit::Occurrences,
                limits.occurrences,
                count,
                regions_at.index(first_over),
            ));
        }
        // The entry's regions by source, then position.
        let mut ranges: stage_storage::ScratchVec<(&CheckedSourceRef, u64, u64, usize)> =
            stage_storage::scratch_vec(cx, &site(entry_index, entry_at), entry.regions.len())?;
        for (region_index, region) in entry.regions.iter().enumerate() {
            let region_at = regions_at.index(region_index);
            if locked.binary_search(&&region.source).is_err() {
                return Err(stage_storage::refuse(
                    cx,
                    &site(entry_index, region_at),
                    Refusal::new(invalid, region_at.key("source")),
                ));
            }
            if region.start >= region.end {
                return Err(stage_storage::refuse(
                    cx,
                    &site(entry_index, region_at),
                    Refusal::new(invalid, region_at),
                ));
            }
            ranges.push((&region.source, region.start, region.end, region_index));
        }
        ranges.sort_unstable();
        if let Some(pair) = ranges
            .windows(2)
            .find(|pair| pair[0].0 == pair[1].0 && pair[0].2 > pair[1].1)
        {
            let region_at = regions_at.index(pair[1].3);
            return Err(stage_storage::refuse(
                cx,
                &site(entry_index, region_at),
                Refusal::new(invalid, region_at),
            ));
        }
    }
    let agrees = actual.len() == expected.len()
        && actual
            .iter()
            .zip(&expected)
            .all(|((key, _), wanted)| key == wanted);
    if !agrees {
        // An entry naming no graph occurrence is the value at fault; an
        // occurrence no entry maps is a defect of the array as a whole.
        let stray = source_map.iter().position(|entry| {
            expected
                .binary_search(&(&entry.node_id, &entry.role, entry.ordinal))
                .is_err()
        });
        let at = stray.map_or(root, |entry| root.index(entry));
        return Err(stage_storage::refuse(
            cx,
            &site(stray.unwrap_or(0), at),
            Refusal::new(invalid, at),
        ));
    }
    Ok(ValidatedSources { entries: actual })
}

#[cfg(test)]
mod tests {
    use super::super::{NativeJoinBudget, NativeJoinLocusSource};
    use super::*;
    use crate::checked_package::common::storage_probe::{is_storage_failure, smallest_unstopped};
    use crate::checked_package::shared::{CheckedNodePathSegment, CheckedSourceRegion};
    use ix_trace_rs::trace;

    #[test]
    #[trace("TC-472", "FR-038-AC-612", "FR-038-AC-663", "FR-358-AC-13")]
    fn validated_occurrence_table_lends_original_rows_without_reallocating_or_hiding_denial() {
        let id = |name: &str| CheckedNodeId {
            package: "source-table".into(),
            path: vec![CheckedNodePathSegment::Name(name.into())],
            ordinal: 0,
        };
        let (a, b, absent) = (id("a"), id("b"), id("absent"));
        let generated = CheckedOccurrence {
            role: CheckedOccurrenceRole::Generated,
            ordinal: 0,
        };
        let claim = CheckedOccurrence {
            role: CheckedOccurrenceRole::Claim,
            ordinal: 7,
        };
        let nodes = [
            (&a, vec![generated.clone(), claim.clone()]),
            (&b, vec![generated.clone()]),
        ];
        let sources = [CheckedSourceRef {
            authority: "test".into(),
            identity: "source-table".into(),
        }];
        let entry =
            |node_id: &CheckedNodeId, occurrence: &CheckedOccurrence| CheckedSourceMapEntry {
                node_id: node_id.clone(),
                role: occurrence.role.clone(),
                ordinal: occurrence.ordinal,
                regions: vec![CheckedSourceRegion {
                    source: sources[0].clone(),
                    start: 0,
                    end: 1,
                }],
                temporal_intervals: None,
            };
        let entries = [
            entry(&b, &generated),
            entry(&a, &claim),
            entry(&a, &generated),
        ];
        let build = |limit| {
            let mut budget = NativeJoinBudget::new(0, limit);
            let table = validate_source_map_entries(
                nodes
                    .iter()
                    .map(|(id, occurrences)| (*id, occurrences.as_slice())),
                &entries,
                &sources,
                CheckedPackageReadLimits::bounded(),
                &mut ReadContext::over(&mut budget),
            );
            (table, budget)
        };
        let (table, measured) = build(u64::MAX);
        let table = table.expect("the original occurrence relation is valid");
        assert!(
            measured.storage().live() > 0,
            "the table holds live storage"
        );
        assert_eq!(measured.visits(), 0);
        let needed =
            smallest_unstopped(|limit| build(limit).0.as_ref().is_err_and(is_storage_failure));
        assert!(needed > 0);
        assert!(
            build(needed).0.is_ok(),
            "the smallest sufficient bound admits"
        );
        let (short, budget) = build(needed - 1);
        assert!(
            short.as_ref().is_err_and(is_storage_failure),
            "{:?}",
            short.as_ref().err()
        );
        // Each entry's region scratch is released before the next, so the
        // live peak is first reached at entry 0.
        assert_eq!(
            budget.denial_locus().unwrap().source,
            NativeJoinLocusSource::PackageRead(PackageReadStage::SourceMap, 0)
        );
        assert_eq!(budget.visits(), 0);
        let storage = budget.storage().clone();
        drop(short);
        drop(budget);
        assert_eq!(storage.live(), 0);

        let requests = allocation_counter::measure(|| {
            for (id, count) in [(&a, 3), (&b, 1), (&absent, 1)] {
                let tail = table
                    .at_or_after_using::<std::convert::Infallible>(|(held, _, _), _| {
                        Ok(held.cmp(id))
                    })
                    .unwrap();
                assert_eq!(tail.len(), count);
            }
            for (id, role, ordinal, expected) in [
                (&a, CheckedOccurrenceRole::Generated, 0, Some(2)),
                (&a, CheckedOccurrenceRole::Claim, 7, Some(1)),
                (&b, CheckedOccurrenceRole::Generated, 0, Some(0)),
                (&a, CheckedOccurrenceRole::Claim, 8, None),
                (&absent, CheckedOccurrenceRole::Generated, 0, None),
            ] {
                let found = table.find_using::<std::convert::Infallible>(
                    |(held, held_role, held_ordinal), _| {
                        Ok(held
                            .cmp(id)
                            .then(held_role.cmp(&role))
                            .then(held_ordinal.cmp(&ordinal)))
                    },
                );
                assert_eq!(found.unwrap(), expected);
            }
        });
        assert_eq!(requests.bytes_total, 0, "lookup borrows the original table");
        let mut reached = 0;
        let denied = table.find_using::<&'static str>(|_, _| {
            reached += 1;
            Err("original comparison denial")
        });
        assert_eq!(denied, Err("original comparison denial"));
        assert_eq!(reached, 1, "no comparison follows the original denial");
        let mut reached = 0;
        let denied = table.at_or_after_using::<&'static str>(|_, _| {
            reached += 1;
            Err("original range comparison denial")
        });
        assert_eq!(denied, Err("original range comparison denial"));
        assert_eq!(
            reached, 1,
            "no range comparison follows the original denial"
        );
    }
}
