---
id: TC-472
title: "Bounded strict V2 checked-package read under live storage"
type: TC
relationships:
  - target: ix://agent-ix/filament-contract-ir/FR-038
    type: verifies
  - target: ix://agent-ix/filament-contract-ir/FR-358
    type: verifies
---
# TC-472: Bounded strict V2 checked-package read under live storage

## Description

Verify that the one strict V2 read threads a caller-owned Exact `Bounds` and one
owner-scoped live `StorageBudget` through its strict, structural and nested
reads; that raw input bytes and node counts are checked during decode, before
growth; that every heap request reserves bytes before the allocation is made;
that scratch leases release on drop, rollback or failure; that the admitted
package and its refusal diagnostics retain their leases and release them when
the last clone drops; that storage denial, allocator failure, cancellation and
value limits return the typed `Stopped` outcome unchanged; that exceeding the
discrete validation-visit limit returns `Incomplete` with limit kind `Work`;
and that every sufficient context returns the same outcome as an ample one.

## Test Procedure

1. Corpus: every positive TC-048 fixture, the FSpec checked-package
   conformance packages this repository reads by reference, one refused input
   per refusal code, and the adverse shapes of FR-038-AC-511 generated in the
   test from the repository's public fixture builders. Select original tests
   and read-bearing fixture closures in memory from their trace attributes and
   compiled test listing. Interpose at their real public read boundaries;
   retain original builders and semantic oracles. Do not equate a handpicked
   registry or every row of a referenced JSON file with the complete corpus.
   Reject zero-test, omitted-test, ignored-test and unexplained-entry runs.
   Persisted per-test reports retain aggregate counts, mode and outcome only;
   do not serialize original-site records, test/callsite provenance or a
   source/FSpec revision id.
2. Read each input through `CheckedPackageV2::read_with_budget` under an ample
   `NativeJoinBudget` (visit limit, `Bounds` and `StorageBudget`), and through
   the unbudgeted `CheckedPackageV2::read` and `read_checked_package` at ample,
   exact and one-below `limits.work`, preserving each original driver's
   structural limits, inputs, evidence and semantic oracle. Record the outcome,
   the visits admitted and the live bytes of the owner after each read.
3. Raw input and node admission during decode. For the byte limit, the node
   limit, and the edge, occurrence and diagnostic caps, read at the exact limit
   and at one over. The exact limit admits; one over returns `Incomplete` with
   the matching limit kind and, except for bytes, the pointer of the value that
   crossed it. Assert the owner's live bytes at the over-limit stop are zero
   after the outcome drops and that no growth beyond the admitted prefix was
   requested: a byte-limit refusal makes no reservation, and a node-limit stop
   reserves nothing for the node it refuses.
4. Reserve before allocation. Read each input under a storage owner whose
   bound is the measured peak live bytes, and under bounds one byte below at
   each reserve site the read reaches (chosen from an owner-side recording of
   reservation sizes, not from the allocator). The peak bound admits and
   returns the ample outcome; every one-below bound returns
   `Stopped(Stop::Physical(WorkspaceLimit { class, bound, requested }))` with
   the configured class and bound and the denied request size, no admitted
   package, and no allocation made for the denied request. Repeat with an
   injected allocator failure at a reserved site: the outcome is
   `Stopped(Stop::Physical(Allocation { requested_bytes }))` and its reservation
   is released.
5. Release. After every outcome (admitted, refused, incomplete, catalog
   unavailable, stopped) and after every scratch phase, assert that the owner's
   live bytes equal the bytes held by the returned outcome, and that dropping
   the outcome returns the owner to zero. For an admitted package and a
   refusal, clone the outcome several times: live bytes do not increase,
   dropping all but one clone releases nothing, and dropping the last releases
   every lease. A read repeated on the same owner after the first outcome drops
   observes the same remaining capacity as the first.
6. Cancellation and value limits. Cancel at entry and at a poll inside each
   size-dependent loop the read reaches (decoding, name table, index
   preparation, validators): the outcome is `Stopped(Stop::Cancelled)`, never
   a refusal, `Incomplete` or admitted package. A value limit crossed while
   decoding a semantic operand or result returns `Stopped(Stop::ValueLimit)`
   when the value limit stop is reached before the structural check that would
   refuse it, and the order of simultaneous failures follows FR-038 "Bounded
   reader admission": entry cancellation, raw and structural size, semantic
   value, workspace reservation, physical allocation, then structural
   validation.
7. Discrete visits. Read each TC-048 fixture that states a visit requirement
   at that requirement, one below and zero. The exact visit limit admits; one
   below returns `Incomplete` with limit kind `Work`, the configured limit and
   the pointer of the value whose validation visit was refused. A denied visit
   is not counted, admitted visits remain counted on a reused context, and the
   unbudgeted entries return the same `Work` outcome. Read the worked
   singleton of FR-038 "Bounded strict read" through both public strict-read
   forms: zero visits denies the first visit at `/semantic_graph/nodes/0/node_id`,
   six admits, five denies the final visit at `/semantic_graph/nodes/0`.
   Prepare the general graph index over 200 ascending and 200 reverse-ordered
   distinct flat node keys with zero visits available and ample storage;
   require zero visits and independently check that its blocks were reserved
   before use. A package with consuming roots checks its separately measured
   visit requirement at zero, exact and one short; consuming-use admission
   shares the already prepared general index and one active-stamp table across
   its roots.
8. Composition. Two reads on one owner whose bounds are below their combined
   peak while each fits alone (the second observes the first's live bytes); a
   read followed by an FR-358 native join on the same owner; the same read
   twice and over an admitted package clone; dropping the first read's outcome
   restores the capacity the second needed.
9. Catalog-bound opaque-law retry. For an input whose strict read refuses on an
   unselected operation law and whose structural retry would admit, the verdict
   is the strict refusal. A `Stop` (cancellation, storage bound, allocation
   failure, value limit) in the strict read or in the retry propagates as
   `Stopped` and is never replaced by the classification result; a retry that
   refuses or reaches a discrete limit leaves the strict refusal as the verdict.
10. Read the strict-grammar inputs of FR-038-AC-509 (each byte-stream fault,
   the precedence pairs, the 300-level body) under ample and exact contexts.
11. Exercise `CheckedJson` (FR-038-AC-514): constructors, `node()`, equality,
   `Debug`, serde round trips of `CheckedTerm` and `CheckedDiagnosticV2`.
12. Enumerate the FSpec adverse corpus for vectors whose expected outcome
   depends on byte-stream fault order (FR-038-AC-509).
13. (Planned: no automated check yet.) Inspect the read path for the absence of
   `serde_json` parsing, `Value`, `RawValue`, `num-bigint` arithmetic, stable
   sorts, `BTreeMap`, `BTreeSet`, `HashMap`, a private meter, an unbounded
   entry or a second read implementation; confirm the public read entries take
   the caller's context and return the public outcomes of FR-038-AC-517, with
   the unbudgeted entries delegating to the one budgeted implementation and no
   accounting member in any package format, identity or public result type.
   Ground all reached functions in the actual compiled production entry with
   opaque borrowed inputs. Map compiler identities and spans back to source
   syntax; unresolved indirect edges fail closed. Do not replace this with
   whole-file scanning of mixed V1/postread code or a name allowlist.
14. Structural ranks (FR-038-AC-673). Over a deep chain, a chain built twice
   independently, keys sharing operands and flat keys, build the graph's
   structural ranks. Compare ranks with `CheckedNodeId` order, then sweep the
   storage bound from zero to the peak live bytes: the build succeeds exactly
   when the bound covers the peak, and otherwise returns the typed
   `WorkspaceLimit` stop with every lease released. Also build ranks over keys
   with an unlisted operand.

## Expected Results

- Each outcome is one of `Admitted`, `Refused`, `Incomplete`,
  `CatalogUnavailable` or `Stopped(Stop)`. A storage denial is
  `Stop::Physical(WorkspaceLimit)`, an allocator failure is
  `Stop::Physical(Allocation)`, cancellation is `Stop::Cancelled` and a value
  limit is `Stop::ValueLimit`; none is relabelled as a refusal, an
  `Incomplete` outcome or a verdict about the package.
- A request is reserved before it is made: a denied reservation makes no
  allocation and leaves live bytes unchanged. Scratch, rolled-back and failed
  reservations release; retained data carries its lease until the last clone
  drops; the owner returns to zero after every outcome is dropped.
- Exact byte, node, edge, occurrence, diagnostic and visit limits admit and
  one over or below returns `Incomplete` with the matching limit kind; an
  over-byte-limit input owns no heap.
- Exact storage bounds admit an outcome equal to the ample outcome, and no
  stop publishes a partial package or diagnostic.
- Each strict read parses and owns its operation catalog under the same
  owner; a catalog that cannot be read returns `CatalogUnavailable` and
  releases its leases (FR-038-AC-515).
- `CheckedJson` and the context API behave as FR-038-AC-514 and FR-358-AC-14
  state.
- Composed reads and joins observe the earlier operation's still-live bytes
  and the later operation's own visit count; repeated reads and reads over a
  clone return equal outcomes.
- Each strict-grammar input refuses with the code, pointer and precedence
  FR-038-AC-509 states, independent of the context once it is sufficient.
- The visit count of every TC-048 fixture that states a visit requirement
  equals that requirement. General-index preparation adds zero validation
  visits for both read forms and both root-presence cases. The worked singleton
  retains its six ordered validation visits and zero, exact and one-short loci.
- The strict refusal is the verdict across the opaque-law retry unless a
  `Stop` occurs, which propagates.
- Inspection finds one bounded read implementation with no `serde_json` parse,
  `Value`, map or set construction, and no private meter.
- The structural ranks order keys as `CheckedNodeId` does; at every bound of
  the sweep the build succeeds exactly when the bound covers its peak and
  otherwise returns the typed storage stop with nothing left live. An unlisted
  operand gives no ranks.
