---
id: TC-050
title: "CheckedPackage V2 items lower independently with exact correspondence"
type: TC
relationships:
  - target: ix://agent-ix/filament-contract-ir/FR-038
    type: verifies
  - target: ix://agent-ix/filament-specification/TC-217
    type: references
---
# TC-050: CheckedPackage V2 items lower independently with exact correspondence

## Description

Verify FR-038-AC-6 (FSpec FR-195-AC-1 through FR-195-AC-5) and FR-038-AC-39
through FR-038-AC-41, FR-038-AC-73, FR-038-AC-308 and FR-038-AC-309
with the admitted V2 package API.

## Test Procedure

Lower every node of the in-repo all-families and nominal fixtures under a
profile supporting every tag. Lower a mixed request holding a supported node,
an absent key, a node reaching an unsupported tag, an unbounded integer type
under a bounds-required profile, the same type with a bounding domain, and a
request past the work limit. Repeat the supported request alone.

## Expected Results

Each supported node lowers with its exact source-map entries, semantic type,
reachable dependencies, bounding domains and reachable claims. The complete
V1 package has exact canonical bytes and no digest field. Each other request returns exactly its
`invalid_input`, `unsupported`, `requires_bound` or `failed` record without a
node, and the supported sibling's record equals its stand-alone record.

## Literal type annotations are not value types (FR-038-AC-39)

Under a bounds-required profile, lower `x + 1` over a parameter `x` typed at an
`integer_range` domain over `integer`; every literal carries its FR-322 `type`,
so the parameter's name literal names the unbounded `text` type. Lower a
parameter typed at an unbounded `integer`, and one typed at `rational`.

The first request lowers, with the domain in `bounds` and the `text`
annotation in `dependencies`. The other two return `requires_bound` naming the
type the parameter is typed at, never an annotation.

## Positions and recursion (FR-038-AC-40, FR-038-AC-41)

Under a bounds-required profile, lower `{n: Integer, k: Int[0,9]}`,
`Sequence<Integer>[0,3]` beside `Int[0,9]`, and `(x + 1) + n` with `x` typed at
`Int[0,9]` and `n` typed at `integer`; lower `Sequence<Boolean>[0,3]` and a
record of bounded collections and ranged fields. Lower a recursive record whose
fields are all bounded and whose nodes share one `recursion_group`.

The first three return `requires_bound` naming `integer`; the bounded ones
lower. The recursive record returns `requires_bound` naming the least offending
node key.

## Quantity positions (FR-038-AC-73)

Under a bounds-required profile, lower a record whose field is typed at a
`unit` node, a parameter typed at a `compound_unit` node, and
`Sequence<Quantity>[0,3]` whose element type is a `unit` node. From the
published FSpec FR-322 `Quantity<u, C>` form, lower three separate positive
value positions declared at self-typed `scalar_type`/`carried_quantity` nodes:
a record field with an admitted `integer_range` carrier, a parameter with an
admitted `decimal_range` carrier, and a record field with an admitted
`rational_range` carrier. Lower a record with both a field declared directly
at the integer-carried field's `unit` and a field declared at that carried
quantity. Lower a `unit` declaration and a
`compound_unit` node as requested nodes, a record with no quantity position
whose closure reaches a unit only as a `literal.type` annotation, and an
application whose `result_type` is a quantity over parameters typed at the
carried quantity.

The first three return `requires_bound` naming the exact `unit` or
`compound_unit` node at the offending position. Each of the three
carried-typed controls lowers. The mixed record returns `requires_bound` naming its
directly used `unit`, despite the bounded carrier elsewhere in its closure. The
requested nodes, the annotation-only record and the application lower.

## Shared closure work (FR-038-AC-308)

Admit a graph with K distinct requested leaves over one shared R-node closure.
Use at least three values each for K and R, including K=2,4,8 and R=4,8,16.
Count body grammar validations during admission and lowering separately from
the contractual per-request visit limit. Admission validates each body once;
lowering validates none again and reuses the retained graph. Compare each
record's outcome, visit count, dependencies, bounds, claims and canonical
bytes against the equivalent single-request result and the unchanged golden
output. Repeat with a grouped recursion component and a work limit that stops
inside the shared closure. The cache may reduce parsing but must not discount
any request's counted node, term or edge visits.

For FR-038-AC-309, call `lower_independent_records` on that shared-closure
package. Assert one component-closure build, zero additional body validations,
input-order records and exact equality to the separate one-key `lower` records.
