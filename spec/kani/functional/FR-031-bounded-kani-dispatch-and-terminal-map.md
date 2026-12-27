---
id: FR-031
title: "Dispatch bounded Kani modules and expose typed outcomes"
type: FR
relationships:
  - target: ix://agent-ix/filament-contract-ir/StR-001
    type: traces_to
  - target: ix://agent-ix/filament-contract-ir/FR-029
    type: depends_on
  - target: ix://agent-ix/filament-contract-ir/FR-030
    type: depends_on
  - target: ix://agent-ix/filament-contract-ir/AD-001
    type: references
  - target: ix://agent-ix/filament-specification/AD-016
    type: references
  - target: ix://agent-ix/filament-specification/FR-331
    type: references
  - target: ix://agent-ix/filament-spec-language/ADR-011
    type: references
  - target: ix://agent-ix/filament-spec-language/ADR-013
    type: references
  - target: ix://agent-ix/filament-spec-language/FR-069
    type: references
  - target: ix://agent-ix/filament-spec-language/FR-070
    type: references
  - target: ix://agent-ix/filament-spec-language/FR-098
    type: references
---
# FR-031: Dispatch bounded Kani modules and expose typed outcomes

## Description

The legacy `kani-bounded/1` boundary dispatches semantic families modularly
and exposes its typed `KaniOutcome`. It is not the proof-spine route. For
proof jobs, the accepted proof architecture requires one Codegen preparation
for all target kinds and one selected encoding per operation; family modules
cannot create a separate proof route, preparation, or settlement. The map
from a legacy `KaniOutcome` to a FSL `TerminalValue` is historical profile
behavior and does not govern the accepted proof spine. The old attribution to
Codegen under IR-358 is superseded for that spine: the Driver invokes replay,
and FSL's result reader and settlement own the terminal record.
Contract IR exports no family lowering. Codegen retains collection and graph
lowerers; arithmetic lowering was retired under FR-015-AC-109. Replay of a
counterexample is not a Contract IR operation: the counterexample envelope,
the witness, the replay source, the FR-331 terminal record and the obligation
identity are FSL's `fsl-replay` types, and replay runs through the FSL layer-6
facade `fsl_replay::replay` (FSL ADR-011 E9, ADR-013 TK-01). The legacy
adapter attribution is historical; the accepted proof spine's caller is the
Driver.

## Inputs

A validated bounded execution input (FR-030) and the selected `kani-bounded/1`
profile and capability matrix (FR-029).

## Outputs

A dispatch route and a typed `KaniOutcome`. Contract IR exposes only its own
Kani outcome types; it produces no `fsl_replay::TerminalValue`.

## Behavior

The dispatch index is the only cross-module vocabulary and routing authority for this legacy profile. Contract IR keeps the profile, the finite input ABI, the dispatch index and its module descriptors, and the typed outcome; the root crate carries no family lowering. Codegen retains collection and graph lowerers, while its arithmetic lowering was retired under FR-015-AC-109. The index selects independently versioned modules for definedness/checked arithmetic, finite object/reference/graph semantics, and bounded collection/query semantics. Each module declares constructs it owns, exact input/output ABI revision, definedness dependencies, resource charges, and supported/refused/unsupported cases (FR-029). Modules cannot invent source meaning, reinterpret another module's values, or silently substitute structural equality for identity, a collection set for an ordered duplicate-preserving sequence, or bounded graph search for unbounded reachability. These modular lowerers do not apply to the shared proof preparation, which is owned by Codegen and must use `Exact` or a qualified operation row.

The legacy map from a `KaniOutcome` to a FSL `TerminalValue`, following FSL
ADR-013 O-16's proof column and FSpec FR-331, is not an active proof-spine
contract and does not authorize Codegen to own terminal settlement. For the
proof spine, Codegen supplies typed provider evidence, the Driver invokes FSL
replay when required, and FSL reads evidence and settles the terminal record.
This profile still exposes the outcome kinds and causes FR-030 defines:
`Proved` with its SUCCESS check
count, `Inconclusive` with cause `kani_vacuous_proof`, `Counterexample`, the
three refusal kinds, the three limit kinds, and `Unavailable` with cause
`kani_checker_absent` or `kani_backend_absent`.

A construct the profile has no qualified interpretation for never becomes
an outcome: FR-029 settles its item `unsupported` at negotiation, with a
warning naming the item's capability kind from the closed `filament.capability-kind/v1` vocabulary (FSpec FR-290), and no `KaniOutcome` exists for it.

Contract IR defines no counterexample packet, witness, replay source, replay
agreement or terminal-record type of its own, parses no Kani transcript text,
and invokes no FSL executor. The Kani transcript parser is the Codegen
provider adapter's; the Driver is the proof-spine replay caller.

## Acceptance Criteria

| ID | Criteria | Verification |
| --- | --- | --- |
| FR-031-AC-1 | The shared dispatch index routes definedness/arithmetic, object/reference/graph, and collection/query work through distinct declared modules and rejects cross-family approximation. | Test (TC-042) |

## Dependencies

[FR-029](./FR-029-versioned-bounded-kani-profile.md) selects module and
artifact ABI versions. [FR-030](./FR-030-bounded-kani-domain-and-outcomes.md)
defines validated inputs and typed non-Boolean outcomes. FSL `fsl-replay`
owns `TerminalValue`, `TerminalRecord`, `Witness`, `ReplaySource`,
`WitnessEnvelope`, `ObligationIdentity` and `replay` (FSL FR-069, FR-070,
FR-098). [FR-039](./FR-039-root-crate-public-interface.md) states
the root crate's public surface after those types leave it.

## Status

AC-1 is implemented for the legacy `kani-bounded/1` profile. The dispatch
index routes the three families through distinct modules, refusing an
unowned construct and a duplicate module owner;
it does not itself prove that a module cannot approximate another family's
structural equality, collection-set, or bounded graph search semantics.

FR-031-AC-5 is retired and its ID is not reused (ADR-0056). Its former
`KaniOutcome` to `TerminalValue` map attribution to Codegen is historical for
the legacy profile and is superseded for the accepted proof spine. IR-347
removed the IR-owned `KaniOutcomeKind::provider_result` map and its
`KaniProviderResult` and `KaniProviderRecord` types (FR-039). For the proof
spine, FSL owns terminal settlement and the Driver owns replay invocation.
IR retains the three-family dispatch index and no family lowerings. Codegen retains collection and graph lowerers; arithmetic lowering was retired under FR-015-AC-109.
