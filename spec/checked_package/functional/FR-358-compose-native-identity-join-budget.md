---
id: FR-358
title: "Compose native selected-identity joins within bounded execution"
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
---
# FR-358: Compose native selected-identity joins within bounded execution

## Description

When a consumer assembles selected Exact identity witnesses from one admitted checked package, Contract IR SHALL use one caller-owned execution context for checked admitted-type row acquisition and all five native source joins. `SelectedSourceObjects::from_stage_rows` stays unmetered with its API unchanged ([FR-367](./FR-367-join-source-object-rows-and-field-reads.md)). The admitted structural joins and producer-supplied opaque identity semantics remain governed by [FR-352](./FR-352-project-admitted-exact-value-types.md).

## Inputs

An admitted `CheckedPackageV2`, selected declaration and field stage rows, source union, record, tuple, enum and collection rows, and a caller resource context containing Exact `Bounds` and `StorageBudget` together with the independent limits for discrete inspections owned by the IR stage. Each acquisition consumes its ordered input rows once. The context used for acquisition SHALL also be used by subsequent projections.

## Outputs

Each successful operation returns one complete selected value. A structural refusal retains its typed cause and first native locus. A semantic or physical execution stop is propagated as its original typed stop. No incomplete authoritative selection or runtime view is published. Diagnostic storage is subject to the same live ownership rules as the successful output.

## Behavior

The context SHALL expose the original caller value limits, cancellation handle and storage owner. All Exact entries consume these bounds and the same storage owner. Bounds are independent of the package raw size and stage-owned discrete visit limits. Calls SHALL poll cancellation even when no allocation is required. An admitted stage inspection increments only the stage's discrete counter. A denied visit does not increment that counter. A caller reusing the context retains previous admitted visits.

The owner SHALL reserve bytes before attempting an allocation, growth or deep copy, and SHALL hold a lease while the allocation is live. Temporary leases release on drop. Acquired rows, retained package and index storage, witnesses and owned diagnostic data SHALL carry the leases for their backing allocations. Shared handles reuse the backing owner's lease. A new backing allocation requires its own lease. Ownership moves transfer leases without a second reservation. A physical allocation failure releases the uncommitted reservation and preserves the original typed failure.

`NativeJoinLocusSource` provides fixed-size original-input locations for discrete stage refusals. `MonitorAuthority` locates authority inspections before a selected occurrence resolves. `AdapterRow(i)`, `AuthorityRow`, `PreparationOutput(i)` and `PreparationSelection(i)` identify the original adapter or preparer input or output position. `PackageRead(PackageReadStage, i)` locates the strict V2 stage and index specified in FR-038. These metadata types do not allocate or own node identities.

The reached model tuple and union closure visits each admitted closure node once and examines each typed member edge once. Each visit is counted at the graph node whose edge is examined. The common pass and row join retain original sidecar row locations. The handle index, common pass, reached closure and in-scope row retention occur in that order. The same selected document, identity and producer-order checks from FR-352 govern semantic refusals.

The admitted equality read SHALL pass the same Bounds and StorageBudget through its FSV materialization. A stop produced by Exact or FSV SHALL retain its original typed cause, including cancellation, value refusal and physical refusal. Owned diagnostic components and any optional original cause payload consume and retain storage under the same owner. Publication of a diagnostic is atomic.

## Acceptance Criteria

| ID | Criteria | Verification |
| --- | --- | --- |
| FR-358-AC-1 | The same caller Bounds and StorageBudget reach checked admitted-type row acquisition and each union, record, tuple, enum and collection join. Independent stage visit limits retain their counts across operations. A second operation competing with still-live storage from the first observes the same owner's remaining capacity. | Test, Inspection |
| FR-358-AC-2 | Representative successful stage, union, record, tuple, enum and collection joins return complete selected values. A value refusal, cancelled operation or denied storage reservation returns its original typed stop and publishes no partial selected value. Refusal location metadata does not require owned identity allocation. | Test, Inspection |
| FR-358-AC-3 | Every newly owned backing allocation used by a join is leased before growth or copy, including an Arc copy-on-write allocation. An Arc clone shares its existing lease. Borrowed inspection reserves no storage. Dropping the final owner releases retained storage. | Test, Inspection |
| FR-358-AC-4 | Across the same ordered joins, discrete stage inspections retain their admitted counts. Live storage is released when a temporary or retained allocation drops, including on refusal or rollback. Repeating the same ordered inputs with equivalent available bounds yields equal decisions. | Test, Inspection |
| FR-358-AC-5 | Each budgeted join preserves FR-352's selected-document, structural node, declaration/member identity, producer order and duplicate checks at sufficient bounds. Missing, foreign, conflicting, stale, wrong-form and incomplete rows retain their existing typed native causes and first loci, without a partial selected value. No caller-created opaque identity becomes authoritative through the budget API. | Test, Inspection |
| FR-358-AC-6 | The exported API is cycle-free and has no FSL or runtime dependency. In-repository callers use the mandatory budget parameter; the IR implementation introduces no compatibility path, pin, copied artifact or diagnostic-payload claim belonging to IR-1359. | Test, Inspection |
| FR-358-AC-7 | The admitted equality read uses the original caller Bounds and live StorageBudget through FSV materialization. A value, cancellation or physical stop propagates directly with no partial decision. Owned diagnostic payloads are reserved before construction and retain their leases until dropped. | Test, Inspection |
| FR-358-AC-8 | The caller value limits, cancellation handle and storage bound remain unchanged across calls. Resource stops retain their original typed configured bound and cause. Diagnostic allocation does not replace the original stop. | Test, Inspection |
| FR-358-AC-9 | An external adapter can share the caller Bounds and StorageBudget with a subsequent join. A still-live adapter allocation consumes the owner's available storage during the join. Dropping it restores that storage without resetting any stage visit count. | Test, Inspection |
| FR-358-AC-10 | An external adapter or preparer's discrete selection refusal retains the original input or output coordinate in AdapterRow, AuthorityRow, PreparationOutput or PreparationSelection. Resolving the coordinate requires no new owned diagnostic allocation. | Test, Inspection |
| FR-358-AC-11 | `NativeJoinLocusSource::PackageRead(stage, index)` exists for every `PackageReadStage` of FR-038 in its stage order, is `Copy` and owns no node, key or string. A strict V2 read whose visit is denied in each stage leaves `denial_locus()` naming exactly that stage, the index FR-038 names and its static `form`, with no allocation made for the locus. The existing variants and their loci are unchanged. | Test, Inspection (TC-472) |
| FR-358-AC-12 | Strict read vectors, strings, boxes, shared allocations, reader/writer buffers, structural indexes and Exact values reserve storage before growth. Scratch leases drop when their allocations are released. The admitted package retains backing leases, and its clones share those leases until the last owner drops. | Test, Inspection |
| FR-358-AC-13 | The reader and writer, walker and Exact entries use the caller's storage owner, and a denied allocation returns the original typed physical stop. A subsequent native join observes the retained package's live bytes and may reuse storage released by dropped reader scratch. | Test, Inspection |
| FR-358-AC-14 | The context exposes stable original limits and the caller StorageBudget. A denied reservation does not increase live storage. A successful reservation increments live storage while held; dropping it decrements the same owner's live storage. Arithmetic overflow returns a typed capacity stop. | Test, Inspection |
| FR-358-AC-15 | The model tuple and model union row join counts visits against one shared `NativeJoinBudget` in the order: handle index over every supplied and retained handle of both channels, the common pass over every row, the reached closure edges, then the row join with retention for in-scope rows. A denied visit is not counted, and `visits()` keeps the admitted count. | Test |
| FR-358-AC-16 | At sufficient value, storage and discrete stage limits, the join returns the same complete selected value. At a denied live allocation or discrete visit it stops at the original cause and publishes no partial selection. | Test, Inspection |
| FR-358-AC-17 | The reached closure counts one visit of form `model_union_closure_edge` per typed member edge it examines, across every form of the closure: each variant case payload, each tuple position, and each record or object field that has a typed member (scalar leaves included; a nullary case and a `Clock` member have none); each closure node is expanded once and each edge examined once, so a cycle terminates. A visit limit one below the measured edges refuses with `visit_denial()` set and `denial_locus()` at the `NativeJoinLocusSource::GraphNode` locus of the admitted package node whose edge is being examined, form `model_union_closure_edge`, never at the package; each edge visit is located at its own origin node, and the first row-join visit after the edges is located at the `ModelTupleRow` or `ModelUnionRow` locus of the row being joined. | Test |
| FR-358-AC-18 | A refused join publishes no result and leaves an earlier selected value unchanged. Temporary storage and unpublished allocations release on failure. Previously admitted discrete visits remain counted. | Test, Inspection |
| FR-358-AC-19 | A refused common-pass or row-join visit reports the attempted visits through `visit_denial()` and a `denial_locus()` naming the channel, the original sidecar index and the form, so that the first refused visit is identifiable in both channels; a closure-edge visit walks package nodes, not sidecar rows, and is located as FR-358-AC-17 states. | Test |
| FR-358-AC-20 | Before a payload form allocates a structural node, reserve its storage. A denied reservation makes no corresponding allocation and returns its typed physical stop. | Test, Inspection |
| FR-358-AC-21 | The caller value bounds and cancellation govern the Exact calls, separately from finite stage-owned discrete visits. A cancellation poll or value refusal returns the original typed stop with no partial result. | Test, Inspection |
| FR-358-AC-22 | Representative owners demonstrate storage release after successful scratch work and after failure, retention after successful publication, and release when the final shared owner drops. Shared output copies hold the same lease for the shared backing allocation. | Test, Inspection |

## Dependencies

- [FR-038](./FR-038-consume-checked-package-v2.md) owns checked-package admission, stage visit semantics, and first structural refusal locations.
- `filament-exact` owns Bounds, Stop, and the StorageBudget and lease types.
- [FR-352](./FR-352-project-admitted-exact-value-types.md) owns native identity join and Exact projection semantics.
- [FR-357](./FR-357-project-selected-generated-type-closure.md) consumes the selected types and joins for the monitor closure.
- [FR-359](./FR-359-bound-native-projection-refusals.md) specifies clock and Exact projection diagnostic ownership.
