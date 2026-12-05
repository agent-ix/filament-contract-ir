// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

#[cfg(test)]
mod tests {
    use super::super::RelationForm;
    use ix_trace_rs::trace;

    #[test]
    #[trace("FR-038-AC-683", "FR-322-AC-667")]
    fn the_induction_relation_form_is_part_of_public_v2() {
        assert_eq!(
            RelationForm::from_wire("induction").map(RelationForm::as_wire),
            Some("induction")
        );
    }
}
