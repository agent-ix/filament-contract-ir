---
id: TC-467
title: "Bounded native selected-identity joins"
type: TC
relationships:
  - target: ix://agent-ix/filament-contract-ir/FR-358
    type: verifies
  - target: ix://agent-ix/filament-contract-ir/FR-352
    type: verifies
---
# TC-467: Bounded native selected-identity joins

## Description

Exercise the mandatory caller-owned execution context (Exact `Bounds`, one live
`StorageBudget` and the stage's discrete visit limit) through admitted
selected-identity stage rows and all five source-row join families. Exercise
the admitted equality read with the same context and its existing
producer-selected application and fact rows.

## Test Procedure

Run the FR-358 tagged tests in the `it` integration binary with
`conformance-cli` enabled. For each family, obtain the successful value, the
visits admitted and the peak live storage from an ample context, then repeat the
same admitted value with the storage bound at the peak and one byte below, and
with the visit limit at the admitted count and one below. Join two collection
rows under one context, including a nonempty prior map copied through an `Arc`
copy-on-write, and repeat the ordered joins against a cloned admitted package.
Run the existing FR-352 semantic-refusal tests at ample limits and inspect the
public API and call sites for the mandatory signature, cycle boundary and
absence of a parallel context path.
Read an admitted Boolean equality at ample, exact storage, one-below storage,
exact and one-below visits, and with zero storage. Repeat two individually
affordable equality reads while the first result is still live against a
storage bound one byte below their combined peak; drop the first and repeat the
second.
Use an FSV materialization refusal whose owned cause has a variable size to
compare the full owned-cause storage boundary with a nonzero bound one byte
below it.

Read the original value limits, cancellation handle and storage bound before
and after successful stage acquisition and type projection, then fail the
second projection against their shared owner. Check the original stop on
storage refusals, a cancelled call and a value refusal, a refusal whose owned
diagnostic cannot fit the remaining storage, and that a semantic refusal has no
resource bound.

From public consumer code, hold an adapter allocation against the shared
`StorageBudget`, run the native stage and projection reads on the same context,
drop the adapter allocation and repeat. Exercise a selection refusal of an
external adapter or preparer at its `AdapterRow`, `AuthorityRow`,
`PreparationOutput` and `PreparationSelection` coordinate. Inspect the visit
denial and the non-owning locus.

## Expected Results

Every exact-limit call yields the same selected identity value. A storage
denial returns `Stop::Physical(WorkspaceLimit)`, an allocator failure returns
`Stop::Physical(Allocation)`, a cancelled call returns `Stop::Cancelled` and a
value refusal returns `Stop::ValueLimit`, each unchanged, with no selected
value; a denied discrete visit reports `visit_denial()` and `denial_locus()`
and publishes no value. Live storage returns to its pre-call level when the
operation fails, and an unreferenced result releases its lease on drop. Admitted
visits equal the sum of the two admitted operation counts; a denied visit is not
counted. The first selected value remains unchanged after a refusal, and a
cloned package gives the same result. Typed non-resource identity refusals
retain their existing causes and first loci. The crate exports one mandatory
`NativeJoinBudget` acquisition path and its locus metadata without an FSL or
runtime dependency.
The equality read returns the same opaque decision at both exact limits, and
its decision lease is released when the last handle drops. At the least
storage bound that holds a refusal's loci the original FSV cause and loci are
retained; one byte below it, or with cancellation observed while they are
copied, the read returns that original stop with no locus, witness or cause.

The `visit_limit()` getter and the configured bounds remain equal to the
caller's original values, independently of denial. A storage stop retains the
original configured class and bound; later diagnostic storage exhaustion
cannot substitute another bound. Zero is a present bound, while a non-resource
refusal has no configured bound. A still-live adapter allocation consumes
available storage of the shared owner and dropping it restores that storage
without resetting `visits()`. The context cannot be cloned or publicly reset.

## Complete-witness acquisition and rebinding

Run the `complete_identity_witness` integration tests through the public
default-feature model API. Use a strict reader-admitted mixed fixture with
selected declarations, an unread effective record field, private model-tuple
and source-unit inputs, and all five source families. Validate unchanged
contents and cloned admission; omit each channel; compare an independently
admitted package with colliding contents; and exercise the mandatory context at
measured exact storage and visit limits, one below each, and after earlier
acquisition. Every failure must leave the input unchanged and expose no rebound
value. The IR-owned rows establish native correspondence, not FSL producer
authority.

The external model test `complete_witness_public` runs without optional model
features. Its strict obligation-free fixture checks all mandatory entry points.
The mixed fixture additionally drops original producer preparation rows and
projects the retained tuple and source-unit identities through selected record
fields. Private stale-buffer controls begin with the strict reader-admitted
relationship fixture, not a manually assembled package.

Fixed-visit controls complement measured exact-limit tests: grow an admitted
unrelated non-unit graph under the same visit limit and assert the first denied
selected-model or declaration candidate, before any kind filter. Deny the owner
comparison for long source owners and model-unit originals at its visit before
its bytes are inspected. A missing model-unit declaration precedes an unread
effective field, and a primitive-node tuple row gives the same native typed
refusal in public acquisition and selected-type projection.
