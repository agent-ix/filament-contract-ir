// SPDX-License-Identifier: AGPL-3.0-or-later
//! Standalone access to the strict reader's existing node-ID decoder.

use super::read_charge::{Denied, ReadStorage, Site};
use super::{
    CheckedNodeId, CheckedTraversalBudget, CheckedTraversalCharge, CheckedTraversalFootprint,
    NativeJoinLocus, PackageReadStage, TermNode,
};
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::JsonPointer;
use filament_canonical::NodeRef;
use ix_trace_rs::implements;

/// Decode a node ID from an already admitted document using the strict reader's
/// existing shape and validity rules. Invalid or malformed IDs return `None`.
/// Every standalone inspection and owned block is admitted by `budget` before
/// it occurs; the document's own read remains the caller's responsibility.
///
/// # Errors
/// Returns the original caller admission error unchanged.
#[implements("FR-038-AC-669")]
pub fn read_checked_node_id_with_budget<B: CheckedTraversalBudget + ?Sized>(
    node: NodeRef<'_>,
    budget: &mut B,
    locus: NativeJoinLocus,
) -> Result<Option<CheckedNodeId>, B::Error> {
    struct Sink<'a, B: CheckedTraversalBudget + ?Sized> {
        caller: &'a mut B,
        locus: NativeJoinLocus,
        denied: Option<B::Error>,
    }
    impl<B: CheckedTraversalBudget + ?Sized> Sink<'_, B> {
        fn pay(&mut self, event: CheckedTraversalCharge) -> Result<(), Denied> {
            self.caller.charge(event).map_err(|error| {
                self.denied = Some(error);
                Denied
            })
        }
    }
    impl<B: CheckedTraversalBudget + ?Sized> ReadStorage for Sink<'_, B> {
        fn node_id_work(&mut self, units: u128) -> Result<(), Denied> {
            self.pay(CheckedTraversalCharge::Work {
                units,
                locus: self.locus,
            })
        }
        fn read_storage_consumed(&self) -> u64 {
            0
        }
        fn node_id_own(&mut self, logical_units: u128, owned_bytes: u128) -> Result<(), Denied> {
            self.pay(CheckedTraversalCharge::Storage {
                footprint: CheckedTraversalFootprint {
                    logical_units,
                    owned_bytes,
                },
                locus: self.locus,
            })
        }
        fn reserve(&mut self, bytes: u128, _: Site) -> Result<(), Denied> {
            // Every decoder block is derived from an addressable source slice.
            let bytes = usize::try_from(bytes).expect("decoder block fits native address space");
            self.pay(CheckedTraversalCharge::AllocationReservation {
                bytes,
                locus: self.locus,
            })
        }
        fn charge_work(
            &mut self,
            _: u64,
            _: Site,
            _: &mut dyn FnMut() -> JsonPointer,
        ) -> Result<(), ValidationFailure> {
            unreachable!("node-ID decoding uses only node_id_work and reserve")
        }
        fn denial(&self) -> ValidationFailure {
            unreachable!("node-ID decoding returns its original caller denial")
        }
        fn known_name(&self, _: &str) -> Option<std::sync::Arc<str>> {
            None
        }
    }
    let mut sink = Sink {
        caller: budget,
        locus,
        denied: None,
    };
    let read = TermNode::from_ref(node).node_id(
        &mut sink,
        Site::new(PackageReadStage::WireDecode, 0, "standalone_node_id"),
    );
    match read {
        Ok(read) => Ok(read.valid()),
        Err(Denied) => Err(sink
            .denied
            .expect("the adapter retained the original admission error")),
    }
}
