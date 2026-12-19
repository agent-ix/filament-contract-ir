//! Bounded exact nonnegative arithmetic and structural validation visits.

use super::stage_storage::{Position, Site};
use super::WorkMeter;
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::JsonPointer;
use filament_exact::Integer;
use ix_trace_rs::implements;
use std::cmp::Ordering;

/// A borrowed arithmetic position at the caller's current graph site.
pub(super) fn site<'a>(meter: &WorkMeter, at: impl Into<Position<'a>>) -> Site<'a> {
    let (index, form) = meter
        .site()
        .map_or((0, "graph"), |site| (site.index, site.form));
    Site::new(super::PackageReadStage::Graph, index, form, at)
}

/// Charges work at the caller's original active locus, preserving its amount
/// and denial accounting. A charge made with no active locus records `site`
/// as its locus instead, so a denial never loses where it happened. Only the
/// denied outcome's borrowed pointer is paid and materialized here; an admitted
/// charge allocates nothing.
#[implements("FR-038-AC-508", "FR-358-AC-11")]
pub(super) fn work_at(
    meter: &mut WorkMeter,
    site: Site<'_>,
    amount: u64,
) -> Result<(), ValidationFailure> {
    if meter.budget_mut().is_none() {
        return meter.charge(amount, || site.at.build());
    }
    // The original charge records its first-unpaid locus before any diagnostic
    // reservation. Its temporary empty pointer owns no heap.
    let borrowed = meter.budget_mut().is_some_and(|budget| {
        let unlocated = budget.active_locus().is_none();
        if unlocated {
            budget.set_active_locus(Some(site.locus(site.form)));
        }
        unlocated
    });
    let charged = meter.charge(amount, JsonPointer::root);
    if borrowed {
        if let Some(budget) = meter.budget_mut() {
            budget.set_active_locus(None);
        }
    }
    match charged {
        Err(ValidationFailure::Budget(mut stop)) => {
            let paid = meter
                .budget_mut()
                .is_some_and(|budget| budget.prepay_diagnostic(site.at.pointer_len() as u128));
            stop.path = paid.then(|| site.at.build());
            Err(ValidationFailure::Budget(stop))
        }
        outcome => outcome,
    }
}

fn parse(digits: &str, meter: &mut WorkMeter, at: Site<'_>) -> Result<Integer, ValidationFailure> {
    meter.exact_integer(digits)?.ok_or_else(|| {
        super::stage_storage::refuse(
            meter,
            &at,
            super::stage_storage::Refusal::new(
                super::CheckedPackageRefusalCode::MalformedWire,
                at.at,
            ),
        )
    })
}

/// Decide reduction from validated canonical decimal magnitudes. Zero and the
/// both-even shortcut do not run a GCD and therefore charge no GCD bound.
pub(super) fn coprime(
    numerator: &str,
    denominator: &str,
    meter: &mut WorkMeter,
    at: Site<'_>,
) -> Result<bool, ValidationFailure> {
    let previous = meter.site();
    meter.at_node(at.index, at.form);
    let result = (|| {
        let left = parse(numerator, meter, at)?;
        let right = parse(denominator, meter, at)?;
        if left.is_zero() {
            return Ok(right == Integer::one());
        }
        if right.is_zero() {
            return Ok(left == Integer::one());
        }
        if left.is_even() && right.is_even() {
            return Ok(false);
        }
        let reduced = meter.exact_rational(&left, &right)?;
        Ok(reduced.numerator() == &left && reduced.denominator() == &right)
    })();
    meter.restore_site(previous);
    result
}

/// Cross multiplication through bounded exact integers.
pub(super) fn compare_rationals(
    left: (&str, &str),
    right: (&str, &str),
    meter: &mut WorkMeter,
    at: Site<'_>,
) -> Result<Ordering, ValidationFailure> {
    let previous = meter.site();
    meter.at_node(at.index, at.form);
    let result = (|| {
        let left_numerator = parse(left.0, meter, at)?;
        let left_denominator = parse(left.1, meter, at)?;
        let right_numerator = parse(right.0, meter, at)?;
        let right_denominator = parse(right.1, meter, at)?;
        let scaled_left = meter.exact_mul(&left_numerator, &right_denominator)?;
        let scaled_right = meter.exact_mul(&right_numerator, &left_denominator)?;
        Ok(scaled_left.cmp(&scaled_right))
    })();
    meter.restore_site(previous);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use filament_exact::{
        Bounds, CancelCause, LimitKind, PhysicalStop, Stop, StorageBudget, StorageClass,
    };
    use ix_trace_rs::trace;

    #[trace("TC-472", "FR-038-AC-516", "FR-038-AC-508")]
    #[test]
    fn bounded_multilimb_reduction_releases_live_storage_and_keeps_stage_visits() {
        let numerator = "340282366920938463463374607431768211457";
        let denominator = "340282366920938463463374607431768211459";
        let bounds = crate::exact_fixture::bounds();
        let owner = StorageBudget::new(StorageClass::Workspace, 1 << 20);
        let mut budget = super::super::NativeJoinBudget::new(0, 0).with_execution(&bounds, &owner);
        assert_eq!(
            coprime(
                numerator,
                denominator,
                &mut WorkMeter::over(&mut budget),
                at()
            ),
            Ok(true)
        );
        assert_eq!(budget.consumed().work, 0);
        assert_eq!(owner.live(), 0);
        let denied = StorageBudget::new(StorageClass::Workspace, 0);
        let mut budget = super::super::NativeJoinBudget::new(0, 0).with_execution(&bounds, &denied);
        assert!(matches!(
            coprime(
                numerator,
                denominator,
                &mut WorkMeter::over(&mut budget),
                at()
            ),
            Err(ValidationFailure::Stopped(Stop::Physical(
                PhysicalStop::WorkspaceLimit { bound: 0, .. }
            )))
        ));
        assert_eq!(denied.live(), 0);
        assert_eq!(budget.consumed().work, 0);
    }

    #[trace("FR-038-AC-516", "FR-038-AC-668")]
    #[test]
    fn bounded_exact_arithmetic_preserves_value_limit_and_cancellation() {
        let fixture = crate::exact_fixture::bounds();
        let mut limits = *fixture.limits();
        limits.integer_bits = 8;
        let bounds = Bounds::new(limits, fixture.cancel().clone());
        let owner = StorageBudget::new(StorageClass::Workspace, 1 << 20);
        let mut budget = super::super::NativeJoinBudget::new(0, 0).with_execution(&bounds, &owner);
        assert!(matches!(
            coprime("256", "1", &mut WorkMeter::over(&mut budget), at()),
            Err(ValidationFailure::Stopped(Stop::ValueLimit {
                limit: LimitKind::IntegerBits,
                bound: 8,
                ..
            }))
        ));
        assert_eq!(owner.live(), 0);
        bounds.cancel().cancel(CancelCause::Deadline);
        assert_eq!(
            compare_rationals(
                ("1", "2"),
                ("2", "3"),
                &mut WorkMeter::over(&mut budget),
                at()
            ),
            Err(ValidationFailure::Stopped(Stop::Cancelled {
                cause: CancelCause::Deadline
            }))
        );
        assert_eq!(owner.live(), 0);
    }

    /// The rational a charge is reported at in these tests.
    fn at() -> Site<'static> {
        Site::new(
            super::super::PackageReadStage::Graph,
            0,
            "timed_model",
            super::super::stage_storage::Path::root().key("scale"),
        )
    }

    fn check(numerator: &str, denominator: &str) -> bool {
        let mut meter = WorkMeter::new(u64::MAX);
        coprime(numerator, denominator, &mut meter, at()).expect("unbounded work")
    }

    #[trace("TC-048", "FR-038-AC-121")]
    #[test]
    fn tc_048_decides_reduction_beyond_u128() {
        assert!(check("340282366920938463463374607431768211457", "1"));
        assert!(check("5463", "20"));
        assert!(!check("27315", "100"));
        assert!(check("0", "1"));
        assert!(!check("0", "2"));
        assert!(!check(
            "680564733841876926926749214863536422914",
            "340282366920938463463374607431768211457"
        ));
        assert!(check(
            "340282366920938463463374607431768211456",
            "340282366920938463463374607431768211457"
        ));
    }

    fn compare(left: (&str, &str), right: (&str, &str)) -> Ordering {
        let mut meter = WorkMeter::new(u64::MAX);
        compare_rationals(left, right, &mut meter, at()).expect("unbounded work")
    }

    /// The cross-multiplied comparison is exact beyond 64 bits and orders
    /// rationals, equal ones included, as their values do.
    #[trace("TC-048", "FR-038-AC-121")]
    #[test]
    fn tc_048_compares_rationals_exactly_beyond_2_pow_64() {
        let above = ("18446744073709551617", "3");
        let below = ("18446744073709551616", "3");
        assert_eq!(compare(above, below), Ordering::Greater);
        assert_eq!(compare(below, above), Ordering::Less);
        assert_eq!(compare(above, above), Ordering::Equal);
        assert_eq!(compare(("1", "2"), ("2", "3")), Ordering::Less);
        assert_eq!(compare(("2", "4"), ("1", "2")), Ordering::Equal);
        assert_eq!(compare(("0", "1"), ("0", "7")), Ordering::Equal);
        assert_eq!(compare(("0", "1"), ("1", "99")), Ordering::Less);
        // 2^32 * 2^32 carries across limbs: (2^32 / 1) against (2^64 / 2^32).
        assert_eq!(
            compare(("4294967296", "1"), ("18446744073709551616", "4294967296")),
            Ordering::Equal
        );
    }

    /// Exact comparison does not spend the stage's discrete visit allowance.
    #[trace("TC-048", "FR-038-AC-3")]
    #[test]
    fn tc_048_comparison_uses_bounds_without_a_stage_visit_charge() {
        let left = ("18446744073709551617", "3");
        let right = ("18446744073709551616", "3");
        let mut meter = WorkMeter::new(0);
        assert_eq!(
            compare_rationals(left, right, &mut meter, at()),
            Ok(Ordering::Greater)
        );
        assert_eq!(meter.consumed(), 0);
    }
}
