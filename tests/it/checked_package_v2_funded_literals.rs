// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Literal ownership stays with the original native decoder and caller ledger.

use crate::support::funding_replay::{assert_observed_step_order, Replay};
use filament_contract_model::{
    CheckedJson, CheckedLiteralReadError, CheckedLiteralValue, CheckedNativeTraversalBudget,
    CheckedNodeId, CheckedTerm, CheckedTraversalBudget, CheckedTraversalCharge, LiteralKind,
    NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource,
};
use filament_exact::funding_replay::{assert_deny_each, Gate};
use filament_exact::{Cancel, CancelCause, Integer};
use ix_trace_rs::trace;
use serde_json::json;
use std::mem::size_of;

fn locus() -> NativeJoinLocus {
    NativeJoinLocus {
        source: NativeJoinLocusSource::Package,
        form: "original_literal",
    }
}

fn literal(kind: LiteralKind, value: serde_json::Value) -> CheckedTerm {
    CheckedTerm::Literal {
        type_id: CheckedNodeId {
            package: "literal".into(),
            path: vec![],
            ordinal: 0,
        },
        value_kind: kind,
        value: CheckedJson::from_serializable(&value).unwrap(),
    }
}

#[derive(Debug)]
struct Original;
static ORIGINAL: Original = Original;

struct Ledger {
    limits: [u128; 3],
    paid: [u128; 3],
    events: Vec<CheckedTraversalCharge>,
    denied: Option<CheckedTraversalCharge>,
    deny_at: Option<usize>,
}
impl Ledger {
    fn new(limits: [u128; 3]) -> Self {
        Self {
            limits,
            paid: [0; 3],
            events: vec![],
            denied: None,
            deny_at: None,
        }
    }
    fn unlimited() -> Self {
        Self::new([u128::MAX; 3])
    }
}
impl CheckedTraversalBudget for Ledger {
    type Error = &'static Original;
    fn charge(&mut self, event: CheckedTraversalCharge) -> Result<(), Self::Error> {
        let amounts = match event {
            CheckedTraversalCharge::Work { units, locus: at } => {
                assert_eq!(at, locus());
                [units, 0, 0]
            }
            CheckedTraversalCharge::Storage {
                footprint,
                locus: at,
            } => {
                assert_eq!(at, locus());
                [0, footprint.logical_units, footprint.owned_bytes]
            }
            CheckedTraversalCharge::AllocationReservation { locus: at, .. } => {
                assert_eq!(at, locus());
                [0; 3]
            }
        };
        if self.denied.is_some()
            || self.deny_at == Some(self.events.len())
            || (0..3).any(|index| amounts[index] > self.limits[index] - self.paid[index])
        {
            self.denied.get_or_insert(event);
            return Err(&ORIGINAL);
        }
        for (paid, amount) in self.paid.iter_mut().zip(amounts) {
            *paid += amount;
        }
        self.events.push(event);
        Ok(())
    }
}

#[trace(
    "FR-038-AC-668",
    "FR-038-AC-669",
    "FSpec-FR-091-AC-56",
    "FSpec-TC-1231"
)]
#[test]
fn funded_literals_preserve_native_values_borrowed_text_and_malformed_outcomes() {
    let cases = [
        (LiteralKind::Boolean, json!(true)),
        (
            LiteralKind::Integer,
            json!("-12345678901234567890123456789012345678901234567890"),
        ),
        (LiteralKind::Integer, json!(42)),
        (
            LiteralKind::Rational,
            json!("-12345678901234567890123456789012345678901234567890/7"),
        ),
        (
            LiteralKind::Quantity,
            json!("2/12345678901234567890123456789012345678901234567891"),
        ),
        (LiteralKind::Decimal, json!("-0001.2300")),
        (LiteralKind::Decimal, json!("-0.000")),
        (LiteralKind::Decimal, json!("--1.0")),
        (LiteralKind::Float32Bits, json!("80000000")),
        (LiteralKind::Float64Bits, json!("7ff8000000000001")),
        (LiteralKind::Text, json!("borrowed text")),
        (LiteralKind::String, json!("native string")),
        (LiteralKind::Bytes, json!("00ff")),
        (LiteralKind::JsonObject, json!(r#"{"a":1}"#)),
        (
            LiteralKind::Uuid,
            json!("00000000-0000-0000-0000-000000000000"),
        ),
        (LiteralKind::Timestamp, json!(i128::MAX.to_string())),
        (LiteralKind::Enum, json!("READY")),
        (LiteralKind::None, json!(null)),
        (LiteralKind::Reference, json!("canonical-target")),
        (LiteralKind::Bytes, json!("00FF")),
        (LiteralKind::JsonObject, json!(r#"{"a": 1}"#)),
        (LiteralKind::Integer, json!("00")),
        (LiteralKind::Rational, json!("1/2/3")),
        (LiteralKind::Decimal, json!("1.2.3")),
        (LiteralKind::Timestamp, json!("too-large")),
        (LiteralKind::Boolean, json!("true")),
        (LiteralKind::None, json!(false)),
    ];
    for (kind, payload) in cases {
        let term = literal(kind, payload);
        let mut ledger = Ledger::unlimited();
        let funded = term.literal_read_with_budget(&mut ledger, locus()).unwrap();
        assert_eq!(funded, term.literal_read(), "{kind:?}");
        if let Some(read) = funded {
            match read.value {
                CheckedLiteralValue::Text(text)
                | CheckedLiteralValue::String(text)
                | CheckedLiteralValue::Uuid(text)
                | CheckedLiteralValue::Enum(text)
                | CheckedLiteralValue::Reference(text) => {
                    let CheckedTerm::Literal { value, .. } = &term else {
                        unreachable!()
                    };
                    assert!(std::ptr::eq(text, value.as_str().unwrap()));
                    assert_eq!(ledger.paid[1..], [0, 0], "borrowing creates no ownership");
                }
                CheckedLiteralValue::Bytes(bytes) => {
                    assert_eq!(bytes, [0x00, 0xff]);
                    assert!(ledger.paid[1] > 0, "decoded Bytes owns storage");
                }
                CheckedLiteralValue::JsonObject(text) => {
                    let CheckedTerm::Literal { value, .. } = &term else {
                        unreachable!()
                    };
                    assert!(std::ptr::eq(text, value.as_str().unwrap()));
                    assert_eq!(
                        ledger.paid[1..],
                        [0, 0],
                        "canonical JSON text stays borrowed"
                    );
                }
                CheckedLiteralValue::Decimal {
                    coefficient,
                    scale: 4,
                } => {
                    assert_eq!(coefficient, Integer::from(-12300_i64));
                }
                CheckedLiteralValue::Decimal {
                    coefficient,
                    scale: 3,
                } => {
                    assert_eq!(coefficient, Integer::zero());
                }
                _ => {}
            }
        }
    }
}

#[trace("FR-038-AC-668", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn funded_literal_footprints_pay_decimal_lengths_and_original_initialized_limb_block() {
    let decimal = literal(LiteralKind::Decimal, json!("1.00"));
    let mut ledger = Ledger::unlimited();
    let read = decimal
        .literal_read_with_budget(&mut ledger, locus())
        .unwrap()
        .unwrap();
    assert_eq!(
        read.value,
        CheckedLiteralValue::Decimal {
            coefficient: Integer::from(100_i64),
            scale: 2
        }
    );
    // Two scratch Strings each own exactly "100", and one native Integer.
    assert_eq!(ledger.paid[1], 2 * (1 + 3) + 1);
    assert_eq!(
        ledger.paid[2],
        (2 * size_of::<String>() + 6 + size_of::<Integer>()) as u128
    );
    let requests: Vec<_> = ledger
        .events
        .iter()
        .filter_map(|event| match event {
            CheckedTraversalCharge::AllocationReservation { bytes, .. } => Some(*bytes),
            _ => None,
        })
        .collect();
    assert_eq!(requests, [3, 3]);

    let text = format!("1{}", "0".repeat(199));
    let integer = literal(LiteralKind::Integer, json!(text));
    let mut ledger = Ledger::unlimited();
    let read = integer
        .literal_read_with_budget(&mut ledger, locus())
        .unwrap()
        .unwrap();
    assert_eq!(
        read.value,
        CheckedLiteralValue::Integer(text.parse().unwrap())
    );
    // Exact's 200-digit parse requests and initializes 22 u32 limbs.
    assert_eq!(ledger.paid[1], 1 + 88);
    assert_eq!(ledger.paid[2], size_of::<Integer>() as u128 + 88);
    assert!(matches!(
        ledger.events.last(),
        Some(CheckedTraversalCharge::AllocationReservation { bytes: 88, .. })
    ));
}

#[trace("FR-038-AC-668", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn funded_literals_use_exact_remaining_original_allowances_without_refunds() {
    let term = literal(
        LiteralKind::Decimal,
        json!(format!("-{}.001", "9".repeat(200))),
    );
    let preconsumed = [7, 11, 13];
    let mut measured = Ledger::unlimited();
    measured.paid = preconsumed;
    let expected = term
        .literal_read_with_budget(&mut measured, locus())
        .unwrap();
    let mut exact = Ledger::new(measured.paid);
    exact.paid = preconsumed;
    assert_eq!(
        term.literal_read_with_budget(&mut exact, locus()).unwrap(),
        expected
    );
    assert_eq!(exact.paid, measured.paid);
    assert_eq!(exact.events, measured.events);
    for resource in 0..3 {
        for limit in [preconsumed[resource], measured.paid[resource] - 1] {
            let mut limits = measured.paid;
            limits[resource] = limit;
            let mut short = Ledger::new(limits);
            short.paid = preconsumed;
            let error = term
                .literal_read_with_budget(&mut short, locus())
                .unwrap_err();
            assert!(
                matches!(error, CheckedLiteralReadError::Budget(original) if std::ptr::eq(original, &ORIGINAL))
            );
            assert_eq!(short.events, measured.events[..short.events.len()]);
            assert!(short.paid[resource] <= limit);
            assert!(short.denied.is_some());
            let paid = short.paid;
            let denied = short.denied;
            assert!(term.literal_read_with_budget(&mut short, locus()).is_err());
            assert_eq!(
                short.paid, paid,
                "retry cannot refund or reset prior payment"
            );
            assert_eq!(short.denied, denied, "original first denial stays first");
        }
    }
}

#[trace(
    "FR-038-AC-668",
    "FR-038-AC-669",
    "FR-358-AC-2",
    "FR-358-AC-3",
    "FR-358-AC-21",
    "FR-358-AC-22"
)]
#[test]
fn funded_literal_reservation_denial_returns_original_error_and_paid_prefix() {
    let term = literal(LiteralKind::Integer, json!("9".repeat(200)));
    assert_deny_each_literal_event(&term);
}

/// Every event of the literal read, denied in turn, returns the original denial
/// at the all-permit prefix (FR-419-AC-1), and its real events and allocations
/// keep Retain before Capacity and allocation after Capacity (FR-358-AC-22).
/// Write markers are not observable, so the write-order part of FR-419-AC-3
/// is not checked.
fn assert_deny_each_literal_event(term: &CheckedTerm) {
    let owner = |gate: &mut Gate<'_, CheckedTraversalCharge>| {
        term.literal_read_with_budget(&mut Replay(gate), locus())
            .map(drop)
            .map_err(|error| match error {
                CheckedLiteralReadError::Budget(index) => index,
                other => panic!("original caller denial required: {other:?}"),
            })
    };
    assert_deny_each(owner, |index| index);
    assert_observed_step_order(owner);
}

#[trace(
    "FR-038-AC-668",
    "FR-038-AC-669",
    "FR-358-AC-2",
    "FR-358-AC-3",
    "FR-358-AC-21",
    "FR-358-AC-22",
    "FSpec-TC-1231"
)]
#[test]
fn funded_json_object_validation_uses_original_reservations() {
    let term = literal(LiteralKind::JsonObject, json!(r#"{"a":[1,true,null]}"#));
    let mut measured = Ledger::unlimited();
    assert!(term
        .literal_read_with_budget(&mut measured, locus())
        .unwrap()
        .is_some());
    assert!(measured
        .events
        .iter()
        .any(|event| matches!(event, CheckedTraversalCharge::AllocationReservation { .. })));
    assert_deny_each_literal_event(&term);
}

#[trace("FR-038-AC-668", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn funded_literal_native_adapter_preserves_original_cancellation_and_counters() {
    use filament_contract_model::CheckedTraversalBudgetError;
    let term = literal(LiteralKind::Integer, json!("9".repeat(200)));
    let mut original = NativeJoinBudget::new(1_000_000, 1_000_000);
    let polls = std::sync::atomic::AtomicUsize::new(0);
    let handle = std::sync::Arc::new(std::sync::OnceLock::<Cancel>::new());
    let observed = std::sync::Arc::downgrade(&handle);
    let cancel = Cancel::observing(move || {
        if polls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 3 {
            observed
                .upgrade()
                .unwrap()
                .get()
                .unwrap()
                .cancel(CancelCause::Deadline);
        }
    });
    assert!(handle.set(cancel.clone()).is_ok());
    let error = term
        .literal_read_with_budget(
            &mut CheckedNativeTraversalBudget::new(&mut original, &cancel),
            locus(),
        )
        .unwrap_err();
    let CheckedLiteralReadError::Budget(CheckedTraversalBudgetError::Cancelled {
        cause,
        paid,
        locus: at,
    }) = error
    else {
        panic!("original cancellation must not become allocation or exhaustion");
    };
    assert_eq!(cause, CancelCause::Deadline);
    assert_eq!(paid, original.consumed());
    assert_eq!(at, locus());
    assert!(paid.work > 0);
    assert_eq!(original.first_unpaid(), None);
}

#[trace("FR-038-AC-668", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn funded_literal_native_adapter_uses_the_original_remaining_logical_budget() {
    use filament_contract_model::{CheckedTraversalBudgetError, NativeJoinChargeKind};
    let term = literal(
        LiteralKind::Decimal,
        json!("-1234567890123456789012345678901234567890.00"),
    );
    let cancel = Cancel::new();
    let prepay = |budget: &mut NativeJoinBudget| {
        budget
            .accounted_charge(NativeJoinChargeKind::Work, 7, locus())
            .unwrap();
        budget
            .accounted_charge(NativeJoinChargeKind::Storage, 11, locus())
            .unwrap();
    };
    let mut measured = NativeJoinBudget::new(1_000_000, 1_000_000);
    prepay(&mut measured);
    let expected = term
        .literal_read_with_budget(
            &mut CheckedNativeTraversalBudget::new(&mut measured, &cancel),
            locus(),
        )
        .unwrap();
    let paid = measured.consumed();
    let mut exact = NativeJoinBudget::new(paid.work, paid.storage);
    prepay(&mut exact);
    assert_eq!(
        term.literal_read_with_budget(
            &mut CheckedNativeTraversalBudget::new(&mut exact, &cancel),
            locus(),
        )
        .unwrap(),
        expected
    );
    assert_eq!(exact.consumed(), paid);
    assert_eq!(exact.read_storage_consumed(), 0);
    for kind in [NativeJoinChargeKind::Work, NativeJoinChargeKind::Storage] {
        for zero in [false, true] {
            let (work, storage) = match kind {
                NativeJoinChargeKind::Work => (if zero { 7 } else { paid.work - 1 }, paid.storage),
                NativeJoinChargeKind::Storage => {
                    (paid.work, if zero { 11 } else { paid.storage - 1 })
                }
            };
            let mut original = NativeJoinBudget::new(work, storage);
            prepay(&mut original);
            let error = term
                .literal_read_with_budget(
                    &mut CheckedNativeTraversalBudget::new(&mut original, &cancel),
                    locus(),
                )
                .unwrap_err();
            let CheckedLiteralReadError::Budget(CheckedTraversalBudgetError::Exhausted {
                denied,
                bound,
                paid,
                locus: at,
            }) = error
            else {
                panic!("original native denial")
            };
            assert_eq!(denied.kind, kind);
            assert_eq!(
                bound,
                if kind == NativeJoinChargeKind::Work {
                    work
                } else {
                    storage
                }
            );
            assert_eq!(paid, original.consumed());
            assert_eq!(at, locus());
            assert_eq!(original.first_unpaid(), Some(denied));
        }
    }
}

#[trace("FR-038-AC-668", "FR-038-AC-669", "FSpec-FR-322-AC-553")]
#[test]
fn funded_model_correspondence_member_uses_the_same_literal_owner() {
    let CheckedTerm::Literal { type_id, value, .. } = literal(LiteralKind::Rational, json!("-5/7"))
    else {
        unreachable!()
    };
    let term = CheckedTerm::ModelCorrespondence {
        literal_types: vec![type_id],
        members: vec![filament_contract_model::CheckedModelCorrespondenceMember {
            type_ref: 0,
            value,
        }],
    };
    let mut ledger = Ledger::unlimited();
    assert_eq!(
        term.model_correspondence_member_read_with_budget(
            0,
            LiteralKind::Rational,
            &mut ledger,
            locus()
        )
        .unwrap(),
        term.model_correspondence_member_read(0, LiteralKind::Rational)
    );
    assert!(term
        .model_correspondence_member_read_with_budget(
            1,
            LiteralKind::Rational,
            &mut ledger,
            locus()
        )
        .unwrap()
        .is_none());
}
