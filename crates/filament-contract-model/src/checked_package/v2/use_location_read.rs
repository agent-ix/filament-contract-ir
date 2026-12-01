// SPDX-License-Identifier: AGPL-3.0-or-later
//! Bounded lending reads of admitted consuming-use locations.

use super::use_location_walk::{self as walk, Charge, CheckedUseLocationLocus as Locus};
use super::{
    CheckedKeyOrdinal, CheckedPackageV2, CheckedUseLocationRoot, CheckedUseSemanticLocation,
};
use ix_trace_rs::implements;

/// Why an exact root's locations could not be reconstructed.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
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
    /// The first unpaid operation exceeded the caller's work allowance.
    #[error("consuming-use reconstruction exhausted its work allowance")]
    WorkExhausted {
        /// Caller-supplied cumulative work ceiling.
        limit: u64,
        /// Attempted cumulative work, including the denied operation.
        consumed: u64,
        /// The first operation the caller could not pay for.
        locus: Locus,
    },
}

/// A factory failure together with the work successfully paid before it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("{error}")]
#[implements("FR-038-AC-660")]
pub struct CheckedUseLocationSetupError {
    /// The original setup error, including attempted work and locus on exhaustion.
    #[source]
    pub error: CheckedUseLocationReadError,
    /// Successfully paid setup work, excluding the entire denied operation.
    pub consumed_work: u64,
}

/// One row and its rebuilt path, borrowed until the cursor advances again.
#[derive(Debug)]
pub struct CheckedUseLocationRead<'a> {
    /// The exact admitted consuming visit and selected occurrence/region.
    pub row: &'a CheckedUseSemanticLocation,
    /// Current independently captured semantic path.
    pub path: &'a [CheckedKeyOrdinal],
}

struct Allowance {
    limit: u64,
    consumed: u64,
}
impl Charge for Allowance {
    type Error = CheckedUseLocationReadError;
    #[implements("FR-038-AC-659")]
    #[implements("FR-038-AC-660")]
    fn work(&mut self, locus: Locus, amount: u64) -> Result<(), Self::Error> {
        let consumed = self.consumed.saturating_add(amount);
        if consumed > self.limit {
            return Err(CheckedUseLocationReadError::WorkExhausted {
                limit: self.limit,
                consumed,
                locus,
            });
        }
        self.consumed = consumed;
        Ok(())
    }
    #[implements("FR-038-AC-659")]
    fn storage(&mut self, locus: Locus, bytes: usize) -> Result<(), Self::Error> {
        self.work(locus, walk::count(bytes))
    }
}

/// A cancellable lending cursor retaining only the current full semantic path.
pub struct CheckedUseLocations<'a> {
    rows: &'a [CheckedUseSemanticLocation],
    next: usize,
    end: usize,
    path: Vec<CheckedKeyOrdinal>,
    allowance: Allowance,
    finished: bool,
}

impl CheckedPackageV2 {
    /// Read one exact consuming root in visit order under a cumulative work limit.
    ///
    /// Setup, root lookup, every pending walk entry, row and path change share
    /// this allowance. A denied step yields no partial view and fuses the
    /// cursor. Dropping it cancels reconstruction without changing the package.
    #[implements("FR-038-AC-657")]
    #[implements("FR-038-AC-659")]
    #[implements("FR-038-AC-660")]
    pub fn use_locations(
        &self,
        root: &CheckedUseLocationRoot,
        work_limit: u64,
    ) -> Result<CheckedUseLocations<'_>, CheckedUseLocationReadError> {
        self.use_locations_with_work(root, work_limit)
            .map_err(|failure| failure.error)
    }

    /// Read one exact root, retaining successfully paid setup work on every failure.
    ///
    /// The failure's `consumed_work` comes from the same allowance used by the
    /// successful cursor. It excludes a denied operation in full, while the
    /// original error retains its attempted cumulative work and unpaid locus.
    #[implements("FR-038-AC-657")]
    #[implements("FR-038-AC-659")]
    #[implements("FR-038-AC-660")]
    pub fn use_locations_with_work(
        &self,
        root: &CheckedUseLocationRoot,
        work_limit: u64,
    ) -> Result<CheckedUseLocations<'_>, CheckedUseLocationSetupError> {
        let mut allowance = Allowance {
            limit: work_limit,
            consumed: 0,
        };
        let setup = (|| {
            allowance.work(Locus::Root, 1)?;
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
                allowance.work(Locus::Root, 3)?;
                let mid = low + (high - low) / 2;
                match roots.roots[mid].key().cmp(&key) {
                    std::cmp::Ordering::Less => low = mid + 1,
                    std::cmp::Ordering::Greater => high = mid,
                    std::cmp::Ordering::Equal => {
                        allowance.work(Locus::Root, 3)?;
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
            }),
            Err(error) => Err(CheckedUseLocationSetupError {
                error,
                consumed_work: allowance.consumed,
            }),
        }
    }
}

impl CheckedUseLocations<'_> {
    /// Work consumed by setup and all successfully prepaid cursor steps.
    #[implements("FR-038-AC-659")]
    #[implements("FR-038-AC-660")]
    pub fn consumed_work(&self) -> u64 {
        self.allowance.consumed
    }

    /// Lend the next exact row and rebuilt semantic path; errors fuse the cursor.
    #[implements("FR-038-AC-657")]
    #[implements("FR-038-AC-659")]
    pub fn next_location(
        &mut self,
    ) -> Result<Option<CheckedUseLocationRead<'_>>, CheckedUseLocationReadError> {
        if self.finished {
            return Ok(None);
        }
        match self.advance() {
            Ok(Some(index)) => Ok(Some(CheckedUseLocationRead {
                row: &self.rows[index],
                path: &self.path,
            })),
            Ok(None) => {
                self.finished = true;
                Ok(None)
            }
            Err(error) => {
                self.finished = true;
                Err(error)
            }
        }
    }

    #[implements("FR-038-AC-657")]
    #[implements("FR-038-AC-659")]
    fn advance(&mut self) -> Result<Option<usize>, CheckedUseLocationReadError> {
        if self.next == self.end {
            self.allowance.work(Locus::Root, 1)?;
            return Ok(None);
        }
        let index = self.next;
        self.allowance.work(Locus::Row(index), 1)?;
        let row = self
            .rows
            .get(index)
            .ok_or(CheckedUseLocationReadError::MissingRow)?;
        if !super::use_locations::delta(&mut self.path, &row.location, index, &mut self.allowance)?
        {
            return Err(CheckedUseLocationReadError::MissingRow);
        }
        self.next += 1;
        Ok(Some(index))
    }
}
