// SPDX-License-Identifier: AGPL-3.0-or-later
//! Shared exact-limit assertion for the six admitted native join families.

use filament_contract_model::{
    CheckedNodeId, ExactTypeProjectionError, ExactTypeProjectionErrorCode, NativeJoinBudget,
    NativeJoinCharge, NativeJoinChargeKind, NativeJoinDeniedCharge, NativeJoinLocus,
    NativeJoinLocusSource, SelectedExactIdentities,
};
use filament_exact::funding_replay::assert_limit_sweep;
use ix_trace_rs::trace;

/// Trace: FR-358-AC-9, FR-357-AC-15.
#[trace("TC-467", "FR-358-AC-9", "FR-357-AC-15")]
#[test]
fn public_call_sites_share_finite_accounting_and_first_denial() {
    use filament_contract_model::test_support::read_account_with_work;
    use filament_exact::accounting_v2::{AdmissionResult, Counter};
    let mut account = read_account_with_work(8);
    let mut cursor = account.cursor();
    assert!(matches!(
        grant_prefix(&mut cursor, 3),
        AdmissionResult::Granted(_)
    ));
    assert!(matches!(
        grant_prefix(&mut cursor, 5),
        AdmissionResult::Granted(_)
    ));
    let paid = cursor.snapshot();
    assert_eq!(paid.consumed(filament_exact::LimitKind::WorkUnits), Some(8));
    let pending = cursor.pending().clone();
    let AdmissionResult::Denied(denied) = grant_prefix(&mut cursor, 3) else {
        panic!("a caller with no remaining work refuses the next selection");
    };
    assert_eq!(denied.denied.counter, Counter::Work);
    assert_eq!(denied.denied.next, 3);
    assert_eq!(denied.paid, paid);
    assert_eq!(cursor.snapshot(), paid);
    assert_eq!(cursor.pending(), &pending);

    let mut shorter = read_account_with_work(7);
    let mut cursor = shorter.cursor();
    assert!(matches!(
        grant_prefix(&mut cursor, 3),
        AdmissionResult::Granted(_)
    ));
    let prefix = cursor.snapshot();
    let pending = cursor.pending().clone();
    let AdmissionResult::Denied(denied) = grant_prefix(&mut cursor, 5) else {
        panic!("the second operation exceeds the remaining caller work");
    };
    assert_eq!(denied.denied.counter, Counter::Work);
    assert_eq!(denied.denied.next, 5);
    assert_eq!(denied.paid, prefix);
    assert_eq!(cursor.pending(), &pending);
    assert_eq!(
        grant_prefix(&mut cursor, 5),
        AdmissionResult::Denied(denied)
    );
    assert_eq!(cursor.snapshot(), prefix);

    let mut zero_storage = NativeJoinBudget::new(u64::MAX, 0);
    zero_storage.resume();
    let allocation_locus = NativeJoinLocus {
        source: NativeJoinLocusSource::TupleRow(2),
        form: "adapter allocation",
    };
    let mut allocation_ran = false;
    let allocation = zero_storage
        .accounted_charge(NativeJoinChargeKind::Storage, 1, allocation_locus)
        .map(|()| {
            allocation_ran = true;
            vec![42_u8]
        });
    assert_eq!(
        allocation,
        Err(NativeJoinDeniedCharge {
            kind: NativeJoinChargeKind::Storage,
            amount: 1,
        })
    );
    assert!(!allocation_ran, "allocation must follow an admitted charge");
    assert_eq!(zero_storage.consumed().storage, 0);
    assert_eq!(zero_storage.first_unpaid_locus(), Some(allocation_locus));
    assert_eq!(
        cursor.snapshot(),
        prefix,
        "native storage denial cannot alter caller work"
    );
}

pub(crate) fn projection_charge(
    budget: &NativeJoinBudget,
    account: &mut filament_exact::accounting_v2::SelectedAccount,
) -> NativeJoinCharge {
    NativeJoinCharge {
        work: account
            .cursor()
            .snapshot()
            .consumed(filament_exact::LimitKind::WorkUnits)
            .unwrap(),
        storage: budget.consumed().storage,
    }
}

pub(crate) fn projection_delta(
    budget: &NativeJoinBudget,
    account: &mut filament_exact::accounting_v2::SelectedAccount,
    prior_work: u64,
) -> NativeJoinCharge {
    let work = projection_charge(budget, account).work - prior_work;
    NativeJoinCharge {
        work,
        storage: budget
            .last_success_delta()
            .expect("native storage read settled")
            .storage,
    }
}

pub(crate) fn assert_projection_stop(
    budget: &NativeJoinBudget,
    denied: Option<NativeJoinDeniedCharge>,
    cursor_stopped: bool,
) {
    if cursor_stopped {
        assert_eq!(budget.first_unpaid(), None);
        assert_eq!(
            denied.expect("work denial").kind,
            NativeJoinChargeKind::Work
        );
    } else {
        assert_eq!(budget.first_unpaid(), denied);
    }
}

pub(crate) fn grant_prefix(
    cursor: &mut filament_exact::accounting_v2::Cursor<'_>,
    work: u64,
) -> filament_exact::accounting_v2::AdmissionResult {
    use filament_exact::accounting_v2::{EventKind, GrantRequest, PreflightOutcome};
    let mut event = cursor.pending().clone();
    event.kind = EventKind::CollectionVisit;
    event.phase_block = None;
    let mut next_pending = cursor.pending().clone();
    next_pending.stream_ordinal += 1;
    let PreflightOutcome::Ready(token) = cursor.preflight(GrantRequest {
        event,
        next_pending,
        work,
        results: 0,
        projection: 0,
        sizes: Vec::new(),
    }) else {
        panic!("fixture prefix preflight");
    };
    cursor.commit(token)
}

pub(crate) fn assert_exact_join(
    locus: &CheckedNodeId,
    mut run: impl FnMut(
        &mut NativeJoinBudget,
        &mut filament_exact::accounting_v2::Cursor<'_>,
    ) -> Result<SelectedExactIdentities, ExactTypeProjectionError>,
) -> (SelectedExactIdentities, NativeJoinCharge) {
    use filament_contract_model::test_support::{read_account, read_account_with_work};
    let mut ample = NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut account = read_account();
    let expected = run(&mut ample, &mut account.cursor()).expect("admitted native join succeeds");
    let required = projection_charge(&ample, &mut account);
    assert!(required.work > 0, "join must charge work");
    assert!(required.storage > 0, "join must charge storage");
    assert_eq!(
        ample.last_success_delta().unwrap().storage,
        required.storage
    );
    assert_eq!(ample.first_unpaid(), None);

    // The work and native storage channels each have their own measured
    // exact and one-below limits on the same caller-owned stream.
    for (total, code, limits) in [
        (
            required.work,
            ExactTypeProjectionErrorCode::ExhaustedWork,
            (|limit| (limit, u64::MAX)) as fn(u64) -> (u64, u64),
        ),
        (
            required.storage,
            ExactTypeProjectionErrorCode::ExhaustedStorage,
            |limit| (u64::MAX, limit),
        ),
    ] {
        assert_limit_sweep(
            total,
            |limit| {
                let (work, storage) = limits(limit);
                run(
                    &mut NativeJoinBudget::new(u64::MAX, storage),
                    &mut read_account_with_work(work).cursor(),
                )
            },
            |denied| denied.code == code,
            &expected,
        );
        let (work, storage) = limits(total);
        let mut exact = NativeJoinBudget::new(u64::MAX, storage);
        let mut account = read_account_with_work(work);
        assert_eq!(run(&mut exact, &mut account.cursor()), Ok(expected.clone()));
        assert_eq!(projection_charge(&exact, &mut account), required);
        assert_eq!(
            exact.last_success_delta().unwrap().storage,
            required.storage
        );
        assert_eq!(exact.first_unpaid(), None);

        let (work, storage) = limits(total - 1);
        let mut short = NativeJoinBudget::new(u64::MAX, storage);
        let mut account = read_account_with_work(work);
        let denied =
            run(&mut short, &mut account.cursor()).expect_err("one below exact allowance refuses");
        assert_eq!(denied.code, code);
        let paid = projection_charge(&short, &mut account);
        assert!(paid.work <= work && paid.storage <= storage);
        assert_eq!(short.last_success_delta(), None);
        match code {
            ExactTypeProjectionErrorCode::ExhaustedWork => {
                assert!(denied.accounting.is_some());
                assert_eq!(denied.configured_bound, Some(work));
                assert_eq!(denied.work, paid.work);
                assert_eq!(denied.denied.unwrap().kind, NativeJoinChargeKind::Work);
            }
            ExactTypeProjectionErrorCode::ExhaustedStorage => {
                if denied.requested.is_some() {
                    assert_eq!(denied.requested.as_deref(), Some(locus));
                    assert_eq!(denied.at.as_deref(), Some(locus));
                    assert!(denied.form.is_some());
                }
                assert_eq!(denied.denied, short.first_unpaid());
                assert_eq!(denied.denied.unwrap().kind, NativeJoinChargeKind::Storage);
            }
            _ => unreachable!(),
        }
    }

    let mut zero_storage = NativeJoinBudget::new(u64::MAX, 0);
    let denied =
        run(&mut zero_storage, &mut read_account().cursor()).expect_err("zero storage refuses");
    assert_eq!(denied.code, ExactTypeProjectionErrorCode::ExhaustedStorage);
    assert_eq!(denied.requested, None);
    assert_eq!(denied.at, None);
    assert_eq!(denied.form, None);
    assert_eq!(zero_storage.consumed().storage, 0);
    assert_eq!(denied.denied, zero_storage.first_unpaid());
    (expected, required)
}

/// Each external locus source is admitted at the exact cumulative allowance and, one
/// unit below, is reported unchanged as the first unpaid locus without consuming.
#[trace("TC-471", "FR-358-AC-10")]
#[test]
fn external_loci_report_their_exact_source_at_the_allowance_edge() {
    let sources = [
        NativeJoinLocusSource::AdapterRow(4),
        NativeJoinLocusSource::AuthorityRow,
        NativeJoinLocusSource::PreparationSelection(7),
        NativeJoinLocusSource::PreparationOutput(9),
        NativeJoinLocusSource::MonitorAuthority,
    ];
    for source in sources {
        let locus = NativeJoinLocus {
            source,
            form: "external form",
        };
        let mut exact = NativeJoinBudget::new(2 + 5, 0);
        exact.resume();
        assert_eq!(
            exact.accounted_charge(NativeJoinChargeKind::Work, 2, locus),
            Ok(())
        );
        assert_eq!(
            exact.accounted_charge(NativeJoinChargeKind::Work, 5, locus),
            Ok(())
        );
        assert_eq!(
            exact.consumed(),
            NativeJoinCharge {
                work: 7,
                storage: 0
            }
        );
        assert_eq!(exact.first_unpaid_locus(), None);

        let mut short = NativeJoinBudget::new(2 + 5 - 1, 0);
        short.resume();
        assert_eq!(
            short.accounted_charge(NativeJoinChargeKind::Work, 2, locus),
            Ok(())
        );
        let denied = NativeJoinDeniedCharge {
            kind: NativeJoinChargeKind::Work,
            amount: 5,
        };
        assert_eq!(
            short.accounted_charge(NativeJoinChargeKind::Work, 5, locus),
            Err(denied)
        );
        assert_eq!(
            short.consumed(),
            NativeJoinCharge {
                work: 2,
                storage: 0
            }
        );
        assert_eq!(short.first_unpaid(), Some(denied));
        assert_eq!(short.first_unpaid_locus(), Some(locus));
    }
}
