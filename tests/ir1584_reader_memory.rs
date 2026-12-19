// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! IR-1584 reader memory. A counting global allocator records the live heap
//! while a strict V2 read runs, beside the live storage the read leases from
//! its caller's owner.
//!
//! The ceiling test bounds two multiples of the package bytes for a chain of
//! 4,000 and 8,000 nodes, and requires neither them nor the lease the read
//! leaves behind to grow when the package doubles:
//! - the live heap peak during the read;
//! - the heap the admitted package retains.
//!
//! It also requires the retained heap to be covered by the lease the admitted
//! package holds, and the owner to return to zero when the package drops.

// Only the package fixtures: the shared `support` module also declares the
// bounding replay helpers, which link `allocation_counter` and its global
// allocator, and this binary installs its own counting allocator.
#[path = "it/support/checked_package.rs"]
mod checked_package;

#[path = "it/support/fspec_read_proof.rs"]
#[allow(dead_code)] // This binary uses only some of the shared read-proof helpers.
mod fspec_read_proof;
use fspec_read_proof::read_and_account;
use read_and_account as fixture_read;

use checked_package::{evidence_for, v2_all_families, v2_reference_chain};
use filament_contract_model::{CheckedPackageReadLimits, CheckedPackageV2BudgetedReadResult};
use fspec_read_proof::Execution;
use ix_trace_rs::trace;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Mutex;

/// Net bytes the armed thread allocated: a block allocated before arming and
/// released while armed counts negative.
static LIVE: AtomicI64 = AtomicI64::new(0);
/// The largest `LIVE` since the read began.
static PEAK: AtomicI64 = AtomicI64::new(0);
/// The counters are process-wide: one measured read at a time.
static MEASURING: Mutex<()> = Mutex::new(());

thread_local! {
    /// Whether this thread's allocations go to the counters above. Only the
    /// reading thread is armed, only around its read and only while it holds
    /// `MEASURING` (FR-038-AC-511 measures "on the reading thread"), so the
    /// harness and other tests' threads never touch them.
    static ARMED: Cell<bool> = const { Cell::new(false) };
    /// This thread's own request total, for the shared support's
    /// `measure_fspec_read_requests`, which other tests call in parallel.
    static OWN_REQUESTS: Cell<Option<u64>> = const { Cell::new(None) };
}

fn armed() -> bool {
    ARMED.try_with(Cell::get).unwrap_or(false)
}

fn note_own_request(bytes: usize) {
    let _ = OWN_REQUESTS.try_with(|own| {
        if let Some(total) = own.get() {
            own.set(Some(total.saturating_add(bytes as u64)));
        }
    });
}

/// Runs `operation` with this thread's allocations counted.
fn counted<T>(operation: impl FnOnce() -> T) -> T {
    struct Disarm;
    impl Drop for Disarm {
        fn drop(&mut self) {
            ARMED.set(false);
        }
    }
    ARMED.set(true);
    let _disarm = Disarm;
    operation()
}

fn live() -> i64 {
    LIVE.load(Ordering::Relaxed)
}

/// `value` above `baseline`, in bytes; zero below it.
fn above(value: i64, baseline: i64) -> u64 {
    u64::try_from(value.saturating_sub(baseline)).unwrap_or(0)
}

struct Counting;

fn note_request(bytes: usize) {
    note_own_request(bytes);
    if !armed() {
        return;
    }
    let bytes = i64::try_from(bytes).unwrap_or(i64::MAX);
    let live = LIVE
        .fetch_add(bytes, Ordering::Relaxed)
        .saturating_add(bytes);
    PEAK.fetch_max(live, Ordering::Relaxed);
}

fn note_release(bytes: usize) {
    if armed() {
        LIVE.fetch_sub(i64::try_from(bytes).unwrap_or(i64::MAX), Ordering::Relaxed);
    }
}

// SAFETY: every method forwards its arguments unchanged to `System`, which
// upholds the `GlobalAlloc` contract; the counters only observe sizes.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's layout contract is forwarded unchanged.
        let block = unsafe { System.alloc(layout) };
        if !block.is_null() {
            note_request(layout.size());
        }
        block
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's layout contract is forwarded unchanged.
        let block = unsafe { System.alloc_zeroed(layout) };
        if !block.is_null() {
            note_request(layout.size());
        }
        block
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        // SAFETY: `block` was allocated by `System` with `layout`.
        unsafe { System.dealloc(block, layout) };
        note_release(layout.size());
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: `block` was allocated by `System` with `layout`.
        let moved = unsafe { System.realloc(block, layout, new_size) };
        if !moved.is_null() {
            // A move holds both blocks while it copies: the new block is
            // live before the old one is released.
            note_request(new_size);
            note_release(layout.size());
        }
        moved
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// One measured read.
struct Measured {
    package_bytes: u64,
    /// Live storage the admitted package holds from its owner.
    leased: u64,
    /// Largest live heap above the pre-read baseline.
    peak: u64,
    /// Live heap the admitted package holds above the baseline.
    retained: u64,
}

impl Measured {
    fn multiples(&self) -> (f64, f64, f64) {
        (
            ratio(self.leased, self.package_bytes),
            ratio(self.peak, self.package_bytes),
            ratio(self.retained, self.package_bytes),
        )
    }
}

fn ratio(value: u64, bytes: u64) -> f64 {
    value as f64 / bytes as f64
}

fn generous_limits(nodes: usize, bytes: usize) -> CheckedPackageReadLimits {
    let count = u64::try_from(nodes).expect("node count");
    CheckedPackageReadLimits {
        bytes: u64::try_from(bytes).expect("byte count") + 1024,
        nodes: count * 2,
        edges: count * 16,
        occurrences: count * 16,
        diagnostics: 1 << 20,
        work: count * 1024,
    }
}

/// Reads a chain of `length` nodes under the plain read's own context and
/// measures the live heap around the read.
fn measure(length: usize) -> Measured {
    let base = v2_all_families();
    let evidence = evidence_for(&base);
    let nodes = length
        + base["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .len();
    drop(base);
    let (bytes, _) = v2_reference_chain(length);
    let limits = generous_limits(nodes, bytes.len());
    let execution = Execution::for_reader(limits);
    let baseline = live();
    PEAK.store(baseline, Ordering::Relaxed);
    let result = counted(|| {
        let (result, budget) = execution.read(&bytes, limits, &evidence, limits.work);
        drop(budget);
        result
    });
    let peak = above(PEAK.load(Ordering::Relaxed), baseline);
    let retained = above(live(), baseline);
    let leased = execution.storage.live();
    let CheckedPackageV2BudgetedReadResult::Admitted(package) = result else {
        panic!("the chain admits: {result:?}");
    };
    assert_eq!(package.graph().node_count(), nodes);
    drop(package);
    assert_eq!(
        execution.storage.live(),
        0,
        "dropping the package returns its lease"
    );
    Measured {
        package_bytes: bytes.len() as u64,
        leased,
        peak,
        retained,
    }
}

/// Live heap peak during the read (measured 10.85x; the canonical writer's
/// staged copies over the retained document).
const PEAK_CEILING: f64 = 11.5;
/// Heap the admitted package retains (measured 8.47x; the shared document is
/// 6.36x of it).
const RETAINED_CEILING: f64 = 9.0;
/// How far a multiple may move when the package doubles: rounding of
/// capacity steps, not growth.
const DOUBLING_SLACK: f64 = 0.05;

/// FR-038 read storage is leased and linear: the heap an admitted package
/// retains is covered by its lease, and the leased, peak and retained
/// multiples do not grow when the package doubles, the peak and retained ones
/// staying under their ceilings.
#[trace("TC-048", "FR-038-AC-214", "FR-038-AC-511", "FR-358-AC-12")]
#[test]
fn reader_memory_multiples_stay_under_ceilings_and_do_not_grow_with_size() {
    let _one = MEASURING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let small = measure(4_000);
    let large = measure(8_000);
    for measured in [&small, &large] {
        assert!(
            measured.retained <= measured.leased,
            "the retained heap {} is covered by the lease {}",
            measured.retained,
            measured.leased
        );
        let (leased, peak, retained) = measured.multiples();
        eprintln!(
            "package_bytes={} leased={leased:.2}x live_peak={peak:.2}x retained={retained:.2}x",
            measured.package_bytes
        );
        assert!(peak <= PEAK_CEILING, "live peak {peak:.2}x");
        assert!(retained <= RETAINED_CEILING, "retained {retained:.2}x");
    }
    let (small_leased, small_peak, small_retained) = small.multiples();
    let (large_leased, large_peak, large_retained) = large.multiples();
    assert!(large_leased <= small_leased + DOUBLING_SLACK);
    assert!(large_peak <= small_peak + DOUBLING_SLACK);
    assert!(large_retained <= small_retained + DOUBLING_SLACK);
}

mod document_arena {
    use super::*;

    /// The exact arena bytes of the subtree at `root` at the element sizes of
    /// filament-canonical v0.3.3: source-selected range, item, and member widths,
    /// a 1-byte tag per value, and decoded text.
    fn arena_bytes(root: filament_canonical::NodeRef<'_>, source_len: usize) -> u64 {
        let (mut slots, mut items, mut members, mut text) = (0u64, 0u64, 0u64, 0u64);
        let (range_bytes, item_bytes, member_bytes) = if u32::try_from(source_len).is_ok() {
            (8_u64, 4_u64, 12_u64)
        } else if u64::try_from(source_len).is_ok_and(|value| value < (1_u64 << 40)) {
            (10_u64, 5_u64, 15_u64)
        } else {
            (
                2 * std::mem::size_of::<usize>() as u64,
                std::mem::size_of::<usize>() as u64,
                3 * std::mem::size_of::<usize>() as u64,
            )
        };
        let slot_bytes = range_bytes + std::mem::size_of::<u8>() as u64;
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            slots += 1;
            match node.node() {
                filament_canonical::Node::Array(children) => {
                    for child in children {
                        items += 1;
                        stack.push(child);
                    }
                }
                filament_canonical::Node::Object(children) => {
                    for (name, child) in children {
                        members += 1;
                        text += name.len() as u64;
                        stack.push(child);
                    }
                }
                filament_canonical::Node::String(value) => text += value.len() as u64,
                filament_canonical::Node::Number(number) => text += number.text().len() as u64,
                _ => {}
            }
        }
        slots * slot_bytes + items * item_bytes + members * member_bytes + text
    }

    /// Prints the package document's retained bytes, its exact arena size,
    /// and the exact arena size of the node bodies the admitted package keeps
    /// handles to.
    #[test]
    #[ignore = "IR-1584 measurement lane; run explicitly"]
    fn document_arena_sizes() {
        for length in [2_000, 8_000] {
            let (bytes, _) = v2_reference_chain(length);
            let document = filament_canonical::read(&bytes, u64::MAX).expect("read");
            let input = bytes.len() as u64;
            let retained = document.retained_bytes() as u64;
            let exact = arena_bytes(document.root(), bytes.len());
            let bodies: u64 = document
                .root()
                .get("semantic_graph")
                .and_then(|graph| graph.get("nodes"))
                .map(|nodes| match nodes.node() {
                    filament_canonical::Node::Array(items) => items
                        .filter_map(|node| node.get("body"))
                        .map(|node| arena_bytes(node, bytes.len()))
                        .sum(),
                    _ => 0,
                })
                .unwrap_or(0);
            eprintln!(
                "chain={length} input={input} retained_bytes={:.2}x exact_arena={:.2}x body_arena={:.2}x",
                ratio(retained, input),
                ratio(exact, input),
                ratio(bodies, input),
            );
        }
    }
}

/// The bytes this thread requests while `read` runs; nested scopes restore
/// the enclosing count.
fn measure_fspec_read_requests(read: impl FnOnce()) -> u64 {
    let outer = OWN_REQUESTS.replace(Some(0));
    read();
    let requested = OWN_REQUESTS.replace(outer).unwrap_or(0);
    if let Some(total) = outer {
        OWN_REQUESTS.set(Some(total.saturating_add(requested)));
    }
    requested
}

/// Runs `operation` without counting this thread's requests.
fn without_fspec_instrumentation<T>(operation: impl FnOnce() -> T) -> T {
    let outer = OWN_REQUESTS.replace(None);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(operation));
    OWN_REQUESTS.set(outer);
    match result {
        Ok(value) => value,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}
