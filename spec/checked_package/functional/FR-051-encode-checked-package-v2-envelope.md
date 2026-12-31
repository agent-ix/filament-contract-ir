---
id: FR-051
title: "Encode the typed checked-package V2 envelope"
type: FR
relationships:
  - target: ix://agent-ix/filament-contract-ir/StR-001
    type: traces_to
  - target: ix://agent-ix/filament-contract-ir/FR-038
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-019
    type: references
  - target: ix://agent-ix/filament-specification/FR-322
    type: references
  - target: ix://agent-ix/filament-specification/FR-322-AC-288
    type: references
  - target: ix://agent-ix/filament-specification/FR-322-AC-297
    type: references
  - target: ix://agent-ix/filament-specification/FR-322-AC-524
    type: references
  - target: ix://agent-ix/filament-specification/FR-322-AC-525
    type: references
  - target: ix://agent-ix/filament-specification/FR-322-AC-526
    type: references
  - target: ix://agent-ix/filament-specification/FR-272
    type: references
---
# FR-051: Encode the typed checked-package V2 envelope

## Description

When a producer has assembled the typed members of a complete checked-package V2 artifact, `filament_contract_model` SHALL encode the closed envelope with its private V2 wire type. The encoder SHALL accept typed members so the producer need not reproduce that wire type or serialize an untyped object map. This is a byte-construction API; the strict reader alone decides admission.

## Inputs

The public `encode_checked_package_v2` function takes a package `name`, `&CheckedPackageLockV2`, `&CheckedSemanticGraphV2`, `CheckedPackageSourceCorrespondenceRef` (the source-map slice and optional refinement-step rows), `Option<&CheckedTermDataV2>` for the producer-captured equality, protocol-location, dispatch and probabilistic-claim rows, `&[CheckedCapability]`, `&CheckedDiagnosticsV2`, and explicit `filament_canonical::Limits`. The package name is its identity; no package id, preimage, projection, digest or seal is accepted or constructed. The graph contains structural `CheckedNodeId` values `{package, path, ordinal}`. The function accepts no source text, compiler state, model document, admitted package or closure.

`encode_checked_package_rows_v2` takes a borrowed `CheckedPackageRowsV2` descriptor and the same limits. The descriptor borrows the package name, lock, graph version, capability report, diagnostics and optional checked term data. Graph nodes, operand rows, source-map rows and the optional top-level row carriers use typed `CheckedRows<T, E>` producers. Each producer declares its exact length and visits rows in wire order, lending each row for the duration of a fallible callback. Each traversal SHALL produce the same rows in the same order and stop on the first producer or callback error.

## Outputs

`Result<Vec<u8>, filament_canonical::Error>` from the slice encoder and `Result<Vec<u8>, E>` from the row encoder, where `E: From<filament_canonical::Error>`. Success returns the complete canonical V2 bytes. A failure returns only the typed error. Neither function returns a public envelope value or builder result.

## Behavior

- The function SHALL instantiate one crate-private generic envelope declaration with `contract_version` fixed to `filament.checked-package/v2` and the six required non-version members, then encode it through `filament_canonical` under the caller's limits. It emits `refinement_step_rows` exactly when the source-correspondence input supplies it and `checked_term_data` exactly when the separate typed input is `Some`. A `Some` value with five empty arrays remains present; `None` omits the member. A present `dispatch_tables` row with an empty `candidates` array remains present and retains that producer-captured empty candidate set. The reader uses the same declaration instantiated with owned member types; intake uses it with borrowed raw-term member types. One top-level field list generates serde reader/intake structure and canonical `Encode` dispatch. Fixed-depth members use `Writer::serialize`; members holding arbitrary-depth terms use their iterative `Encode` implementations. No separate envelope schema or serializer is retained.
- The encoder SHALL borrow the graph, lock and other supplied members without cloning them. It SHALL preserve the supplied node order, complete bodies, source occurrences, diagnostics, capability values, all five sidecar arrays and their row order, and dispatch candidate order. Nonempty probabilistic-claim rows encode with their exact structural `declaration` and `occurrence` members; writer success does not pre-admit their joins or order. It SHALL never mint or compare an identity derived from the contents.
- A canonical-invalid typed value SHALL return the encoder's typed error and no partial bytes. The strict reader SHALL refuse an empty name under FR-038. An exact-length limit admits complete encoding; one byte less returns the typed limit error and no bytes.
- The reader SHALL validate the resulting package independently under FR-038 and FSpec FR-322, including sidecar joins and duplicate keys.
- The encoder SHALL NOT silently normalize, sort, rekey or repair graph nodes, selections or producer-captured sidecar facts. Successfully writing bytes does not claim admission.

The slice encoder SHALL adapt its borrowed slices to the row encoder, using the same private envelope declaration, row encoders and canonical writer. The row encoder SHALL preflight path segments of graph node identities, semantic types and dependencies before opening the writer, verify the exact row count on every traversal, and run the final inline-node-path check on the complete bytes. Producer errors SHALL propagate unchanged and canonical errors, including declared row count mismatches, SHALL convert to `E`. `CheckedPackageV2` remains a reader-admitted value. FSL adoption remains a separate producer task.

### Schedulability carrier preservation

`CheckedPackageSidecarsRef<'a>` SHALL gain
`schedulability_claims: Option<&'a [CheckedSchedulabilityClaimRow]>` using
[FR-038](./FR-038-consume-checked-package-v2.md)'s raw row with its exact
declaration, occurrence, task-set, release-binding and mode-switch-binding
fields. The complete encoder SHALL omit the top-level index for `None` and
encode exactly the supplied rows for `Some`, retaining every exact identity,
task-set identifier, binding field and supplied order. This includes a
supplied empty array; encoding it does not assert admission. The same optional
field SHALL be retained by owned read, raw-term intake, lossless comparison
and the borrowed canonical envelope. The encoder borrows the index without
cloning it or the claim body; it neither sorts rows or bindings nor fills
missing coverage. Public raw rows are producer inputs and cannot construct an
authenticated claim view.

An admitted package's `schedulability_claim_rows` read supplies the borrowed
rows for complete re-encoding. The exact-length and one-byte-short limits
apply to the entire envelope including the index. Re-reading valid encoded
bytes SHALL preserve the exact admitted claim body, identity and occurrence;
invalid supplied rows remain subject to FR-038's independent strict refusal.
This extends the existing complete writer only and introduces no new envelope
builder, evaluator or certificate member.

## Acceptance Criteria

| ID | Criteria | Verification |
| --- | --- | --- |
| FR-051-AC-1 | A default-feature external consumer calls `filament_contract_model::encode_checked_package_v2` with the six typed required non-version members, an optional borrowed `CheckedTermDataV2` and explicit limits, and receives exactly `contract_version`, `name`, `lock`, `semantic_graph`, `source_map`, `capability_report` and `diagnostics`, plus `refinement_step_rows` and `checked_term_data` exactly when their separate inputs are present. The bytes equal those of the same private wire assembled in an IR unit test; the private wire cannot be imported from `filament_contract_ir` or the model crate. | Test (TC-451) |
| FR-051-AC-2 | For an otherwise valid package, a limit equal to its canonical length returns complete bytes and one byte lower returns `filament_canonical::Error` and no bytes. A canonical-invalid typed value returns a typed encoder error and no bytes; bytes with an empty name are refused by the strict reader. | Test (TC-451) |
| FR-051-AC-3 | An external producer supplies a package name and structural node ids, encodes the envelope and passes it to `CheckedPackageV2::read`; the reader admits the valid fixture. Removing a required member, adding an unknown member or duplicating a member yields FR-038's exact typed refusal. Source inspection finds one private generic top-level wire declaration used by owned read, raw-term intake and typed borrowed encode; no package-id derivation, admission, second envelope schema or producer byte-limit constant is added. | Test (TC-451) |
| FR-051-AC-4 | Empty, nested and deeply nested node bodies and present or absent optional fields are serialized once and retain their full values and node order. The optional checked-term-data member is omitted for `None` and present with all five empty arrays for `Some(empty)`; neither case is normalized into the other. Exact-length and one-byte-short limits give their specified outcomes. No owned graph projection, sidecar clone or body clone is introduced on the borrowed encode path. | Test |
| FR-051-AC-5 | Given shared typed checked-term-data inputs built from FSpec FR-322's equality, protocol-location, dispatch, probabilistic-claim and body-location vectors (BL-01, BL-03), the public encoder emits all five arrays with canonical bytes matching the private envelope at the same limit. It preserves each array's producer order and a present dispatch row with an empty candidate set. At the complete sidecar envelope's exact byte limit it returns those bytes; one byte below it returns only the canonical limit error and no bytes. Writer success alone does not claim strict reader admission; FR-051-AC-6 and FR-038-AC-390 through FR-038-AC-395 require the nonempty probabilistic round trip. | Test |
| FR-051-AC-6 | A default-feature external producer constructs two typed nonempty probabilistic-claim rows using FSpec `PC-01` and `PC-02` identities by reference, passes them through the borrowed public encoder, and the strict reader admits both with their exact distinct declaration `NodeRef` and claim occurrence. The bytes equal the same five-array private envelope's canonical bytes; no name/span inference, row dropping, sorting or pre-admission occurs on the writer path. `None` and `Some` with five empty arrays remain distinct through write/read round trips. | Test (TC-451, TC-233) |
| FR-051-AC-7 | Implemented. An external producer encodes the complete SCC-01 and SCC-02 packages with `CheckedPackageSidecarsRef::schedulability_claims`; strict read and borrowed re-encode/read preserve the complete FR-482 body and every exact declaration-occurrence row, including both shared-node occurrences. The bytes equal the private envelope's canonical bytes at an exact measured byte limit; one byte less returns only the typed canonical limit error. `None` omits the index and `Some(empty)` encodes an empty array, with no writer normalization; malformed joins, missing coverage or reversed rows can be encoded but retain FR-038's refusal on read. No row or body clone or admission-proof constructor is introduced. | Test |
| FR-051-AC-8 | Planned until QSL-3121's expanded row lands. An external producer encodes each exact `CheckedSchedulabilityClaimRow` field and both binding arrays; strict read and borrowed re-encode/read preserve every task-set identifier and binding field, its row key `(declaration, occurrence)`, and supplied array order. `None` omits the index and `Some(empty)` encodes an empty array. The encoder writes a malformed or descending row unchanged; only strict read refuses it under FR-038. | Test |
| FR-051-AC-9 | An external typed row producer returns bytes identical to the slice encoder and an independent canonical fixture, including graph nodes, local and dependency operands, source-map order, and absent versus present empty sidecars. An exact ceiling succeeds and a one-byte-short ceiling, either row count mismatch, or an inline node path returns a converted canonical error and no bytes. A producer's own failure is returned unchanged. Node identity paths are preflighted before writing begins. | Test |

## Dependencies

FSpec `ix://agent-ix/filament-specification/FR-322` owns the envelope shape and structural identity semantics. FR-038 owns the strict reader and private wire; FR-019 owns the model-crate public inventory. FSpec FR-272 owns typed diagnostic causes. FSL owns adoption in its emitter and its emitted-package round-trip evidence.
