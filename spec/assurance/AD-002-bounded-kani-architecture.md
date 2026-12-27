---
id: AD-002
title: "Bounded Kani backend architecture"
type: ArchitectureDescription
status: accepted
owner: kreneskyp
system: filament-contract-ir bounded Kani backend profile family
relationships:
  - target: ix://agent-ix/filament-contract-ir/FR-029
    type: realizes
  - target: ix://agent-ix/filament-contract-ir/FR-030
    type: realizes
  - target: ix://agent-ix/filament-contract-ir/FR-031
    type: realizes
  - target: ix://agent-ix/filament-specification/AD-016
    type: references
  - target: ix://agent-ix/filament-contract-ir/AD-001
    type: references
---
# Bounded Kani backend architecture

## System Boundary

This description records the legacy `kani-bounded/1` capability profile and its outcome vocabulary. It does not define a second route for the accepted proof spine. For proof jobs, the accepted architecture in `qsl-proof-system-handoff-2026-12-26.md` controls: FSL owns the borrowed request and one negotiation; Codegen owns one checked preparation shared by Kani and Verus; the Driver owns provider execution and replay invocation; FSL owns terminal settlement; `filament-exact` owns the Exact operation and agreement evidence. The dispatch index and family modules below are profile history and cannot select a family-specific proof route or introduce a family-specific result.

For a proof job, Contract IR supplies its owned catalog and typed operation facts, and its moved shared runner owns the one `ProofBudget`, including time-bound and first-stop classification. Contract IR does not construct or copy `ProofJob`, `Target`, `Invocation`, `PreparedMember`, `Encoding`, `Event`, `ReplayNeed`, a second limits type, or a parallel terminal record. Qualification rows and their private constructor/evidence rules are owned by Codegen and Exact as assigned by the accepted architecture; no row is implied by this document. The current direct CG replay call and the IR-492 transition note are historical: the Driver invokes the FSL replay entry after receiving typed evidence from CG, and FSL settles the terminal result.

## Views

```text
legacy checked clause + exact profile + finite ABI input
  -> profile/matrix selection -> input validation -> dispatch index
  -> family module -> legacy harness artifact -> Kani -> typed KaniOutcome

accepted proof spine:
FSL borrowed ProofJob -> one Codegen prepared member -> Kani or Verus evidence
  -> Driver replay invocation when owed -> FSL result reader and settlement
```

The dispatch index is shared by this legacy profile; its active codegen lowerers are separate for finite reference graphs and collections. Checked arithmetic remains a profile family, but its former codegen lowerer and corpus arm are retired. These modules do not define proof-spine lowering. In the proof spine, one checked preparation handles all target kinds and uses `Exact` unless the exact operation has a current qualified agreement row. Validation runs before any Kani `assume`; assumptions restrict only a previously validated finite model. The output envelope is shared and no non-success kind has a Boolean value.

## Decisions

- Version profile, ABI, support matrix, and generators together.
- Make finite universes, snapshots, completeness, identities, and resource bounds explicit.
- Preserve invalid, incomplete, unavailable, and exhausted inputs as results rather than assumptions.
- For the legacy profile, map each outcome to its one FSL terminal value. For the proof spine, CG supplies typed evidence and replay inputs; the Driver calls FSL replay and FSL alone settles the terminal record.
- Keep the shared vocabulary and dispatch index in Contract IR; keep active collection and graph lowerings in codegen's separate modules. Do not count the retired arithmetic lowerer as a current backend path.

## Risks

- A generator could claim support without native parity; replay agreement through FSL's facade and corpus parity expose it. The current CG caller does not transfer E9 ownership from the driver.
- A cross-family shortcut could erase identity or duplicate/order semantics; module ownership and refusal tests forbid it.
- Resource pressure could look like success; the outcome envelope preserves exhaustion and timeout.
