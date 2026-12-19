---
id: TC-473
title: "Reached map rows under the shared bounded context"
type: TC
relationships:
  - target: ix://agent-ix/filament-contract-ir/FR-357
    type: verifies
  - target: ix://agent-ix/filament-contract-ir/FR-358
    type: verifies
---
# TC-473: Reached map rows under the shared bounded context

## Description

Verify that reached map rows expose and retain the admitted key and value
structural nodes and complete producer Exact map value, and run selection,
row materialization and nested projection under one caller-owned context.

## Test Procedure

Strictly admit a fixture with a selected monitor root whose reached types
include a map with an admitted Text key and record value. Supply its complete producer
collection row with distinct structural, base, key and value node handles and
its Exact map type. Put an unrelated unreached map row before that row in the
original collection channel. Join the map through the public source-collection
row acquisition and Exact projection path, then exercise the selected monitor
closure with the corresponding real rows. Compare every retained node handle,
full Exact map value, key-then-value edge order, reached record members and
selected map-row census with independently stated expectations. Exercise the
existing sequence, set, bag and ordered-set controls with no key node.

Repeat with the reached key absent, foreign or replaced by its value node,
and with a key supplied on a non-map collection. Assert the existing closure
`CollectionKey` code and the collection node, with no partial closure. Supply
a scalar Exact value through the collection row channel and assert the
existing `MismatchedIdentityWitness` refusal instead of a successful map.
Do not treat a general scalar Exact projection as a collection-row request.

Run the valid ordered selection, row acquisition and projection on one shared
context and record its successful value, visits and peak live storage.
Reproduce that value at the measured exact combined bounds. Repeat with each
bound one lower, with an earlier admitted prefix of visits before the failed
map step. Independently identify the expected original row index and key or
value structural node; do not derive the expected locus from the refusal
being asserted. Observe that row selection uses its original `ReachedRow`
index and that a still-live adapter allocation on the same owner keeps its
supplied native locus and reduces the following native read's available
storage until it drops. With all fixture inputs constructed before measurement,
count allocations during a zero-storage denial.

## Expected Results

The valid row and closure retain the exact complete map value and its separate
key/value structural nodes in admitted order. Only the reached map row enters
the result, while existing non-map collection values are unchanged. Invalid
key joins and the non-collection/non-map row retain their specified typed
refusals without a partial result.

Exact shared bounds succeed. A one-under storage bound returns the typed
storage stop with its original class and bound, and a one-under visit limit
reports the visit denial at the independently expected row/key/value locus;
either publishes no partial result and releases its temporaries. No fresh
context hides the denial. Zero-storage denial
allocates nothing, including owned diagnostic material, and returns the
existing compact typed refusal. The later reached row retains its original
channel index rather than a compacted selected-row index.

## Package map key type and bound

Replay every `package_map_types` case of the owner's `map-type-vectors.json`
through the selected-document reader and compare each admitted case's
rendered type, minimum and maximum, and each refused case's code, cause,
declaration and member with the published expectation. Project a map whose key
node is `Boolean` and assert the Exact map carries a `Boolean` key.
