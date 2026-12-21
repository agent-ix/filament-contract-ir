// SPDX-License-Identifier: AGPL-3.0-or-later
//! Standalone access to the strict reader's existing node-ID decoder.

use super::native_join_storage::Leased;
use super::read_charge::{Denied, ReadStorage, Site};
use super::{CheckedNodeId, CheckedTraversalBudget, NativeJoinLocus, PackageReadStage, TermNode};
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::JsonPointer;
use filament_canonical::NodeRef;
use filament_exact::{Needed, PhysicalStop, Stop, StorageBox, StorageLease};
use ix_trace_rs::implements;

/// A standalone decoded node key with storage retained through its last copy.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedOwnedNodeId(StorageBox<Leased<CheckedNodeId>>);

impl std::ops::Deref for CheckedOwnedNodeId {
    type Target = CheckedNodeId;
    fn deref(&self) -> &CheckedNodeId {
        &self.0
    }
}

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
) -> Result<Option<CheckedOwnedNodeId>, B::Error> {
    struct Sink<'a, B: CheckedTraversalBudget + ?Sized> {
        caller: &'a mut B,
        denied: Option<B::Error>,
        storage: StorageLease,
    }
    impl<B: CheckedTraversalBudget + ?Sized> Sink<'_, B> {
        fn stopped(&mut self, stop: Stop) -> Denied {
            self.denied = Some(stop.into());
            Denied
        }
    }
    impl<B: CheckedTraversalBudget + ?Sized> ReadStorage for Sink<'_, B> {
        fn node_id_work(&mut self, _units: u128) -> Result<(), Denied> {
            self.caller
                .bounds()
                .poll()
                .map_err(|stop| self.stopped(stop))
        }
        fn node_id_text(&mut self, text: &str) -> Result<(), Denied> {
            super::native_join_storage::check_text_bytes(self.caller.bounds(), text.len())
                .map_err(|stop| self.stopped(stop))
        }
        fn reserve(&mut self, bytes: u128, _: Site) -> Result<(), Denied> {
            self.caller
                .bounds()
                .poll()
                .map_err(|stop| self.stopped(stop))?;
            let bytes = u64::try_from(bytes).map_err(|_| {
                self.stopped(Stop::Physical(PhysicalStop::Capacity {
                    requested: Needed::from_size(bytes),
                }))
            })?;
            let lease = self
                .caller
                .storage()
                .reserve(bytes)
                .map_err(|stop| self.stopped(stop))?;
            self.storage
                .merge(lease)
                .expect("one standalone decoder owner");
            Ok(())
        }
        fn release(&mut self, bytes: u64) {
            self.storage
                .resize(self.storage.bytes() - bytes)
                .expect("shrinking is admitted");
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
    let _ = locus;
    let storage = budget.storage().reserve(0)?;
    let mut sink = Sink {
        caller: budget,
        denied: None,
        storage,
    };
    let read = TermNode::from_ref(node).node_id(
        &mut sink,
        Site::new(PackageReadStage::WireDecode, 0, "standalone_node_id"),
    );
    match read {
        Ok(read) => read
            .valid()
            .map(|key| {
                StorageBox::admitted(
                    Leased::new((key, sink.storage)),
                    sink.caller.bounds(),
                    sink.caller.storage(),
                )
                .map(CheckedOwnedNodeId)
                .map_err(Into::into)
            })
            .transpose(),
        Err(Denied) => Err(sink
            .denied
            .expect("the adapter retained the original admission error")),
    }
}
