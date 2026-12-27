---
id: FR-037
title: "Hand backend counterexamples to replay only through the FSL replay envelope"
type: FR
relationships:
  - target: ix://agent-ix/filament-contract-ir/StR-001
    type: traces_to
  - target: ix://agent-ix/filament-contract-ir/AD-003
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-039
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-036
    type: depends_on
  - target: ix://agent-ix/filament-specification/FR-197
    type: references
  - target: ix://agent-ix/filament-specification/FR-336
    type: references
  - target: ix://agent-ix/filament-specification/AD-016
    type: references
  - target: ix://agent-ix/filament-spec-language/FR-070
    type: references
  - target: ix://agent-ix/filament-spec-language/FR-098
    type: references
---
# FR-037: Hand backend counterexamples to replay only through the FSL replay envelope

## Description

Contract IR shall define no replay envelope, replay request, replay result,
parity verdict or minimization lineage of its own. When a backend reports a
counterexample for a ContractPackage item, Contract IR shall not invoke a
replay executor.
For the legacy bounded backend boundary, FSL's `fsl-replay` crate owns the
`WitnessEnvelope`, `ReplayRequest`, `ReplayResult` and facade
`fsl_replay::replay` (FSL ADR-011 E9, FR-098). For the accepted proof spine,
the Driver invokes that facade after receiving typed provider evidence and
the retained replay need from Codegen. FSL reads the result and owns terminal
settlement. The old Codegen direct-call adapter is not a permitted
proof-spine route.

## Inputs

None of Contract IR's own. The envelope's members are FSL's (FSL FR-070); the
checked package, obligation and backend identities it binds come from FSL's
compile and the codegen backend adapter.

## Outputs

None of Contract IR's own. The replay result is FSL's `ReplayResult`.

## Behavior

Canonical round-trip, backend-result digest verification, exact value and
IEEE width preservation, verdict parity and minimization lineage are
properties of the FSL envelope and replay executor (FSL FR-070 through
FR-073, FR-098), not of Contract IR. In the proof spine, the Driver is the
only replay caller; Codegen parses provider output and supplies typed replay
inputs, but does not invoke the FSL executor.
Contract IR's part in a counterexample ends at the typed `KaniOutcome`
([FR-030](../../kani/functional/FR-030-bounded-kani-domain-and-outcomes.md)); the map to a FSL
`TerminalValue` belongs to the FSL result reader and settlement in the proof
spine; the historical Codegen map tracked under IR-358 is not this route.
The root crate has no `replay` or `witness` module: the witness and replay
types are FSL's `fsl-replay` types, and the Kani transcript parser is the
Codegen provider adapter's.

## Acceptance Criteria

| ID | Criteria | Verification |
| --- | --- | --- |
| FR-037-AC-6 | Contract IR's public API names no replay envelope, replay request, replay result, witness, parity verdict or minimization type other than FSL's, the root crate has no `replay` or `witness` module, and no Contract IR source calls a replay executor. | Test (TC-055) |

## Dependencies

[FR-036](./FR-036-exact-backend-negotiation-and-emission.md) owns backend
inputs. FSpec FR-197 owns the normative replay and corpus contract; FSL
`fsl-replay` implements it.
