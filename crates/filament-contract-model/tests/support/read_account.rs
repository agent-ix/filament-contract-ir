// SPDX-License-Identifier: AGPL-3.0-or-later

use filament_exact::accounting_v2::{EventDescriptor, EventKind, EventLocus, SelectedAccount};
use filament_exact::ScalarLimits;

/// A caller-owned account for fixtures that exercise native reader admission.
/// Tests of semantic accounting supply their own limits instead.
pub fn read_account() -> SelectedAccount {
    read_account_with_work(u64::MAX)
}

/// A fixture account with an explicit semantic work ceiling.
pub fn read_account_with_work(work_units: u64) -> SelectedAccount {
    SelectedAccount::new(
        ScalarLimits {
            integer_bits: u64::MAX,
            decimal_digits: u64::MAX,
            scale_expansion: u64::MAX,
            text_input_bytes: u64::MAX,
            text_scalars: u64::MAX,
            normalized_scalars: u64::MAX,
            unit_edges: u64::MAX,
            value_occurrences: u64::MAX,
            work_units,
            result_units: u64::MAX,
            projection_bytes: u64::MAX,
        },
        EventDescriptor {
            kind: EventKind::Span,
            stream_ordinal: 0,
            phase_block: None,
            locus: EventLocus::RoutePosition {
                route: 0,
                ordinal: 0,
            },
        },
    )
    .expect("fixture opens a valid non-bulk accounting stream")
}
