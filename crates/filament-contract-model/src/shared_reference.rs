//! Shared artifact and semantic reference values (FR-493, FR-494).

use std::collections::BTreeSet;

use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};

/// Wire identity and version selected by an artifact reference.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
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
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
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
    /// Source language metadata.
    pub language: Option<LanguageRef>,
    /// Source semantic profile metadata.
    #[serde(rename = "semanticProfile")]
    pub semantic_profile: Option<SemanticProfileRef>,
    /// Duplicate-free required feature set.
    #[serde(
        rename = "requiredFeatures",
        deserialize_with = "deserialize_feature_set"
    )]
    pub required_features: BTreeSet<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArtifactRefWire {
    #[serde(rename = "refVersion")]
    ref_version: String,
    kind: String,
    authority: String,
    identity: String,
    wire: WireRef,
    language: RequiredOption<LanguageRef>,
    #[serde(rename = "semanticProfile")]
    semantic_profile: RequiredOption<SemanticProfileRef>,
    #[serde(
        rename = "requiredFeatures",
        deserialize_with = "deserialize_feature_set"
    )]
    required_features: BTreeSet<String>,
}

impl From<ArtifactRefWire> for ArtifactRef {
    fn from(value: ArtifactRefWire) -> Self {
        Self {
            ref_version: value.ref_version,
            kind: value.kind,
            authority: value.authority,
            identity: value.identity,
            wire: value.wire,
            language: value.language.0,
            semantic_profile: value.semantic_profile.0,
            required_features: value.required_features,
        }
    }
}

impl<'de> Deserialize<'de> for ArtifactRef {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        ArtifactRefWire::deserialize(deserializer).map(Into::into)
    }
}

/// Semantic projection of an artifact reference and its authored metadata.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "SemanticRefWire")]
pub struct SemanticRef {
    /// Complete source artifact reference.
    artifact: ArtifactRef,
    /// Language metadata.
    language: Option<LanguageRef>,
    /// Semantic profile metadata.
    #[serde(rename = "semanticProfile")]
    semantic_profile: Option<SemanticProfileRef>,
    /// Duplicate-free required feature set.
    #[serde(rename = "requiredFeatures")]
    #[serde(deserialize_with = "deserialize_feature_set")]
    required_features: BTreeSet<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SemanticRefWire {
    artifact: ArtifactRef,
    language: RequiredOption<LanguageRef>,
    #[serde(rename = "semanticProfile")]
    semantic_profile: RequiredOption<SemanticProfileRef>,
    #[serde(
        rename = "requiredFeatures",
        deserialize_with = "deserialize_feature_set"
    )]
    required_features: BTreeSet<String>,
}

impl TryFrom<SemanticRefWire> for SemanticRef {
    type Error = &'static str;

    fn try_from(value: SemanticRefWire) -> Result<Self, Self::Error> {
        let projected = Self::from_artifact(value.artifact)?;
        if projected.language != value.language.0
            || projected.semantic_profile != value.semantic_profile.0
            || projected.required_features != value.required_features
        {
            return Err("SemanticRef metadata must exactly match its ArtifactRef");
        }
        Ok(projected)
    }
}

struct RequiredOption<T>(Option<T>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for RequiredOption<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Option::<T>::deserialize(deserializer).map(Self)
    }
}

fn deserialize_feature_set<'de, D>(deserializer: D) -> Result<BTreeSet<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let values = Vec::<String>::deserialize(deserializer)?;
    let mut features = BTreeSet::new();
    for value in values {
        if value.is_empty() || !features.insert(value) {
            return Err(serde::de::Error::custom(
                "empty or duplicate required feature",
            ));
        }
    }
    Ok(features)
}

impl SemanticRef {
    /// Derive semantic metadata without loading or fetching the referenced artifact.
    #[implements("FR-494-AC-1", "FR-494-AC-2")]
    pub fn from_artifact(artifact: ArtifactRef) -> Result<Self, &'static str> {
        if artifact.semantic_profile.is_none()
            && (artifact.language.is_some() || !artifact.required_features.is_empty())
        {
            return Err("null semantic profile requires null language and no required features");
        }
        if artifact.required_features.iter().any(String::is_empty) {
            return Err("required features must be nonempty");
        }
        if artifact
            .language
            .as_ref()
            .is_some_and(|value| value.identity.is_empty() || value.edition.is_empty())
            || artifact
                .semantic_profile
                .as_ref()
                .is_some_and(|value| value.identity.is_empty() || value.version.is_empty())
        {
            return Err("semantic metadata values must be nonempty");
        }
        Ok(Self {
            language: artifact.language.clone(),
            semantic_profile: artifact.semantic_profile.clone(),
            required_features: artifact.required_features.clone(),
            artifact,
        })
    }

    /// Return the complete source artifact reference.
    pub fn artifact(&self) -> &ArtifactRef {
        &self.artifact
    }

    /// Return the copied language metadata.
    pub fn language(&self) -> Option<&LanguageRef> {
        self.language.as_ref()
    }

    /// Return the copied semantic profile metadata.
    pub fn semantic_profile(&self) -> Option<&SemanticProfileRef> {
        self.semantic_profile.as_ref()
    }

    /// Return the duplicate-free required feature set.
    pub fn required_features(&self) -> &BTreeSet<String> {
        &self.required_features
    }
}
