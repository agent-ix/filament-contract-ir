// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! One literal decoder with legacy and original-caller cost policies.

use super::super::natural;
use super::super::traversal_budget::{self, CheckedTraversalBudget};
use super::super::NativeJoinLocus;
use super::{CheckedJson, CheckedLiteralRead, CheckedLiteralValue, CheckedTerm, LiteralKind};
use filament_canonical::{
    Reservation as CanonicalReservation, ReservationDenied as CanonicalReservationDenied,
};
use filament_exact::{
    Integer, IntegerParseError, IntegerReserveError, Reservation, ReservationDenied,
};
use ix_trace_rs::implements;
use std::convert::Infallible;
use std::mem::size_of;

/// Stable funded-literal failure category.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedLiteralReadErrorCode {
    /// The original caller denied an event or observed cancellation.
    Budget,
    /// Exact could not allocate its admitted native limb buffer.
    Integer,
    /// A decimal text buffer could not be allocated.
    Buffer,
}

/// A funded literal read preserves the caller's error separately from owner failures.
#[derive(Debug, thiserror::Error)]
pub enum CheckedLiteralReadError<E> {
    /// The original error, without conversion or replacement.
    #[error("literal caller admission failed")]
    Budget(E),
    /// The Exact owner's failure after caller admission.
    #[error(transparent)]
    Integer(IntegerReserveError),
    /// The decimal text owner could not allocate an admitted buffer.
    #[error("literal text allocation of {requested} bytes failed")]
    Buffer {
        /// Requested byte length, or `usize::MAX` for length overflow.
        requested: usize,
    },
}

impl<E> CheckedLiteralReadError<E> {
    /// Stable failure category independent of diagnostic text.
    pub const fn code(&self) -> CheckedLiteralReadErrorCode {
        match self {
            Self::Budget(_) => CheckedLiteralReadErrorCode::Budget,
            Self::Integer(_) => CheckedLiteralReadErrorCode::Integer,
            Self::Buffer { .. } => CheckedLiteralReadErrorCode::Buffer,
        }
    }
}

trait Cost {
    type Error;
    fn work(&mut self, units: usize) -> Result<(), Self::Error>;
    fn integer(&mut self, text: &str) -> Result<Option<Integer>, Self::Error>;
    fn bytes(&mut self, text: &str) -> Result<Option<Vec<u8>>, Self::Error>;
    fn json_object(&mut self, text: &str) -> Result<bool, Self::Error>;
    fn text(&mut self, parts: &[&str]) -> Result<String, Self::Error>;
}

struct Legacy;
impl Cost for Legacy {
    type Error = Infallible;
    fn work(&mut self, _: usize) -> Result<(), Self::Error> {
        Ok(())
    }
    fn integer(&mut self, text: &str) -> Result<Option<Integer>, Self::Error> {
        Ok(text.parse().ok())
    }
    #[implements("FR-038-AC-668", "FR-038-AC-669", "FSpec-FR-091-AC-56")]
    fn bytes(&mut self, text: &str) -> Result<Option<Vec<u8>>, Self::Error> {
        if !is_lower_hex(text) {
            return Ok(None);
        }
        let mut bytes = Vec::with_capacity(text.len() / 2);
        Ok(decode_lower_hex(text, &mut bytes).then_some(bytes))
    }
    fn json_object(&mut self, text: &str) -> Result<bool, Self::Error> {
        Ok(is_canonical_json_text(text))
    }
    fn text(&mut self, parts: &[&str]) -> Result<String, Self::Error> {
        Ok(parts.concat())
    }
}

struct Funded<'a, B: CheckedTraversalBudget + ?Sized> {
    budget: &'a mut B,
    locus: NativeJoinLocus,
    failure: Option<B::Error>,
}

impl<B: CheckedTraversalBudget + ?Sized> CanonicalReservation for Funded<'_, B> {
    fn reserve(&mut self, bytes: usize) -> Result<(), CanonicalReservationDenied> {
        if self.failure.is_some() {
            return Err(CanonicalReservationDenied);
        }
        traversal_budget::reserve(self.budget, bytes, self.locus).map_err(|error| {
            self.failure = Some(error);
            CanonicalReservationDenied
        })
    }
}

struct Limbs<'a, B: CheckedTraversalBudget + ?Sized> {
    budget: &'a mut B,
    locus: NativeJoinLocus,
    failure: Option<B::Error>,
}

impl<B: CheckedTraversalBudget + ?Sized> Reservation for Limbs<'_, B> {
    #[implements("FR-038-AC-668", "FR-038-AC-669")]
    fn reserve(&mut self, bytes: usize) -> Result<(), ReservationDenied> {
        if self.failure.is_some() {
            return Err(ReservationDenied);
        }
        // Exact initializes this entire requested limb block before parsing.
        // The Integer header is funded separately; these are its actual buffer
        // length bytes, not spare capacity inferred from the finished value.
        let paid = traversal_budget::own(self.budget, bytes as u128, bytes as u128, self.locus)
            .and_then(|()| traversal_budget::reserve(self.budget, bytes, self.locus));
        paid.map_err(|error| {
            self.failure = Some(error);
            ReservationDenied
        })
    }
}

impl<B: CheckedTraversalBudget + ?Sized> Cost for Funded<'_, B> {
    type Error = CheckedLiteralReadError<B::Error>;

    #[implements("FR-038-AC-668", "FR-038-AC-669")]
    fn work(&mut self, units: usize) -> Result<(), Self::Error> {
        traversal_budget::work(self.budget, units as u128, self.locus)
            .map_err(CheckedLiteralReadError::Budget)
    }

    #[implements("FR-038-AC-668", "FR-038-AC-669")]
    fn integer(&mut self, text: &str) -> Result<Option<Integer>, Self::Error> {
        traversal_budget::work(
            self.budget,
            u128::from(natural::parse_work(text.len())),
            self.locus,
        )
        .map_err(CheckedLiteralReadError::Budget)?;
        traversal_budget::own(self.budget, 1, size_of::<Integer>() as u128, self.locus)
            .map_err(CheckedLiteralReadError::Budget)?;
        let mut reservation = Limbs {
            budget: self.budget,
            locus: self.locus,
            failure: None,
        };
        let parsed = Integer::parse_reserved(text, &mut reservation);
        if let Some(error) = reservation.failure {
            return Err(CheckedLiteralReadError::Budget(error));
        }
        match parsed {
            Ok(integer) => Ok(Some(integer)),
            Err(IntegerParseError::NonCanonical(_)) => Ok(None),
            Err(IntegerParseError::Reserve(error)) => Err(CheckedLiteralReadError::Integer(error)),
        }
    }

    fn bytes(&mut self, text: &str) -> Result<Option<Vec<u8>>, Self::Error> {
        self.work(text.len())?;
        if !is_lower_hex(text) {
            return Ok(None);
        }
        let len = text.len() / 2;
        let owned =
            size_of::<Vec<u8>>()
                .checked_add(len)
                .ok_or(CheckedLiteralReadError::Buffer {
                    requested: usize::MAX,
                })?;
        traversal_budget::own(self.budget, 1_u128 + len as u128, owned as u128, self.locus)
            .map_err(CheckedLiteralReadError::Budget)?;
        traversal_budget::reserve(self.budget, len, self.locus)
            .map_err(CheckedLiteralReadError::Budget)?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(len)
            .map_err(|_| CheckedLiteralReadError::Buffer { requested: len })?;
        let decoded = decode_lower_hex(text, &mut bytes);
        debug_assert!(decoded, "canonical lowercase hex validated before decoding");
        Ok(Some(bytes))
    }

    fn json_object(&mut self, text: &str) -> Result<bool, Self::Error> {
        let max_input_bytes = u64::try_from(text.len()).unwrap_or(u64::MAX);
        let document =
            match filament_canonical::read_with_reservation(text.as_bytes(), max_input_bytes, self)
            {
                Ok(document) => document,
                Err(filament_canonical::ReadError::Allocation { requested }) => {
                    return Err(CheckedLiteralReadError::Buffer { requested });
                }
                Err(_) => {
                    return match self.failure.take() {
                        Some(error) => Err(CheckedLiteralReadError::Budget(error)),
                        None => Ok(false),
                    };
                }
            };
        let mut sink = ComparingSink::new(text.as_bytes());
        match filament_canonical::encode_in_order_with_reservation(
            &mut sink,
            &document,
            filament_canonical::Limits::new(max_input_bytes),
            self,
        ) {
            Ok(_) => Ok(sink.agrees && sink.at == text.len()),
            Err(filament_canonical::Error::Allocation { requested }) => {
                Err(CheckedLiteralReadError::Buffer { requested })
            }
            Err(_) => match self.failure.take() {
                Some(error) => Err(CheckedLiteralReadError::Budget(error)),
                None => Ok(false),
            },
        }
    }

    #[implements("FR-038-AC-668", "FR-038-AC-669")]
    fn text(&mut self, parts: &[&str]) -> Result<String, Self::Error> {
        let len = parts
            .iter()
            .try_fold(0_usize, |len, part| len.checked_add(part.len()))
            .ok_or(CheckedLiteralReadError::Buffer {
                requested: usize::MAX,
            })?;
        self.work(len)?;
        traversal_budget::own(
            self.budget,
            1 + len as u128,
            size_of::<String>() as u128 + len as u128,
            self.locus,
        )
        .map_err(CheckedLiteralReadError::Budget)?;
        traversal_budget::reserve(self.budget, len, self.locus)
            .map_err(CheckedLiteralReadError::Budget)?;
        let mut text = String::new();
        text.try_reserve_exact(len)
            .map_err(|_| CheckedLiteralReadError::Buffer { requested: len })?;
        for part in parts {
            text.push_str(part);
        }
        Ok(text)
    }
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

#[implements("FSpec-FR-091-AC-56")]
fn is_lower_hex(text: &str) -> bool {
    text.len().is_multiple_of(2) && text.bytes().all(|byte| hex_nibble(byte).is_some())
}

#[implements("FSpec-FR-091-AC-56")]
fn decode_lower_hex(text: &str, output: &mut Vec<u8>) -> bool {
    if !is_lower_hex(text) {
        return false;
    }
    for pair in text.as_bytes().as_chunks::<2>().0 {
        let (Some(high), Some(low)) = (hex_nibble(pair[0]), hex_nibble(pair[1])) else {
            return false;
        };
        output.push((high << 4) | low);
    }
    true
}

fn is_canonical_json_text(text: &str) -> bool {
    let max_input_bytes = u64::try_from(text.len()).unwrap_or(u64::MAX);
    super::CheckedJson::from_canonical_bytes(text.as_bytes(), max_input_bytes).is_ok()
}

struct ComparingSink<'a> {
    expected: &'a [u8],
    at: usize,
    agrees: bool,
}

impl<'a> ComparingSink<'a> {
    fn new(expected: &'a [u8]) -> Self {
        Self {
            expected,
            at: 0,
            agrees: true,
        }
    }
}

impl filament_canonical::Sink for ComparingSink<'_> {
    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), filament_canonical::Error> {
        let end = self.at.saturating_add(bytes.len());
        if self.expected.get(self.at..end) != Some(bytes) {
            self.agrees = false;
        }
        self.at = end;
        Ok(())
    }
}

#[implements("FR-038-AC-668")]
pub(super) fn unmetered_value(
    kind: LiteralKind,
    value: &CheckedJson,
) -> Option<CheckedLiteralValue<'_>> {
    match decode(kind, value, &mut Legacy) {
        Ok(value) => value,
        Err(never) => match never {},
    }
}

#[implements("FR-038-AC-668")]
fn decode<'a, C: Cost>(
    kind: LiteralKind,
    value: &'a CheckedJson,
    cost: &mut C,
) -> Result<Option<CheckedLiteralValue<'a>>, C::Error> {
    macro_rules! present {
        ($value:expr) => {
            match $value {
                Some(value) => value,
                None => return Ok(None),
            }
        };
    }
    cost.work(1)?;
    Ok(Some(match kind {
        LiteralKind::Boolean => CheckedLiteralValue::Boolean(present!(value.as_bool())),
        LiteralKind::Integer => {
            let text = present!(value.as_str().or_else(|| value.number_text()));
            CheckedLiteralValue::Integer(present!(cost.integer(text)?))
        }
        LiteralKind::Rational | LiteralKind::Quantity => {
            let text = present!(value.as_str());
            cost.work(text.len())?;
            let (numerator, denominator) = text.split_once('/').unwrap_or((text, "1"));
            let numerator = present!(cost.integer(numerator)?);
            let denominator = present!(cost.integer(denominator)?);
            CheckedLiteralValue::Rational {
                numerator,
                denominator,
            }
        }
        LiteralKind::Decimal => {
            let text = present!(value.as_str());
            cost.work(text.len())?;
            let (whole, fractional) = text.split_once('.').unwrap_or((text, ""));
            let scale = fractional.len();
            let digits = cost.text(&[whole, fractional])?;
            cost.work(digits.len())?;
            let negative = digits.starts_with('-');
            let magnitude = digits.trim_start_matches('-').trim_start_matches('0');
            let canonical = if magnitude.is_empty() {
                cost.text(&["0"])?
            } else if negative {
                cost.text(&["-", magnitude])?
            } else {
                cost.text(&[magnitude])?
            };
            CheckedLiteralValue::Decimal {
                coefficient: present!(cost.integer(&canonical)?),
                scale,
            }
        }
        LiteralKind::Float32Bits => {
            let text = present!(value.as_str());
            cost.work(text.len())?;
            CheckedLiteralValue::Float32Bits(present!(u32::from_str_radix(text, 16).ok()))
        }
        LiteralKind::Float64Bits => {
            let text = present!(value.as_str());
            cost.work(text.len())?;
            CheckedLiteralValue::Float64Bits(present!(u64::from_str_radix(text, 16).ok()))
        }
        LiteralKind::Text => CheckedLiteralValue::Text(present!(value.as_str())),
        LiteralKind::String => CheckedLiteralValue::String(present!(value.as_str())),
        LiteralKind::Bytes => {
            let text = present!(value.as_str());
            CheckedLiteralValue::Bytes(present!(cost.bytes(text)?))
        }
        LiteralKind::JsonObject => {
            let text = present!(value.as_str());
            cost.work(text.len())?;
            if !cost.json_object(text)? {
                return Ok(None);
            }
            CheckedLiteralValue::JsonObject(text)
        }
        LiteralKind::Uuid => CheckedLiteralValue::Uuid(present!(value.as_str())),
        LiteralKind::Timestamp => {
            let text = present!(value.as_str());
            cost.work(text.len())?;
            CheckedLiteralValue::Timestamp(present!(text.parse().ok()))
        }
        LiteralKind::Enum => CheckedLiteralValue::Enum(present!(value.as_str())),
        LiteralKind::None if value.is_null() => CheckedLiteralValue::None,
        LiteralKind::None => return Ok(None),
        LiteralKind::Reference => CheckedLiteralValue::Reference(present!(value.as_str())),
    }))
}

impl CheckedTerm {
    /// Read the existing native literal carrier under the original caller's
    /// work, ownership, reservation and cancellation admission. Text and
    /// canonical JsonObject text stay borrowed; Bytes owns its decoded octets.
    /// Numbers can be moved directly from the returned value.
    /// Another term or a malformed directly decoded literal returns `Ok(None)`.
    #[implements("FR-038-AC-668", "FR-038-AC-669")]
    pub fn literal_read_with_budget<B: CheckedTraversalBudget + ?Sized>(
        &self,
        budget: &mut B,
        locus: NativeJoinLocus,
    ) -> Result<Option<CheckedLiteralRead<'_>>, CheckedLiteralReadError<B::Error>> {
        let mut cost = Funded {
            budget,
            locus,
            failure: None,
        };
        cost.work(1)?;
        let Self::Literal {
            type_id,
            value_kind,
            value,
        } = self
        else {
            return Ok(None);
        };
        Ok(
            decode(*value_kind, value, &mut cost)?.map(|value| CheckedLiteralRead {
                type_id,
                kind: *value_kind,
                value,
            }),
        )
    }

    /// Read one compact member through the same funded literal decoder.
    /// The table and payload are borrowed; only decoded native numbers and
    /// decimal scratch buffers acquire ownership in this operation.
    #[implements("FR-038-AC-668", "FR-038-AC-669", "FSpec-FR-322-AC-553")]
    pub fn model_correspondence_member_read_with_budget<B: CheckedTraversalBudget + ?Sized>(
        &self,
        member_index: usize,
        kind: LiteralKind,
        budget: &mut B,
        locus: NativeJoinLocus,
    ) -> Result<Option<CheckedLiteralRead<'_>>, CheckedLiteralReadError<B::Error>> {
        let mut cost = Funded {
            budget,
            locus,
            failure: None,
        };
        cost.work(1)?;
        let Self::ModelCorrespondence {
            literal_types,
            members,
        } = self
        else {
            return Ok(None);
        };
        cost.work(1)?;
        let Some(member) = members.get(member_index) else {
            return Ok(None);
        };
        let Ok(type_index) = usize::try_from(member.type_ref) else {
            return Ok(None);
        };
        cost.work(1)?;
        let Some(type_id) = literal_types.get(type_index) else {
            return Ok(None);
        };
        Ok(
            decode(kind, &member.value, &mut cost)?.map(|value| CheckedLiteralRead {
                type_id,
                kind,
                value,
            }),
        )
    }
}
