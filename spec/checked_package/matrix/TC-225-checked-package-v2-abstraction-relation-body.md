---
id: TC-225
title: "CheckedPackage V2 abstraction relation bodies admit or refuse exactly"
type: TC
relationships:
  - target: ix://agent-ix/filament-contract-ir/FR-346
    type: verifies
  - target: ix://agent-ix/filament-specification/FR-451
    type: references
---
# TC-225: CheckedPackage V2 abstraction relation bodies admit or refuse exactly

## Description

Verify FR-346-AC-1 through FR-346-AC-9: the V2 reader admits FSpec FR-451's
`correspondence`/`abstraction_relation` body and refuses every other shape
with the code, cause and locus FR-346 names, which are FR-451's where FR-451
states them and FR-346's marked IR readings where it does not.

## Test Procedure

Over a lock selecting a domain package document built here (`ConfigVersion`
with the field `version`, the operations `attemptUpdate(next: Integer)` and
`rebase(from: Integer, to: Integer)`, a subtype `ConfigVersionDraft` that only
inherits `attemptUpdate`, and a type inheriting one field name and one
operation name from two supertypes), build checked packages holding one
abstraction relation node and read each: the minimal body of FR-346-AC-1, an
all-empty body, a tuple-field `rust_field`, and a body beside a
`state`/`frame` node and its operation anchor for the same pair. Then apply
each single mutation the FR-346 criteria name and read each mutated package:
each missing or extra member, an empty `RustPath`, each wrong member type, the
`term`, an application body root and an application member value, an
occurrence role, another form carrying the body, each identity member, a stale
`node_id`, each array's order, each target defect, each member defect (the
keyword and non-identifier Rust strings, each frame operation outcome, the
parameter list, the equal `rust_parameter` pair over `rebase` and the
receiver clash over `attemptUpdate`), a duplicate key within one node and
across two nodes, and pairs of defects across the frame, state, abstraction
and operation steps, across the checks of one node and across two nodes.
Compute each expected `node_id` from the body in the test through
`filament-canonical`, not through the reader.

For FR-346-AC-10, independently verify recursive child-type mismatch, nested
member-order refusal at that nested `members` array, nested-only omitted
dependency refusal at the relation node before joins, and a deep malformed
view that remains bounded by the package nesting limit. Strict-read bytes from
the production package encoder and compare the admitted typed tree and every
nested view target ID. Admit both a non-unit operation result with a view and a
unit operation result with `result_view: null`; refuse an unexpected result
view on a unit operation.

For FR-346-AC-7 and FR-154-AC-14, first admit an unchanged selected domain
document declaring `rebase(from, to)` with a frame entry that binds both
parameters. Separately admit `rebase(from, From)` with distinct parameter
identities ending in `from` and `From` and a frame entry binding both names;
the case-only difference must not be treated as a duplicate. Then change only
the original `rebase(from, to)` declaration: remove a parameter `name`,
make it null or non-string, make it empty or syntactically invalid, give it a
valid name that differs from its identity's last segment (including the other
parameter's name while retaining distinct identities), and repeat one
parameter identity. Every name mutation refuses `invalid_model_binding`/
`malformed-declaration` at the domain selection row; the repeated identity
refuses `invalid_model_binding`/
`conflicting-binding` there before either colliding name is checked. None
reaches the frame entry.

## Expected Results

The unmutated packages admit. Each mutation returns exactly the code, cause,
path and locus its criterion names and no package; a package with defects in
two steps or two checks reports the earlier one.

## Status

Partially implemented in `tests/it/checked_package_v2_abstraction_relation.rs`
(the existing FR-346-AC-1 to AC-10 cases and one lowering test that asserts no
AC) and the Rust spelling and body grammar unit tests in
`crates/filament-contract-model/src/checked_package/v2/rust_spelling.rs` and
`crates/filament-contract-model/src/checked_package/v2/mod.rs`. The new
FR-154-AC-14 selection-row refusals, collision precedence, and admitted
case-only name control remain planned; the existing parameter-name test still
asserts the former frame-entry refusal until the IR-571 code change lands.
