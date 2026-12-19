---
id: TC-468
title: "Bounded native clock and type-projection refusals"
type: TC
relationships:
  - target: ix://agent-ix/filament-contract-ir/FR-359
    type: verifies
---
# TC-468: Bounded native clock and Exact-projection refusals

## Description

Verify that selected monitor clock reads and Exact type projection share one
caller-owned `Bounds` and live `StorageBudget`, including owned diagnostics and
nested Exact projection.
Inspect the selected runtime projection public signature; its full allocation
qualification is tracked separately under IR-1366.

## Test Procedure

For each qualified public read, run an admitted success and a semantic refusal
with an owned dynamic node path or form. Measure the peak live storage and
discrete visits under an ample caller-owned context, then repeat at the exact
storage bound and visit limit, one below each, and zero storage. Compose a read
after an earlier stage or source join under the same owner. Exercise a nested Exact refusal. Repeat
against an admitted package clone. Inspect allocation sites and public
signatures, including the staged runtime signature.

## Expected Results

Exact limits preserve complete success and semantic errors whose diagnostics
fit. A one-below storage bound returns `Stop::Physical(WorkspaceLimit)` before
the allocation, and a one-below visit limit reports the visit denial; neither
publishes a partial value. When an owned diagnostic cannot be reserved, the
original storage stop is returned without a partial diagnostic, and
cancellation observed while a diagnostic is copied returns the cancellation
stop. Zero storage allocates no diagnostic. Leases of temporaries release on
drop and the diagnostic's lease releases with its last clone; repeated inputs
agree. The public clock and Exact reads use the shared context without numeric
entry points.
