// SPDX-License-Identifier: AGPL-3.0-or-later

use filament_contract_model::{CheckedNodeKind, CheckedOccurrenceRole, ExpressionForm, ValueForm};
use ix_trace_rs::trace;

#[test]
#[trace("FR-038-AC-2")]
fn occurrence_roles_round_trip_their_exact_wire_spellings() {
    let cases = [
        (CheckedOccurrenceRole::Declaration, "declaration"),
        (CheckedOccurrenceRole::Type, "type"),
        (CheckedOccurrenceRole::Expression, "expression"),
        (CheckedOccurrenceRole::Anchor, "anchor"),
        (CheckedOccurrenceRole::Claim, "claim"),
        (CheckedOccurrenceRole::Generated, "generated"),
    ];

    for (role, spelling) in cases {
        assert_eq!(role.as_wire(), spelling);
        assert_eq!(
            CheckedOccurrenceRole::from_wire(spelling),
            Some(role.clone())
        );
        assert_eq!(
            serde_json::to_value(&role).unwrap(),
            serde_json::Value::String(spelling.to_owned())
        );
        assert_eq!(
            serde_json::from_value::<CheckedOccurrenceRole>(serde_json::Value::String(
                spelling.to_owned()
            ))
            .unwrap(),
            role
        );
    }

    assert_eq!(CheckedOccurrenceRole::from_wire("unknown"), None);
}

#[test]
#[trace("FR-322-AC-539", "FR-038-AC-658", "FR-322-AC-659")]
fn public_body_walk_accessor_includes_map_values() {
    for form in [
        ValueForm::RecordValue,
        ValueForm::TupleValue,
        ValueForm::OptionValue,
        ValueForm::MapValue,
    ] {
        assert!(CheckedNodeKind::Value(form).is_body_walk_node());
    }

    for form in [
        ValueForm::Literal,
        ValueForm::EnumValue,
        ValueForm::CollectionValue,
        ValueForm::UnionValue,
        ValueForm::Parameter,
    ] {
        assert!(!CheckedNodeKind::Value(form).is_body_walk_node());
    }

    assert!(CheckedNodeKind::Expression(ExpressionForm::Reference).is_body_walk_node());
}
