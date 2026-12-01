//! Strict bounded reader and writer for shared references (FR-014).

use std::collections::BTreeSet;

use filament_contract_model::{ArtifactRef, SemanticRef, WireRef};
use ix_trace_rs::implements;
use serde::{
    de::{MapAccess, SeqAccess, Visitor},
    Deserialize, Deserializer,
};
use serde_json::Value;
use thiserror::Error;

/// Selected wire version for shared reference envelopes.
pub const SHARED_REFERENCE_WIRE_VERSION: &str = "ix.shared-reference/2-draft";

/// A fully checked shared reference envelope.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SharedReference {
    /// An artifact identity.
    Artifact(ArtifactRef),
    /// A semantic identity and its metadata projection.
    Semantic(SemanticRef),
}

/// Stable error distinction for shared reference intake.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SharedReferenceErrorCode {
    /// The envelope selected an unknown version.
    UnsupportedVersion,
    /// The selected version's shape or values are invalid.
    InvalidWire,
    /// A required semantic feature was not supported by the caller.
    UnsupportedFeature,
}

/// Shared reference read or write failure.
#[derive(Debug, Error)]
#[error("shared reference {code:?}: {message}")]
pub struct SharedReferenceError {
    /// Stable error category.
    pub code: SharedReferenceErrorCode,
    /// Human-readable explanation.
    pub message: String,
}

fn error(code: SharedReferenceErrorCode, message: impl Into<String>) -> SharedReferenceError {
    SharedReferenceError {
        code,
        message: message.into(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    #[serde(rename = "wireVersion")]
    _wire_version: String,
    kind: String,
    value: Value,
}

/// Read a shared reference, refusing duplicate keys and unsupported feature or wire sets.
#[implements("FR-014-AC-1", "FR-493-AC-1", "FR-494-AC-1")]
pub fn read_shared_reference(
    input: &[u8],
    supported_features: &BTreeSet<String>,
    supported_wire_versions: &BTreeSet<WireRef>,
) -> Result<SharedReference, SharedReferenceError> {
    let unique = serde_json::from_slice::<UniqueValue>(input)
        .map_err(|e| error(SharedReferenceErrorCode::InvalidWire, e.to_string()))?;
    let value = unique.into_value();
    let wire_version = value
        .as_object()
        .and_then(|object| object.get("wireVersion"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            error(
                SharedReferenceErrorCode::InvalidWire,
                "wireVersion must be a string",
            )
        })?;
    if wire_version != SHARED_REFERENCE_WIRE_VERSION {
        return Err(error(
            SharedReferenceErrorCode::UnsupportedVersion,
            "unsupported wireVersion",
        ));
    }
    let envelope: Envelope = serde_json::from_value(value)
        .map_err(|e| error(SharedReferenceErrorCode::InvalidWire, e.to_string()))?;
    let reference = match envelope.kind.as_str() {
        "artifact" => SharedReference::Artifact(
            serde_json::from_value(envelope.value)
                .map_err(|e| error(SharedReferenceErrorCode::InvalidWire, e.to_string()))?,
        ),
        "semantic" => {
            let semantic: SemanticRef = serde_json::from_value(envelope.value)
                .map_err(|e| error(SharedReferenceErrorCode::InvalidWire, e.to_string()))?;
            if semantic.semantic_profile().is_none()
                && (semantic.language().is_some() || !semantic.required_features().is_empty())
            {
                return Err(error(
                    SharedReferenceErrorCode::InvalidWire,
                    "null semanticProfile requires null language and empty requiredFeatures",
                ));
            }
            SharedReference::Semantic(semantic)
        }
        _ => {
            return Err(error(
                SharedReferenceErrorCode::InvalidWire,
                "kind must be artifact or semantic",
            ))
        }
    };
    validate(&reference)?;
    let artifact = match &reference {
        SharedReference::Artifact(value) => value,
        SharedReference::Semantic(value) => value.artifact(),
    };
    if !supported_wire_versions.contains(&artifact.wire) {
        return Err(error(
            SharedReferenceErrorCode::UnsupportedVersion,
            "unsupported selected artifact wire version",
        ));
    }
    if artifact
        .required_features
        .iter()
        .any(|feature| !supported_features.contains(feature))
    {
        return Err(error(
            SharedReferenceErrorCode::UnsupportedFeature,
            "unsupported required feature",
        ));
    }
    Ok(reference)
}

/// Encode a shared reference using its selected closed envelope.
#[implements("FR-014-AC-1", "FR-493-AC-1", "FR-494-AC-1")]
pub fn write_shared_reference(
    reference: &SharedReference,
) -> Result<Vec<u8>, SharedReferenceError> {
    validate(reference)?;
    let (kind, value) = match reference {
        SharedReference::Artifact(value) => ("artifact", serde_json::to_value(value)),
        SharedReference::Semantic(value) => ("semantic", serde_json::to_value(value)),
    };
    let value = value.map_err(|e| error(SharedReferenceErrorCode::InvalidWire, e.to_string()))?;
    serde_json::to_vec(&serde_json::json!({
        "wireVersion": SHARED_REFERENCE_WIRE_VERSION,
        "kind": kind,
        "value": value,
    }))
    .map_err(|e| error(SharedReferenceErrorCode::InvalidWire, e.to_string()))
}

fn validate(reference: &SharedReference) -> Result<(), SharedReferenceError> {
    let invalid = |message| error(SharedReferenceErrorCode::InvalidWire, message);
    let artifact = match reference {
        SharedReference::Artifact(value) => value,
        SharedReference::Semantic(value) => value.artifact(),
    };
    if artifact.ref_version != "ix.artifact-ref/3-draft" {
        return Err(error(
            SharedReferenceErrorCode::UnsupportedVersion,
            "unsupported refVersion",
        ));
    }
    if artifact.kind.is_empty()
        || artifact.authority.is_empty()
        || artifact.identity.is_empty()
        || artifact.wire.identity.is_empty()
        || artifact.wire.version.is_empty()
    {
        return Err(invalid("invalid ArtifactRef values"));
    }
    if artifact.required_features.iter().any(String::is_empty)
        || artifact
            .language
            .as_ref()
            .is_some_and(|v| v.identity.is_empty() || v.edition.is_empty())
        || artifact
            .semantic_profile
            .as_ref()
            .is_some_and(|v| v.identity.is_empty() || v.version.is_empty())
    {
        return Err(invalid("invalid ArtifactRef semantic metadata"));
    }
    if let SharedReference::Semantic(value) = reference {
        if value.required_features().iter().any(String::is_empty) {
            return Err(invalid("requiredFeatures members must be nonempty"));
        }
        if value.semantic_profile().is_none()
            && (value.language().is_some() || !value.required_features().is_empty())
        {
            return Err(invalid(
                "null semanticProfile requires null language and empty requiredFeatures",
            ));
        }
    }
    Ok(())
}

/// A JSON value decoder that refuses duplicate decoded object member names.
enum UniqueValue {
    Value(Value),
}

impl<'de> Deserialize<'de> for UniqueValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct UniqueVisitor;
        impl<'de> Visitor<'de> for UniqueVisitor {
            type Value = UniqueValue;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON value without duplicate object members")
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(UniqueValue::Value(Value::Bool(v)))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(UniqueValue::Value(Value::from(v)))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(UniqueValue::Value(Value::from(v)))
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Self::Value, E> {
                serde_json::Number::from_f64(v)
                    .map(|n| UniqueValue::Value(Value::Number(n)))
                    .ok_or_else(|| E::custom("non-finite number"))
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(UniqueValue::Value(Value::String(v.to_owned())))
            }
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(UniqueValue::Value(Value::String(v)))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(UniqueValue::Value(Value::Null))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(UniqueValue::Value(Value::Null))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut items = Vec::new();
                while let Some(value) = seq.next_element::<UniqueValue>()? {
                    items.push(value.into_value());
                }
                Ok(UniqueValue::Value(Value::Array(items)))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut values = serde_json::Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if values.contains_key(&key) {
                        return Err(serde::de::Error::custom("duplicate decoded object member"));
                    }
                    let value = map.next_value::<UniqueValue>()?.into_value();
                    values.insert(key, value);
                }
                Ok(UniqueValue::Value(Value::Object(values)))
            }
        }
        deserializer.deserialize_any(UniqueVisitor)
    }
}

impl UniqueValue {
    fn into_value(self) -> Value {
        let Self::Value(value) = self;
        value
    }
}
