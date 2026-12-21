// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Structural key ordering and comparison for admitted graph nodes (TC-472).

use crate::support::checked_package::{canonical, evidence_for, v2_all_families};
use filament_contract_model::CheckedPackageReadLimits;
use ix_trace_rs::trace;

/// The canonical key of an id: bytes whose lexicographic order is the id
/// order. A string is its bytes with `0x00` written `0x00 0xFF` and ended
/// by `0x00 0x01`; a segment is a kind tag (name 1, index 2, operand 3,
/// dependency position 4, node 5) and its value, a nested node being its own whole key; a path
/// ends with tag 0; the ordinal comes last.
fn canonical_key(id: &filament_contract_model::CheckedNodeId, out: &mut Vec<u8>) {
    use filament_contract_model::CheckedNodePathSegment as Segment;
    fn text(value: &str, out: &mut Vec<u8>) {
        for byte in value.bytes() {
            out.push(byte);
            if byte == 0 {
                out.push(0xFF);
            }
        }
        out.extend([0, 1]);
    }
    text(&id.package, out);
    for segment in &id.path {
        match segment {
            Segment::Name(name) => {
                out.push(1);
                text(name, out);
            }
            Segment::Index(index) => {
                out.push(2);
                out.extend(index.to_be_bytes());
            }
            Segment::Operand(slot) => {
                out.push(3);
                out.extend(slot.to_be_bytes());
            }
            Segment::Dependency { package, node } => {
                out.push(4);
                text(package, out);
                out.extend(node.to_be_bytes());
            }
            Segment::Node(node) => {
                out.push(5);
                canonical_key(node, out);
            }
        }
    }
    out.push(0);
    out.extend(id.ordinal.to_be_bytes());
}

/// On the structural keys of every node of real packages, the id order is
/// the order of the canonical key's bytes (FR-038-AC-504).
#[trace("TC-472", "FR-038-AC-504")]
#[test]
fn node_id_order_equals_canonical_key_byte_order_on_real_packages() {
    use filament_contract_model::CheckedPackageV2ReadResult;
    let mut ids = Vec::new();
    let wires = [
        v2_all_families(),
        crate::checked_package_v2_map_type::nested_bounded_quantity_wire().0,
    ];
    for value in &wires {
        let result = crate::read_and_account(
            &canonical(value),
            CheckedPackageReadLimits::bounded(),
            &evidence_for(value),
        );
        let CheckedPackageV2ReadResult::Admitted(package) = result else {
            panic!("fixture admits");
        };
        for at in 0..package.graph().node_count() {
            ids.push(package.structural_key_at(at).expect("key").clone());
        }
    }
    assert!(ids.len() > 10, "{} ids", ids.len());
    let keys: Vec<Vec<u8>> = ids
        .iter()
        .map(|id| {
            let mut key = Vec::new();
            canonical_key(id, &mut key);
            key
        })
        .collect();
    for (left, left_key) in ids.iter().zip(&keys) {
        for (right, right_key) in ids.iter().zip(&keys) {
            assert_eq!(
                left.cmp(right),
                left_key.cmp(right_key),
                "{left:?} {right:?}"
            );
        }
    }
}

/// A full read of packages whose structural keys nest far past the inline
/// comparison stack performs no uncharged `CheckedNodeId::cmp` spill: the
/// debug guard panics on this thread at the first plain comparison that
/// would allocate (FR-038-AC-504).
#[trace("TC-472", "FR-038-AC-504")]
#[test]
fn deeply_nested_keys_read_without_a_plain_comparison_spill() {
    use filament_contract_model::CheckedPackageV2ReadResult;
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            std::env::remove_var("FILAMENT_FORBID_PLAIN_CMP_SPILL_ON");
        }
    }
    let name = std::thread::current()
        .name()
        .expect("test threads are named")
        .to_owned();
    // The guard is armed: two separately read 40-level chains of keys compare
    // past the inline stack, and the plain comparison panics on this thread.
    let (wire, maps, _) = crate::checked_package_v2_map_type::map_chain_wire(40);
    let read_key = || {
        let CheckedPackageV2ReadResult::Admitted(package) = crate::read_and_account(
            &canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &evidence_for(&wire),
        ) else {
            panic!("chain admits");
        };
        package
            .structural_key_at(maps[39])
            .expect("deepest map key")
            .clone()
    };
    let (left, right) = (read_key(), read_key());
    std::env::set_var("FILAMENT_FORBID_PLAIN_CMP_SPILL_ON", &name);
    let _armed = Guard;
    let spilled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| left.cmp(&right)));
    assert!(spilled.is_err(), "a deep plain comparison trips the guard");
    for depth in [40_usize, 120] {
        let (wire, maps, _) = crate::checked_package_v2_map_type::map_chain_wire(depth);
        assert_eq!(maps.len(), depth);
        std::env::set_var("FILAMENT_FORBID_PLAIN_CMP_SPILL_ON", &name);
        let _guard = Guard;
        let result = crate::read_and_account(
            &canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &evidence_for(&wire),
        );
        assert!(
            matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
            "depth {depth} admits: {result:?}"
        );
    }
}
