// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Same-emission order and progress authority bound to the selected monitor
//! closure (FR-361).

use super::selected_type_closure::SelectedMonitorTypeClosureErrorCode;
use super::selected_type_closure::{
    SelectedMonitorTypeClosureBoundedError, SelectedMonitorTypeClosureError,
};
use super::{CheckedMonitorClock, CheckedMonitorClockRead, CheckedMonitorPlanRef};
use crate::checked_package::v2::native_join_storage as storage;
use crate::checked_package::v2::timed_model::{admitted_time_source, AdmittedTimeSource};
use crate::checked_package::v2::{
    AdmissionBinding, CheckedNodeId, CheckedNodePathSegment, CheckedOccurrence,
    CheckedOccurrenceRole, CheckedRational,
};
use filament_exact::{Integer, Rational, Stop};

/// The admitted time source FSL selected for the monitored claim.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SelectedMonitorTimeSource {
    /// A dense time source.
    Dense,
    /// A tick time source with its exact checked period.
    Tick {
        /// The exact period of the checked time source.
        period: CheckedRational,
    },
}

/// The component of an authority row that failed its construction check.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectedMonitorAuthorityComponent {
    /// The occurrence is not a claim occurrence.
    Occurrence,
    /// The admitted order value is empty.
    OrderValue,
    /// The admitted progress association value is empty.
    ProgressAssociation,
}

/// The first component an authority row refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("selected monitor authority row refused: {component:?}")]
pub struct SelectedMonitorAuthorityRowError {
    /// The first refused component.
    pub component: SelectedMonitorAuthorityComponent,
}

/// Stable cause of a refused authority binding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectedMonitorAuthorityErrorCode {
    /// The plan's package does not retain the row's admission capability.
    ForeignEmission,
    /// The row's clause is not the plan's admitted clause.
    ClauseMismatch,
    /// The row's occurrence is not an admitted claim occurrence of the clause.
    OccurrenceMismatch,
    /// The occurrence's admitted time source differs from the row's.
    TimeSourceMismatch,
    /// The Exact identity of the clause's model subject or of the time source's
    /// unit is missing, ambiguous, or not a supported kind (FR-361).
    LayoutIdentityUnavailable,
}

/// The same-emission authority FSL admitted for one monitor root, as IR checks it.
///
/// The order and progress association values are FSL's and the observation
/// owner's; the row borrows them and IR never decodes or re-encodes them.
///
/// ```compile_fail
/// use filament_contract_model::SelectedMonitorAuthorityRow;
/// fn fabricate(row: &SelectedMonitorAuthorityRow<'_>) {
///     let _ = row.order_value;
/// }
/// ```
#[derive(Clone, Debug)]
pub struct SelectedMonitorAuthorityRow<'a> {
    admission: AdmissionBinding,
    clause: CheckedNodeId,
    occurrence: CheckedOccurrence,
    time_source: SelectedMonitorTimeSource,
    order_value: &'a [u8],
    progress_association: &'a [u8],
}

impl<'a> SelectedMonitorAuthorityRow<'a> {
    /// Build a row from FSL's `AdmittedPlanAuthority` components, unchanged.
    ///
    /// Refuses, in this order, a non-claim occurrence, an empty order value
    /// and an empty progress association value.
    pub fn try_new(
        admission: AdmissionBinding,
        clause: CheckedNodeId,
        occurrence: CheckedOccurrence,
        time_source: SelectedMonitorTimeSource,
        order_value: &'a [u8],
        progress_association: &'a [u8],
    ) -> Result<Self, SelectedMonitorAuthorityRowError> {
        let component = if occurrence.role != CheckedOccurrenceRole::Claim {
            Some(SelectedMonitorAuthorityComponent::Occurrence)
        } else if order_value.is_empty() {
            Some(SelectedMonitorAuthorityComponent::OrderValue)
        } else if progress_association.is_empty() {
            Some(SelectedMonitorAuthorityComponent::ProgressAssociation)
        } else {
            None
        };
        match component {
            Some(component) => Err(SelectedMonitorAuthorityRowError { component }),
            None => Ok(Self {
                admission,
                clause,
                occurrence,
                time_source,
                order_value,
                progress_association,
            }),
        }
    }
}

/// The result of IR's structural correspondence checks over the admitted facts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedMonitorAuthorityReceipt<'a> {
    clause: &'a CheckedNodeId,
    occurrence: CheckedOccurrence,
    clock: CheckedMonitorClockRead<'a>,
    order_value: &'a [u8],
    progress_association: &'a [u8],
}

impl<'a> SelectedMonitorAuthorityReceipt<'a> {
    /// The admitted clause of the monitor plan.
    pub fn clause(&self) -> &'a CheckedNodeId {
        self.clause
    }
    /// The selected claim occurrence.
    pub fn occurrence(&self) -> &CheckedOccurrence {
        &self.occurrence
    }
    /// The admitted clock read for the selected occurrence.
    pub fn clock(&self) -> &CheckedMonitorClockRead<'a> {
        &self.clock
    }
    /// FSL's admitted order value, as the row borrowed it.
    pub fn order_value(&self) -> &'a [u8] {
        self.order_value
    }
    /// The observation owner's admitted progress association value, as the row borrowed it.
    pub fn progress_association(&self) -> &'a [u8] {
        self.progress_association
    }
}

fn bounded_refusal(
    code: SelectedMonitorAuthorityErrorCode,
    at: &CheckedNodeId,
    occurrence: Option<&CheckedOccurrence>,
    bounds: &filament_exact::Bounds,
    storage_budget: &filament_exact::StorageBudget,
) -> Result<SelectedMonitorTypeClosureBoundedError, SelectedMonitorTypeClosureBoundedError> {
    let at = super::super::DiagnosticNode::copy(at, bounds, storage_budget)
        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
    Ok(SelectedMonitorTypeClosureBoundedError::Refused(
        SelectedMonitorTypeClosureError {
            code: SelectedMonitorTypeClosureErrorCode::Authority(code),
            at: Some(at),
            occurrence: occurrence.cloned(),
        },
    ))
}

fn same_period_bounded(
    admitted: &str,
    row: &CheckedRational,
    bounds: &filament_exact::Bounds,
    storage_budget: &filament_exact::StorageBudget,
) -> Result<bool, SelectedMonitorTypeClosureBoundedError> {
    let (numerator, denominator) = admitted.split_once('/').unwrap_or((admitted, "1"));
    let parse = |numerator: &str, denominator: &str| {
        let numerator = Integer::parse_canonical(numerator, bounds, storage_budget)?;
        let denominator = Integer::parse_canonical(denominator, bounds, storage_budget)?;
        if numerator.is_negative() || denominator.is_negative() || denominator.is_zero() {
            return Ok(None);
        }
        Rational::from_parts(&numerator, &denominator, bounds, storage_budget).map(Some)
    };
    let left = match parse(numerator, denominator) {
        Ok(Some(value)) => value,
        Err(Stop::Semantic(_)) | Ok(None) => return Ok(false),
        Err(stop) => return Err(SelectedMonitorTypeClosureBoundedError::Stopped(stop)),
    };
    let right = match parse(&row.numerator, &row.denominator) {
        Ok(Some(value)) => value,
        Err(Stop::Semantic(_)) | Ok(None) => return Ok(false),
        Err(stop) => return Err(SelectedMonitorTypeClosureBoundedError::Stopped(stop)),
    };
    bounds
        .poll()
        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
    Ok(left == right)
}

fn same_clause_bounded(
    left: &CheckedNodeId,
    right: &CheckedNodeId,
    bounds: &filament_exact::Bounds,
    storage_budget: &filament_exact::StorageBudget,
) -> Result<bool, SelectedMonitorTypeClosureBoundedError> {
    let mut pending = storage::LeasedVec::with_capacity(storage_budget, 0)
        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
    pending
        .push(left)
        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
    pending
        .push(right)
        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
    while let Some(node) = pending.pop() {
        bounds
            .poll()
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        storage::check_text_bytes(bounds, node.package.len())
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        for segment in &node.path {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            match segment {
                CheckedNodePathSegment::Name(name) => {
                    storage::check_text_bytes(bounds, name.len())
                        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                }
                CheckedNodePathSegment::Node(child) => pending
                    .push(child.as_ref())
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?,
                CheckedNodePathSegment::Dependency { package, .. } => {
                    storage::check_text_bytes(bounds, package.len())
                        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                }
                CheckedNodePathSegment::Index(_) | CheckedNodePathSegment::Operand(_) => {}
            }
        }
    }
    bounds
        .poll()
        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
    let mut current = storage_budget
        .reserve(0)
        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
    let mut old = None;
    use crate::checked_package::shared::{NodeComparisonEvent, NodeComparisonFailure};
    left.cmp_charged(right, &mut |event| {
        bounds
            .poll()
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        if let NodeComparisonEvent::Reserve(bytes) = event {
            drop(old.take());
            let next = storage_budget
                .reserve(bytes as u64)
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            old = Some(std::mem::replace(&mut current, next));
        }
        Ok(())
    })
    .map(|order| order.is_eq())
    .map_err(|error| match error {
        NodeComparisonFailure::Caller(error) => error,
        NodeComparisonFailure::Allocation { requested, .. } => {
            SelectedMonitorTypeClosureBoundedError::Stopped(Stop::Physical(
                filament_exact::PhysicalStop::Allocation {
                    requested_bytes: requested,
                },
            ))
        }
    })
}

impl<'a> CheckedMonitorPlanRef<'a> {
    pub(super) fn bind_authority_bounded(
        &self,
        row: &'a SelectedMonitorAuthorityRow<'a>,
        clocks: &[CheckedMonitorClockRead<'a>],
        bounds: &filament_exact::Bounds,
        storage_budget: &filament_exact::StorageBudget,
    ) -> Result<(SelectedMonitorAuthorityReceipt<'a>, usize), SelectedMonitorTypeClosureBoundedError>
    {
        bounds
            .poll()
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        let root = self.node_id();
        if !self.package.retains(&row.admission) {
            return Err(bounded_refusal(
                SelectedMonitorAuthorityErrorCode::ForeignEmission,
                root,
                None,
                bounds,
                storage_budget,
            )?);
        }
        if !same_clause_bounded(&row.clause, self.clause(), bounds, storage_budget)? {
            return Err(bounded_refusal(
                SelectedMonitorAuthorityErrorCode::ClauseMismatch,
                root,
                None,
                bounds,
                storage_budget,
            )?);
        }
        let mut selected = None;
        for (index, clock) in clocks.iter().enumerate() {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            if *clock.occurrence() == row.occurrence {
                selected = Some((index, clock));
                break;
            }
        }
        let Some((index, clock)) = selected else {
            return Err(bounded_refusal(
                SelectedMonitorAuthorityErrorCode::OccurrenceMismatch,
                self.clause(),
                Some(&row.occurrence),
                bounds,
                storage_budget,
            )?);
        };
        let mismatch = || {
            bounded_refusal(
                SelectedMonitorAuthorityErrorCode::TimeSourceMismatch,
                self.clause(),
                Some(&row.occurrence),
                bounds,
                storage_budget,
            )
        };
        bounds
            .poll()
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        let CheckedMonitorClock::ModelTime { source, .. } = clock.clock() else {
            return Err(mismatch()?);
        };
        bounds
            .poll()
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        let agrees = match (admitted_time_source(self.package, source), &row.time_source) {
            (Some(AdmittedTimeSource::Dense), SelectedMonitorTimeSource::Dense) => true,
            (
                Some(AdmittedTimeSource::Tick { period }),
                SelectedMonitorTimeSource::Tick { period: exact },
            ) => same_period_bounded(period, exact, bounds, storage_budget)?,
            _ => false,
        };
        if !agrees {
            return Err(mismatch()?);
        }
        Ok((
            SelectedMonitorAuthorityReceipt {
                clause: self.clause(),
                occurrence: row.occurrence.clone(),
                clock: clock.clone(),
                order_value: row.order_value,
                progress_association: row.progress_association,
            },
            index,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ix_trace_rs::trace;

    fn period(numerator: &str, denominator: &str) -> CheckedRational {
        CheckedRational {
            numerator: numerator.into(),
            denominator: denominator.into(),
        }
    }

    #[trace("TC-471", "FR-361-AC-1")]
    #[test]
    fn exact_period_comparison_rejects_invalid_denominators_and_text() {
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        assert!(same_period_bounded("2", &period("4", "2"), &bounds, &storage).unwrap());
        assert!(same_period_bounded("2/3", &period("4", "6"), &bounds, &storage).unwrap());
        for row in [
            period("0", "0"),
            period("2", "0"),
            period("-2", "1"),
            period("x", "1"),
            period("", "1"),
            period("2", "3"),
        ] {
            assert!(
                !same_period_bounded("2", &row, &bounds, &storage).unwrap(),
                "{row:?}"
            );
        }
    }

    #[trace("TC-471", "FR-361-AC-4")]
    #[test]
    fn exact_period_comparison_leases_scratch_from_the_caller_storage_owner() {
        let row = period(
            "40000000000000000000000000000000000000000000000000",
            "20000000000000000000000000000000000000000000000000",
        );
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let ample =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        assert!(same_period_bounded("2", &row, &bounds, &ample).unwrap());
        assert_eq!(ample.live(), 0, "scratch is released with the comparison");
        let starved =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 0);
        let error = same_period_bounded("2", &row, &bounds, &starved)
            .expect_err("no storage admits no arithmetic");
        assert!(matches!(
            error,
            SelectedMonitorTypeClosureBoundedError::Stopped(Stop::Physical(
                filament_exact::PhysicalStop::WorkspaceLimit { .. }
            ))
        ));
        assert_eq!(starved.live(), 0);
    }

    fn identity(text: &str, ordinal: u64) -> CheckedNodeId {
        CheckedNodeId {
            package: "ir-owned-authority-test".into(),
            path: vec![CheckedNodePathSegment::Name(text.into())],
            ordinal,
        }
    }

    #[trace("TC-471", "FR-361-AC-4")]
    #[test]
    fn clause_comparison_visits_each_component_and_leases_comparator_scratch() {
        let prefix = "prefix".repeat(2048);
        let left = identity(&format!("{prefix}a"), 0);
        let right = identity(&format!("{prefix}b"), 0);
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let ample =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        assert!(!same_clause_bounded(&left, &right, &bounds, &ample).unwrap());
        assert_eq!(ample.live(), 0, "flat borrowed comparisons keep no scratch");

        let wrap = |child| CheckedNodeId {
            package: "nested".into(),
            path: vec![CheckedNodePathSegment::Node(std::sync::Arc::new(child))],
            ordinal: 0,
        };
        let left = wrap(left);
        let right = wrap(identity(&format!("{prefix}a"), 0));
        let equal_storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        assert!(same_clause_bounded(&left, &right, &bounds, &equal_storage).unwrap());
        assert_eq!(equal_storage.live(), 0, "comparator scratch is released");
        let starved =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 0);
        let error = same_clause_bounded(&left, &right, &bounds, &starved).unwrap_err();
        assert!(matches!(
            error,
            SelectedMonitorTypeClosureBoundedError::Stopped(Stop::Physical(
                filament_exact::PhysicalStop::WorkspaceLimit { .. }
            ))
        ));
        assert_eq!(starved.live(), 0);
        let dependent = |package: &str, node| CheckedNodeId {
            package: "nested-dependency".into(),
            path: vec![CheckedNodePathSegment::Node(std::sync::Arc::new(
                CheckedNodeId {
                    package: "child".into(),
                    path: vec![CheckedNodePathSegment::Dependency {
                        package: package.into(),
                        node,
                    }],
                    ordinal: 0,
                },
            ))],
            ordinal: 0,
        };
        let selected = dependent("producer", 7);
        for (candidate, expected) in [
            (dependent("producer", 7), true),
            (dependent("producer-next", 7), false),
            (dependent("producer", 8), false),
        ] {
            assert_eq!(
                same_clause_bounded(&selected, &candidate, &bounds, &ample).unwrap(),
                expected,
                "nested dependency package and position keep their shared structural semantics"
            );
        }
    }

    #[trace("TC-471", "FR-358-AC-3")]
    #[test]
    fn authority_refusal_leases_its_owned_diagnostic_or_reports_the_storage_stop() {
        let mut at = identity(&"diagnostic".repeat(128), 4);
        let dependency = "diagnostic-selected-dependency".repeat(64);
        at.path.push(CheckedNodePathSegment::Dependency {
            package: dependency.into(),
            node: 3,
        });
        let occurrence = CheckedOccurrence {
            role: CheckedOccurrenceRole::Claim,
            ordinal: 7,
        };
        let code = SelectedMonitorAuthorityErrorCode::OccurrenceMismatch;
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        let full = bounded_refusal(code, &at, Some(&occurrence), &bounds, &storage).unwrap();
        let SelectedMonitorTypeClosureBoundedError::Refused(full) = full else {
            panic!("diagnostic should be retained")
        };
        assert_eq!(
            full.code,
            SelectedMonitorTypeClosureErrorCode::Authority(code)
        );
        assert_eq!(full.at.as_deref(), Some(&at));
        assert_eq!(full.occurrence, Some(occurrence.clone()));
        assert!(storage.live() > 0, "the held diagnostic owns a lease");
        drop(full);
        assert_eq!(
            storage.live(),
            0,
            "the lease is released with the diagnostic"
        );

        let starved =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 0);
        let stopped = bounded_refusal(code, &at, Some(&occurrence), &bounds, &starved)
            .expect_err("an unaffordable diagnostic stops");
        assert!(matches!(
            stopped,
            SelectedMonitorTypeClosureBoundedError::Stopped(Stop::Physical(
                filament_exact::PhysicalStop::WorkspaceLimit { .. }
            ))
        ));
        assert_eq!(starved.live(), 0);
    }
}
