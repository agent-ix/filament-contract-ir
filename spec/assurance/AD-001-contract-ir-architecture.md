---
id: AD-001
title: "filament-contract-ir repository architecture and versioning"
type: ArchitectureDescription
status: accepted
owner: kreneskyp
system: filament-contract-ir workspace (filament-contract-model and filament-contract-ir crates), its versioned contracts and its boundaries with FSpec, FSL, codegen and runtime
relationships:
  - target: ix://agent-ix/filament-contract-ir/AD-002
    type: references
  - target: ix://agent-ix/filament-contract-ir/AD-003
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-019
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-028
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-039
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-350
    type: references
  - target: ix://agent-ix/filament-spec-language/FR-045
    type: references
  - target: ix://agent-ix/filament-specification/FR-095
    type: references
  - target: ix://agent-ix/filament-specification/AD-016
    type: references
  - target: ix://agent-ix/filament-spec-language/ADR-011
    type: references
  - target: ix://agent-ix/filament-spec-language/ADR-013
    type: references
---
# filament-contract-ir repository architecture and versioning

This is the one architecture description for the repository. AD-002 (the
bounded-Kani profile) and AD-003 (complete-V1 backend delivery) are views of
one boundary each inside it.

## System Boundary

The workspace holds two crates. Each public item has one owning crate and
one import path.

`filament-contract-model` is the cycle-free semantic substrate. It owns
unvalidated wire values, validated semantic values, identity and source-span
types, type and definedness checking, dependency derivation,
canonicalization, digests, coverage classification, the conformance
registries, the target-neutral output-mapping foundation (FR-032 through
FR-034), and the `filament.checked-package/v2` reader and lowerer (FR-038,
FR-040) with the `ContractPackage` it emits (FR-035). Its crate root
re-exports each public item by name from its module, and the items it
re-exports are exactly FR-019's public item table. It has no dependency on
FSL, Filament Observation, Filament Protocol, tl-syntax, tl-mltl or
`filament-contract-ir` (FR-028).

`filament-contract-ir` is the root crate. Its public API is its own owner
integrations, which need other owners' crates (FR-039), and it re-exports no
`filament-contract-model` item. A consumer that needs a model type depends on
`filament-contract-model` and imports it from there.

| Module | Owns | Requirement |
| --- | --- | --- |
| `kani` | the `kani-bounded/1` profile, finite input ABI, dispatch index and typed outcome | FR-029 through FR-031 |

The conformance runner (`src/bin/`) and its fixtures stay in the root
package.

### What each owner holds

| Owner | Holds | Contract IR's relation |
| --- | --- | --- |
| FSpec (`filament-specification`) | the normative language, the `filament.checked-package/v2` wire contract (FR-322, FR-340 through FR-342), the FR-331 backend-provider envelope, AD-016 | Contract IR reads FSpec's contracts and cites them; it copies none of FSpec's files |
| FSL (`filament-spec-language`) | the compiler that produces checked packages, FSL FR-527's `mapping_support` classification, FR-050's strict `/2` package and FR-043/FR-052's native temporal evaluator and report; also the `fsl-replay` crate and replay facade | FSL depends on `filament-contract-model`; Contract IR defines no replay types and implements no temporal bridge; the FR-350 native temporal to TL bridge is in `agent-ix/filament-integration` (AD-009) |
| codegen (`filament-contract-codegen`) | provider generation, bounded Kani harness emission, the active collection and finite-reference-graph lowerings in its backend adapter (checked arithmetic retired under CG FR-015-AC-109, CG AD-004:327), the Kani transcript parser in that adapter, and the replay adapter that builds FSL's request and currently calls `fsl_replay::replay`; FSL ADR-011 E9 assigns the call to the orchestrating driver (IR-492 residual) | codegen depends on the root crate for the `kani` profile, input ABI, dispatch index and outcomes, and on `filament-contract-model` for model types |
| runtime (`filament-contract-runtime`) | the `no_std` support library generated oracles link | no dependency in either direction |

### Kani boundary

The root crate's `kani` module holds the parts of the bounded-Kani boundary
every backend reads: the `kani-bounded/1` profile and capability matrix
(FR-029), the finite input ABI and typed outcome (FR-030), and the dispatch
index and module descriptors (FR-031). The active collection and finite-reference-graph lowerings are
Kani-specific and belong to the backend adapter in codegen, which emits the
harness. The dispatch index names each family module and its declared
constructs; the lowering behind a module is codegen's.

A construct for which the profile has no qualified interpretation is settled
at negotiation: the capability matrix records it `unsupported`, its item
settles `unsupported` in the FSpec FR-331 `dispositions` vocabulary with a
warning naming the item's capability kind from the closed `filament.capability-kind/v1` vocabulary (FSpec FR-290), and no artifact, `KaniOutcome` or
`TerminalValue` exists for it (FR-029). Resource exhaustion, cancellation and
an absent solver or backend are run outcomes only (FR-030).

### Replay ownership

The counterexample envelope, witness, replay source, FR-331 terminal record
and obligation identity are FSL's `fsl-replay` types, and Contract IR defines
none of them. The root crate has no `replay` or `witness` module, and
[FR-039](../kani/functional/FR-039-root-crate-public-interface.md) "Items FSL owns"
names each item that therefore has no place in its interface. Kani
transcript parsing is the codegen backend adapter's.

Contract IR's part ends at its own typed `KaniOutcome`. The map from a Kani
outcome to a FSL `TerminalValue` is owned by `agent-ix/filament-contract-codegen`,
which depends on both sides, and is tracked there under Linear IR-358.
Contract IR exposes only its own Kani outcome types. An `Unavailable` outcome
carries one of two cause codes, solver absent or backend absent, and the only
`Inconclusive` outcome is a vacuous proof, a run whose obligation completed
with zero SUCCESS checks (FR-030).

Replay runs through FSL's `fsl_replay::replay` facade. Today CG's replay adapter
builds the request and calls the facade (`filament-contract-codegen` `bec3f380`,
`src/replay/function.rs:180-197,809-817`). FSL ADR-011 E9 assigns the facade call
to the orchestrating driver, with CG constructing the request (`adde683e`,
`spec/decisions/ADR-011-stage-dag-and-dependency-architecture.md:264-266`);
IR-492 tracks the current CG call as a transition residual. Contract IR has no
dependency on `filament_spec_language::runtime` and calls no executor. The root crate depends on no FSL crate (FR-028), so the
outcome map to `fsl_replay::TerminalValue` is not here; codegen owns it.

## Views

```text
JSON bytes -> wire model -> schema validation -> semantic validation
                                         |-> ordered diagnostics
validated package -> dependency walk -> canonical encoder -> structural names and node ids
validated package + artifact traces -> shallow/deep/uncovered/orphaned coverage
checked-package/v2 bytes -> strict reader -> admitted package -> per-item lowering -> FR-330 ContractPackage v1
output-mapping request -> mapper seam -> per-obligation records -> atomic package
checked clause + kani-bounded/1 + finite input -> dispatch index -> codegen family lowering -> KaniOutcome
schema + corpus fixtures -> process runner -> JSON Lines results
```

The Rust library and process runner share semantic operations. `serde`
transports values; `sha2` computes identities; neither defines semantics.
Downstream engines depend on published types and bytes, not internal modules.

### Versioned contracts

Four contracts carry a version. Each is described here in its current form
only, and each refuses a version it does not know rather than interpreting
it.

| Contract | Version | Direction | Requirement |
| --- | --- | --- | --- |
| Contract IR wire schema | `contract-package-reference-v1.schema.json`, `schema_version` 1.1 | authored contract in, canonical JSON (`filament.contract.canonical-json/v1`) out | FR-011 through FR-020 |
| Checked package | `filament.checked-package/v2` only, parsed once from `contract_version`; every other version refuses `unknown_contract_version` | FSL-produced input | FR-038, FR-040 |
| ContractPackage | `filament.contract-package/v1`; one key-ordered `semantic_graph` with `package`, `source_map`, `feature_accounting` and `identity` | Contract IR output to backend providers; codegen consumer adoption remains IR-744 | FR-035, FSpec FR-330 |
| Bounded Kani profile | `kani-bounded/1`, whose profile revision, capability matrix, input ABI and module revisions are selected together | checked clause and finite input in, `KaniOutcome` out | FR-029 through FR-031 |

The checked package is the only input from which a `ContractPackage` is
built: its version selects the reader. The FR-330 output uses one tagged node
set, with local semantic references resolved by typed key and selected
dependency references resolved externally under FR-322. Protocol-tagged nodes
remain in that graph; FR-322 defines no protocol-reference carrier or target
rule. Explicit recursion groups remain keyed graph
semantics. Contract IR emits this published wire and reads it through the
strict admitted-package boundary; IR-744 will adopt it in codegen.
The Kani profile reads checked native clauses and finite inputs, not a `ContractPackage`; its
artifacts bind the checked-clause identity. The wire schema applies only to
the authored-contract interchange.

## Decisions

- Separate wire parsing from validated semantic construction.
- Use closed type/operator/form vocabularies and reject unknown variants.
- Canonicalize with explicit ordering rules instead of serializer defaults.
- Treat source spans as provenance excluded from expression equivalence but
  included in diagnostics and package-level provenance.
- Refuse a contract version the reader does not know; never interpret it.
- Keep owner integrations in the root crate and keep the model crate free of
  FSL, observation, protocol, TL, and self dependencies.
- Give every public item one owning crate and one import path. The model
  crate re-exports its items by name, as FR-019 lists them, with no glob
  re-export. The root crate re-exports nothing from the model: a root
  re-export would duplicate the model's whole public surface under a second
  path and would let two copies of the model crate coexist in one
  dependency graph. Consumers that need model types depend on
  `filament-contract-model` directly.
- Keep the shared bounded-Kani contract in Contract IR: the `kani-bounded/1`
  profile, the finite input ABI, the dispatch index and the typed outcome
  (`profile`, `abi`, `dispatch`, `outcome`), so any
  backend can read one versioned profile and input firewall. The
  Active Kani-specific collection and finite-reference-graph lowerings belong
  to codegen's backend adapter, which emits the harness; the former arithmetic
  lowerer and corpus arm retired under CG FR-015-AC-109.
- Leave the map from a Kani outcome to a FSL `TerminalValue` to
  `agent-ix/filament-contract-codegen` (Linear IR-358), so the root crate
  depends on no FSL crate. Contract IR keeps the outcome's cause codes that map
  reads: `Unavailable` splits by its cause code into solver absence and backend
  absence, a vacuous proof is the only `Inconclusive` outcome, and a construct
  the profile cannot interpret settles `unsupported` at negotiation, before
  any run, and never becomes an outcome.
- Construct and strict-read owner artifacts without parsing or evaluating an
  owner language inside Contract IR; preserve typed non-values at every join.
- Use FSL's `fsl-replay` types for every replay, witness, envelope,
  terminal-record and obligation-identity concept; define none locally.
- Make the bounded strict V2 read (FR-038 "Bounded strict read") the single
  V2 read. It takes the caller's `NativeJoinBudget` (FR-358): one Exact
  `Bounds` (value limits and cancellation), one live `StorageBudget`, and a
  discrete visit limit for the semantic-term validation visits. Every heap
  request reserves bytes from the storage owner before the allocation;
  temporary allocations release their lease when dropped, and retained
  package, index and diagnostic data carry their lease until the last handle
  drops. The budgeted entry `read_with_budget` is the one implementation; the
  existing `read` and `read_checked_package` keep their signatures and call it
  with a context of their own. Their results replace the host-allocation
  outcome with `Stopped(Stop)`, so a caller that matched the old outcome
  matches `Stopped` instead. A storage,
  value or cancellation stop is returned as the typed `Stop` and is never a
  verdict. There is no second read implementation. Structural read limits
  stay validation caps, checked while decoding.
- Read the package bytes and every selected model document with the one
  shared strict JSON reader owned by `agent-ix/quire-canonical`, and compare
  canonical bytes with its writer, both through their lease-reserving
  entries; run the read's term walks on filament-walk and its exact numeric
  checks on filament-exact, also through lease-reserving entries. Decode the
  typed wire from the reader's arena document with containers whose request
  size is computed before the request, and retain JSON payloads as
  `CheckedJson` handles into that document. `serde_json` and `num-bigint` are
  not on the V2 read path: neither offers an allocation hook. The
  process-wide operation catalog is initialised outside any read, by the
  catalog gate, and parsed by the shared reader.

## Risks

- Schema and Rust model drift: controlled by round-trip and schema mutation tests.
- Canonicalization ambiguity: controlled by golden bytes and property tests.
- Partial-operation unsoundness: controlled by definedness rules and negative fixtures.
- Orphan false coverage: controlled by exact revision identities and separate class.
- Owner-contract drift against FSpec and FSL: controlled by
  constructor-private inputs and strict re-derivation.
- Native/TL semantic disagreement: retained as a typed conflict rather than
  repaired, coerced, or hidden behind either owner's result vocabulary.
- Unreserved allocation in the strict read: controlled by a counting-allocator
  test binary that requires every allocation request of a read to be covered
  by a live lease and every lease to be released once the read's results are
  dropped, over genuine and adverse packages.
- Self-model authority confusion: controlled by constructor-private checked
  views, absent acceptance fields, and no conversion from model/proposal output
  into executable owner inputs.
