//! Strict intake for FSpec FR-322's model-correspondence literal table.
//!
//! The body uses one closed type table and `type_ref` indexes from each
//! literal row. Table references are graph dependencies, and every row is
//! checked before the reader retains its typed body.

use super::super::terms::TermSource;
use super::read_charge::{charge_node_id_clone, ReadStorage, Site};
use super::term_view::NodeIdRead;
use super::{BodyTerm, CheckedNodeId, CheckedPackageRefusalCode};
use crate::checked_package::common::{
    Ids, ReferenceMember, ReferenceSite, ReferenceVisitor, Trail, ValidationFailure,
};
use filament_canonical::{Limits, Reservation, ReservationDenied, Sink};
use ix_trace_rs::implements;
use std::cell::{Cell, RefCell};

struct OrderReservation<'a, 's> {
    storage: &'a RefCell<&'s mut dyn ReadStorage>,
    last_admitted: &'a Cell<usize>,
    site: Site,
}

impl Reservation for OrderReservation<'_, '_> {
    #[implements("FR-358-AC-13")]
    fn reserve(&mut self, bytes: usize) -> Result<(), ReservationDenied> {
        self.storage
            .borrow_mut()
            .reserve(bytes as u128, self.site)
            .map_err(|_| ReservationDenied)?;
        self.last_admitted.set(bytes);
        Ok(())
    }
}

struct OrderOutput<'a, 's> {
    reservation: OrderReservation<'a, 's>,
    bytes: Vec<u8>,
}

#[cfg(test)]
thread_local! {
    static FAIL_OUTPUT_ALLOCATION: Cell<bool> = const { Cell::new(false) };
}

impl Sink for OrderOutput<'_, '_> {
    #[implements("FR-358-AC-12", "FR-358-AC-13")]
    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), filament_canonical::Error> {
        let needed = self.bytes.len().checked_add(bytes.len()).ok_or(
            filament_canonical::Error::Allocation {
                requested: usize::MAX,
            },
        )?;
        if needed > self.bytes.capacity() {
            let target = needed.max(self.bytes.capacity().saturating_mul(2)).max(4);
            self.reservation
                .reserve(target)
                .map_err(|_| filament_canonical::Error::ReservationDenied { requested: target })?;
            #[cfg(test)]
            if FAIL_OUTPUT_ALLOCATION.with(|fail| fail.replace(false)) {
                return Err(filament_canonical::Error::Allocation { requested: target });
            }
            self.bytes
                .try_reserve_exact(target - self.bytes.len())
                .map_err(|_| filament_canonical::Error::Allocation { requested: target })?;
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
}

#[implements("FR-358-AC-13", "FSpec-FR-330-AC-17")]
fn encode_node_ref(
    id: &CheckedNodeId,
    sink: &mut dyn ReadStorage,
    site: Site,
    at: &Trail<'_>,
) -> Result<Vec<u8>, ValidationFailure> {
    let Ok(limit) = u64::try_from(node_ref_encoded_bound(id)) else {
        return Err(sink.denial());
    };
    let storage = RefCell::new(sink);
    let last_admitted = Cell::new(0);
    let mut reservation = OrderReservation {
        storage: &storage,
        last_admitted: &last_admitted,
        site,
    };
    let mut output = OrderOutput {
        reservation: OrderReservation {
            storage: &storage,
            last_admitted: &last_admitted,
            site,
        },
        bytes: Vec::new(),
    };
    match filament_canonical::encode_with_reservation(
        &mut output,
        id,
        Limits::new(limit),
        &mut reservation,
    ) {
        Ok(_) => Ok(output.bytes),
        Err(filament_canonical::Error::ReservationDenied { .. }) => Err(storage.borrow().denial()),
        Err(filament_canonical::Error::Allocation { .. }) => {
            Err(super::read_charge::allocation_failed(last_admitted.get()))
        }
        Err(_) => Err(ValidationFailure::refused(
            CheckedPackageRefusalCode::MalformedWire,
            at.pointer(),
        )),
    }
}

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
#[implements("FSpec-FR-322-AC-553", "FR-358-AC-12", "FR-358-AC-13")]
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
        let encoded = encode_node_ref(
            &id,
            &mut *sink,
            ids.site.form("model_correspondence_node_ref_order"),
            &entry_at,
        )?;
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
        if !member.exact_members(&["type_ref", "value"]) {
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
        if !member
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

#[cfg(test)]
mod tests {
    use super::super::native_join_budget::PackageReadStage;
    use super::super::read_charge::Denied;
    use super::super::{CheckedJson, TermNode};
    use super::*;
    use crate::checked_package::shared::JsonPointer;
    use filament_exact::{Bounds, PhysicalStop, Stop, StorageBudget, StorageClass, StorageLease};
    use ix_trace_rs::trace;
    use serde_json::json;

    struct Requests {
        bounds: Bounds,
        storage: StorageBudget,
        leases: Vec<(u64, StorageLease)>,
        stop: Option<Stop>,
        blocks: [Option<u128>; 256],
        count: usize,
    }

    impl ReadStorage for Requests {
        fn known_name(&self, _text: &str) -> Option<std::sync::Arc<str>> {
            None
        }

        fn reserve(&mut self, bytes: u128, _site: Site) -> Result<(), Denied> {
            if bytes != 0 {
                let slot = self
                    .blocks
                    .get_mut(self.count)
                    .expect("fixture request capacity");
                *slot = Some(bytes);
                self.count += 1;
            }
            let Ok(bytes) = u64::try_from(bytes) else {
                self.stop = Some(Stop::Physical(PhysicalStop::Allocation {
                    requested_bytes: usize::MAX,
                }));
                return Err(Denied);
            };
            match self.storage.reserve(bytes) {
                Ok(lease) => {
                    self.leases.push((bytes, lease));
                    Ok(())
                }
                Err(stop) => {
                    self.stop = Some(stop);
                    Err(Denied)
                }
            }
        }

        fn release(&mut self, bytes: u64) {
            if let Some(position) = self
                .leases
                .iter()
                .rposition(|(reserved, _)| *reserved == bytes)
            {
                drop(self.leases.remove(position));
            }
        }

        fn node_id_work(&mut self, _units: u128) -> Result<(), Denied> {
            self.bounds.poll().map_err(|stop| {
                self.stop = Some(stop);
                Denied
            })
        }

        fn node_id_text(&mut self, text: &str) -> Result<(), Denied> {
            super::super::native_join_storage::check_text_bytes(&self.bounds, text.len()).map_err(
                |stop| {
                    self.stop = Some(stop);
                    Denied
                },
            )
        }

        fn charge_work(
            &mut self,
            _work: u64,
            _site: Site,
            _at: &mut dyn FnMut() -> JsonPointer,
        ) -> Result<(), ValidationFailure> {
            self.bounds.poll().map_err(ValidationFailure::Stopped)
        }

        fn denial(&self) -> ValidationFailure {
            ValidationFailure::Stopped(self.stop.clone().expect("a stop is recorded on denial"))
        }
    }

    fn body() -> CheckedJson {
        let id = |head: &str| {
            json!({
                "package": "pkg",
                "path": [format!("{head}{}", "\\\"\u{10000}".repeat(32))],
                "ordinal": 0
            })
        };
        serde_json::from_value(json!({
            "term": "model_correspondence",
            "literal_types": [id("a"), id("b")],
            "members": [{"type_ref": 0, "value": 1}, {"type_ref": 1, "value": "text"}]
        }))
        .unwrap()
    }

    fn run(body: &CheckedJson, limit: u64) -> (Result<u64, ValidationFailure>, u64, Requests) {
        let mut requests = Requests {
            bounds: crate::checked_package::v2::test_unbounded_bounds(),
            storage: StorageBudget::new(StorageClass::Workspace, limit),
            leases: Vec::new(),
            stop: None,
            blocks: [None; 256],
            count: 0,
        };
        let site = Site::new(PackageReadStage::Graph, 7, "model_correspondence");
        let mut result = None;
        let measured = allocation_counter::measure(|| {
            result = Some(scan_body(
                TermNode::of(body),
                &Trail::Base(&[]),
                &mut |_, _, _, _, _| Ok(()),
                Ids {
                    sink: &mut requests,
                    site,
                    row: &[],
                },
            ));
        });
        (result.unwrap(), measured.bytes_total, requests)
    }

    #[test]
    #[trace("TC-472", "FR-358-AC-12", "FR-358-AC-13")]
    fn model_correspondence_reserves_every_allocator_request() {
        let body = body();
        let (result, _, requests) = run(&body, 1_048_576);
        result.unwrap();
        assert!(requests.count > 0, "the scan requests storage");
        let storage = requests.storage.clone();
        drop(requests);
        assert_eq!(storage.live(), 0);
        let needed = (0..)
            .find(|&bound| run(&body, bound).0.is_ok())
            .expect("some bound admits the scan");
        assert!(needed > 0);
        for bound in 0..needed {
            let (result, _, denied) = run(&body, bound);
            assert!(
                matches!(
                    result,
                    Err(ValidationFailure::Stopped(Stop::Physical(
                        PhysicalStop::WorkspaceLimit { .. }
                    )))
                ),
                "a bound of {bound} below the need is the live storage stop"
            );
            assert!(denied.stop.is_some(), "the storage stop is retained");
            let storage = denied.storage.clone();
            drop(denied);
            assert_eq!(storage.live(), 0);
        }
    }

    #[test]
    #[trace("TC-472", "FR-358-AC-12", "FSpec-FR-330-AC-17")]
    fn model_correspondence_output_allocation_failure_is_distinct_from_denial() {
        let body = body();
        // Inject at the fallible output allocation boundary after admission;
        // this does not simulate physical memory exhaustion.
        FAIL_OUTPUT_ALLOCATION.with(|fail| fail.set(true));
        let (result, _, requests) = run(&body, 1_048_576);
        assert!(!FAIL_OUTPUT_ALLOCATION.with(Cell::get));
        let Err(ValidationFailure::Stopped(stop)) = result else {
            panic!("an admitted allocation failure must stay the allocator's stop");
        };
        let Stop::Physical(PhysicalStop::Allocation { requested_bytes }) = stop.clone() else {
            panic!("the stop is the allocation failure, not a storage denial: {stop:?}");
        };
        let bytes = requests.blocks[requests.count - 1].expect("the failed block was reserved");
        assert_eq!(bytes, requested_bytes as u128);
        assert_eq!(
            super::super::contract_package::ContractRootViewError::from(
                ValidationFailure::Stopped(stop.clone())
            ),
            super::super::contract_package::ContractRootViewError::Stopped(stop)
        );
    }

    #[test]
    #[trace("TC-472", "FR-358-AC-12", "FSpec-FR-322-AC-553")]
    fn model_correspondence_preserves_canonical_byte_order_and_duplicates() {
        for (indices, valid) in [([10, 2], true), ([2, 10], false), ([10, 10], false)] {
            let ids = indices.map(|index| {
                json!({
                    "package": "pkg", "path": [{"node": index}], "ordinal": 0
                })
            });
            let body: CheckedJson = serde_json::from_value(json!({
                "term": "model_correspondence", "literal_types": ids,
                "members": [{"type_ref": 0, "value": 1}, {"type_ref": 1, "value": 2}]
            }))
            .unwrap();
            let result = run(&body, 1_048_576).0;
            if valid {
                result.unwrap();
            } else {
                let Err(ValidationFailure::Refused(refusal)) = result else {
                    panic!("non-increasing canonical table accepted: {indices:?}");
                };
                assert_eq!(
                    refusal.code,
                    CheckedPackageRefusalCode::InvalidSemanticGraph
                );
                assert_eq!(refusal.primary_path().unwrap().as_str(), "/literal_types/1");
            }
        }

        let id: CheckedNodeId = serde_json::from_value(json!({
            "package": "pkg/\\\"\u{10000}",
            "path": ["a\\\"\u{10000}", {"node": 10}], "ordinal": 0
        }))
        .unwrap();
        let expected = filament_canonical::to_vec(&id, Limits::new(1_048_576)).unwrap();
        let mut budget = Requests {
            bounds: crate::checked_package::v2::test_unbounded_bounds(),
            storage: StorageBudget::new(StorageClass::Workspace, 1_048_576),
            leases: Vec::new(),
            stop: None,
            blocks: [None; 256],
            count: 0,
        };
        let encoded = encode_node_ref(
            &id,
            &mut budget,
            Site::new(
                PackageReadStage::Graph,
                7,
                "model_correspondence_node_ref_order",
            ),
            &Trail::Base(&[]),
        )
        .unwrap();
        assert_eq!(encoded, expected);
    }
}
