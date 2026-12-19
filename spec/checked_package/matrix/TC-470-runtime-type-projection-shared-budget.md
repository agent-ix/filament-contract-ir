---
id: TC-470
title: "Bounded execution for runtime type projection"
type: TC
relationships:
  - target: ix://agent-ix/filament-contract-ir/FR-360
    type: verifies
---
# TC-470: Bounded execution for runtime type projection

## Description

Verify that runtime type projection, monitor-closure, nominal and selected
unit-definition reads use one caller-owned Exact `Bounds` and one live
`StorageBudget`, reserve storage before any reachable IR-owned allocation, and
preserve admitted facts within the measured bounds.

## Test Procedure

Using strict reader-admitted fixtures with selected source and model type
declarations, selected members, nominal rows, and a selected unit conversion
closure, invoke each public runtime projection, monitor-closure, nominal-read,
and unit-definition path with ample limits and record the successful value, the
discrete visits admitted and the peak live storage. Repeat each operation with
exactly the measured storage bound and visit limit, then with each reduced by
one in turn, and with a cancelled handle. Include runtime-reachable member
types that exercise `element_type` and `slot_type`, including a unit-bearing
member that requires unit-string formatting. Exercise a refusal that has no
remaining storage for an owned diagnostic locus and expect the original
storage stop. Inspect these entry-point
signatures and the call graph: their helper variants must reserve from the
caller's storage owner directly, without routing storage through
`model_members::Budget` or a private meter. Confirm that `model_fields`,
`model_operations`, semantic operation, state, `step_relation`,
`comparison_operands`, `model_tuple_position_type`,
`model_variant_payload_member_type`, and `read_enum_index` remain unchanged and
outside the audited runtime/closure call path.

## Expected Results

Every exact-limit operation returns the same complete runtime view and typed
semantic result as the ample-limit operation. A one-below storage bound returns
`Stop::Physical(WorkspaceLimit)` before the allocation, a cancelled handle
returns `Stop::Cancelled`, and a one-below visit limit reports the visit
denial; none exposes a partial view and each leaves the owner at its prior live
bytes. A refusal whose diagnostic locus does not fit returns the original
storage stop and allocates no owned locus.
Tests demonstrate that every member-type helper allocation and formatting
operation reachable from runtime projection or monitor closure reserves from
the same caller-owned storage owner, that temporaries release on drop, and that
a retained view releases its lease when its last clone drops. The excluded
model, operation, state, comparison, tuple-position, and variant-payload APIs
remain unchanged. Repeating the same reads over a clone of the admitted package
produces equal values, equal visit counts and equal refusal loci.
