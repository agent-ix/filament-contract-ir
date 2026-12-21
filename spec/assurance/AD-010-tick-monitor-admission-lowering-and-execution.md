---
id: AD-010
title: "Tick-monitor admission, lowering and execution pipeline"
type: ArchitectureDescription
status: proposed
owner: kreneskyp
system: the path of one FSL tick-monitor plan from its final emission through Contract IR admission and selected closure, driver preparation under one preparation context, and runtime construction and bounded execution, with the public seam each repository owns
relationships:
  - target: ix://agent-ix/filament-contract-ir/AD-001
    type: references
  - target: ix://agent-ix/filament-contract-ir/AD-005
    type: references
  - target: ix://agent-ix/filament-contract-ir/AD-007
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-038
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-357
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-358
    type: references
  - target: ix://agent-ix/filament-contract-ir/FR-361
    type: references
  - target: ix://agent-ix/filament-spec-language/FR-251
    type: references
  - target: ix://agent-ix/filament-spec-language/ADR-026
    type: references
  - target: ix://agent-ix/filament-observation/FR-004
    type: references
  - target: ix://agent-ix/filament-driver/FR-019
    type: references
  - target: ix://agent-ix/filament-contract-runtime/FR-276
    type: references
---
# Tick-monitor admission, lowering and execution pipeline

## System Boundary

In scope: one timed claim's tick-monitor plan, from FSL's final `PlanRoot`
emission to a runtime monitor executing events, watermarks and gaps. Five
repositories take part. Each owns one stage and one public seam; no stage
reads another stage's private representation, re-derives its meaning, or
supplies a missing fact by callback, copy or default.

Out of scope: plan derivation and temporal meaning (FSL FR-251, ADR-026),
the checked-package wire (FSpec FR-487, FR-322), observation progress
admission (observation FR-004), code generation, and the hardware acquisition
of readings. Each is consumed by reference.

## Views

The views give the owning component of each stage, the data flow between
them, the public seams, plan identity, the one preparation context and the
component dependencies.

### Components and owners

| Component | Repository | Owns |
| --- | --- | --- |
| Plan producer | `filament-spec-language` | `PlanRoot`: the plan, timing obligations and final `Emission`; same-emission witness rows; budgeted row adapters; the canonical model-step order value; the same-emission authority handoff with the observation association value. |
| Observation owner | `filament-observation` | Progress association rows with structural node and claim identities, and their canonical association value. |
| Contract IR | `filament-contract-ir` (model crate) | Strict admission; `CheckedMonitorPlanRef`; the atomic selected closure with its authority receipt and layout context; the shared `NativeJoinBudget`. |
| Driver | `filament-driver` | `prepare_monitor`: independent selection, the one preparation context, lowering into `ProgramParts`, the call to `Program::try_new`. |
| Runtime | `filament-contract-runtime` | `Program` construction and its bounded scratch; `build`, `event`, `watermark`, `gap` and `poll` under `StepBudget`; bounded state. |

### Data flow

```mermaid
flowchart LR
  OBS["Observation owner<br/>progress view"] --> A
  FSL["FSL PlanRoot<br/>plan, obligations, emission"] --> A["FSL admit_authority<br/>one strict read, order value,<br/>association value"]
  A -->|AdmittedPlanAuthority:<br/>admitted package, binding, bytes| D["Driver prepare_monitor"]
  FSL -->|budgeted adapters: IR-owned rows| D
  D -->|rows + authority row + budget| C["IR closure read<br/>SelectedMonitorTypeClosure"]
  C -->|closure, receipt, layout context| D
  D -->|ProgramParts| P["RT Program::try_new"]
  P --> B["RT build + execute<br/>StepBudget"]
```

1. FSL emits one `PlanRoot` for an independently selected clause and target.
   Its accessors are read-only; its `Emission` carries the plan-root bytes
   and every witness row of the same acquisition.
2. FSL's `PlanRoot::admit_authority` consumes the plan root with the
   independent selection and the observation progress view, makes the one
   strict IR read of the final emission, admits the order and association
   values, and returns `AdmittedPlanAuthority`, which owns the root, the
   admitted package and both values.
3. The driver uses that authority's `admitted_package()` as the only admitted
   package. It obtains same-emission rows through FSL's budgeted adapters,
   which return IR-owned row types, and builds `SelectedMonitorAuthorityRow`
   from the authority's admission binding, components and borrowed bytes.
4. IR's one closure read over that package checks authority, joins every
   reached row, projects Exact and nominal facts, reads admitted equality
   decisions, and returns the closure, the receipt and the layout context, or
   one typed refusal.
5. The driver lowers the four entries' reachable closure into the RT function
   and expression arenas, builds the canonical `TypeEnvironment` and `Layout`,
   and moves them into `Program::try_new`.
6. RT validates the parts and returns `Rc<Program>`; `build` allocates fresh
   state under `StepBudget` and runs `init`; the monitor then executes
   admitted inputs.

### Public seams

| Seam | Provider | Consumer | Contract |
| --- | --- | --- | --- |
| Emission bytes and witness rows | FSL | FSL's own strict read, driver | FSL FR-251 Outputs; FR-038 strict reader. |
| Budgeted row adapters returning IR-owned rows | FSL | driver | Each takes the caller's `&mut NativeJoinBudget`, reserves live storage before every owned allocation, and on a stop returns the original typed `Stop` or the IR visit denial and locus unchanged with no rows (driver FR-019 seam table). |
| `PlanRoot::admit_authority` and `AdmittedPlanAuthority` | FSL (with the observation owner's value) | driver | FSL FR-251-AC-45 through AC-48; the seam requirements of FR-361. |
| `SelectedMonitorAuthorityRow`, closure read, receipt and layout context | IR | driver | FR-357, FR-361. |
| `NativeJoinBudget` `bounds`, `storage`, `visit_limit`, `visits`, `visit_denial` and `denial_locus` | IR | FSL adapters, driver | FR-358. |
| `ProgramParts`, `Program::try_new` | RT | driver | RT interface-002, FR-276. |
| `BuildPlan`, `StepBudget`, entry dispatch | RT | caller | RT interface-003, interface-012, FR-276. |

### Plan identity

The plan's identity is its resolved root content key. That key covers the
four entries, every premise and the helper call closure (FSpec FR-487). The
driver retains it as `Layout.root` together with the four entry keys and the
independently selected lock, clause, subject and occurrence. FSL's `PlanId`
is source metadata and is not read. No stage adds a second identity, digest
or hash.

### One preparation context

One caller-owned finite `NativeJoinBudget` covers preparation from the first
driver selection to the last `ProgramParts` allocation. It carries one Exact
`Bounds`, one live `StorageBudget` and a discrete visit limit. Every phase
reserves live storage from that owner before each allocation, growth or copy;
a temporary allocation releases its lease when it drops, and retained data
carries its lease until its last owner drops. The visit limit counts only
the stage's own discrete inspections, and admitted visits stay counted across
phases:

| Phase | Owner | Reserves or visits before |
| --- | --- | --- |
| P1 authority admission | FSL `admit_authority` | its selection checks, the strict read and both canonical values |
| P2 selection | driver | final-subject comparisons, partial selection, clock admission |
| P3 identity rows | FSL `identity_rows` | the native join and each owned record, member and union allocation |
| P4 row adapters | FSL adapters | equality witness rows, source enum rows, model enum shape rows, collection rows |
| P5 authority row | driver | inspecting the handoff components, and, at locus `AuthorityRow`, the lease for cloning the `admission_binding()` handle; the row borrows the order and association bytes, so no storage is reserved for them |
| P6 closure | IR | every inspection, join, projection, receipt and context allocation |
| P7 lowering | driver | every arena, environment, layout and diagnostic allocation |

A visit denial returns the attempted visits and a non-owning locus, and a
storage, value or allocation stop returns its original typed `Stop`; neither
leaves a partial result. Cancellation is polled in every phase and returns
`Stop::Cancelled`, never a verdict. The preparation context ends when the
driver moves the complete `ProgramParts` into `Program::try_new`; scratch
leases are released by then. RT construction then uses its own scratch bound,
and `build` and every step use the caller's `StepBudget`. Plan capacities are
semantic premises, not operating budgets, and are never changed by either
context.

### Component dependencies

Each component consumes only the public seams named here.

| Component | Consumes |
| --- | --- |
| Observation owner | Nothing in this pipeline. |
| Plan producer (FSL) | The observation owner's association value and its structural identities; IR's `NativeJoinBudget`, `NativeJoinLocusSource` and IR-owned row types for its budgeted adapters. |
| Contract IR | The emission bytes FSL asks it to read strictly; the IR-owned rows and authority row supplied to the closure read. It consumes no FSL, observation or runtime type. |
| Driver | FSL's `admit_authority`, `AdmittedPlanAuthority` and adapters; IR's closure read, receipt, layout context and budget; RT's `ProgramParts` and `Program::try_new`. |
| Runtime | `ProgramParts` and the caller's `StepBudget`. It consumes no IR, FSL or driver type. |

A component's IR-owned criteria that use only fixtures need nothing from
another component; each genuine producer-to-runtime criterion needs every seam
it crosses.

## Decisions

- The closure read is the single place where same-emission authority meets
  the admitted package, so a receipt cannot exist without a complete closure.
- IR checks only admitted structural correspondence. Order and association
  values stay opaque bytes owned by FSL and the observation owner, and IR
  takes no FSL, observation or runtime dependency.
- IR supplies the canonical clock-binding value and the lock and occurrence
  bytes, because it owns the admitted facts they encode.
- Preparation has one context, the shared `NativeJoinBudget`; storage is a
  live lease that is released when its allocation drops.
- The order and association bytes are borrowed from FSL's admitted authority
  by the row and the receipt, and copied exactly once, by the driver, into
  `Layout` during P7.

## Risks

- The canonical clock-binding member set for `model-time` is fixed here from
  FSpec FR-252's key components; a published FSpec encoding would supersede it.
  Owner: Contract IR lane. Review when FSpec publishes a clock-binding value.
- RT construction validates parts linearly with no separate counter; its
  bound depends on part sizes that the preparation context has already
  bounded. Owner: Runtime lane.
