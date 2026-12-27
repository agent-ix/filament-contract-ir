// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Bounded literal admission and lifetime of decoded native storage.

use filament_contract_model::{
    CheckedJson, CheckedLiteralValue, CheckedNodeId, CheckedTerm, LiteralKind,
};
use filament_exact::{
    Bounds, Cancel, CancelCause, Integer, LimitKind, PhysicalStop, Stop, StorageBudget,
    StorageClass, ValueLimits,
};
use ix_trace_rs::trace;
use serde_json::json;

fn limits() -> ValueLimits {
    ValueLimits {
        integer_bits: 4096,
        decimal_digits: 4096,
        scale_expansion: 4096,
        text_input_bytes: 4096,
        text_scalars: 4096,
        normalized_scalars: 4096,
        unit_edges: 128,
        value_occurrences: 128,
    }
}

fn literal_execution() -> (Bounds, StorageBudget) {
    (
        Bounds::new(limits(), Cancel::new()),
        StorageBudget::new(StorageClass::Workspace, 1 << 20),
    )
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

#[trace(
    "FR-038-AC-668",
    "FR-038-AC-669",
    "FSpec-FR-091-AC-56",
    "FSpec-TC-1231"
)]
#[test]
fn bounded_literals_preserve_native_values_and_borrowed_text() {
    let (bounds, storage) = literal_execution();
    let large = "-12345678901234567890123456789012345678901234567890";
    let integer_term = literal(LiteralKind::Integer, json!(large));
    let read = integer_term
        .literal_read(&bounds, &storage)
        .unwrap()
        .unwrap();
    let CheckedLiteralValue::Integer(integer) = read.value else {
        panic!("integer");
    };
    assert_eq!(
        integer.to_decimal_text(&bounds, &storage).unwrap().as_str(),
        large
    );
    assert!(storage.live() > 0);
    drop(integer);
    assert_eq!(storage.live(), 0);

    let ratio_term = literal(LiteralKind::Rational, json!(format!("{large}/7")));
    let read = ratio_term.literal_read(&bounds, &storage).unwrap().unwrap();
    let CheckedLiteralValue::Rational {
        numerator,
        denominator,
    } = read.value
    else {
        panic!("rational");
    };
    assert_eq!(
        numerator
            .to_decimal_text(&bounds, &storage)
            .unwrap()
            .as_str(),
        large
    );
    assert_eq!(denominator, Integer::from(7_i64));
    drop(numerator);
    drop(denominator);
    assert_eq!(storage.live(), 0);

    for (text, coefficient, scale) in [("-0001.2300", -12300, 4), ("-0.000", 0, 3)] {
        let term = literal(LiteralKind::Decimal, json!(text));
        let read = term.literal_read(&bounds, &storage).unwrap().unwrap();
        assert_eq!(
            read.value,
            CheckedLiteralValue::Decimal {
                coefficient: Integer::from(i64::from(coefficient)),
                scale,
            }
        );
        assert_eq!(storage.live(), 0, "decimal scratch releases before return");
    }

    for (kind, text) in [
        (LiteralKind::Text, "borrowed text"),
        (LiteralKind::String, "native string"),
        (LiteralKind::Enum, "READY"),
        (LiteralKind::Reference, "canonical-target"),
        (LiteralKind::Uuid, "00000000-0000-0000-0000-000000000000"),
        (LiteralKind::JsonObject, r#"{"a":1}"#),
    ] {
        let term = literal(kind, json!(text));
        let read = term.literal_read(&bounds, &storage).unwrap().unwrap();
        let borrowed = match read.value {
            CheckedLiteralValue::Text(text)
            | CheckedLiteralValue::String(text)
            | CheckedLiteralValue::Enum(text)
            | CheckedLiteralValue::Reference(text)
            | CheckedLiteralValue::Uuid(text)
            | CheckedLiteralValue::JsonObject(text) => text,
            _ => panic!("borrowed literal"),
        };
        let CheckedTerm::Literal { value, .. } = &term else {
            unreachable!()
        };
        assert!(std::ptr::eq(borrowed, value.as_str().unwrap()));
        assert_eq!(storage.live(), 0);
    }

    for (kind, value) in [
        (LiteralKind::Integer, json!("00")),
        (LiteralKind::Rational, json!("1/2/3")),
        (LiteralKind::Decimal, json!("1.2.3")),
        (LiteralKind::Bytes, json!("00FF")),
        (LiteralKind::JsonObject, json!(r#"{"a": 1}"#)),
        (LiteralKind::Timestamp, json!("too-large")),
        (LiteralKind::Boolean, json!("true")),
        (LiteralKind::None, json!(false)),
    ] {
        let term = literal(kind, value);
        assert!(term.literal_read(&bounds, &storage).unwrap().is_none());
        assert_eq!(storage.live(), 0);
    }
}

#[trace("FR-038-AC-668", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn literal_raw_value_and_storage_exact_fit_and_one_over() {
    let term = literal(LiteralKind::Integer, json!("255"));
    let storage = StorageBudget::new(StorageClass::Builder, 1024);
    let fit = ValueLimits {
        integer_bits: 8,
        decimal_digits: 3,
        text_input_bytes: 3,
        ..limits()
    };
    assert!(term
        .literal_read(&Bounds::new(fit, Cancel::new()), &storage)
        .unwrap()
        .is_some());
    for (values, limit) in [
        (
            ValueLimits {
                text_input_bytes: 2,
                ..fit
            },
            LimitKind::TextInputBytes,
        ),
        (
            ValueLimits {
                integer_bits: 7,
                ..fit
            },
            LimitKind::IntegerBits,
        ),
        (
            ValueLimits {
                decimal_digits: 2,
                ..fit
            },
            LimitKind::DecimalDigits,
        ),
    ] {
        assert!(
            matches!(term.literal_read(&Bounds::new(values, Cancel::new()), &storage),
            Err(Stop::ValueLimit { limit: actual, .. }) if actual == limit)
        );
        assert_eq!(storage.live(), 0);
    }

    let bounds = Bounds::new(limits(), Cancel::new());
    let bytes_term = literal(LiteralKind::Bytes, json!("00ff"));
    let exact = StorageBudget::new(StorageClass::Builder, 2);
    let read = bytes_term.literal_read(&bounds, &exact).unwrap().unwrap();
    let CheckedLiteralValue::Bytes(bytes) = read.value else {
        panic!("bytes")
    };
    assert_eq!(bytes.as_ref(), [0x00, 0xff]);
    assert_eq!(exact.live(), 2);
    assert!(matches!(
        bytes_term.literal_read(&bounds, &exact),
        Err(Stop::Physical(PhysicalStop::WorkspaceLimit {
            bound: 2,
            ..
        }))
    ));
    drop(bytes);
    assert_eq!(exact.live(), 0);
    let short = StorageBudget::new(StorageClass::Builder, 1);
    assert!(matches!(
        bytes_term.literal_read(&bounds, &short),
        Err(Stop::Physical(PhysicalStop::WorkspaceLimit {
            bound: 1,
            ..
        }))
    ));
    assert_eq!(short.live(), 0);

    let decimal = literal(LiteralKind::Decimal, json!("1.00"));
    let exact = StorageBudget::new(StorageClass::Builder, 6);
    assert!(decimal.literal_read(&bounds, &exact).unwrap().is_some());
    assert_eq!(exact.live(), 0);
    let short = StorageBudget::new(StorageClass::Builder, 5);
    assert!(matches!(
        decimal.literal_read(&bounds, &short),
        Err(Stop::Physical(PhysicalStop::WorkspaceLimit {
            bound: 5,
            ..
        }))
    ));
    assert_eq!(short.live(), 0, "temporary coefficient lease rolls back");
}

#[trace("FR-038-AC-668", "FR-038-AC-669", "FR-358-AC-22")]
#[test]
fn literal_cancellation_precedes_size_and_storage_denial() {
    let cancel = Cancel::new();
    cancel.cancel(CancelCause::Deadline);
    let bounds = Bounds::new(
        ValueLimits {
            text_input_bytes: 0,
            ..limits()
        },
        cancel,
    );
    let storage = StorageBudget::new(StorageClass::Builder, 0);
    let term = literal(LiteralKind::Bytes, json!("00ff"));
    assert!(matches!(
        term.literal_read(&bounds, &storage),
        Err(Stop::Cancelled {
            cause: CancelCause::Deadline
        })
    ));
    assert_eq!(storage.live(), 0);
}

#[trace("FR-038-AC-668", "FR-038-AC-669", "FSpec-FR-322-AC-553")]
#[test]
fn bounded_model_correspondence_member_uses_the_same_decoder() {
    let (bounds, storage) = literal_execution();
    let literal = literal(LiteralKind::Rational, json!("-5/7"));
    let CheckedTerm::Literal { type_id, value, .. } = &literal else {
        unreachable!()
    };
    let term = CheckedTerm::ModelCorrespondence {
        literal_types: vec![type_id.clone()],
        members: vec![filament_contract_model::CheckedModelCorrespondenceMember {
            type_ref: 0,
            value: value.clone(),
        }],
    };
    let read = term
        .model_correspondence_member_read(0, LiteralKind::Rational, &bounds, &storage)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.value,
        CheckedLiteralValue::Rational {
            numerator: Integer::from(-5_i64),
            denominator: Integer::from(7_i64),
        }
    );
    assert!(term
        .model_correspondence_member_read(1, LiteralKind::Rational, &bounds, &storage)
        .unwrap()
        .is_none());
}
