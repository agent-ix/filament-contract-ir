---
id: PLAN-009
title: "Deliver the complete-V1 exact Contract IR and backend chain"
type: Plan
status: active
relationships:
  - target: ix://agent-ix/filament-contract-ir/issues/99
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-035
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-036
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-037
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-038
    type: references
  - target: ix://agent-ix/filament-contract-ir/issues/106
    type: references
---
# PLAN-009: Deliver the complete-V1 exact Contract IR and backend chain

## Source Authority

The accepted QSpec is the semantic
source for AD-004, AD-010, FR-195 through FR-197, I12, I13, I16, I19,
and TC-217 through TC-219. This plan does not amend Quire grammar, model, or
protocol authority. Closed Contract IR #69/#82–#86 and #95 are retained as
evidence for their exact bounded profiles and common output seam; they are not
reopened or generalized by implication.

## Dependency DAG

No consumer may start an implementation interface before its direct producer
has merged its reviewed contract. Each ticket runs its own scoped spec cycle if
it introduces a new representation, correspondence, or compatibility promise.

## Capability Allocation and Disposition

| Capability | Contract / interface | Producer | Consumer / ticket | Current disposition |
| --- | --- | --- | --- | --- |
| V1-BACK-001 | QSpec FR-031, I12/I13/I19 | Contract IR #100 | runtime #16, codegen #48 | planned exact lowering; no new artifact in #99 |
| V1-BACK-002 | QSpec FR-031, I12/I13/I19 | Contract IR #100 | runtime #16, codegen #48 | planned exact lowering; no new artifact in #99 |
| V1-BACK-003 | QSpec FR-030, I12/I13/I19 | Contract IR #100 | runtime #16, codegen #48 | planned exact lowering; no new artifact in #99 |
| V1-BACK-004 | QSpec FR-195, I12/I13/I19 | Contract IR #100 | runtime #16, codegen #48 | planned exact lowering; refusal is per item |
| V1-BACK-005 | QSpec FR-196, I13/I19 | codegen #49 | codegen #50 | requires model bound or exact encoding; no approximate harness |
| V1-BACK-006 | QSpec FR-197, I13/I19 | codegen #50 | runtime #16 | canonical replay only; mismatch is parity failure |
| V1-BACK-007 | QSpec FR-120, I12/I16 | #55 OCL | #58/#101 | output only; preservation/conditional/unrepresented/refused record |
| V1-BACK-008 | QSpec FR-120, I12/I16 | #56 SysML/KerML | #58/#101 | output only; preservation/conditional/unrepresented/refused record |
| V1-BACK-009 | QSpec FR-120, I12/I16 | #57 FRETish | #58/#101 | output only; preservation/conditional/unrepresented/refused record |
| V1-BACK-010 | QSpec FR-125, I12/I16 | #55/#56/#57 | #58/#101 | output only; target parser acceptance is not equivalence |
| V1-BACK-011 | QSpec FR-121, I12/I16 | #55/#56/#57 | #58/#101 | explicit source-bound loss accounting |
| V1-BACK-012 | QSpec FR-019, I12/I16 | #55/#56/#57 | #58/#101 | deterministic derived package; never source authority |
| V1-BACK-013 | QSpec FR-052, I12/I16 | #55/#56/#57 | #58/#101 | exact pins and output-map qualification |
| V1-BACK-014 | QSpec FR-019, I12/I13/I19 | Contract IR #100 | runtime #16, codegen #48–#50 | identity-preserving cross-backend contract |

`planned` records incomplete delivery, never implementation support. At runtime
and provider boundaries, every non-representable item must instead receive the
terminal disposition named by FR-035 or FR-036 and no artifact.

## Work Packages

| Order | Ticket | Owning repository | Required evidence before successor |
| --- | --- | --- | --- |
| E00 | Contract IR #99 | filament-contract-ir | AD-003, FR-035–037, TC-044–046, this plan, accepted self review |
| E01 | Contract IR #100 | filament-contract-ir | ✅ merged #104: strict I04 reader, complete node-family lowering, independent per-item records and TC-044 evidence |
| E01b | Contract IR issue #106 (PR #107/#108) | filament-contract-ir | FR-038 and TC-048/TC-050: strict CheckedPackage V2 reader with nominal identity re-derivation, typed version refusal and per-item V2 lowering against the QSpec I04 contract |
| E02 | runtime #16 | filament-contract-runtime | exact oracle outcomes over the merged ContractPackage |
| E03 | codegen #48 | filament-contract-codegen | deterministic oracle artifacts and accounting |
| E04 | codegen #49 | filament-contract-codegen | exact bounded Kani harnesses and pins |
| E05 | codegen #50 | filament-contract-codegen | canonical replay/parity evidence |
| E06 | #55/#56/#57/#58/#40 -> #101 | Contract IR plus consumers | output records, coverage, exact pins, cross-backend qualification |

## Exit Criteria

- Every V1-BACK row has a single producer, direct consumer, test/corpus control,
  and terminal per-item outcome vocabulary.
- No ticket treats a source, model, bound, artifact, target parse, or sibling
  result mutation as an approximation or an implicit success.
- Generated OCL, SysML/KerML, and FRETish remain outputs only.
- The complete corpus and cross-backend qualification retain unexecuted and
  unavailable work as visible gaps rather than deferrals or success claims.
