---
id: FR-359
title: "Bound clock and type-projection refusal payloads under the native join budget"
type: FR
relationships:
  - target: ix://agent-ix/filament-contract-ir/StR-001
    type: traces_to
  - target: ix://agent-ix/filament-contract-ir/FR-352
    type: depends_on
  - target: ix://agent-ix/filament-contract-ir/FR-354
    type: depends_on
  - target: ix://agent-ix/filament-contract-ir/FR-358
    type: depends_on
  - target: ix://agent-ix/filament-contract-ir/FR-019
    type: references
---
# FR-359: Bound clock and Exact-projection refusals under the native join budget

## Description

When a consumer reads a selected monitor clock or projects one Exact value type
from an admitted checked package, Contract IR SHALL count the read's discrete
inspections as visits against the caller's shared
[FR-358](./FR-358-compose-native-identity-join-budget.md) `NativeJoinBudget`
and SHALL reserve live storage for its owned result, scratch data and owned
refusal payload from the context's `StorageBudget` before the corresponding
allocation. Each read SHALL return a complete success or one typed refusal or
stop without a partial view.

## Inputs

An admitted `CheckedPackageV2`, the selected clause and occurrence for a clock
read or requested node and selected identities for an Exact projection, and
one mutable `NativeJoinBudget` that may already have admitted visits and live
leases from stage-row acquisition or source joins.

## Outputs

A successful read returns the same selected clock or Exact type under every
sufficient bound. A semantic refusal returns its existing stable category and
owns its diagnostic payload under a lease. A reached visit limit returns fixed-size
metadata identifying the attempted visits and the first refused locus without
allocating an owned node path, form or partial view. A storage bound denial
returns `Stop::Physical(WorkspaceLimit)`, an allocator failure
`Stop::Physical(Allocation)`, cancellation `Stop::Cancelled` and a value limit
`Stop::ValueLimit`, each unchanged.

## Behavior

The two reads SHALL require `&mut NativeJoinBudget` and use its visit counter,
`Bounds` and `StorageBudget`. Neither read SHALL create a fresh visit limit or
storage owner from a numeric limit or expose a numeric-limit overload. A denied
visit leaves the visit counter unchanged and previously admitted visits stay
counted.

Before cloning a `CheckedNodeId`, copying a dynamic form or path, creating an
owned diagnostic container, reserving a result container, or retaining an
owned result element, Contract IR SHALL reserve the corresponding live storage
under [FR-358](./FR-358-compose-native-identity-join-budget.md)'s lease rules.
Temporary leases release on drop; the returned value and any owned diagnostic
hold the leases of their backing allocations until their last handle drops. A
read that cannot reserve a diagnostic's storage SHALL return the original
typed stop and no partial diagnostic payload.

Semantic defects retain their stable category, first selected locus and
meaning. Visit and reservation order SHALL follow actual inspection and
ownership steps, including nested Exact projection. The implementation SHALL
not reserve a worst-case diagnostic that a successful read never uses.

Selected facts and type decisions remain governed by
[FR-352](./FR-352-project-admitted-exact-value-types.md). The clock read retains
its admitted clause, occurrence, binding and name checks. No FSL identity
judgment, source reparse, evaluator, compatibility entry point, copied
artifact or fixed fallback limit is introduced.

The public `project_selected_type_declarations` API takes the required
`&mut NativeJoinBudget`. Its unit-definition and model member helpers reserve
live storage under [FR-360](./FR-360-charge-runtime-type-projection-with-shared-budget.md).

## Acceptance Criteria

| ID | Criteria | Verification |
| --- | --- | --- |
| FR-359-AC-1 | Selected clock and Exact projection require the same caller-owned `&mut NativeJoinBudget` used by stage-row acquisition and source joins. A prior affordable operation can leave the visit limit or the owner's live storage one unit short of a read that succeeds under a fresh ample budget; the shared read then refuses at its first refused visit or returns the storage stop. The runtime projection public signature also requires this budget, with no numeric-limit overload. | Test, Inspection |
| FR-359-AC-2 | Each qualified read family returns its complete value under sufficient bounds. A denied discrete inspection retains its stage cause. Value, storage and cancellation stops propagate directly without partial output, and temporary leases release on failure. | Test |
| FR-359-AC-3 | A semantic refusal with an owned dynamic node path or form reserves diagnostic backing storage before allocation and retains its lease until drop. If a diagnostic cannot be constructed, return the original typed physical stop without partial diagnostic payload. A prior exact interruption retains its original cause. | Test, Inspection |
| FR-359-AC-4 | Nested Exact projection and conversion of its errors transfer the backing lease for retained payloads and release uncommitted allocations. Shared diagnostic handles reuse their lease. Repeated inputs with equivalent available bounds, including a package clone, return equal values or typed stops. | Test |
| FR-359-AC-5 | Existing selected clock and Exact success and non-budget refusal decisions remain unchanged at sufficient limits. Neither qualified read has an unleased owned result, scratch or refusal allocation, a second resource context, or a FSL or runtime dependency in the IR model. | Test, Inspection |

## Dependencies

- [FR-358](./FR-358-compose-native-identity-join-budget.md) defines the shared
  context, live storage leases and discrete stage visits.
- [FR-352](./FR-352-project-admitted-exact-value-types.md) owns Exact identity
  and type projection decisions.
- [FR-354](./FR-354-project-admitted-runtime-context.md) owns selected runtime
  declaration decisions and the staged API transition.
- [FR-019](../../model/functional/FR-019-rust-library-interface.md) indexes
  the public model API.
