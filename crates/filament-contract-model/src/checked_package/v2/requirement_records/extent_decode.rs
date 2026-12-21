// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Streams the selected requirement variant through the bounded document decoder.

use super::{DomainKey, RequirementDomain, RequirementExtentWire};
use crate::checked_package::shared::CheckedNodeId;
use crate::checked_package::v2::document_de;
use ix_trace_rs::implements;
use serde::de::{EnumAccess, VariantAccess, Visitor};
use serde::{Deserialize, Deserializer};

impl<'de> Deserialize<'de> for DomainKey {
    #[implements("FR-358-AC-12", "FR-358-AC-13")]
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Ordinary serde deserializers retain their original tagged decode.
        #[derive(Deserialize)]
        #[serde(tag = "type", deny_unknown_fields)]
        enum Wire {
            #[serde(rename = "node")]
            Node { node: CheckedNodeId, path: Vec<u32> },
            #[serde(rename = "population")]
            Population {
                member_type: CheckedNodeId,
                ordinal: u32,
            },
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Tag {
            Node,
            Population,
        }
        struct Decode;
        impl<'de> Visitor<'de> for Decode {
            type Value = DomainKey;
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a requirement domain")
            }
            fn visit_newtype_struct<D: Deserializer<'de>>(
                self,
                inner: D,
            ) -> Result<Self::Value, D::Error> {
                Ok(match Wire::deserialize(inner)? {
                    Wire::Node { node, path } => DomainKey::Node { node, path },
                    Wire::Population {
                        member_type,
                        ordinal,
                    } => DomainKey::Population {
                        member_type,
                        ordinal,
                    },
                })
            }
            #[implements("FR-358-AC-12", "FR-358-AC-13")]
            fn visit_enum<A: EnumAccess<'de>>(self, record: A) -> Result<Self::Value, A::Error> {
                let (tag, fields) = record.variant::<Tag>()?;
                match tag {
                    Tag::Node => {
                        #[derive(Deserialize)]
                        #[serde(deny_unknown_fields)]
                        struct Fields {
                            node: CheckedNodeId,
                            #[serde(deserialize_with = "document_de::exact_vec")]
                            path: Vec<u32>,
                        }
                        let Fields { node, path } = fields.newtype_variant::<Fields>()?;
                        Ok(DomainKey::Node { node, path })
                    }
                    Tag::Population => {
                        #[derive(Deserialize)]
                        #[serde(deny_unknown_fields)]
                        struct Fields {
                            member_type: CheckedNodeId,
                            ordinal: u32,
                        }
                        let Fields {
                            member_type,
                            ordinal,
                        } = fields.newtype_variant::<Fields>()?;
                        Ok(DomainKey::Population {
                            member_type,
                            ordinal,
                        })
                    }
                }
            }
        }
        deserializer.deserialize_newtype_struct(document_de::DOMAIN_KEY_TOKEN, Decode)
    }
}

impl<'de> Deserialize<'de> for RequirementExtentWire {
    #[implements("FR-358-AC-12", "FR-358-AC-13")]
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(tag = "classification", deny_unknown_fields)]
        enum Wire {
            #[serde(rename = "bounded")]
            Bounded,
            #[serde(rename = "unbounded")]
            Unbounded { domains: Vec<RequirementDomain> },
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Tag {
            Bounded,
            Unbounded,
        }
        struct Decode;
        impl<'de> Visitor<'de> for Decode {
            type Value = RequirementExtentWire;
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a requirement extent")
            }
            fn visit_newtype_struct<D: Deserializer<'de>>(
                self,
                inner: D,
            ) -> Result<Self::Value, D::Error> {
                Ok(match Wire::deserialize(inner)? {
                    Wire::Bounded => RequirementExtentWire::Bounded,
                    Wire::Unbounded { domains } => RequirementExtentWire::Unbounded { domains },
                })
            }
            #[implements("FR-358-AC-12", "FR-358-AC-13")]
            fn visit_enum<A: EnumAccess<'de>>(self, record: A) -> Result<Self::Value, A::Error> {
                let (tag, fields) = record.variant::<Tag>()?;
                match tag {
                    Tag::Bounded => {
                        // Serde's internally tagged unit variant ignores its
                        // payload; the envelope's lossless check rejects extras.
                        fields.newtype_variant::<serde::de::IgnoredAny>()?;
                        Ok(RequirementExtentWire::Bounded)
                    }
                    Tag::Unbounded => {
                        #[derive(Deserialize)]
                        #[serde(deny_unknown_fields)]
                        struct Fields {
                            #[serde(deserialize_with = "document_de::exact_vec")]
                            domains: Vec<RequirementDomain>,
                        }
                        let Fields { domains } = fields.newtype_variant::<Fields>()?;
                        Ok(RequirementExtentWire::Unbounded { domains })
                    }
                }
            }
        }
        deserializer.deserialize_newtype_struct(document_de::REQUIREMENT_EXTENT_TOKEN, Decode)
    }
}
