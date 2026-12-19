---
id: FR-358
title: "Compose native selected-identity joins within one work and storage budget"
type: FR
relationships:
  - target: ix://agent-ix/filament-contract-ir/StR-001
    type: traces_to
  - target: ix://agent-ix/filament-contract-ir/FR-038
    type: depends_on
  - target: ix://agent-ix/filament-contract-ir/FR-352
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-357
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-019
    type: references
  - target: ix://agent-ix/filament-exact/FR-419
    type: references
---
# FR-358: Compose native selected-identity joins within one work and storage budget

## Description

When a consumer assembles selected Exact identity witnesses from one admitted
checked package, Contract IR SHALL expose one caller-owned, finite work and
storage budget that composes across stage-row acquisition and all five native
source joins. The budgeted path owns no FSL identity judgment: the admitted
structural joins and the producer-supplied opaque identities remain governed by
[FR-352](./FR-352-project-admitted-exact-value-types.md). This requirement is
the native-join prerequisite for [FR-357](./FR-357-project-selected-generated-type-closure.md).

## Inputs

An admitted `CheckedPackageV2`; its selected declaration and field stage rows;
source union, record, tuple, enum and collection rows; and a mutable budget
created with finite `u64` work and storage limits. The caller passes the **same**
budget to `SelectedExactIdentities::from_stage_rows` and each
`with_source_*_rows` join. Each join consumes its input rows once. The caller
owns row construction before entry; the IR budget covers the work and logical
storage IR takes ownership of or allocates during the call.

## Outputs

Each successful operation returns one complete `SelectedExactIdentities` value
and records its work and storage delta in the budget. The budget exposes
cumulative consumed work and storage plus the most recent successful
operation's delta. A refusal returns the existing typed native cause and first
structural locus when its diagnostic storage is affordable, no partially
authoritative selected-identity value, and the budget's first unpaid charge
when a limit denies work or storage. If diagnostic storage is unaffordable,
the refusal retains the exhausted kind, attempted charge and consumed work
in a fixed-size form without an owned structural locus. The budget
itself has fixed-size counters and charge metadata; it retains no per-charge
log or caller row.

Before a native read, a driver MAY call `NativeJoinBudget::resume` and then
`accounted_charge(kind, amount, locus)` to admit selection, adapter work and
logical storage before performing that work or allocation. These public calls
use the same finite counters as the subsequent native read. `resume` clears
the previous operation's delta and denial metadata but leaves admitted charges
and original limits unchanged. A denied external charge records the first
unpaid kind, full attempted amount and caller-supplied non-owning locus without
incrementing consumption. Later external charges in that phase return the
first refusal without performing work. No public method restores spent allowance.

`NativeJoinLocusSource` SHALL include the unindexed native source
`MonitorAuthority` for Contract IR's own authority-row inspections made before
the selected occurrence is resolved, `AdapterRow(usize)` for a producer
row being converted into an IR-owned row by an external adapter,
`AuthorityRow` for an external preparer's charges while building the
same-emission authority row of
[FR-361](./FR-361-bind-monitor-authority-and-runtime-layout-context.md),
`PreparationOutput(usize)` for an owned output item an external preparer
allocates after a native read, and `PreparationSelection(usize)` for an
external preparer's selection comparison, indexed by its position in that
preparer's comparison order. The index is the position in the adapter's
input or the preparer's output sequence, and the locus `form` names the row
channel or output kind. The external variants let every external charge in
one preparation report a non-owning first-unpaid locus without allocating;
they do not change any native read's own loci.

`NativeJoinLocusSource` SHALL also include `PackageRead(PackageReadStage,
usize)` for a charge of the strict V2 checked-package read of
[FR-038](./FR-038-consume-checked-package-v2.md). `PackageReadStage` is a
closed, `Copy` enum of the read's stages in their order: `Envelope`,
`Canonical`, `WireDecode`, `WireChecks`, `NodeIndex`, `Lock`, `ModelDocument`,
`Graph`, `SourceMap`, `Equivalence`, `Extension`, `Capabilities`,
`Diagnostics`, `OperationEffects`, `CheckedTermData` and `Retained`. The index
and `form` of each stage are those FR-038's stage table names.

The budget SHALL expose its original configured work and storage limits through
`work_limit` and `storage_limit`; successful charges, denied charges and later
operations SHALL NOT change these values. A native resource refusal carried by
`ExactTypeProjectionError` SHALL expose `configured_bound` as the original
limit for its denied resource, including zero. This bound SHALL remain present
when diagnostic storage is unavailable and the refusal has no owned locus.
If allocating a work refusal's diagnostic also exceeds storage, the compact
refusal SHALL retain the original work denial and work limit. Non-resource
refusals SHALL carry no configured bound.

## Behavior

`NativeJoinBudget` SHALL be the sole public budget for this acquisition path.
The public stage-row constructor and the union, record, tuple, enum and
collection row joins SHALL require `&mut NativeJoinBudget`.
No join SHALL create a local fresh work or storage allowance. An operation starts with the
budget's current cumulative counters. On full success it records the exact
delta from that starting point; on refusal its success delta is absent. The
counters are monotone across calls, including a refused call. They count each
admitted charge, with no refund for temporary storage later released. A denied
charge does not increment either counter; it records its kind and attempted
amount at the first unpaid native step. Checked arithmetic exhaustion is a
denial, not a wrapped counter. A caller may inspect cumulative consumption
after success or refusal and may reuse the remaining allowance.

A **work unit** is one bounded native inspection or validation step over an
admitted node, source, row, member, identity or candidate entry. A scan over
caller-controlled text or a sequence charges each examined byte or element
before advancing. Charge order follows the admitted and input row order used
by the join; an unrelated graph node is not visited solely to consume budget.
The budgeted stage-row constructor charges declaration and field rows,
identity uniqueness checks and inserts. Each source join charges its row,
selected-source checks, member or case validations and duplicate/identity
checks. Successful work is never discarded between operations.

A **storage unit** is a logical ownership unit, not an allocator byte count
(the strict package read charges its heap bytes to the separate read-storage
counter below, never to this one):
one unit for each newly owned container, retained row, key, handle, element or
map/set entry, plus one unit per byte of newly copied owned text or binary
payload. An opaque fixed-size identity counts as one handle; an owned dynamic
payload counts its contained elements and bytes. Moving a caller-owned row
into the IR selection charges its retained logical footprint. Cloning a prior
map or row charges that footprint again; merely borrowing it charges no
storage. A shared `Arc` handle costs one handle unit, and `Arc::make_mut`
charges the cloned map, its entries and any deep-copied payload before the
copy begins. Temporary uniqueness sets, buffers and owner maps use the same
rule. The charged total is deliberately conservative and deterministic for
the same admitted package and ordered rows; it does not claim exact heap
capacity or allocator overhead. IR SHALL compute and admit the required
storage charge before every corresponding reserve, clone or insertion. A
storage refusal cannot expose a partly extended selection.

**Read storage.** `NativeJoinBudget` SHALL hold a second storage counter,
**read storage**, with its own configured limit, used only by the strict V2
checked-package read of FR-038. Its unit is one byte of heap requested from
the allocator. The logical storage counter above, its unit and every existing
charge to it are unchanged; the strict read charges nothing to it, and no
other operation charges read storage. Each counter therefore has one unit and
its limit keeps one meaning.

- `NativeJoinBudget::new(work_limit, storage_limit)` creates a budget whose
  read-storage limit is zero, so a strict read with no read-storage allowance
  refuses at its first allocation rather than reading unbounded.
- `with_read_storage_limit(self, bytes) -> Self` sets that limit at
  construction; `read_storage_limit()` returns it unchanged by any charge or
  operation.
- `read_storage_consumed()` returns cumulative admitted read storage, and
  `last_success_read_storage_delta()` the most recent successful operation's
  read-storage delta, absent after a refused or exhausted operation.
- `NativeJoinBudget::unlimited()` creates a budget whose work, logical storage
  and read-storage allowances are unlimited: it admits every charge, and its
  counters saturate at `u64::MAX` instead of denying, so an operation on it is
  never refused for a budget charge.
- A read-storage denial is reported by `first_unpaid_read_storage() ->
  Option<u128>`, the full attempted amount, with its locus in
  `first_unpaid_locus()`; it increments no counter. `first_unpaid()` reports
  only work and logical storage denials and is `None` after a read-storage
  denial. `NativeJoinChargeKind`, `NativeJoinCharge`, `NativeJoinDeniedCharge`
  and the existing getters keep their variants, fields and meanings, so no
  existing match on them changes.

Each allocation request, and each reallocation request, made by the strict
read charges read storage with the full size in bytes of the block requested
(for a reallocation, its full new size, not the growth), before the request is
made. The read's read-storage delta is therefore the total number of bytes it
requested from the allocator, counted at each request, not its peak or
retained heap. The allocation classes are:

- a `Vec`, boxed slice or `String` that grows: element size times the new
  capacity, the read reserving exactly the capacity it computed
  (`try_reserve_exact` or `with_capacity`);
- a `Box<T>` or `Box<str>`: the size of `T` or the string's byte length;
- an `Arc<T>`, `Arc<[T]>` or `Arc<str>`: the size of the shared allocation,
  its two reference counts followed by the value, padded to the value's
  alignment; cloning an `Arc` charges nothing;
- the shared reader's arena and scratch lists and the shared writer's work
  lists, the filament-walk walker's work stacks, and the limbs of filament-exact
  integers the read parses or reduces: the bytes each library's caller
  reservation asks, which is the full size of each block it requests;
- decoded or copied text: its byte length, inside its containing class.

A zero-size allocation requests nothing and charges nothing; a borrowed
inspection charges nothing. The rule is cumulative with no refund: memory
released during the read, including scratch lists, temporary tables, a parsed
document that is not retained and a partly built diagnostic, keeps its charge.
The read's work counter keeps FR-038's validation-visit units.

IR SHALL supply the budget, as a reservation charging read storage at the
active `PackageRead` locus, to `filament_canonical`'s reader and writer, to the
filament-walk walker and to the filament-exact parse and reduction entries the read
uses. A denied reservation records the first unpaid read-storage charge with
the bytes asked and that locus; the library then makes no request for it and
returns no document, output, walk or number.

When a native stage-row or source-join budget charge is denied, IR SHALL attempt to charge
the complete owned diagnostic before constructing it. Its logical-storage
floor is the footprint of the requested node, the footprint of the first
native locus, one form container and its bytes, and one error envelope unit.
When the floor is affordable, the refusal carries that first locus and the
admitted diagnostic charge remains in cumulative storage. When it is not
affordable, IR SHALL return a fixed-size exhausted refusal without allocating
an owned node, form or envelope. The first unpaid charge remains the original
work or storage denial, including when diagnostic storage is also denied.

The reached closure of the model tuple and model union join (FSpec FR-830)
walks admitted package nodes, not sidecar rows. Its work charges are
`model_union_closure_node` for each closure node entered and
`model_union_closure_edge` for each closure edge examined; its storage charges
are `model_union_closure` for the start node and for each node entered, and
member-type resolution made while a variant case or tuple position is read is
charged under `model_union_closure_type`. FSpec FR-830 states that the denial's
compact locus "names the channel, the sidecar row index and the form of the
charge", and that "which native locus source carries it is the budget owner's
choice and is not preselected here". A closure charge has no sidecar row to
name. As the budget owner, this requirement therefore chooses, for every
closure charge above, that IR SHALL locate it at `NativeJoinLocusSource::GraphNode`
of the admitted package node being expanded or whose edge is being examined,
because that node is the true coordinate of the work. This is a decision of this
budget, not a rule stated by FSpec FR-830. Common-pass and row-join charges keep
their sidecar-row loci, and the closure's charge amounts, order and atomic
refusal are unchanged.

The budgeted path SHALL retain FR-352's structural, selected-document,
producer-order and opaque-identity comparisons. At sufficient limits its
selected values and typed non-budget refusals SHALL equal the corresponding
unbounded native decisions, including on an admitted package clone. Existing
in-repository callers SHALL pass a caller-owned budget; no compatibility
wrapper, fallback limit or second budgeted algorithm is introduced. Downstream
FSL callers must adapt before updating their IR dependency.

The owned diagnostic payloads of clock admission and Exact projection are governed by
[FR-359](./FR-359-bound-native-projection-refusals.md). This FR defines the
shared accounting rules and governs native stage-row and source-join budget
denials; it does not claim that other diagnostic payloads are precharged.

The admitted equality read SHALL accept the caller's same mutable
`NativeJoinBudget` and charge inspected equality decisions, selected identity
rows, copied row material, FSV materialization work, and owned typed refusals
against its cumulative work and logical storage. An equality work or storage
denial SHALL retain the first unpaid kind and amount in the budget. The read
SHALL precharge the full owned diagnostic before allocation. A nonzero budget
that cannot hold FSV's full cause SHALL retain its fixed-size typed code and
first FSV locus without owning that cause; at zero available storage it SHALL
return a fixed-size typed refusal with no owned node or form.
Successful reads record their work and storage delta. No local equality work
limit or compatibility entry point is permitted.

### Live storage and stage limits

The shared resource context SHALL contain the caller's Exact `Bounds` and
`StorageBudget`, with independent finite structural visit counters only where
the stage owns a discrete visit limit. A reader, a type projection, and native
joins SHALL borrow the same owner storage allowance. Check semantic value and
raw size limits separately from storage. Cancellation is a direct typed stop.
Temporary allocation leases SHALL release on drop and rollback on failure.
Retained package, index, witness, row and diagnostic data SHALL retain the
lease for its backing allocation with shared ownership until the last owner
drops. Reserve before allocating, growing, copying, or publishing. Transfer
the lease to the retained owner without a second reservation. A denied
reservation or physical allocation failure SHALL publish no partial result.
Caller-visible interruption metadata SHALL preserve the typed stop including
configured limits and distinguish workspace denial from allocation failure.

These live storage rules replace cumulative storage charge counters, kernel
work counters, event replay and funding hooks. Independent discrete stage
inspection and closure-edge limits, ordered structural checks and the native
first-failure loci remain in force.


## Acceptance Criteria

| ID | Criteria | Verification |
| --- | --- | --- |
| FR-358-AC-1 | A public `NativeJoinBudget` with finite work and storage limits is passed by mutable reference to stage-row acquisition and each union, record, tuple, enum and collection join. Two individually affordable operations whose combined work or storage exceeds one limit stop at the first unpaid step of the second operation; no operation silently resets either counter. The public item list and call graph contain one mandatory budgeted acquisition path and no compatibility wrapper or parallel one-shot join entry. | Test, Inspection |
| FR-358-AC-2 | For each of stage-row, union, record, tuple, enum and collection acquisition, a real admitted fixture at both exact work and exact storage limits yields the complete same selected value as an ample allowance. One unit below either measured requirement refuses with the typed exhausted kind and attempted charge, without a partially authoritative result. When the diagnostic floor is affordable, the refusal carries the first native locus; otherwise it carries no owned locus or form and preserves the budget's first unpaid charge. | Test |
| FR-358-AC-3 | Every IR-owned row, key, handle, container and map/set entry retained or cloned by the budgeted path, and each byte of copied dynamic payload, is charged by the defined logical-storage rule before the corresponding reserve, clone or insert. On a budget denial the complete owned diagnostic floor is charged before any owned diagnostic allocation; at zero storage the refusal allocates no owned diagnostic. The tests make a prior nonempty map require an `Arc::make_mut` copy and show that a limit one below that copy's charge refuses before the new row appears. A borrowed inspection incurs no storage charge. | Test, Inspection |
| FR-358-AC-4 | Cumulative counters equal the sum of admitted charges across a successful stage acquisition and all five joins, while each success delta equals that operation's charge. A refusal clears the current success delta, leaves earlier admitted consumption visible, and records the first unpaid kind and amount without incrementing the denied charge; overflow cannot wrap either counter. Repeating the ordered inputs and limits, including against an admitted package clone, gives equal counters, values or first stops. | Test |
| FR-358-AC-5 | Each budgeted join preserves FR-352's selected-document, structural node, declaration/member identity, producer order and duplicate checks at sufficient allowance. Missing, foreign, conflicting, stale, wrong-form and incomplete rows retain their existing typed native causes and first loci, without a partial selected value. No caller-created opaque identity becomes authoritative through the budget API. | Test, Inspection |
| FR-358-AC-6 | The exported API is cycle-free and has no FSL or runtime dependency. In-repository callers use the mandatory budget parameter; the IR implementation introduces no compatibility path, pin, copied artifact or diagnostic-payload claim belonging to IR-1359. | Test, Inspection |
| FR-358-AC-7 | The admitted equality read requires the same caller-owned `NativeJoinBudget` and charges selected decisions, owned identities, row material, FSV work and typed refusal storage before the corresponding inspection or allocation. A complete admitted decision at exact work and storage allowances equals the ample value; one unit below either allowance refuses with the exhausted kind and first unpaid amount. Two individually affordable equality reads composed on a shared budget refuse at the first unpaid step of the second, retain cumulative consumption and clear the success delta. A nonzero allowance below a variable-size FSV cause's full diagnostic charge returns a compact typed code and original locus without the owned cause; its exact full charge retains the original cause. At zero storage a refusal owns no node, form or materialization payload. | Test, Inspection |
| FR-358-AC-8 | The public work and storage getters return the caller's original, distinct configured limits before acquisition, after successful stage and type projection operations, and after a later shared-budget denial; neither getter reports the remaining allowance. Each full or compact `ExactTypeProjectionError` resource refusal carries the original bound of its denied resource, including zero and the first work denial when diagnostic storage is also denied. A non-resource refusal has no configured bound. | Test |
| FR-358-AC-9 | Two external call sites use public `resume` and `accounted_charge` on one `NativeJoinBudget` before passing it to a native stage and projection read. Exact combined work and storage limits succeed; one below refuses with typed first unpaid charge, original bound and first locus. An external zero-storage denial occurs before allocation and does not consume storage. Resuming preserves all spent counters and configured limits; the budget offers no public counter reset or clone. | Test, Inspection |
| FR-358-AC-10 | An external adapter charging row `i` of a channel with `NativeJoinLocusSource::AdapterRow(i)`, a charge with `AuthorityRow`, a preparer charging output item `k` with `PreparationOutput(k)`, and a preparer charging comparison `k` with `PreparationSelection(k)` each admit at an allowance exactly equal to the cumulative consumption including that charge, and, one unit below, leave exactly that source, form, kind and attempted amount as the first unpaid locus without allocating; admitted charges with these sources are cumulative with the following native read. | Test |
| FR-358-AC-11 | `NativeJoinLocusSource::PackageRead(stage, index)` exists for every `PackageReadStage` of FR-038 in its stage order, is `Copy` and owns no node, key or string. A strict V2 read denied in each stage leaves `first_unpaid_locus` naming exactly that stage, the index FR-038 names and its static `form`, with no allocation made for the locus. The existing variants and their loci are unchanged. | Test, Inspection (TC-472) |
| FR-358-AC-12 | At a `PackageRead` locus, the read-storage charge of each allocation class — exact-capacity `Vec`, boxed slice and `String` growth charged at the full new capacity, `Box<T>`, `Box<str>`, `Arc<T>`, `Arc<[T]>` and `Arc<str>` allocation, and shared reader, writer, filament-walk and filament-exact reservations — equals the size a counting global allocator observes for that allocation or reallocation request (a reallocation counted at its new size); a zero-size allocation and an `Arc` clone charge nothing and are observed as nothing. Released memory keeps its charge: a read whose scratch and temporary tables are dropped before it returns has a read-storage delta that is at least the total bytes it requested less 4096 bytes (FR-038-AC-511), not its retained bytes. | Test (TC-472) |
| FR-358-AC-13 | The strict read passes the caller budget to `filament_canonical`'s reader and writer, the filament-walk walker and the filament-exact entries it uses as their reservation; a reservation one byte past the remaining read storage is denied with `first_unpaid_read_storage` equal to the bytes asked at the active `PackageRead` locus, the library makes no request for it and returns no partial result. A strict read charges zero logical storage, and a native join after it on the same budget has the same exact and one-below logical storage limits as on a fresh budget, while their work charges sum in the one work counter. | Test (TC-472) |
| FR-358-AC-14 | `NativeJoinBudget::new(work, storage)` has a zero read-storage limit; `with_read_storage_limit(bytes)` sets it; `read_storage_limit()` returns it unchanged after admitted charges, a denial and later operations. `read_storage_consumed()` and `last_success_read_storage_delta()` report the read-storage counter alone; `consumed()`, `last_success_delta()`, `work_limit()` and `storage_limit()` keep their meanings and are unchanged by read-storage charges. A read-storage denial reports its attempted amount through `first_unpaid_read_storage` and its locus through `first_unpaid_locus`, leaves `first_unpaid` `None`, and increments no counter; checked arithmetic exhaustion is a denial. `NativeJoinBudget::unlimited()` admits charges whose sum exceeds `u64::MAX` on every counter, saturating, and never records a denial. `NativeJoinChargeKind`, `NativeJoinCharge` and `NativeJoinDeniedCharge` gain no variant or field. | Test (TC-472) |
| FR-358-AC-15 | The model tuple and model union row join charges one shared `NativeJoinBudget` in the order: handle index over every supplied and retained handle of both channels, the common pass over every row, the reached closure edges, then the row join with retention for in-scope rows. A denied charge consumes nothing. | Test |
| FR-358-AC-16 | The measured exact cumulative work and storage of the join succeed with the same result as an ample allowance, and one unit below either resource refuses with the typed exhausted kind. | Test |
| FR-358-AC-17 | The reached closure charges one work unit of form `model_union_closure_edge` per typed member edge it examines, across every form of the closure: each variant case payload, each tuple position, and each record or object field that has a typed member (scalar leaves included; a nullary case and a `Clock` member have none); each closure node is expanded once and each edge examined once, so a cycle terminates. A budget one unit below the measured edges refuses with the typed exhausted kind at the `NativeJoinLocusSource::GraphNode` locus of the admitted package node whose edge is being examined, form `model_union_closure_edge`, never at the package; each edge charge is located at its own origin node, and the first row-join charge after the edges is located at the `ModelTupleRow` or `ModelUnionRow` locus of the row being joined. | Test |
| FR-358-AC-18 | A refused join publishes nothing and the receiver is unchanged; consumption already charged stays charged, a later begin does not clear it, and a zero budget refuses before any row is retained. | Test |
| FR-358-AC-19 | An exhausted common-pass or row-join charge reports the attempted amount and a locus naming the channel, the original sidecar index and the form, so that the first unpaid charge is identifiable in both channels; a closure-edge charge walks package nodes, not sidecar rows, and is located as FR-358-AC-17 states. | Test |
| FR-358-AC-20 | The structural node allocated for a payload form is charged before it is made, so a budget refused at that charge allocates nothing. | Test |
| FR-358-AC-21 | In [FR-419](ix://agent-ix/filament-exact/FR-419)'s terms, `CheckedTraversalCharge::Work` is Work, `Storage` is Retain and `AllocationReservation` is Capacity; `NativeJoinChargeKind::Work` and `Storage` are the counters that Work and Retain events charge, and a Capacity event charges neither; the strict reader's read-storage limit is the allocation bytes of its Capacity requests. The recorded events of a real traversal owner, with every event permitted, denied one at a time, and under limits measured from that run, behave as FR-419-AC-1 and FR-419-AC-2 state, and `NativeJoinCharge` and `NativeJoinChargeKind` are unchanged (FR-358-AC-14). | Test |
| FR-358-AC-22 | The events of a real traversal owner, classified as FR-358-AC-21 maps them and interleaved with the allocations the allocator observes (one marker per allocation, including any before the first event), pass the allocation-after-Capacity and Retain-before-Capacity checks of FR-419-AC-3; an owner that allocates before its Capacity event, allocates twice for one Capacity event, or admits a Retain while a Capacity is pending fails them. Write markers are not observable on these traces, so FR-419-AC-3's write-order part is outside this criterion. | Test |

## Dependencies

- [FR-038](./FR-038-consume-checked-package-v2.md) owns admission, selected
  source identity and typed first structural refusals, and the stages and
  outcomes of the budget-charged strict read. This FR owns that read's
  accounting unit, retention rule and loci.
- `agent-ix/quire-canonical` owns the shared strict reader and the canonical
  writer and their caller `Reservation` entries (filament-canonical PR #17 for
  the writer and PR #18 for the reader), which charge the full size of each
  block requested.
- `agent-ix/filament-walk` owns the walker whose caller-reservation entry the
  read's term walks use, and `agent-ix/filament-exact` owns the charged integer
  and rational parse and reduction entries the read's numeric checks use;
  FR-038's "Owner prerequisites" states each entry point.
- [FR-352](./FR-352-project-admitted-exact-value-types.md) owns the native
  identity joins and Exact projection semantics. This FR owns their shared
  work and storage accounting.
- [FR-357](./FR-357-project-selected-generated-type-closure.md) consumes the
  budgeted joins for a future complete selected monitor closure.
- [FR-359](./FR-359-bound-native-projection-refusals.md) applies this budget
  to bounded clock and Exact projection reads and their diagnostic payloads.
