use std::collections::BTreeSet;

use filament_contract_ir::shared_reference::{
    read_shared_reference, write_shared_reference, SharedReference, SharedReferenceErrorCode,
};
use filament_contract_model::{ArtifactRef, LanguageRef, SemanticProfileRef, SemanticRef, WireRef};
use ix_trace_rs::trace;

fn artifact() -> ArtifactRef {
    ArtifactRef {
        ref_version: "ix.artifact-ref/3-draft".into(),
        kind: "source".into(),
        authority: "authority".into(),
        identity: "identity".into(),
        wire: WireRef {
            identity: "json".into(),
            version: "1".into(),
        },
        language: None,
        semantic_profile: None,
        required_features: BTreeSet::new(),
    }
}

fn supported_wire_versions() -> BTreeSet<WireRef> {
    BTreeSet::from([artifact().wire])
}

#[test]
#[trace("FR-493-AC-1", "FR-014-AC-6")]
fn artifact_reference_round_trips_closed_shape() {
    let reference = SharedReference::Artifact(ArtifactRef {
        language: Some(LanguageRef {
            identity: "rust".into(),
            edition: "2021".into(),
        }),
        semantic_profile: Some(SemanticProfileRef {
            identity: "profile".into(),
            version: "1".into(),
        }),
        required_features: BTreeSet::from(["feature-a".into()]),
        ..artifact()
    });
    let encoded = write_shared_reference(&reference).unwrap();
    assert_eq!(
        read_shared_reference(
            &encoded,
            &BTreeSet::from(["feature-a".into()]),
            &supported_wire_versions()
        )
        .unwrap(),
        reference
    );
    let mut missing_member: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
    missing_member["value"]
        .as_object_mut()
        .unwrap()
        .remove("language");
    let missing_member = serde_json::to_vec(&missing_member).unwrap();
    assert_eq!(
        read_shared_reference(
            &missing_member,
            &BTreeSet::from(["feature-a".into()]),
            &supported_wire_versions()
        )
        .unwrap_err()
        .code,
        SharedReferenceErrorCode::InvalidWire
    );
    let extra_member = br#"{"wireVersion":"ix.shared-reference/2-draft","kind":"artifact","value":{"refVersion":"ix.artifact-ref/3-draft","kind":"source","authority":"authority","identity":"identity","wire":{"identity":"json","version":"1"},"language":null,"semanticProfile":null,"requiredFeatures":[],"extra":true}}"#;
    assert_eq!(
        read_shared_reference(extra_member, &BTreeSet::new(), &supported_wire_versions())
            .unwrap_err()
            .code,
        SharedReferenceErrorCode::InvalidWire
    );
}

#[test]
#[trace("FR-494-AC-1", "FR-014-AC-1")]
fn semantic_reference_enforces_null_profile_invariant() {
    let input = br#"{"wireVersion":"ix.shared-reference/2-draft","kind":"semantic","value":{"artifact":{"refVersion":"ix.artifact-ref/3-draft","kind":"source","authority":"a","identity":"i","wire":{"identity":"json","version":"1"},"language":{"identity":"rust","edition":"2021"},"semanticProfile":null,"requiredFeatures":[]},"language":{"identity":"rust","edition":"2021"},"semanticProfile":null,"requiredFeatures":[]}}"#;
    let error =
        read_shared_reference(input, &BTreeSet::new(), &supported_wire_versions()).unwrap_err();
    assert_eq!(error.code, SharedReferenceErrorCode::InvalidWire);
}

#[test]
#[trace("FR-494-AC-2")]
fn semantic_reference_retains_whole_artifact() {
    let input = br#"{"wireVersion":"ix.shared-reference/2-draft","kind":"semantic","value":{"artifact":{"refVersion":"ix.artifact-ref/3-draft","kind":"source","authority":"a","identity":"i","wire":{"identity":"json","version":"1"},"language":{"identity":"rust","edition":"2021"},"semanticProfile":{"identity":"profile","version":"1"},"requiredFeatures":["f"]},"language":{"identity":"rust","edition":"2021"},"semanticProfile":{"identity":"profile","version":"1"},"requiredFeatures":["f"]}}"#;
    let features = BTreeSet::from(["f".to_owned()]);
    let SharedReference::Semantic(value) =
        read_shared_reference(input, &features, &supported_wire_versions()).unwrap()
    else {
        panic!("semantic envelope")
    };
    let source = ArtifactRef {
        authority: "a".into(),
        identity: "i".into(),
        language: Some(LanguageRef {
            identity: "rust".into(),
            edition: "2021".into(),
        }),
        semantic_profile: Some(SemanticProfileRef {
            identity: "profile".into(),
            version: "1".into(),
        }),
        required_features: features.clone(),
        ..artifact()
    };
    assert_eq!(value.artifact(), &source);
    assert_eq!(value.required_features(), &features);
    let projection = SemanticRef::from_artifact(source).unwrap();
    assert_eq!(projection, value);
    let mismatched_metadata = std::str::from_utf8(input).unwrap().replacen(
        "\"requiredFeatures\":[\"f\"]},\"language\"",
        "\"requiredFeatures\":[\"g\"]},\"language\"",
        1,
    );
    assert_eq!(
        read_shared_reference(
            mismatched_metadata.as_bytes(),
            &BTreeSet::from(["f".into(), "g".into()]),
            &supported_wire_versions()
        )
        .unwrap_err()
        .code,
        SharedReferenceErrorCode::InvalidWire
    );
}

#[test]
#[trace("FR-014-AC-1")]
fn reader_rejects_duplicate_decoded_members_and_features() {
    let duplicate_key = br#"{"wireVersion":"ix.shared-reference/2-draft","kind":"artifact","value":{"refVersion":"ix.artifact-ref/3-draft","kind":"source","authority":"a","identity":"i","wire":{"identity":"json","version":"1"},"language":null,"semanticProfile":null,"requiredFeatures":[],"ident\u0069ty":"j"}}"#;
    assert_eq!(
        read_shared_reference(duplicate_key, &BTreeSet::new(), &supported_wire_versions())
            .unwrap_err()
            .code,
        SharedReferenceErrorCode::InvalidWire
    );
    let duplicate_feature = br#"{"wireVersion":"ix.shared-reference/2-draft","kind":"semantic","value":{"artifact":{"refVersion":"ix.artifact-ref/3-draft","kind":"source","authority":"a","identity":"i","wire":{"identity":"json","version":"1"},"language":null,"semanticProfile":{"identity":"p","version":"1"},"requiredFeatures":["f","f"]},"language":null,"semanticProfile":{"identity":"p","version":"1"},"requiredFeatures":["f","f"]}}"#;
    assert_eq!(
        read_shared_reference(
            duplicate_feature,
            &BTreeSet::from(["f".to_owned()]),
            &supported_wire_versions()
        )
        .unwrap_err()
        .code,
        SharedReferenceErrorCode::InvalidWire
    );
}

#[test]
#[trace("FR-014-AC-3")]
fn reader_distinguishes_versions_and_supported_features() {
    let unknown_version =
        br#"{"wireVersion":"ix.shared-reference/9","kind":"artifact","value":{}}"#;
    assert_eq!(
        read_shared_reference(
            unknown_version,
            &BTreeSet::new(),
            &supported_wire_versions()
        )
        .unwrap_err()
        .code,
        SharedReferenceErrorCode::UnsupportedVersion
    );
    let unknown_selected_wire = br#"{"wireVersion":"ix.shared-reference/2-draft","kind":"artifact","value":{"refVersion":"ix.artifact-ref/3-draft","kind":"source","authority":"a","identity":"i","wire":{"identity":"json","version":"future/99"},"language":null,"semanticProfile":null,"requiredFeatures":[]}}"#;
    assert_eq!(
        read_shared_reference(
            unknown_selected_wire,
            &BTreeSet::new(),
            &supported_wire_versions()
        )
        .unwrap_err()
        .code,
        SharedReferenceErrorCode::UnsupportedVersion
    );
    let unsupported = br#"{"wireVersion":"ix.shared-reference/2-draft","kind":"semantic","value":{"artifact":{"refVersion":"ix.artifact-ref/3-draft","kind":"source","authority":"a","identity":"i","wire":{"identity":"json","version":"1"},"language":null,"semanticProfile":{"identity":"p","version":"1"},"requiredFeatures":["f"]},"language":null,"semanticProfile":{"identity":"p","version":"1"},"requiredFeatures":["f"]}}"#;
    assert_eq!(
        read_shared_reference(unsupported, &BTreeSet::new(), &supported_wire_versions())
            .unwrap_err()
            .code,
        SharedReferenceErrorCode::UnsupportedFeature
    );
}
