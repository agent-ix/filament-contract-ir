// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Canonical reader controls over minimal inputs, one per growth shape of the
//! shared reader: its arena, text, stack, children and duplicate-name scratch.
//! Kernel controls deny one reservation callback and require the reader to
//! stop at it with its typed error. Whole-read controls give the same inputs
//! to the strict read and check the lease properties of its outcome.

use super::fspec_read_proof::{assert_lease_properties, ReadViewScope};
use filament_contract_model::{
    CheckedPackageEvidence, CheckedPackageReadLimits, CheckedPackageRefusalCode, CheckedPackageV2,
    CheckedPackageV2ReadResult,
};

#[derive(Clone, Copy)]
struct Provider {
    name: &'static str,
    input: &'static [u8],
    /// The reservation callback the denial control refuses.
    target: usize,
}
const PROVIDERS: &[Provider] = &[
    Provider {
        name: "arena",
        input: b"null",
        target: 0,
    },
    Provider {
        name: "text",
        input: br#""x""#,
        target: 0,
    },
    Provider {
        name: "stack",
        input: b"[]",
        target: 0,
    },
    // Source path: value/stack -> node/slots -> complete/scratch_items -> close/items.
    Provider {
        name: "children",
        input: b"[null]",
        target: 3,
    },
    // Empty names reserve no text; the first two members fit MIN_CAPACITY.
    // Source path: stack -> scratch_members -> slots -> check_unique_names/order.
    Provider {
        name: "duplicate_sort",
        input: br#"{"":null,"":null}"#,
        target: 3,
    },
];
fn provider(name: &str) -> Provider {
    *PROVIDERS
        .iter()
        .find(|p| p.name == name)
        .expect("declared source provider")
}

struct KernelReservation {
    deny: Option<usize>,
    calls: usize,
    amounts: [usize; 32],
}
impl filament_canonical::Reservation for KernelReservation {
    fn reserve(&mut self, bytes: usize) -> Result<(), filament_canonical::ReservationDenied> {
        assert!(
            self.calls < self.amounts.len(),
            "source control callback capacity"
        );
        self.amounts[self.calls] = bytes;
        let at = self.calls;
        self.calls += 1;
        if self.deny == Some(at) {
            return Err(filament_canonical::ReservationDenied);
        }
        Ok(())
    }
}

/// Reads `input` with the shared reader, refusing reservation callback `deny`
/// when given. A denial returns the reader's typed error for exactly that
/// request and no later callback follows it.
fn kernel(input: &[u8], name: &str, deny: Option<usize>) {
    let mut reservation = KernelReservation {
        deny,
        calls: 0,
        amounts: [0; 32],
    };
    let result = filament_canonical::read_with_reservation(input, u64::MAX, &mut reservation);
    if let Some(index) = deny {
        assert_eq!(
            reservation.calls,
            index + 1,
            "the designated refusal stops subsequent reservations"
        );
        let Err(filament_canonical::ReadError::ReservationDenied { requested }) = &result else {
            panic!("actual kernel reservation denial required: {result:?}")
        };
        assert_eq!(*requested, reservation.amounts[index]);
    } else if name == "empty" {
        assert!(result.is_err());
    } else if name == "duplicate_sort" {
        assert!(matches!(
            result,
            Err(filament_canonical::ReadError::DuplicateName { .. })
        ));
    } else {
        assert!(result.is_ok());
    }
}

/// Reads `name`'s input as a package: none is a V2 package, so each refuses,
/// and the lease properties of that refusal hold.
fn whole(name: &str) {
    let input = if name == "empty" {
        b"".as_slice()
    } else {
        provider(name).input
    };
    filament_contract_model::initialize_operation_catalog().expect("catalogue gate");
    let evidence = CheckedPackageEvidence::new();
    let limits = CheckedPackageReadLimits::bounded();
    let plain = CheckedPackageV2::read(input, limits, &evidence);
    let CheckedPackageV2ReadResult::Refused(refusal) = &plain else {
        panic!("a minimal scalar or container is not a positive V2 package: {plain:?}");
    };
    if name == "duplicate_sort" {
        assert_eq!(refusal.code, CheckedPackageRefusalCode::DuplicateMember);
    }
    assert_lease_properties(name, input, limits, &evidence, &plain, ReadViewScope::Core);
}

#[test]
fn kernel_empty() {
    kernel(b"", "empty", None);
}
#[ix_trace_rs::trace("TC-472", "FR-038-AC-496", "FR-038-AC-511")]
#[test]
fn whole_empty() {
    whole("empty");
}
macro_rules! controls {
    ($allow:ident,$deny:ident,$whole:ident,$name:literal) => {
        #[test]
        fn $allow() {
            let p = provider($name);
            kernel(p.input, p.name, None);
        }
        #[ix_trace_rs::trace("TC-472", "FR-038-AC-614")]
        #[test]
        fn $deny() {
            let p = provider($name);
            kernel(p.input, p.name, Some(p.target));
        }
        #[ix_trace_rs::trace("TC-472", "FR-038-AC-496", "FR-038-AC-511")]
        #[test]
        fn $whole() {
            whole($name);
        }
    };
}
controls!(
    kernel_arena_allow,
    kernel_arena_deny,
    whole_arena,
    "arena"
);
controls!(kernel_text_allow, kernel_text_deny, whole_text, "text");
controls!(
    kernel_stack_allow,
    kernel_stack_deny,
    whole_stack,
    "stack"
);
controls!(
    kernel_children_allow,
    kernel_children_deny,
    whole_children,
    "children"
);
controls!(
    kernel_duplicate_sort_allow,
    kernel_duplicate_sort_deny,
    whole_duplicate_sort,
    "duplicate_sort"
);
