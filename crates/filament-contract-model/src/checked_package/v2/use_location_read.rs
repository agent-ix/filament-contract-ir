// SPDX-License-Identifier: AGPL-3.0-or-later
//! Bounded lending reads of admitted consuming-use locations.

use super::use_location_walk::{self as walk, Charge, CheckedUseLocationLocus as Locus};
use super::{
    CheckedKeyOrdinal, CheckedPackageV2, CheckedUseLocationRoot, CheckedUseSemanticLocation,
    NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource, PackageReadStage,
};
use filament_exact::{Bounds, PhysicalStop, Stop, StorageBudget, StorageLease};
use ix_trace_rs::implements;

/// Why an exact root's locations could not be reconstructed.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum CheckedUseLocationReadError {
    /// The package carries no consuming-use array.
    #[error("consuming-use location data is unavailable")]
    Unavailable,
    /// The requested owner, occurrence or slot is absent.
    #[error("the selected consuming-use root is absent")]
    MissingRoot,
    /// An admitted row or walk invariant is unavailable.
    #[error("the consuming-use walk has no corresponding captured row")]
    MissingRow,
    /// The caller's discrete visit limit refused a step.
    #[error("consuming-use reconstruction reached the caller's visit limit")]
    VisitLimit {
        /// The first step the visit limit refused.
        locus: Locus,
    },
    /// The caller's cancellation, value bounds or live storage stopped the read.
    #[error("consuming-use reconstruction was stopped: {0:?}")]
    Stopped(Stop),
}

/// One row and its rebuilt path, borrowed until the cursor advances again.
#[derive(Debug)]
pub struct CheckedUseLocationRead<'a> {
    /// The exact admitted consuming visit and selected occurrence/region.
    pub row: &'a CheckedUseSemanticLocation,
    /// Current independently captured semantic path.
    pub path: &'a [CheckedKeyOrdinal],
    /// The original explicitly captured member pair for an interval slot.
    /// Its source ordinal is provenance, not formula traversal order.
    pub temporal_interval: Option<&'a crate::CheckedTemporalIntervalSource>,
}

/// The caller's context for one cursor: its visit limit, bounds and storage
/// owner, with the lease that covers the cursor's current path.
struct Admission<'a> {
    budget: JoinBudget<'a>,
    storage: StorageLease,
}

enum JoinBudget<'a> {
    Borrowed(&'a mut NativeJoinBudget),
    Bounded {
        bounds: &'a Bounds,
        storage: &'a StorageBudget,
    },
}

#[implements("FR-038-AC-678", "FSpec-FR-322-AC-666")]
fn native_locus(at: Locus) -> NativeJoinLocus {
    let (source, form) = match at {
        Locus::Root => (
            NativeJoinLocusSource::PackageRead(PackageReadStage::CheckedTermData, 0),
            "use_locations",
        ),
        Locus::Row(row) | Locus::Path(row) => (
            NativeJoinLocusSource::PackageRead(PackageReadStage::CheckedTermData, row),
            "use_locations",
        ),
        Locus::Node(node) => (NativeJoinLocusSource::GraphNode(node), "use_locations"),
        Locus::Source(row) => (
            NativeJoinLocusSource::PackageRead(PackageReadStage::SourceMap, row),
            "temporal_intervals",
        ),
    };
    NativeJoinLocus { source, form }
}

impl Charge for Admission<'_> {
    type Error = CheckedUseLocationReadError;
    #[implements("FR-038-AC-659")]
    #[implements("FR-038-AC-678", "FSpec-FR-322-AC-666")]
    fn visit(&mut self, locus: Locus, visits: u64) -> Result<(), Self::Error> {
        match &mut self.budget {
            JoinBudget::Borrowed(budget) => {
                budget
                    .bounds()
                    .poll()
                    .map_err(CheckedUseLocationReadError::Stopped)?;
                let previous = budget.active_locus();
                budget.set_active_locus(Some(native_locus(locus)));
                let admitted = budget.visit(u128::from(visits));
                budget.set_active_locus(previous);
                if admitted {
                    Ok(())
                } else {
                    Err(CheckedUseLocationReadError::VisitLimit { locus })
                }
            }
            JoinBudget::Bounded { bounds, .. } => bounds
                .poll()
                .map_err(CheckedUseLocationReadError::Stopped),
        }
    }
    #[implements("FR-038-AC-659")]
    #[implements("FR-038-AC-678", "FSpec-FR-322-AC-666")]
    fn storage(&mut self, _: Locus, bytes: usize) -> Result<(), Self::Error> {
        let incoming = match &mut self.budget {
            JoinBudget::Borrowed(budget) => {
                budget
                    .bounds()
                    .poll()
                    .map_err(CheckedUseLocationReadError::Stopped)?;
                budget
                    .storage()
                    .reserve(bytes as u64)
                    .map_err(CheckedUseLocationReadError::Stopped)?
            }
            JoinBudget::Bounded { bounds, storage } => {
                bounds
                    .poll()
                    .map_err(CheckedUseLocationReadError::Stopped)?;
                storage
                    .reserve(bytes as u64)
                    .map_err(CheckedUseLocationReadError::Stopped)?
            }
        };
        self.storage
            .merge(incoming)
            .expect("one cursor owns one storage budget");
        Ok(())
    }
    fn release(&mut self, bytes: usize) {
        let live = self.storage.bytes().saturating_sub(bytes as u64);
        self.storage
            .resize(live)
            .expect("shrinking a cursor lease is admitted");
    }
    fn unavailable(&mut self, bytes: usize) -> Self::Error {
        CheckedUseLocationReadError::Stopped(Stop::Physical(PhysicalStop::Allocation {
            requested_bytes: bytes,
        }))
    }
}

/// A cancellable lending cursor retaining only the current full semantic path.
pub struct CheckedUseLocations<'a> {
    rows: &'a [CheckedUseSemanticLocation],
    next: usize,
    end: usize,
    path: Vec<CheckedKeyOrdinal>,
    allowance: Admission<'a>,
    finished: bool,
    sources: &'a [crate::CheckedSourceMapEntry],
    intervals: &'a [Option<(usize, usize)>],
}

impl CheckedPackageV2 {
    /// Lend exact consuming facts for one root under the caller's context.
    ///
    /// Setup, root lookup, every row and path change admit their discrete
    /// visits against the context's visit limit and poll its cancellation.
    /// The cursor's path holds a lease from the context's storage owner until
    /// the cursor is dropped. A refused step yields no partial view and fuses
    /// the cursor.
    #[implements("FR-038-AC-657")]
    #[implements("FR-038-AC-659")]
    #[implements("FR-038-AC-660")]
    #[implements("FR-038-AC-678", "FSpec-FR-322-AC-666")]
    pub fn use_locations_with_budget<'a>(
        &'a self,
        root: &CheckedUseLocationRoot,
        budget: &'a mut NativeJoinBudget,
    ) -> Result<CheckedUseLocations<'a>, CheckedUseLocationReadError> {
        let storage = budget
            .storage()
            .reserve(0)
            .map_err(CheckedUseLocationReadError::Stopped)?;
        self.use_locations_with_admission(
            root,
            Admission {
                budget: JoinBudget::Borrowed(budget),
                storage,
            },
        )
    }

    /// Lend exact consuming facts for one root under caller-owned exact bounds.
    ///
    /// Kernel stops remain `Stopped` and are distinct from missing roots,
    /// missing rows, or unavailable consuming-use data.
    #[implements("FR-038-AC-657")]
    #[implements("FR-038-AC-659")]
    #[implements("FR-038-AC-660")]
    #[implements("FR-038-AC-678", "FSpec-FR-322-AC-666")]
    pub fn use_locations_bounded<'a>(
        &'a self,
        root: &CheckedUseLocationRoot,
        bounds: &'a Bounds,
        storage: &'a StorageBudget,
    ) -> Result<CheckedUseLocations<'a>, CheckedUseLocationReadError> {
        let lease = storage
            .reserve(0)
            .map_err(CheckedUseLocationReadError::Stopped)?;
        self.use_locations_with_admission(
            root,
            Admission {
                budget: JoinBudget::Bounded { bounds, storage },
                storage: lease,
            },
        )
    }

    fn use_locations_with_admission<'a>(
        &'a self,
        root: &CheckedUseLocationRoot,
        mut allowance: Admission<'a>,
    ) -> Result<CheckedUseLocations<'a>, CheckedUseLocationReadError> {
        let setup = (|| {
            allowance.visit(Locus::Root, 1)?;
            let rows = self
                .wire
                .checked_term_data
                .as_ref()
                .and_then(|data| data.use_locations.as_deref())
                .ok_or(CheckedUseLocationReadError::Unavailable)?;
            let position = self
                .node_index
                .find_using(|position| {
                    walk::cmp_ids(
                        &self.wire.semantic_graph.nodes[position].node_id,
                        &root.declaration,
                        Locus::Node(position),
                        &mut allowance,
                    )
                })?
                .ok_or(CheckedUseLocationReadError::MissingRoot)?;
            let roots = self
                .use_location_roots
                .as_ref()
                .ok_or(CheckedUseLocationReadError::MissingRoot)?;
            let key = (position, root.occurrence, root.slot);
            let (mut low, mut high) = (0, roots.roots.len());
            while low < high {
                allowance.visit(Locus::Root, 1)?;
                let mid = low + (high - low) / 2;
                match roots.roots[mid].key().cmp(&key) {
                    std::cmp::Ordering::Less => low = mid + 1,
                    std::cmp::Ordering::Greater => high = mid,
                    std::cmp::Ordering::Equal => {
                        allowance.visit(Locus::Root, 1)?;
                        let selected = &roots.roots[mid];
                        return Ok((rows, selected.first, selected.end));
                    }
                }
            }
            Err(CheckedUseLocationReadError::MissingRoot)
        })();
        match setup {
            Ok((rows, next, end)) => Ok(CheckedUseLocations {
                rows,
                next,
                end,
                path: Vec::new(),
                allowance,
                finished: false,
                sources: &self.wire.source_map,
                intervals: self
                    .use_location_roots
                    .as_ref()
                    .map_or(&[], |retained| retained.intervals.as_slice()),
            }),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod bounded_tests {
    use super::*;
    use filament_exact::{CancelCause, Stop};

    fn fixture_package() -> CheckedPackageV2 {
        super::super::relationship_end::tests::admitted().0
    }

    #[test]
    fn bounded_use_locations_keeps_refusal_distinct_from_stop() {
        let package = fixture_package();
        let root = CheckedUseLocationRoot {
            declaration: serde_json::from_value(serde_json::json!({
                "package": package.name(), "path": ["unselected"], "ordinal": 0
            }))
            .unwrap(),
            occurrence: 0,
            slot: super::super::CheckedUseLocationSlot::Formula,
        };
        let storage = crate::exact_fixture::storage();
        let refusal = package
            .use_locations_bounded(&root, &crate::exact_fixture::bounds(), &storage)
            .err()
            .expect("absent consuming-use data remains unavailable");
        assert_eq!(refusal, CheckedUseLocationReadError::Unavailable);

        let bounds = crate::exact_fixture::bounds();
        bounds.cancel().cancel(CancelCause::Requested);
        let stopped = package
            .use_locations_bounded(&root, &bounds, &storage)
            .err()
            .expect("pre-cancelled execution must stop");
        assert!(matches!(stopped, CheckedUseLocationReadError::Stopped(Stop::Cancelled {
            cause: CancelCause::Requested
        })));
    }
}

impl CheckedUseLocations<'_> {
    /// Lend the next exact row and rebuilt semantic path; errors fuse the cursor.
    #[implements("FR-038-AC-657")]
    #[implements("FR-038-AC-659")]
    #[implements("FR-038-AC-678", "FSpec-FR-322-AC-662", "FSpec-FR-322-AC-666")]
    pub fn next_location(
        &mut self,
    ) -> Result<Option<CheckedUseLocationRead<'_>>, CheckedUseLocationReadError> {
        if self.finished {
            return Ok(None);
        }
        match self.advance() {
            Ok(Some(index)) => {
                Ok(Some(CheckedUseLocationRead {
                    row: &self.rows[index],
                    path: &self.path,
                    temporal_interval: self.intervals.get(index).copied().flatten().and_then(
                        |(j, k)| self.sources.get(j)?.temporal_intervals.as_ref()?.get(k),
                    ),
                }))
            }
            Ok(None) => {
                self.finish();
                Ok(None)
            }
            Err(error) => {
                self.finish();
                Err(error)
            }
        }
    }

    /// Fuses the cursor and returns its path and lease to the caller's owner.
    fn finish(&mut self) {
        self.finished = true;
        self.path = Vec::new();
        self.allowance
            .storage
            .resize(0)
            .expect("shrinking a cursor lease is admitted");
    }

    #[implements("FR-038-AC-657")]
    #[implements("FR-038-AC-659")]
    #[implements("FR-038-AC-678", "FSpec-FR-322-AC-666")]
    fn advance(&mut self) -> Result<Option<usize>, CheckedUseLocationReadError> {
        if self.next == self.end {
            self.allowance.visit(Locus::Root, 1)?;
            return Ok(None);
        }
        let index = self.next;
        self.allowance.visit(Locus::Row(index), 1)?;
        let row = self
            .rows
            .get(index)
            .ok_or(CheckedUseLocationReadError::MissingRow)?;
        if !super::use_locations::delta(&mut self.path, &row.location, index, &mut self.allowance)?
        {
            return Err(CheckedUseLocationReadError::MissingRow);
        }
        if matches!(
            row.root.slot,
            super::CheckedUseLocationSlot::TemporalInterval { .. }
        ) {
            self.allowance.visit(Locus::Row(index), 1)?;
            let (j, k) = self
                .intervals
                .get(index)
                .copied()
                .flatten()
                .ok_or(CheckedUseLocationReadError::MissingRow)?;
            self.allowance.visit(Locus::Source(j), 1)?;
            self.sources
                .get(j)
                .and_then(|entry| entry.temporal_intervals.as_ref())
                .and_then(|pairs| pairs.get(k))
                .ok_or(CheckedUseLocationReadError::MissingRow)?;
        }
        self.next += 1;
        Ok(Some(index))
    }
}
