---
id: FR-032
title: "Admit one exact output-mapping request"
type: FR
relationships:
  - target: ix://agent-ix/filament-contract-ir/StR-001
    type: traces_to
  - target: ix://agent-ix/filament-contract-ir/FR-023
    type: depends_on
  - target: ix://agent-ix/filament-contract-ir/FR-028
    type: depends_on
  - target: ix://agent-ix/filament-contract-ir/STD-003
    type: references
  - target: ix://agent-ix/filament-specification/FR-120
    type: implements
  - target: ix://agent-ix/filament-specification/FR-297
    type: implements
  - target: ix://agent-ix/filament-specification/NFR-060
    type: constrained_by
---
# FR-032: Admit one exact output-mapping request

## Description

When admitting an output-mapping request, the Contract IR coordinator shall
derive one immutable request from a strictly read bound package, a nonempty
ordered unique obligation selection, exact source/model/semantic selections,
one target profile, and explicit aggregate limits before mapper dispatch.

## Inputs

- One constructor-private `BoundPackage` produced by strict executable-projection admission.
- An ordered nonempty list of executable clause identities and their exact source-fact states.
- Exact native, model, and semantic selection names and versions.
- One target family, ordered target-standard references, mapping profile name,
  mapping revision, and closed requested-capability set.
- Explicit request-byte, obligation, expression-node, nesting-depth, mapping-work,
  record, and emitted-byte limits.

## Outputs

- One immutable admitted request exposing read-only source obligations, selections,
  target profile, and limits.
- One typed refusal carrying exactly one stable code registered in
  [STD-003](./STD-003-output-mapping-refusal-registry.md) and the affected field
  path that registry requires, with no mapper invocation or target bytes. The
  code spelling is the refusal contract; no caller recovers the outcome from
  message text.

## Behavior

- The coordinator shall resolve each selected clause through the supplied
  `BoundPackage` and retain its clause reference, kind, anchor, source span,
  typed declaration environment, typed expression, and ordered dependencies.
- The coordinator shall reject an empty, duplicate, informational, missing,
  stale, foreign, or reordered-after-admission obligation selection.
- The coordinator shall classify an obligation that resolves to no executable
  clause with exactly one code under a total order, never by a pooled or
  ambiguous choice:
  `foreign_obligation` when the identity names a package other than the bound
  package; otherwise `stale_obligation` when the bound package holds that
  requirement id at a different revision; otherwise `unknown_obligation`.
  The package name is compared before any revision in the bound package is
  read, so an identity that is both foreign and would be stale elsewhere is
  `foreign_obligation`.
- The coordinator shall accept only the fixed FS06 target-family/profile pairs
  and revision `1-draft.1` without inferring a target, revision,
  capability, tool, observer, path, or default.
- The coordinator shall preserve native/model/semantic selections independently
  from the selected target profile.
- The coordinator shall reject zero, exceeded, or arithmetically overflowing
  limits before mapper dispatch whenever the nonempty request cannot fit.
- The coordinator shall canonicalize the request material through
  `filament-canonical` with `maximum_request_bytes` as the encoder's ceiling,
  never encoding without a ceiling and comparing lengths afterwards.
- The coordinator shall admit canonical request material of exactly
  `maximum_request_bytes` and refuse material one byte over with
  `request_limit_exceeded` at `request` (FR-034 states the same rule for record
  and package material).
- The coordinator shall write the request limits into the canonical material as
  decimal strings.
- The coordinator shall expose no partially admitted request after validation,
  allocation, cancellation, or resource failure.

## Acceptance Criteria

| ID | Criteria | Verification |
| --- | --- | --- |
| FR-032-AC-1 | A valid request retains the exact bound package, ordered unique executable obligations, three source selections, one matching target profile, closed capabilities, and all limits. | Test (TC-043) |
| FR-032-AC-2 | Empty, duplicate, informational, missing, stale, foreign, cross-family, unknown, omitted, zero-limit, over-limit, and overflowed inputs refuse before mapper dispatch with no target bytes. | Test (TC-043) |
| FR-032-AC-3 | Target family, standard references, mapping revision, capability, and native/model/semantic selection name or version mutations change the admitted request's typed values or refuse admission; no raw digest or content identity is retained. | Test (TC-043) |
| FR-032-AC-4 | Path, timestamp, locale, display text, installed software, observer state, and previous requests cannot supply or alter an admitted semantic selection. | Test (TC-043) |
| FR-032-AC-5 | Every emitted refusal code has exactly one STD-003 row and every STD-003 row is emittable, no spelling is shared with the STD-001 diagnostic catalog in either direction, and an obligation that is simultaneously foreign and stale-by-revision refuses as `foreign_obligation` while a same-package present-requirement wrong-revision obligation refuses as `stale_obligation` rather than `unknown_obligation`. | Test (TC-051, TC-043) |
| FR-032-AC-6 | A request whose canonical material is exactly `maximum_request_bytes` long admits and one whose material is one byte longer refuses `request_limit_exceeded` at `request` with no mapper invocation; the bounded request encoding step passes exactly `maximum_request_bytes` to the encoder and never `u64::MAX`, without retaining a digest or identity material; a request whose `maximum_emitted_bytes` is `18446744073709551615` admits. | Test (TC-043) |

## Dependencies

- [FR-023](../../model/functional/FR-023-executable-projection-binding.md) supplies the strict bound-package
  and bound-clause boundary.
- [FR-028](../../model/functional/FR-028-separate-cycle-free-contract-model.md) requires this target-neutral
  contract to remain in the cycle-free model crate.
- [STD-003](STD-003-output-mapping-refusal-registry.md) owns the closed refusal
  code catalog this requirement, FR-033 and FR-034 emit from.
- `ix://agent-ix/filament-specification/FR-120`, `FR-297`, and `NFR-060` are the
  FS06 request, profile, and resource authorities. Their current content-digest
  selection clauses require a FSpec revision before this name/version-only
  request contract can be implemented.
