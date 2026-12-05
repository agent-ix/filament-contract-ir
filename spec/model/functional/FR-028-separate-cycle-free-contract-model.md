---
id: FR-028
title: "Separate the cycle-free Contract IR model package"
type: FR
relationships:
  - target: ix://agent-ix/filament-contract-ir/StR-001
    type: traces_to
  - target: ix://agent-ix/filament-contract-ir/FR-019
    type: depends_on
  - target: ix://agent-ix/tl-syntax/IF-008
    type: implements
---
# FR-028: Separate the cycle-free Contract IR model package

## Description

The Contract IR repository SHALL expose its stable semantic substrate only from a dependency-free `filament-contract-model` package, which the `filament-contract-ir` package consumes without re-exporting it, so the production Cargo graph remains acyclic, the root package depends on no crate from the agent-ix/filament-spec-language repository, and every model item has one import path.

## Package architecture

The repository becomes one Cargo workspace with:

- `filament-contract-model`: the existing package/requirement/clause, type,
  expression, definedness, canonicalization, identity, binding, limit,
  diagnostic, wire and conformance model. It has no dependency on FSL,
  observation, protocol or TL crates.
- `filament-contract-ir`: the root package. It depends on the model package and
  on no crate from the agent-ix/filament-spec-language repository, in any dependency kind, re-exports none of its items, and owns the bounded-Kani subsystem from
  FR-029 through FR-031 (FR-039).

A model type, function, error, feature, canonical byte, diagnostic and
conformance outcome is reached through `filament_contract_model` only (FR-019).
The package split changes no wire/schema/profile/identity.

FSL's production graph depends on `filament-contract-model` and not on
`filament-contract-ir`. The root package depends on no crate from the agent-ix/filament-spec-language repository, so no path or git
split of the model crate can arise in this repository's `Cargo.lock`: the
workspace path model is the only copy. Test-only dependencies cannot enter
production code.

The production admission boundary excludes FR-019's default-off fixture APIs
under `test-support` and `fault-injection`. Audit scope follows reachable Rust
modules and their test/dev conditions; an unknown platform or production
feature condition remains potentially production. Fixture authoring code is
kept outside the production source roots, without adding a production callback
or weakening any production admission check.

## Dependency and admission rules

The workspace Cargo graph SHALL have these directions:

```text
filament-verification-contracts -> filament-contract-model
filament-contract-model -> filament-contract-ir
filament-semantic-value -> filament-contract-model  (planned for FR-353 / IR-1223)
```

Arrows point from dependency to consumer. No package may depend, directly or
transitively, on itself. The model package admits no optional feature that
reintroduces an owner/bridge dependency. The bridge accepts owner values only
through their constructor-private public APIs; the package split adds no
callback, trait-object validator, wire mirror, trust flag or local owner parser.
The planned FSV semantic-value edge is lower than the model package and does
not add a FSL, observation, protocol or TL owner dependency. It is a planned
edge until the FR-353 admitted-decision read and FSV IR-1223 code land; the
implemented FR-028/TC-041 graph claim does not assert that edge already exists.

## Acceptance Criteria

| ID | Criteria | Verification |
|---|---|---|
| FR-028-AC-1 | Cargo metadata for every production feature combination is acyclic and contains no owner or TL dependency reachable from `filament-contract-model`. | Test (TC-041) |
| FR-028-AC-2 | Schemas, canonical bytes, identities, diagnostics and the conformance corpus are byte/result identical through `filament_contract_model` paths, and the root package's runner produces the same results from them. | Test (TC-041) |
| FR-028-AC-3 | The root package's own manifest names no dependency in any kind on a crate from the agent-ix/filament-spec-language repository, by name or by git source. | Test (TC-041) |
| FR-028-AC-4 | Default, all-feature and minimum-version builds prove that no optional, dev or historical dependency leaks into the production graph. | Test (TC-041) |
| FR-028-AC-5 | The split introduces no copied owner wire type, public validation constructor, callback, trait object, trust flag or local FSL/observation/protocol/TL parser. The only callbacks and trait objects permitted are budget plumbing, by exact shape: a scoped thunk `FnOnce() -> R`, the `fn(NativeBudgetEvent)` budget observer, the `Fn(usize) -> &CheckedNodeId` position accessor and `dyn ReadStorage`; additionally the FR-038-AC-666/669 `with_checked_node_order` factory lends only its branded `CheckedNodeOrderIndex<'ids, 'order>` and original mutable budget `&mut B` through `for<'order> FnOnce(...) -> Result<R, CheckedNodeComparisonError<B::Error>>`. Its result cannot capture the fresh brand, and it outsources no semantic admission. The FR-038-AC-667/669 method CheckedTerm::visit_reference_targets_with_budget additionally permits only a visitor FnMut(&'a CheckedNodeId, &mut B) -> Result<(), B::Error>, lending its same original budget and returning the original error; it returns no admission decision. Every other callback shape is refused. | Test (TC-041) |

## Dependencies

FR-019 supplies the model crate's Rust library surface, which the root
package does not re-export. The exact
workspace boundary and owner direction are defined by `tl-syntax` ADR-003 and
IF-008.

## Status

AC-1 through AC-5 are implemented and backed by TC-041. The resolved Cargo
graph control covers production feature combinations and rejects a transitive
owner dependency; the explicit build lane runs default, all-feature and
minimum-version builds. Model and root conformance outputs are compared byte
for byte, including canonical identities and typed diagnostics, with a changed
schema refusal control. The source-boundary control checks for owner mirrors,
parsers and admission escape surfaces.

Planned work outside this repository includes proving that FSL's production graph has no
`filament-contract-ir` and building the cross-repo composition that imports both
the root package and the real FSL owner API in agent-ix/filament-integration
(Linear IR-358).
