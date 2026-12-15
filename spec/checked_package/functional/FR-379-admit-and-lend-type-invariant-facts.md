---
id: FR-379
title: "Admit and lend checked type-invariant facts"
type: FR
relationships:
  - target: ix://agent-ix/filament-contract-ir/StR-001
    type: traces_to
  - target: ix://agent-ix/filament-contract-ir/FR-038
    type: depends_on
  - target: ix://agent-ix/filament-contract-ir/FR-358
    type: depends_on
  - target: ix://agent-ix/filament-specification/FR-832
    type: references
  - target: ix://agent-ix/filament-specification/FR-208
    type: references
---

# FR-379: Admit and lend checked type-invariant facts

## Description

The V2 checked-package reader and canonical writer SHALL implement the optional
`type_invariant_forms` carrier defined by FSpec FR-832, without changing the
package version, reconstructing compiler typestate or parsing clause text.

## Behavior

The shared public row type owns exactly `owner`, `clause`, `body`,
`self_parameter` and `applies_to`. The canonical writer preserves absence,
present emptiness and row order. Strict closed-shape decoding precedes semantic
joins. A present table is admitted wholly or not at all.

After ordinary package and checked-term-data validation, and before the final
FR-378 correlation admission, the reader SHALL check owner, declared clause
role and row order, receiver, Boolean body, exact effective applicability and
complete selected-model coverage in FR-832 order. It SHALL preserve FR-832's
refusal codes, causes and member pointers. Guard, operation pre/postcondition
and clauses in valid carried languages other than `filament` are not invariant rows. Inherited invariants retain
their declaring owner, clause and receiver.

`filament` is the exact checked clause-language wire value. The reader SHALL
refuse a selected type's clause with the old bare `quire` language, an
unapproved alias (`fsl`, `Filament`, `QUIRE`), an empty language or an unknown
bare name as
`invalid_model_binding`/`malformed-declaration` at its `language` member,
including an old-only or mixed-language clause list, whether the invariant
table is absent, empty or populated. The reader SHALL NOT translate that
language or treat it as a carried language. Admitted languages are exactly
`filament`, `ocl`, `sysml`, `fretish`, or a namespaced language matching
`[a-z0-9][a-z0-9.-]*:[A-Za-z0-9][A-Za-z0-9._-]*` in its entirety.
The authored clause list is checked even for event types whose clauses are
not retained as model members. A state-machine transition guard is the string id of a clause in the machine (FR-208), so
the referenced clause SHALL name `filament`. Other spellings are
not aliases for the checked language. Existing declaration-refusal order
and cumulative read charging still apply.

The reader SHALL fund every row, selected declaration, inheritance edge,
identity comparison and retained reference before its work or retention through the
strict read's existing cumulative FR-358 budget. No table creates a new
allowance. The public funded read SHALL borrow original admitted row and body
data, return `None` for unavailable facts and `Some` for a complete table,
including an empty one, and preserve original cancellation and first denial.
It SHALL NOT require a source graph, copy a second expression graph or grant
new observation or object-read permissions.

For exact canonical re-encoding, the package SHALL expose its admitted
`type_invariant_forms` wire slot as an O(1) borrowed optional row slice,
preserving absence, present emptiness, row order and original row addresses,
without validation, allocation, budget use or checked semantic meaning;
`type_invariant_forms_with_budget` remains the sole semantic reader.

This provider step does not implement producer emission or invariant execution
at runtime value paths; those remain the consumers' separate obligations.

## Acceptance Criteria

| ID | Criteria | Verification |
| --- | --- | --- |
| FR-379-AC-1 | Closed typed encoding/reading distinguishes absent from complete empty and nonempty tables; rejects null, non-array, missing/extra members, empty clause/applicability and malformed references; encoding preserves supplied rows and ordinary node identities. | Test |
| FR-379-AC-2 | Producer-compatible selected Money/NonNegative and TaxedMoney data admits with the original owner, clause, Boolean body and receiver, and exact inherited applicability; guard, operation-contract and other-language clauses are excluded. No source graph or source files are required. | Test |
| FR-379-AC-3 | Dangling owner/body/clause, wrong owner/role/receiver, non-Boolean body, missing/extra applicability, duplicate/reversed rows and incomplete coverage refuse in FR-832 order with the prescribed code, cause and pointer. An earlier ordinary defect wins; no partial table is exposed. | Test |
| FR-379-AC-4 | The original cumulative strict-read budget admits at its measured exact allowances and denies the first unpaid charge one unit below with its paid prefix. Repeated funded accesses advance that same allowance, lend original row/body addresses and preserve cancellation without a new grant. | Test |
| FR-379-AC-5 | The exact `filament` language admits for a checked invariant and for the clause a state-machine guard id references; an unknown guard clause id refuses `missing_name`, and a guard that is not a string refuses malformed. Old-only and mixed `quire` clause lists, the aliases `fsl`, `Filament`, `QUIRE`, empty/unknown bare languages and malformed namespaced languages refuse `invalid_model_binding`/`malformed-declaration` at the invalid clause's `language` member, including event types and absent or empty invariant tables; a guard-referenced clause using `quire` refuses. `ocl`, `sysml`, `fretish` and valid namespaced languages remain excluded from invariant rows. An earlier ordinary package defect retains precedence. | Test |

| FR-379-AC-6 | The encoding-only accessor borrows the admitted optional wire slot in O(1), without validation, allocation, budget use or checked semantic meaning. It preserves absent, present-empty and populated slots, original row order and addresses; each populated row is the same row lent by the funded semantic reader on that package. Encoding the borrowed slot preserves the complete admitted canonical bytes and ordinary node identities. | Test and Inspection |

## Change record

QSL-4081 adopts the approved `filament` wire language with no old-name alias.

## Dependencies

- FR-038 owns the package read, writer, selected owners and ordinary body rules.
- FR-358 owns the one native allowance; FR-832 owns the carrier and joins.
