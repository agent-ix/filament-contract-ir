//! Shared artifact and semantic reference values (FR-493, FR-494).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// Wire identity and version selected by an artifact reference.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WireRef {
    /// Wire-format identity.
    pub identity: String,
    /// Wire-format version.
    pub version: String,
}

/// Language identity and edition carried as semantic metadata.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LanguageRef {
    /// Language identity.
    pub identity: String,
    /// Language edition.
    pub edition: String,
}

/// Semantic profile identity and version.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticProfileRef {
    /// Profile identity.
    pub identity: String,
    /// Profile version.
    pub version: String,
}

/// Exact reference to an artifact, independent of the artifact's bytes.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactRef {
    /// Reference schema version.
    #[serde(rename = "refVersion")]
    pub ref_version: String,
    /// Artifact role.
    pub kind: String,
    /// Authority that names the artifact.
    pub authority: String,
    /// Artifact identity within its authority and role.
    pub identity: String,
    /// Wire identity and version.
    pub wire: WireRef,
}

/// Semantic projection of an artifact reference and its authored metadata.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticRef {
    /// Complete source artifact reference.
    pub artifact: ArtifactRef,
    /// Language metadata.
    pub language: Option<LanguageRef>,
    /// Semantic profile metadata.
    #[serde(rename = "semanticProfile")]
    pub semantic_profile: Option<SemanticProfileRef>,
    /// Duplicate-free required feature set.
    #[serde(deserialize_with = "deserialize_feature_set")]
    pub required_features: BTreeSet<String>,
}

fn deserialize_feature_set<'de, D>(deserializer: D) -> Result<BTreeSet<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let values = Vec::<String>::deserialize(deserializer)?;
    let mut features = BTreeSet::new();
    for value in values {
        if value.is_empty() || !features.insert(value) {
            return Err(serde::de::Error::custom("empty or duplicate required feature"));
        }
    }
    Ok(features)
}

impl SemanticRef {
    /// Derive semantic metadata without loading or fetching the referenced artifact.
    pub fn from_artifact(artifact: ArtifactRef, language: Option<LanguageRef>, semantic_profile: Option<SemanticProfileRef>, required_features: BTreeSet<String>) -> Result<Self, &'static str> {
        if semantic_profile.is_none() && (language.is_some() || !required_features.is_empty()) {
            return Err("null semantic profile requires null language and no required features");
        }
        if required_features.iter().any(String::is_empty) {
            return Err("required features must be nonempty");
        }
        Ok(Self { artifact, language, semantic_profile, required_features })
    }
}
