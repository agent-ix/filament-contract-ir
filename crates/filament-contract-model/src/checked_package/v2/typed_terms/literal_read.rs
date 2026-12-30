// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Decode scalar literal carriers under the original value and storage bounds.

use super::{CheckedJson, CheckedLiteralRead, CheckedLiteralValue, CheckedTerm, LiteralKind};
use filament_exact::{
    Bounds, Integer, LimitKind, Needed, PhysicalStop, SemanticStop, Stop, StorageBudget,
    StorageLease,
};
use ix_trace_rs::implements;

/// Owned decoded octets. Their storage lease follows the returned value.
#[derive(Debug)]
pub struct CheckedLiteralBytes {
    bytes: Vec<u8>,
    _storage: StorageLease,
}

impl core::ops::Deref for CheckedLiteralBytes {
    type Target = [u8];

    fn deref(&self) -> &Self::Target {
        &self.bytes
    }
}

impl AsRef<[u8]> for CheckedLiteralBytes {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

impl PartialEq for CheckedLiteralBytes {
    fn eq(&self, other: &Self) -> bool {
        self.bytes == other.bytes
    }
}

impl Eq for CheckedLiteralBytes {}

struct ScratchText {
    text: String,
    _storage: StorageLease,
}

impl core::ops::Deref for ScratchText {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        &self.text
    }
}

fn check_size(kind: LimitKind, bound: u64, needed: u128) -> Result<(), Stop> {
    if needed > u128::from(bound) {
        return Err(Stop::ValueLimit {
            limit: kind,
            bound,
            needed: Needed::from_size(needed),
        });
    }
    Ok(())
}

fn raw_text(text: &str, bounds: &Bounds) -> Result<(), Stop> {
    check_size(
        LimitKind::TextInputBytes,
        bounds.limits().text_input_bytes,
        text.len() as u128,
    )
}

fn text_scalars(text: &str, bounds: &Bounds) -> Result<(), Stop> {
    raw_text(text, bounds)?;
    let mut count = 0u128;
    for _ in text.chars() {
        bounds.poll()?;
        count += 1;
        check_size(LimitKind::TextScalars, bounds.limits().text_scalars, count)?;
    }
    Ok(())
}

fn integer(text: &str, bounds: &Bounds) -> Result<Option<Integer>, Stop> {
    match Integer::parse_canonical(text, bounds) {
        Ok(integer) => Ok(Some(integer)),
        Err(Stop::Semantic(SemanticStop::IntegerSpelling)) => Ok(None),
        Err(stop) => Err(stop),
    }
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

#[implements("FR-038-AC-668", "FR-038-AC-669", "FSpec-FR-091-AC-56")]
fn bytes(
    text: &str,
    bounds: &Bounds,
    storage: &StorageBudget,
) -> Result<Option<CheckedLiteralBytes>, Stop> {
    raw_text(text, bounds)?;
    if !text.len().is_multiple_of(2) {
        return Ok(None);
    }
    for byte in text.bytes() {
        bounds.poll()?;
        if hex_nibble(byte).is_none() {
            return Ok(None);
        }
    }
    let len = text.len() / 2;
    let mut lease = storage.reserve(filament_exact::length_amount(len))?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).map_err(|_| {
        Stop::Physical(PhysicalStop::Allocation {
            requested_bytes: len,
        })
    })?;
    // A standard allocator may round up the actual capacity.
    lease.resize(filament_exact::length_amount(bytes.capacity()))?;
    for pair in text.as_bytes().as_chunks::<2>().0 {
        bounds.poll()?;
        let (Some(high), Some(low)) = (hex_nibble(pair[0]), hex_nibble(pair[1])) else {
            return Ok(None);
        };
        bytes.push((high << 4) | low);
    }
    Ok(Some(CheckedLiteralBytes {
        bytes,
        _storage: lease,
    }))
}

fn scratch_text(
    parts: &[&str],
    bounds: &Bounds,
    storage: &StorageBudget,
) -> Result<ScratchText, Stop> {
    let len = parts
        .iter()
        .try_fold(0_usize, |len, part| len.checked_add(part.len()))
        .ok_or(Stop::Physical(PhysicalStop::Capacity {
            requested: Needed::Unrepresentable,
        }))?;
    check_size(
        LimitKind::TextInputBytes,
        bounds.limits().text_input_bytes,
        len as u128,
    )?;
    let mut lease = storage.reserve(filament_exact::length_amount(len))?;
    let mut text = String::new();
    text.try_reserve_exact(len).map_err(|_| {
        Stop::Physical(PhysicalStop::Allocation {
            requested_bytes: len,
        })
    })?;
    lease.resize(filament_exact::length_amount(text.capacity()))?;
    for part in parts {
        for scalar in part.chars() {
            bounds.poll()?;
            text.push(scalar);
        }
    }
    Ok(ScratchText {
        text,
        _storage: lease,
    })
}

fn split_decimal<'a>(text: &'a str, bounds: &Bounds) -> Result<(&'a str, &'a str), Stop> {
    for (offset, byte) in text.bytes().enumerate() {
        bounds.poll()?;
        if byte == b'.' {
            return Ok((&text[..offset], &text[offset + 1..]));
        }
    }
    Ok((text, ""))
}

fn split_ratio<'a>(text: &'a str, bounds: &Bounds) -> Result<(&'a str, &'a str), Stop> {
    for (offset, byte) in text.bytes().enumerate() {
        bounds.poll()?;
        if byte == b'/' {
            return Ok((&text[..offset], &text[offset + 1..]));
        }
    }
    Ok((text, "1"))
}

#[implements("FR-038-AC-668")]
pub(in crate::checked_package::v2) fn decode<'a>(
    kind: LiteralKind,
    value: &'a CheckedJson,
    bounds: &Bounds,
    storage: &StorageBudget,
) -> Result<Option<CheckedLiteralValue<'a>>, Stop> {
    macro_rules! present {
        ($value:expr) => {
            match $value {
                Some(value) => value,
                None => return Ok(None),
            }
        };
    }
    bounds.poll()?;
    check_size(
        LimitKind::ValueOccurrences,
        bounds.limits().value_occurrences,
        1,
    )?;
    if let Some(text) = value.as_str().or_else(|| value.number_text()) {
        raw_text(text, bounds)?;
    }
    Ok(Some(match kind {
        LiteralKind::Boolean => CheckedLiteralValue::Boolean(present!(value.as_bool())),
        LiteralKind::Integer => {
            let text = present!(value.as_str().or_else(|| value.number_text()));
            CheckedLiteralValue::Integer(present!(integer(text, bounds)?))
        }
        LiteralKind::Rational | LiteralKind::Quantity => {
            let text = present!(value.as_str());
            let (numerator, denominator) = split_ratio(text, bounds)?;
            CheckedLiteralValue::Rational {
                numerator: present!(integer(numerator, bounds)?),
                denominator: present!(integer(denominator, bounds)?),
            }
        }
        LiteralKind::Decimal => {
            let text = present!(value.as_str());
            let (whole, fractional) = split_decimal(text, bounds)?;
            let scale = fractional.len();
            check_size(
                LimitKind::ScaleExpansion,
                bounds.limits().scale_expansion,
                scale as u128,
            )?;
            let mut significant = false;
            let mut digit_count = 0_u128;
            for byte in whole
                .strip_prefix('-')
                .unwrap_or(whole)
                .bytes()
                .chain(fractional.bytes())
            {
                bounds.poll()?;
                if significant || byte != b'0' {
                    significant = true;
                    digit_count += 1;
                }
            }
            check_size(
                LimitKind::DecimalDigits,
                bounds.limits().decimal_digits,
                digit_count.max(1),
            )?;
            let digits = scratch_text(&[whole, fractional], bounds, storage)?;
            let negative = digits.starts_with('-');
            let magnitude = digits.strip_prefix('-').unwrap_or(&digits);
            let mut leading = 0;
            for byte in magnitude.bytes() {
                bounds.poll()?;
                if byte != b'0' {
                    break;
                }
                leading += 1;
            }
            let magnitude = &magnitude[leading..];
            let canonical = if magnitude.is_empty() {
                scratch_text(&["0"], bounds, storage)?
            } else if negative {
                scratch_text(&["-", magnitude], bounds, storage)?
            } else {
                scratch_text(&[magnitude], bounds, storage)?
            };
            CheckedLiteralValue::Decimal {
                coefficient: present!(integer(&canonical, bounds)?),
                scale,
            }
        }
        LiteralKind::Float32Bits => {
            let text = present!(value.as_str());
            if text.len() > 8 {
                return Ok(None);
            }
            CheckedLiteralValue::Float32Bits(present!(u32::from_str_radix(text, 16).ok()))
        }
        LiteralKind::Float64Bits => {
            let text = present!(value.as_str());
            if text.len() > 16 {
                return Ok(None);
            }
            CheckedLiteralValue::Float64Bits(present!(u64::from_str_radix(text, 16).ok()))
        }
        LiteralKind::Text => {
            let text = present!(value.as_str());
            text_scalars(text, bounds)?;
            CheckedLiteralValue::Text(text)
        }
        LiteralKind::String => {
            let text = present!(value.as_str());
            text_scalars(text, bounds)?;
            CheckedLiteralValue::String(text)
        }
        LiteralKind::Bytes => {
            let text = present!(value.as_str());
            CheckedLiteralValue::Bytes(present!(bytes(text, bounds, storage)?))
        }
        LiteralKind::JsonObject => {
            let text = present!(value.as_str());
            match filament_exact::JsonObject::from_json_text(text, bounds, storage) {
                Ok(object) if object.canonical_text() == text => {}
                Ok(_) | Err(Stop::Semantic(SemanticStop::JsonObject(_))) => return Ok(None),
                Err(stop) => return Err(stop),
            }
            CheckedLiteralValue::JsonObject(text)
        }
        LiteralKind::Uuid => CheckedLiteralValue::Uuid(present!(value.as_str())),
        LiteralKind::Timestamp => {
            let text = present!(value.as_str());
            // The timestamp carrier has i128's finite decimal width.
            if text.len() > 40 {
                return Ok(None);
            }
            CheckedLiteralValue::Timestamp(present!(text.parse().ok()))
        }
        LiteralKind::Enum => {
            let text = present!(value.as_str());
            text_scalars(text, bounds)?;
            CheckedLiteralValue::Enum(text)
        }
        LiteralKind::None if value.is_null() => CheckedLiteralValue::None,
        LiteralKind::None => return Ok(None),
        LiteralKind::Reference => CheckedLiteralValue::Reference(present!(value.as_str())),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use filament_exact::{Cancel, ValueLimits};
    use ix_trace_rs::trace;

    fn bounds_with(integer_bits: u64, decimal_digits: u64, text_scalars: u64) -> Bounds {
        let unbounded = u64::MAX;
        Bounds::new(
            ValueLimits {
                integer_bits,
                decimal_digits,
                scale_expansion: unbounded,
                text_input_bytes: unbounded,
                text_scalars,
                normalized_scalars: unbounded,
                unit_edges: unbounded,
                value_occurrences: unbounded,
            },
            Cancel::new(),
        )
    }

    #[trace("FR-038-AC-516")]
    #[test]
    fn scalar_value_limits_refuse_before_temporary_cost_is_charged() {
        let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, 0);
        let integer = CheckedJson::from_value(&serde_json::json!("256")).unwrap();
        let bounds = bounds_with(8, u64::MAX, u64::MAX);
        assert!(matches!(
            decode(LiteralKind::Integer, &integer, &bounds, &storage),
            Err(Stop::ValueLimit {
                limit: LimitKind::IntegerBits,
                bound: 8,
                ..
            })
        ));

        let decimal = CheckedJson::from_value(&serde_json::json!("1234")).unwrap();
        let bounds = bounds_with(u64::MAX, 3, u64::MAX);
        assert!(matches!(
            decode(LiteralKind::Decimal, &decimal, &bounds, &storage),
            Err(Stop::ValueLimit {
                limit: LimitKind::DecimalDigits,
                bound: 3,
                ..
            })
        ));

        let text = CheckedJson::from_value(&serde_json::json!("four")).unwrap();
        let bounds = bounds_with(u64::MAX, u64::MAX, 3);
        assert!(matches!(
            decode(LiteralKind::Text, &text, &bounds, &storage),
            Err(Stop::ValueLimit {
                limit: LimitKind::TextScalars,
                bound: 3,
                ..
            })
        ));
    }
}

impl CheckedTerm {
    /// Read an admitted literal under the caller's value bounds and storage owner.
    /// Unrecognized or malformed literal data returns Ok(None).
    #[implements("FR-038-AC-668", "FR-038-AC-669", "FSpec-FR-091-AC-56")]
    pub fn literal_read(
        &self,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Option<CheckedLiteralRead<'_>>, Stop> {
        bounds.poll()?;
        let Self::Literal {
            type_id,
            value_kind,
            value,
        } = self
        else {
            return Ok(None);
        };
        Ok(
            decode(*value_kind, value, bounds, storage)?.map(|value| CheckedLiteralRead {
                type_id,
                kind: *value_kind,
                value,
            }),
        )
    }

    /// Read one compact member through the same bounded literal decoder.
    #[implements("FR-038-AC-668", "FR-038-AC-669", "FSpec-FR-322-AC-553")]
    pub fn model_correspondence_member_read(
        &self,
        member_index: usize,
        kind: LiteralKind,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Option<CheckedLiteralRead<'_>>, Stop> {
        bounds.poll()?;
        let Self::ModelCorrespondence {
            literal_types,
            members,
        } = self
        else {
            return Ok(None);
        };
        let Some(member) = members.get(member_index) else {
            return Ok(None);
        };
        let Ok(type_index) = usize::try_from(member.type_ref) else {
            return Ok(None);
        };
        let Some(type_id) = literal_types.get(type_index) else {
            return Ok(None);
        };
        Ok(
            decode(kind, &member.value, bounds, storage)?.map(|value| CheckedLiteralRead {
                type_id,
                kind,
                value,
            }),
        )
    }
}
