---
id: TC-474
title: "Implementation guarantee and component composition bodies"
type: TC
relationships:
  - target: ix://agent-ix/filament-contract-ir/FR-038
    type: verifies
---
# TC-474: Implementation guarantee and component composition bodies

## Description

Verify FR-038-AC-531 through FR-038-AC-540, FR-038-AC-602 through
FR-038-AC-605, and FR-038-AC-672: the strict V2 reader admits the
`correspondence`/`implementation_guarantee` and `correspondence`/
`component_composition` bodies of FSpec FR-490 and FR-491 as typed terms and
refuses every other shape, identity, order, target and member in reader order.

## Test Procedure

Build each package in-repo from the temporal fixture (a clause under the
infinite-trace profile, the `Order` and `Sub` object types), an empty
abstraction relation node, a `predicate` node and the node under test. Admit
the valid guarantee and composition and compare the typed term with the body.
Then edit one member per case: wrong shapes, `semantic_type` and
`dependencies`, array order, target kinds, unresolved or inherited
operations, non-Rust paths, `bound` 0, duplicate progress and environment
members, duplicate components, undeclared or self-referring premises, and
safety/liveness premise mismatches. For composition profile admission, read a
body with explicit `null` and one with a closed DefinitionRef against lock rows
for the exact role and identity; also omit or malform the body member, use a
different identity or role, remove the selection, duplicate an equal selection,
and retain an unused profile selection while the body is null. Supply an
admitted dependency package for the composition targets and verify cross-package subject, clause,
operation and environment resolution, including clauses of another model
subject and malformed structural keys. Name a dependency clause by its own
operand through a dependency position in the composition's operand row, and
refuse an unsupplied package, a position past the dependency's last node, a
position written as a path segment and a local index in a foreign id.
Give the composition its declared name, its name row and one literal authored
region per member (the guarantees authored in reverse canonical order), read it
back after reversing the source map and after a write, then mutate its
coordinates one at a time and combine a coordinate defect with each earlier and
later defect to fix the reader order.

## Expected Results

The valid nodes admit with their typed terms. `null` does not authorize an
unused profile selection. The exact selected DefinitionRef admits only with
one equal lock row of role `composition_profile`; missing or malformed body
references refuse `malformed_wire`, and absent, wrong-role, differing or
ambiguous lock matches refuse `invalid_package`/`operation-law-unselected`
at the body's `composition_profile` member. Each other edited case refuses
with the code, cause and pointer FR-038 "Implementation guarantee and
component composition bodies" names.

## Status

Implemented in `tests/it/checked_package_v2_guarantee_composition.rs`.
FSpec FR-491 static checks 2 through 5 read the admitted component packages;
clause classification uses their typed formula graphs.
