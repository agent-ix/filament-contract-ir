---
id: FR-380
title: "Expose admitted typed scalar claims for exact SMT negotiation"
type: FR
relationships:
  - target: ix://agent-ix/filament-contract-ir/StR-001
    type: traces_to
  - target: ix://agent-ix/filament-contract-ir/FR-038
    type: depends_on
  - target: ix://agent-ix/filament-contract-ir/FR-349
    type: depends_on
  - target: ix://agent-ix/filament-contract-ir/FR-049
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-050
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-054
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-036
    type: references
  - target: ix://agent-ix/filament-contract-ir/AD-007
    type: references
  - target: ix://agent-ix/filament-specification/FR-349
    type: references
  - target: ix://agent-ix/filament-spec-language/FR-1065
    type: references
  - target: ix://agent-ix/filament-contract-codegen/FR-058
    type: references
---
# FR-380: Expose admitted typed scalar claims for exact SMT negotiation

## Description

When a consumer requests one admitted scalar claim for SMT negotiation,
Contract IR SHALL expose the original typed claim selection and its exact
capability, type, extent and definition facts, or the first typed located
refusal. Admission is structural and semantic-input validation; it is not an
SMT encoding, solver verdict, native evaluation or proof certificate.

## Inputs

One reader-admitted checked-package/v2 and its admitted dependency closure;
the exact requirement item/occurrence and claim selection; caller limits and
cancellation; and, when the consumer uses contract-package lowering, the
selected lowering profile and exact context roots/occurrences supplied by
the producer/driver. No source display string or independently constructed
JSON body substitutes for an admitted selection.

## Outputs

Read-only typed projections of the selected claim, its operation and ordered
operands, parameters and original domains, profiles, ordered selected law
definitions, dependencies, result type/bound and conversion context,
occurrence and path guards; or an existing typed admission, selection,
unsupported, requires-bound, resource or cancellation result with the original
item and locus. New wire members and parallel semantic identity schemas are
outside this requirement.

## Behavior

### Identity and typed reads

Contract IR SHALL validate the supplied claim against the same admitted
package and dependency selections using the existing package/node and
occurrence identities. The selection SHALL preserve requirement kind/mode,
request position, node/role/ordinal, target function or application, result
type/bound and optional conversion occurrence. Raw indexed ids from different
package/source/output frames, source spans and equal display names SHALL NOT
be treated as interchangeable identity.

The public projection SHALL expose declared parameters in authored order with
their admitted identities and exact types/domains, and each operand in checked
operand order using [FR-349](./FR-349-retain-typed-checked-v2-terms.md)'s typed
bodies and [FR-054](./FR-054-admitted-scalar-operand-projection.md)'s operand
reads. Integer literal magnitude and sign SHALL remain exact, including
values outside native machine integers. Bounded integer endpoints remain
inclusive; unbounded `Integer` SHALL remain unbounded. Definition identities,
law order, profile selections and dependency references SHALL come from the
admitted operation/package, not consumer parsing of display text or a default
law supplied by the SMT backend.

For lowered contract-package inputs, IR SHALL retain the exact independent
feature-accounting disposition for every selected application and context
root. Result context follows
[FR-049](./FR-049-admitted-scalar-result-context.md); guards follow
[FR-050](./FR-050-admitted-scalar-path-guard-context.md), retaining source-frame
correspondence, occurrence, polarity and outermost-first order. No reverse
graph search may invent an enclosing conversion or guard. IR validates
structure and correspondence; only FSL's checked record and the driver's
faithful per-item mapping authorize guard membership/order. A consumer-supplied
list of separately valid guards alone does not prove that association.

### Exact capability and refusal facts

IR SHALL expose the declared Boolean/mathematical-integer scalar forms
needed by FSL [FR-1065](ix://agent-ix/filament-spec-language/FR-1065): authentic
scalar-operation div/rem/mod claims with unbounded Integer result, Boolean
and integer literals/reads, nonrecursive local bindings, negation/addition/
subtraction/literal-times-term multiplication, integer comparison, Boolean
connectives and lazy if in total linear operands and reachability guards.
Bounded result claims, nonliteral multiplication and division-dependent
operands/guards retain distinguishable typed facts for exact unsupported
negotiation, rather than being silently accepted by this initial slice. The projection
retains selected Euclidean, floor or truncating div/rem definitions and the
independent Euclidean mod identity without interpreting them as host integer
instructions. Missing, conflicting, foreign or incompatible definition facts
retain their reader's invalid-input cause and locus, before a successful view.

IR SHALL distinguish a malformed/unbound claim from a valid claim outside
the consumer's declared form set. The former retains invalid input and the
offending typed identity; the latter exposes unsupported form and occurrence
facts for the provider's existing warning/accounting. A profile demanding a
finite bound on unbounded Integer retains requires-bound when a bound can be
supplied; it SHALL NOT manufacture a range, truncate a literal, rewrite a
definition or relabel it as a supported bounded item. A mathematical-integer
profile accepting unbounded inputs SHALL NOT require a machine bound solely
because the finite Kani path does. Profile-specific negotiation remains the
provider's [FR-036](../../kani/functional/FR-036-exact-backend-negotiation-and-emission.md)
responsibility; an IR structural view alone does not assert supported execution.

Quantifiers, recursive/user calls, rational/decimal/float/text, options,
collections, object/state/history and temporal forms remain distinguishable
typed forms. A valid one outside this first scalar provider slice is not
invalid checked-package input merely because the scalar encoder refuses it.
IR SHALL preserve it for its owning consumer or return its exact selected
profile refusal. General unbounded-quantifier admission/provider work and
SMT/runtime parity remain required beyond this scalar slice; a scalar
negotiation receipt supplies neither implementation nor qualification credit.

### Failure order, budgets and owner boundary

IR SHALL apply ordinary package admission and its first diagnostic before a
claim view; then exact selection/correspondence checks before capability/form
and extent decisions. Ordered parameter/operand/guard reads SHALL report the
first failure in retained order, preserving node/occurrence and original code,
cause and locus with no partial successful view. A failure for one selected
item SHALL NOT shift another request index or rewrite another item's facts.
An admitted but unsupported term SHALL NOT disappear from accounting.

IR SHALL run typed projection under the existing caller-owned IR `Bounds`, `StorageBudget` and
visit limits, honor cancellation, and return an `Incomplete` visit outcome and each typed `Stop`
(cancellation, value limit, storage bound, allocation failure) distinctly from unsupported semantics. Limits SHALL NOT
change original Integer domains or definitions. Solver process budgets belong
to CG; symbolic encoding, exact model decoding, native replay, certificate
checking and final settlement belong to FSL. No IR solver launcher, evaluator,
SMT printer, proof checker or production dependency on FSL/CG is introduced;
[AD-007](../../assurance/AD-007-cross-repo-dependency-graph.md)'s acyclic boundary
remains normative.

## Acceptance Criteria

| ID | Criteria | Verification |
| --- | --- | --- |
| FR-380-AC-1 | An external consumer reads a genuinely reader-admitted DIV-14 scalar item through public typed views and obtains the original item/occurrence, function/application, result context, profile, selected division definition, dependency selections and declaration-order parameters. Unbounded Integer and signed values above 2^100 remain exact. No JSON-key or debug-text interpretation supplies the view. | Test |
| FR-380-AC-2 | Changing the package selection, node, role, ordinal, result context, dependency or parameter binding to one absent from that admitted selection returns the first typed located selection error without a partial view. Two valid items sharing an expression remain distinct by their original occurrence/context. Cross-frame raw index collisions cannot authorize a selection. | Test |
| FR-380-AC-3 | Euclidean, floor and truncating div/rem project their exact admitted law selections; mod projects its independent Euclidean identity. Missing/conflicting/foreign/incompatible definitions retain admission failure. IR exposes the facts without selecting a default law or computing the quotient. | Test |
| FR-380-AC-4 | The declared scalar syntax is distinguishable from admitted quantifier, recursive, rational, option, collection, object/state and temporal forms. Scalar-only profile refusal preserves unsupported-form and occurrence, while malformed input remains invalid. A bounded-only request over Integer keeps requires-bound; an unbounded mathematical-integer request does not acquire an artificial interval. | Test |
| FR-380-AC-5 | Lowered source/output ids differing in raw index still select the exact FR-049 result and FR-050 ordered guard contexts. A missing/non-lowered conversion or guard retains its original disposition; opposite guard polarity remains opposite; separately valid guard substitution does not acquire FSL-checked membership from IR alone. | Test |
| FR-380-AC-6 | Typed reads preserve the selected semantic domain and original sibling positions. A value, discrete stage, cancellation or physical stop returns its original typed cause and publishes no partial view. | Test |
| FR-380-AC-7 | Dependency and public-boundary inspection finds only IR-owned admitted types/read-only views here: no FSL/CG production edge, SMT query printer, solver process, model decoder, native evaluator or proof checker. Existing checked-package and contract-package wires are unchanged. | Inspection |

## Dependencies

[FR-038](./FR-038-consume-checked-package-v2.md) owns admission order and
diagnostics; [FR-349](./FR-349-retain-typed-checked-v2-terms.md) owns typed
terms. FSL [FR-1065](ix://agent-ix/filament-spec-language/FR-1065) owns scalar
encoding and replay; CG [FR-058](ix://agent-ix/filament-contract-codegen/FR-058)
owns linked execution and evidence. FSpec FR-349 owns the exact provider
contract. This specification neither registers a backend nor claims runtime
qualification.
