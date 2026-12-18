---
id: FR-354
title: "Project admitted runtime context from checked-package decisions"
type: FR
relationships:
  - target: ix://agent-ix/filament-contract-ir/StR-001
    type: traces_to
  - target: ix://agent-ix/filament-contract-ir/FR-038
    type: depends_on
  - target: ix://agent-ix/filament-contract-ir/FR-349
    type: depends_on
  - target: ix://agent-ix/filament-contract-ir/FR-352
    type: depends_on
  - target: ix://agent-ix/filament-contract-ir/FR-358
    type: depends_on
  - target: ix://agent-ix/filament-spec-language/FR-390
    type: references
  - target: ix://agent-ix/filament-spec-language/FR-103
    type: references
---
# FR-354: Project admitted runtime context from checked-package decisions

## Description

When a consumer builds the sealed runtime adapter for an admitted
`CheckedPackageV2`, Contract IR SHALL expose read-only, typed projections of
the package's selected type declarations, callable bodies and frames, dispatch
candidates and effective preconditions, units, enum members, and captured protocol semantic locations.
Contract IR SHALL return complete admitted facts or a typed refusal before exposing a
partial view. Contract IR SHALL neither create a second checker nor reconstruct FSL
`Scope` or `CheckedGraph`. FSL [FR-390](ix://agent-ix/filament-spec-language/FR-390)
owns runtime interpretation and supplied-state admission.

## Inputs

- An owner-admitted `CheckedPackageV2`, requested admitted node or model
  identity, and finite projection work limit.
- Where an Exact identity is required, the selected-document identity rows of
  [FR-352](./FR-352-project-admitted-exact-value-types.md), produced by the
  same FSL selection stage as the admitted package.
- For `project_selected_type_declarations`, the caller-owned mutable
  `NativeJoinBudget` of [FR-358](./FR-358-compose-native-identity-join-budget.md)
  for its checked admitted-type acquisition. This mandatory parameter is
  additional to the existing projection work limit; the latter continues to
  bound projection work, rather than silently creating a native join allowance.
- Additional FSL-stage rows for selected tuple declarations, source-owned
  declared units, enum declarations, and enum members. Each row carries the
  selected source/document identity, original declaration or member identity,
  admitted structural node identity, closed form, and the stage's Exact
  `NodeKey` or declared `UnitId` as applicable. An enum member row also names
  its selected enum declaration and case. These rows extend the stage's
  acquisition contract. The checked admitted-type join retains complete tuple
  and source-unit provenance privately in `SelectedExactIdentities`; the type
  declaration projection uses that same checked path and accepts an exactly
  equal previously joined row after revalidation. Standalone enum reads still
  consume their explicit declaration and member inputs. A required identity
  without its checked producer row SHALL refuse.
  A bare name or Exact key does not establish selection.
- For a model-owned operation anchor, the `SelectedOperationMemberRow` acquired
  under [FR-352](./FR-352-project-admitted-exact-value-types.md): full admitted
  anchor key, selected document, declaring model form and original model/member
  identities, and the stage's selected operation identity. The public callable
  read SHALL take this row through a typed admitted join; an absent row or an
  anchor outside a selected model SHALL return typed unavailable-witness.
- For an object type's own declared operations, producer-supplied selected
  operation facts from the same FSL selection as the admitted package. Each
  fact identifies the selected document, declaring object and original operation
  member, and carries the declared effect (`modifies`, `creates`, `deletes`,
  `deletes_scoped`). The admission-retained selected operation alone supplies
  its ordered parameter and optional result signature. FSL
  [FR-103](ix://agent-ix/filament-spec-language/FR-103) owns the declared effect;
  FSpec STD-640 carries that effect without a second signature witness.

## Outputs

- Public typed views of the admitted runtime context. An index built by FSL
  over these views is a lookup cache, not a new admission decision.
- A closed typed outcome identifying an absent, foreign, ambiguous, malformed,
  or unsupported selected join, or the exhausted limit and first failing
  locus. No outcome contains a partial authoritative table.

## Behavior

When the consumer requests the runtime type environment, Contract IR SHALL
project the complete selected composite and object declarations, effective
field identities and types, each object's own declared operations in declaration
order, inheritance edges, and unit identities needed by
semantic-value `TypeEnvironment`. It SHALL preserve [FR-352](./FR-352-project-admitted-exact-value-types.md)'s
selected-document and structural-key joins. For tuples, source-owned units,
and enums, Contract IR SHALL check each additional FSL-stage row against the
admission-retained selected source/document, original identity, node form,
and structural node; the opaque Exact identity remains a producer fact.
Contract IR SHALL reject a member row that names another enum declaration or case.
Contract IR SHALL reject one Exact identity claimed by competing selected nodes.
Contract IR SHALL return a typed refusal if any required declaration, member, parent, or unit lacks a unique witnessed
identity or a representable type. FSL may construct its `TypeEnvironment`
from the complete view, but Contract IR SHALL NOT claim that a newly constructed
environment was itself the producer's checked result.

For a selected object, the projection SHALL publish the object's own admitted
clock-place fields in a separate list in authored order. Each entry SHALL
preserve the original member identity, name, presence, declaring object node and
zero-based position among all of the object's authored fields. Only a clock-only
member type derived from the retained selected model document authorizes a
clock entry. This includes optional and collection clock places. Clock
references remain data fields. The projection SHALL omit clock places from its
effective and declared data-field lists. Existing supertype links identify the
declaring object of an inherited place. The projection SHALL retain the
original Exact refusal for any unsupported data field and the separate Exact
value-type read SHALL still refuse a plain Clock. The caller's work and storage
budget SHALL pay for clock-field reads and owned output before allocation.

For each selected object operation, Contract IR SHALL preserve its declaring
object and original member identity, admission-retained ordered parameter names
and projected types, admission-retained optional result type, and the FSL producer's declared effect, including
an intentionally empty effect. It SHALL join the producer operation fact to
the admission-retained selected document, object declaration and own operation
member; inherited visibility SHALL NOT change that declaring owner or duplicate
the operation as an own declaration on a subtype. Contract IR SHALL refuse a
missing, foreign, duplicate or conflicting producer fact, mismatched owner or
member, a producer row with no admission-retained own operation, or
unrepresentable admission-retained signature or producer effect before exposing
any partial type-declaration view. It SHALL NOT derive an effect from an
operation name, callable frame, state/frame node or default empty effect. Until the FSL producer
supplies the selected operation effect facts, an object with operations SHALL
return typed unavailable-witness; the admitted model signature alone does not
authorize a complete `ObjectTypeDeclaration`. The projection SHALL charge
bounded work for each operation, parameter and effect entry and preserve the
same result or refusal for equal admitted packages and their clones.

When the consumer requests callables, Contract IR SHALL expose a table keyed
by admitted callable and operation identities, with each callable's ordered
parameters, body handle, model context and admitted effect frame where
applicable. For a model-owned operation anchor, the callable read SHALL consume
the [FR-352](./FR-352-project-admitted-exact-value-types.md) stage row through
its public admitted join and SHALL refuse a missing, foreign or conflicting
row before returning a callable view. A source-declared operation anchor with
no selected model member SHALL return typed unavailable-witness. A pure
function node with no operation anchor needs no operation-member row.
A callable body handle SHALL resolve only to a term of that admitted package.
For ordinary source and table callables, that handle MAY name an admitted
expression or value node, including a directly returned parameter or literal.
The reader SHALL retain the node's admitted form without evaluating it.

The callable table SHALL preserve an intentionally empty operation frame and
distinguish it from a missing frame.
The table SHALL NOT treat a call expression or a similarly named declaration
as proof of a callable definition.

An admitted monitor-plan entry SHALL continue to require an expression body.
The selective source-function read SHALL return its charged work on success,
including an absent callable. A borrowed admitted monitor-entry view SHALL
provide a selective bounded callable read with the admitted root and entry
identities, ordered
parameter handles and expression body handle. This read SHALL inspect only the
selected entry and its referenced terms, without scanning unrelated graph nodes
or requiring operation-member rows. It SHALL return charged work on success and
report charged exhaustion one unit below the exact successful limit, without a
partial callable. These handles do not assert complete type closure.
Each projection visit is admitted against the private reader work limit before
it occurs. When the next visit would exceed that limit, the callable refusal
shall report the already admitted work and the locus of the unpaid visit.
Projection of a callable does not charge its subsequent checked application.

When the consumer requests dispatch, Contract IR SHALL expose the admitted
candidate set, its order and selection keys, and each candidate's effective
precondition body handle. It SHALL reject missing or competing selected joins
without choosing a candidate. The consumer SHALL evaluate those preconditions
at runtime; IR SHALL NOT evaluate them or infer a dispatch decision from names.
If the checked package does not retain a producer decision required by this
view, Contract IR SHALL return a typed unsupported outcome until FSpec and its
producer carry that fact. A newly inferred value is not an admitted decision.

### Inherited operation dispatch admission

For a captured dispatch row, Contract IR SHALL distinguish the call member's
static receiver declaration from the selected operation family's declaring
witness. Equality of these two declaration identities SHALL NOT be required
for an inherited operation. When the identities differ, admission SHALL join
both identities to the retained selected model, resolve the named effective
operation on the static receiver, and establish that the table's declaring
witness owns an operation in that same admitted redefinition family. Family
membership SHALL follow admitted inheritance and declared `redefines` edges;
matching operation names or a subtype relationship alone SHALL NOT establish
that join. An operation inherited unchanged and a most-derived redefinition
belong to their admitted family's original operation. The check SHALL use the
reader's bounded selected-model resolution and charge its inspection work to
the existing reader meter before exposing the row.

Admission SHALL require the captured receiver context to equal the call
member's static declaration, and the selected model SHALL establish that this
context conforms to the operation-family declaring witness. Each candidate's
original selected type SHALL conform to that family declaration; a candidate
need not conform to the narrower static receiver subtype. Candidate effective
operations SHALL reach the same declared family anchor through admitted
`redefines` links. Each traversed target SHALL be an actual retained operation
member declared by an ancestor of the redefining operation's owner in the same
selected document; the existence of a member identifier alone SHALL NOT
establish a valid edge. The bounded walk SHALL refuse absent, wrong-kind or
unrelated-owner targets and cycles rather than treating them as family
membership. Work exhaustion SHALL propagate the existing selected-model
reader exhaustion and owner locus without resetting the meter or returning a
partial family result.

Admission SHALL preserve the call member's static declaration, the table's
selected declaring witness, the receiver context, and each candidate's exact
selected-operation witness. It SHALL NOT repair either identity, choose a
candidate, or re-link a dispatch table. Existing direct-operation joins and
application, occurrence, candidate-key uniqueness, body and precondition
checks remain required. A mismatched table witness outside the selected operation family,
including an unrelated same-named operation or a mismatch with no inherited
family relation, SHALL refuse `InvalidPackage` with cause `InvalidValue` at
`/checked_term_data/dispatch_tables/{row}/operation`, before returning an
admitted dispatch view.

When the consumer requests units, Contract IR SHALL expose each selected
unit's witnessed identity, dimension, target unit, exact scale and offset, and
the admitted links needed to form a semantic-value `UnitTable`. It SHALL keep
declared and derived identities distinct. When the consumer requests enum
members, Contract IR SHALL expose the selected enum declaration, ordered flag,
case order, and each member's witnessed identity and position, sufficient to
form a semantic-value `EnumMemberIndex`. Neither view SHALL derive identity
from case text or display names.

When a consumer requests a protocol semantic location, Contract IR SHALL
borrow the canonical producer-captured row keyed by exact local application,
source occurrence and per-term ordinal from the admitted checked-term sidecar.
Admission SHALL refuse an omitted required term mapping with the exact FSpec
FR-322/STD-614 invalid-package outcome; it SHALL NOT invent a required-term
census from graph shape or source text. Admission SHALL validate local application and source-occurrence joins, sorted
unique per-term keys, the closed origin and canonical child ordinals under
FSpec FR-322/STD-614. A row preserves its named type-declaration or protocol
attempt origin and complete child-index path. The read SHALL distinguish an
absent sidecar from a present sidecar missing the requested row, and SHALL
bound work before returning a complete borrowed row. It SHALL NOT infer a
location from a source region, display name or sibling term.

All projections SHALL use admission-retained typed graph and selected-document
facts. They SHALL NOT parse source or wire again, attach an arbitrary source
package, broaden the package's admitted vocabulary, or hide absent producer
facts behind default values. Contract IR SHALL bound projection work and report
exhaustion before disclosing an incomplete authoritative view. Equal admitted
packages and equal selected identity rows SHALL return equal views or equal
typed outcomes.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-354-AC-1 | With the FR-352 and additional FSL-stage rows for selected tuples and source-owned units, and the required FSL producer facts for object operations, a public IR-model read supplies complete record, tuple and object declarations, effective fields, ancestry, own object operations and units from which FSL constructs the expected `TypeEnvironment`; no source or JSON is reparsed. Before a required producer fact exists, the corresponding request refuses rather than claiming a complete view. | Test |
| FR-354-AC-2 | A missing, foreign, duplicated or conflicting selected declaration, field, parent or unit identity, including an additional tuple or source-unit row, returns a named typed outcome before any partial type-environment view; matching display names do not make a join. | Test |
| FR-354-AC-3 | Given a matching FR-352 `SelectedOperationMemberRow`, the callable projection returns each selected model-owned operation's ordered parameters, admitted body handle, context and frame, including an intentionally empty frame; a pure function can be read from its admitted node without that row. A source-function read reports charged work on success, including an absent callable. A missing or conflicting model-member row, a source-declared operation anchor without its own producer witness, a dangling body, wrong owner or absent required frame returns a typed outcome without a callable view. | Test |
| FR-354-AC-4 | The dispatch projection preserves every admitted candidate in producer order with its effective precondition term reference; a missing or ambiguous candidate/precondition join refuses without choosing a candidate or evaluating a predicate. | Test |
| FR-354-AC-5 | With FSL-stage unit rows for source-owned declarations, a selected root and converted unit yield exact dimension, target, scale, offset and witnessed identity sufficient for `UnitTable`; absent rows, a dangling target, foreign identity or unresolved conversion return a typed outcome without a partial resolver. | Test |
| FR-354-AC-6 | With FSL-stage enum declaration and member rows, an ordered and an unordered selected enum each yield exact case order, member identity and position sufficient for `EnumMemberIndex`; absent, duplicate, mismatched-case or foreign member witnesses refuse before any partial index. | Test |
| FR-354-AC-7 | Repeated bounded reads of an admitted package and its clone agree; a selective admitted monitor-entry callable read returns its entry identity, ordered parameter handles and expression body handle with charged success work, without scanning unrelated graph nodes or claiming complete type closure. The exact successful work limit admits; a limit one below reports charged work and locus without a partial view, source recheck, wire reparse or stack growth with term depth. | Test |
| FR-354-AC-8 | Public API and dependency inspection finds the runtime projections in IR model, no FSL `Scope`, `CheckedGraph`, evaluator, supplied-state admission or mirror expression type in IR, and no claimed success for a producer decision absent from the package. | Inspection |
| FR-354-AC-9 | Captured protocol semantic location reads preserve the exact application, occurrence, per-term ordinal, closed origin and child path; two terms sharing one application occurrence remain distinct. Foreign, absent or non-application targets, missing source occurrences, duplicate keys and malformed origin or ordinal shapes refuse before admission. An absent sidecar and an absent selected row return distinct typed outcomes; a bounded read returns the complete borrowed row at its exact work limit and reports charged exhaustion one below without a partial value or source-region inference. | Test |
| FR-354-AC-10 | A selected `Ledger` with own `pay` and `payTaxed` operations (the FSL `child_composite` signature pattern) exposes them in declaration order with their selected declaring owner and original member identities, ordered typed parameters, optional result and producer-declared effects, including an empty effect and a nonempty effect in the test case, sufficient for FSL `ObjectTypeDeclaration::with_operations`; inherited visibility does not change ownership or add an own operation to the subtype. | Test |
| FR-354-AC-11 | A missing, foreign, duplicate or conflicting operation/effect fact, wrong document, owner or member, a producer row with no admission-retained own operation, or unrepresentable admission-retained signature or producer effect returns a named typed outcome without any partial declaration view; an admitted signature without the required producer effect fact refuses. The operation signature comes only from the admission-retained selected `OperationDecl`; the FSpec STD-640 producer effect row contains no parameter or result signature to compare. Repeated bounded reads of the admitted package and its clone agree, and a limit one below the charged work reports exhaustion without a partial view. | Test |
| FR-354-AC-12 | A strictly admitted ordinary source function whose body directly references a parameter or literal value returns that admitted Value node as its callable body through source_callable and the general callable table; an expression body remains valid. The selective read reports its charged work and succeeds at that exact limit, refuses one below with WorkLimit, charged work and the selected function locus, and agrees across a package clone. A body reference to a scalar type or foreign-owned value refuses with MalformedBody. An admitted monitor-plan entry still accepts only an expression body. | Test |
| FR-354-AC-13 | A genuine inherited call whose operation member names static receiver `Sub` while its captured table names the selected `ConfigVersion` operation-family witness admits through the strict reader. Its public dispatch view preserves both distinct identities, receiver context `Sub`, the complete producer candidate order and each candidate's exact selected-operation witness. A genuine `ConfigVersion` family candidate remains admitted although it is not a subtype of the narrower static receiver `Sub`. A direct call with equal declaration identities continues to admit. | Test |
| FR-354-AC-14 | Changing only that captured table's declaring witness to an unrelated selected declaration with a same-named operation refuses `InvalidPackage` with cause `InvalidValue` at `/checked_term_data/dispatch_tables/0/operation`; it returns no admitted package or dispatch view. Names alone cannot satisfy the family join. | Test |
| FR-354-AC-15 | A table witness that differs from the call member's static declaration without an admitted inherited operation-family relation refuses `InvalidPackage` with cause `InvalidValue` at `/checked_term_data/dispatch_tables/0/operation`. In particular, merely making its declaration an ancestor with a same-named independent operation cannot replace the declared operation/redefinition-family join. | Test |
| FR-354-AC-16 | A retained redefinition link to a field, to an operation outside the redefiner owner's ancestry, or into a cycle cannot authorize a mismatched table witness and refuses `InvalidPackage` with cause `InvalidValue` at the row's `operation` pointer. A valid multi-hop operation-family join succeeds with sufficient reader work; one unit below its measured successful work allowance returns the existing typed reader exhaustion with its selected-model owner locus and no admitted package. | Test |
| FR-354-AC-17 | A selected object with ordinary fields and required or optional clock places projects its data fields and separate clock entries, each with original identity, name, presence, declaring object node, and authored position. Clock-only collection fields are clock places and clock references remain data fields. Inherited places are available on their declaring object. | Test |
| FR-354-AC-18 | A purported clock mark cannot override an admitted data field. Unsupported data fields retain the existing refusal code, locus and field projection charges. A separate Exact request for a plain Clock still refuses. | Test |
| FR-354-AC-19 | Clock-place field projection charges the caller's existing budget for each read and allocation. At the exact successful work and storage limits the complete view is available, and one unit below either limit returns typed exhaustion without a partial view. | Test |

## Dependencies

- [FR-038](./FR-038-consume-checked-package-v2.md) owns V2 reader admission and
  selected package closure.
- [FR-349](./FR-349-retain-typed-checked-v2-terms.md) owns typed retained terms.
- [FR-352](./FR-352-project-admitted-exact-value-types.md) owns Exact type and
  selected identity joins; its remaining obligations precede complete AC-1.
- FSL [FR-390](ix://agent-ix/filament-spec-language/FR-390) owns the sealed runtime
  adapter and evaluation. FSpec FR-322 owns any producer decision not retained
  by the current checked package.
- FSL [FR-103](ix://agent-ix/filament-spec-language/FR-103) owns the declared
  operation effects. The FSL producer must expose those selected facts with
  object/member provenance before IR can satisfy operation-bearing AC-1 and
  AC-10/AC-11; the current checked-package model carries no operation-member effect.
- FSpec STD-640 owns the checked-package operation-effect carrier and its
  producer provenance. IR-1226 depends on that carrier; no effect-bearing read
  is complete before it is produced and admitted.
