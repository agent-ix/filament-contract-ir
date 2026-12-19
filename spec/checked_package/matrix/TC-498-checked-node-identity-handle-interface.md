---
id: TC-498
title: "Checked node identity handle interface"
type: TC
relationships:
  - target: ix://agent-ix/filament-contract-ir/FR-038
    type: verifies
---
# TC-498: Checked node identity handle interface

## Description

Verify the public handle lookup and handle-keyed map contract for admitted
checked packages without changing the checked-node wire identity.

## Test Procedure

Read a package containing at least two structurally distinct nodes. Through
`CheckedPackageV2::find_handle_using`, compare candidates using borrowed
`&CheckedNodeId` values and a caller-owned comparator that can interrupt. Resolve an existing
identity, an independently built equal identity, a distinct identity, and an
absent identity. Make the comparator interrupt before it inspects the row and
verify the typed interruption is returned immediately without a further comparison. Resolve the same
identities through a clone retaining the admission and through a separately
admitted equal package. Exhaust the checked numeric-range allocator and confirm
it refuses without wrapping or reusing a value. Put values in `NodeIdMap` using
handles and query them with equal, distinct, clone-retained and foreign-package
handles.

## Expected Results

Equal identities within one retained admission resolve to equal handles;
distinct identities and absent identities resolve distinctly (`Ok(None)` for
the absent identity). A visit or storage stop precedes comparison and propagates without
producing a handle. Package clones retaining the admission share a handle
domain. Numeric namespace exhaustion is a typed refusal and never wraps or
reuses a handle value. An independent admission has a disjoint domain, so its handle cannot retrieve
another package's map value. `NodeIdMap` operations use opaque handles
only. The serialized checked-node identity remains `{package,path,ordinal}`.
