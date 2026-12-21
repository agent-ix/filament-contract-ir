---
id: FR-360
title: "Bound runtime type projection through one caller context"
type: FR
relationships:
  - target: ix://agent-ix/filament-contract-ir/FR-358
    type: depends_on
  - target: ix://agent-ix/filament-contract-ir/FR-354
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-019
    type: references
---
# FR-360: Bound runtime type projection through one caller context

## Description

When a consumer reads selected runtime type declarations from an admitted checked package, Contract IR SHALL use the caller's original Bounds and live StorageBudget through the runtime type projection, monitor-closure reads, their nominal reads and the selected unit-definition read.

## Inputs

An admitted `CheckedPackageV2`, the selected declarations and any producer-supplied nominal rows required for the read, together with the caller's original Bounds, StorageBudget and applicable limits for discrete stage inspections.

## Outputs

A complete borrowed or owned runtime type view, a typed semantic refusal, or the original typed execution stop. The view preserves selected identity and authored member order.

## Behavior

The runtime type projection, monitor-closure, runtime-reachable nominal-read and selected unit-definition entry points SHALL propagate the resource context to each reachable helper. This includes selected DomainModel member type resolution, the reached model graph walk, tuple and variant members, object operation slots, enum stages and shape joins, and model unit and dimension reconstruction.

Every Exact call SHALL receive the caller Bounds and storage owner. The runtime read SHALL poll cancellation through its traversal. It SHALL enforce independently specified discrete stage inspection limits at their own stage. Every backing allocation, deep copy or growth SHALL reserve storage before allocation, and release a temporary lease when the corresponding allocation drops. A retained view or diagnostic SHALL hold the lease of its backing allocation. A shared reference to existing retained data SHALL reuse that owner.

A refusal SHALL preserve its typed cause. Non-owning structural locations can be expressed as `NativeJoinLocus` and `NativeJoinLocusSource`, defined by [FR-358](./FR-358-compose-native-identity-join-budget.md). A stop SHALL publish no partial runtime view. An owned diagnostic SHALL use the caller's storage owner.

## Acceptance Criteria

| ID | Criteria | Verification |
| --- | --- | --- |
| FR-360-AC-1 | Runtime projection, monitor-closure, runtime-reachable nominal and selected unit-definition entry points require the caller resource context. Every reachable Exact operation uses the same Bounds and StorageBudget. | Inspection, Test |
| FR-360-AC-2 | Representative runtime declarations, reached closure nodes and edges, nominal rows and selected unit edges preserve discrete stage visit limits. Temporary and retained allocations require a live lease before growth. Cancellation and a denied lease return the original stop before publication. | Test, Inspection |
| FR-360-AC-3 | A storage denial produces the original typed physical stop and no partial runtime view. Temporary leases release when dropped on the failed path. Any retained diagnostic carries its own storage lease. | Test |
| FR-360-AC-4 | With sufficient bounds, representative source and model runtime projections, nominal reads and selected unit reads return the same identities, authored order and semantic decisions. Equal inputs and equivalent available bounds yield equal decisions, including from a clone of the admitted package. | Test |
| FR-360-AC-5 | DomainModel element_type and slot_type helpers, temporary sets and vectors, copied member types and formatted unit strings use the same caller context. Borrowed data holds its existing owner. After a read failure the owner's live storage returns to its level before the call. After success the held view keeps only the storage it owns, and the owner's live storage returns to its level before the call when the last retained owner drops. | Test, Inspection |

## Dependencies

- [FR-358](./FR-358-compose-native-identity-join-budget.md) defines ownership, live storage and discrete stage visits.
- [FR-354](./FR-354-project-admitted-runtime-context.md) owns selected runtime type projection and admitted source facts.
- [FR-019](../../model/functional/FR-019-rust-library-interface.md) owns the library export inventory.
