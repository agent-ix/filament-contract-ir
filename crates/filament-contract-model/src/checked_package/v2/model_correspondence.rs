//! Strict intake for FSpec FR-322's model-correspondence literal table.
//!
//! The body uses one closed type table and `type_ref` indexes from each
//! literal row. Table references are graph dependencies, and every row is
//! checked before the reader retains its typed body.

use super::super::terms::TermSource;
use super::read_charge::{charge_node_id_clone, ReadStorage, Site};
use super::term_view::NodeIdRead;
use super::{BodyTerm, CheckedNodeId, CheckedPackageRefusalCode, LiteralKind};
use crate::checked_package::common::{
    Ids, ReferenceMember, ReferenceSite, ReferenceVisitor, Trail, ValidationFailure,
};
use ix_trace_rs::implements;
use quire_canonical::{to_vec, Limits};

fn node_ref_encoded_bound(id: &CheckedNodeId) -> u128 {
    let mut bytes = 128_u128.saturating_add((id.package.len() as u128).saturating_mul(6));
    for segment in &id.path {
        bytes = bytes.saturating_add(64);
        match segment {
            super::CheckedNodePathSegment::Name(name) => {
                bytes = bytes.saturating_add((name.len() as u128).saturating_mul(6));
            }
            super::CheckedNodePathSegment::Node(nested) => {
                bytes = bytes.saturating_add(node_ref_encoded_bound(nested));
            }
            super::CheckedNodePathSegment::Dependency { package, .. } => {
                bytes = bytes.saturating_add((package.len() as u128).saturating_mul(6));
            }
            super::CheckedNodePathSegment::Index(_) | super::CheckedNodePathSegment::Operand(_) => {
            }
        }
    }
    bytes
}

/// Validate the compact model-correspondence body and report its type-table
/// references to graph admission. Storage for the table and usage bitmap is
/// reserved before either allocation.
#[implements("FSpec-FR-322-AC-553")]
pub(super) fn scan_body<'a, V: TermSource<'a>>(
    body: V,
    at: &Trail<'a>,
    visit: &mut ReferenceVisitor<'_>,
    ids: Ids<'_, '_>,
) -> Result<u64, ValidationFailure> {
    if body.kind() != Some(BodyTerm::ModelCorrespondence)
        || !body.exact_members(&["term", "literal_types", "members"])
    {
        return Err(ValidationFailure::refused(
            CheckedPackageRefusalCode::MalformedWire,
            at.pointer(),
        ));
    }
    charge_work(ids.sink, ids.site.form("model_correspondence_body"), at)?;
    let table_len = count_rows(body, "literal_types", at, ids.sink, ids.site)?;
    if table_len == 0 {
        return Err(ValidationFailure::refused(
            CheckedPackageRefusalCode::MalformedWire,
            at.key("literal_types").pointer(),
        ));
    }
    let members_len = count_rows(body, "members", at, ids.sink, ids.site)?;
    if members_len == 0 {
        return Err(ValidationFailure::refused(
            CheckedPackageRefusalCode::MalformedWire,
            at.key("members").pointer(),
        ));
    }

    let usage_bytes = table_len.saturating_mul(std::mem::size_of::<u8>());
    ids.sink
        .reserve(
            usage_bytes as u128,
            ids.site.form("model_correspondence_usage"),
        )
        .map_err(|_| ids.sink.denial())?;
    let mut used = vec![0_u8; table_len];
    let mut previous: Option<Vec<u8>> = None;
    let sink = ids.sink;
    let table_at = at.key("literal_types");
    let Some(table) = body.member("literal_types").and_then(TermSource::items) else {
        return Err(ValidationFailure::refused(
            CheckedPackageRefusalCode::MalformedWire,
            table_at.pointer(),
        ));
    };
    for (index, value) in table.enumerate() {
        let entry_at = table_at.index(index);
        charge_work(
            &mut *sink,
            ids.site.form("model_correspondence_type_table"),
            &entry_at,
        )?;
        let parsed = value
            .node_id(&mut *sink, ids.site, ids.row)
            .map_err(|_| sink.denial())?;
        let NodeIdRead::Id(id) = parsed else {
            return Err(ValidationFailure::refused(
                CheckedPackageRefusalCode::MalformedWire,
                entry_at.pointer(),
            ));
        };
        let encoded_bound = node_ref_encoded_bound(&id);
        let Ok(encoded_limit) = u64::try_from(encoded_bound) else {
            return Err(sink.denial());
        };
        sink.reserve(
            encoded_bound,
            ids.site.form("model_correspondence_node_ref_order"),
        )
        .map_err(|_| sink.denial())?;
        let encoded = to_vec(&id, Limits::new(encoded_limit)).map_err(|_| {
            ValidationFailure::refused(CheckedPackageRefusalCode::MalformedWire, entry_at.pointer())
        })?;
        if previous.as_ref().is_some_and(|prior| prior >= &encoded) {
            return Err(ValidationFailure::refused(
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                entry_at.pointer(),
            ));
        }
        charge_node_id_clone(&mut *sink, ids.site, &id)?;
        visit(
            id.clone(),
            ReferenceSite {
                member: ReferenceMember::Type,
                is_body_root: false,
            },
            &entry_at,
            &mut *sink,
            ids.site,
        )?;
        previous = Some(encoded);
    }

    let members_at = at.key("members");
    let Some(members) = body.member("members").and_then(TermSource::items) else {
        return Err(ValidationFailure::refused(
            CheckedPackageRefusalCode::MalformedWire,
            members_at.pointer(),
        ));
    };
    for (index, member) in members.enumerate() {
        let member_at = members_at.index(index);
        charge_work(
            &mut *sink,
            ids.site.form("model_correspondence_member"),
            &member_at,
        )?;
        if !member.exact_members(&["type_ref", "value_kind", "value"]) {
            return Err(ValidationFailure::refused(
                CheckedPackageRefusalCode::MalformedWire,
                member_at.pointer(),
            ));
        }
        let Some(raw_type_ref) = member.member("type_ref").and_then(TermSource::as_u64) else {
            return Err(ValidationFailure::refused(
                CheckedPackageRefusalCode::MalformedWire,
                member_at.key("type_ref").pointer(),
            ));
        };
        let Ok(type_ref) = u32::try_from(raw_type_ref)
            .ok()
            .and_then(|type_ref| usize::try_from(type_ref).ok())
            .ok_or(())
        else {
            return Err(ValidationFailure::refused(
                CheckedPackageRefusalCode::MalformedWire,
                member_at.key("type_ref").pointer(),
            ));
        };
        let Some(used_entry) = used.get_mut(type_ref) else {
            return Err(ValidationFailure::refused(
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                member_at.key("type_ref").pointer(),
            ));
        };
        *used_entry = 1;
        let kind = member
            .member("value_kind")
            .and_then(TermSource::text)
            .and_then(LiteralKind::from_wire);
        if kind.is_none()
            || !member
                .member("value")
                .is_some_and(TermSource::literal_value_ok)
        {
            return Err(ValidationFailure::refused(
                CheckedPackageRefusalCode::MalformedWire,
                member_at.pointer(),
            ));
        }
    }
    let literal_types_at = at.key("literal_types");
    for (index, is_used) in used.iter().enumerate() {
        let entry_at = literal_types_at.index(index);
        charge_work(
            &mut *sink,
            ids.site.form("model_correspondence_table_usage"),
            &entry_at,
        )?;
        if *is_used == 0 {
            return Err(ValidationFailure::refused(
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                entry_at.pointer(),
            ));
        }
    }
    Ok(0)
}

fn count_rows<'a, V: TermSource<'a>>(
    body: V,
    field: &'static str,
    at: &Trail<'a>,
    sink: &mut dyn ReadStorage,
    site: Site,
) -> Result<usize, ValidationFailure> {
    let field_at = at.key(field);
    let Some(rows) = body.member(field).and_then(TermSource::items) else {
        return Err(ValidationFailure::refused(
            CheckedPackageRefusalCode::MalformedWire,
            field_at.pointer(),
        ));
    };
    let mut count = 0_usize;
    for (index, _) in rows.enumerate() {
        let row_at = field_at.index(index);
        charge_work(sink, site.form("model_correspondence_array_count"), &row_at)?;
        count = count.saturating_add(1);
    }
    Ok(count)
}

fn charge_work(
    sink: &mut dyn ReadStorage,
    site: Site,
    at: &Trail<'_>,
) -> Result<(), ValidationFailure> {
    let mut pointer = || at.pointer();
    sink.charge_work(1, site, &mut pointer)
}
