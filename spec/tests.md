---
id: TM-009
title: "filament-contract-ir test matrix index"
type: TestMatrixIndex
---
# TM-009: filament-contract-ir test matrix index

## Requirements Traceability

| Subsystem | Local Matrix |
| --- | --- |
| Core | [core](./core/matrix/tests.md) |
| Model | [model](./model/matrix/tests.md) |
| Conformance | [conformance](./conformance/matrix/tests.md) |
| Checked package | [checked_package](./checked_package/matrix/tests.md) |
| Output mapping | [output_mapping](./output_mapping/matrix/tests.md) |
| Kani | [kani](./kani/matrix/tests.md) |
| Temporal | [temporal](./temporal/matrix/tests.md) |

## Requirements and Status Notes

| Subsystem | Requirements | Status |
| --- | --- | --- |
| Core | StR-001 through StR-004, FR-011, FR-012, FR-044, FR-045, FR-056, NFR-001, NFR-002, NFR-003, STD-001 | 🚧 FR-045 proof-coverage baseline (TC-446) is planned; StR-001, StR-003 and NFR-001..NFR-003 are partial: cross-platform determinism (TC-019) is planned; STD-001 is implemented, with TC-223 covering the `kani_outcome_invalid` raise sites in `src/kani/outcome.rs`; TC-456 backs NFR-002-AC-1 and TC-015 backs NFR-002-AC-3 after removal of the temporary registered-code allowance, while the remaining public-name inventory is partial; NFR-003-AC-1 and NFR-003-AC-2 are implemented (TC-454); the typed `Std001Code` (FR-044, TC-442) is implemented; FR-011-AC-3 and FR-012-AC-6 retain their registered codes in constructors and typed decoders. Whole projections meet the published schema first (`invalid_wire_format` at `projection`, implemented FR-023-AC-6 in TC-035); probe and coverage corpus inputs meet their fixture schema before decoding (IR-574). FR-056/TC-460 string-edge consumer criteria are planned with no consumer implementation or actual-source-clean credit. |
| Model | FR-013, FR-014, FR-015, FR-016, FR-017, FR-019, FR-023, FR-028 | 🚧 FR-013-AC-5 and FR-016-AC-5 through FR-016-AC-8 are implemented (IR-274 code change B); FR-019-AC-5 is implemented and backed by TC-058, including the no-glob, inventory and path probes; FR-019-AC-6 artifact-reference member sets are backed by TC-018. FR-028-AC-2 and AC-5 have non-ignored tagged TC-041 model/root corpus-parity, changed-schema refusal and source-boundary tests; AC-4 is tagged only by the ignored explicit build-lane test. The FSL-side graph and cross-repo composition checks are outside this repository. FR-023-AC-6 is implemented in TC-035. |
| Conformance | FR-018, FR-020, FR-057 | 🚧 FR-057 is proposed/planned (IR-123), with shared-owner concurrence and verification allocation pending; 🚧 FR-020-AC-16 through FR-020-AC-19 implemented with focused controls (IR-941 shared CLI adoption); independent review and final aggregate pending; existing FR-018 and FR-020-AC-1 through AC-15 implemented (FR-020-AC-3 through AC-14, IR-274 code change B: every one of the 47 canonical files holding one of the eight integer members equals bytes written out in the test) |
| Checked package | FR-035, FR-038, FR-040, FR-344, FR-346, FR-347 | ✅ FR-040-AC-17 through FR-040-AC-30 are implemented with tagged TC-056 reader tests (IR-816). ✅ FR-040-AC-14 through FR-040-AC-16 are implemented and verified by TC-056 selected-record tests (IR-770). 🚧 IR-663 private intake retention (AC-174/175 and AC-186 through AC-196) is implemented; final-head runtime/Clippy checks are UNRUN and full gates remain pending. AC-193/194 source Inspections are completed. 🚧 FR-038-AC-177 through FR-038-AC-182 are implemented and verified (IR-651 typed composite operand projection; TC-048); FR-038's row is marked partial in its matrix (AC-81 through AC-88 implemented, IR-532; AC-112 and AC-113 implemented, IR-552, run by `make conformance-qspec`; AC-114 through AC-118 implemented, IR-495 (AC-118 run by `make conformance-qspec`); AC-96 through AC-108 implemented, IR-549, and AC-66 retired; AC-119 through AC-122 implemented, IR-551; AC-109 through AC-111 implemented, IR-542 (AC-110's `1e400`/`-1e400` mapping, IR-555, and its first-fault rule, IR-573); AC-107's target is not wired into CI); AC-16 and AC-34 are not declared by FR-038; AC-124 through AC-125, AC-127 through AC-130, AC-132 through AC-135, AC-145 through AC-147 and AC-149 through AC-150 are planned, not implemented (IR-627 spec, TC-226; AC-132 and AC-150 are gated on IR-627-Q1 to Q4; AC-133 through AC-135 follow FSpec fixtures per IR-627-Q5; AC-145 through AC-149 specify the skip of a node of a real recursion group and the shapes that are never skipped); AC-136 through AC-144 are implemented (IR-628, TC-227: the typed accessor for a model object type's fields; the limits of what backs AC-140 and AC-142 are stated in the checked_package matrix); the other rows are implemente; FR-038-AC-217 and AC-218 cover the dependency `content-mismatch`. 🚧 FR-347-AC-1 through FR-347-AC-14 are implemented and verified by tagged TC-448 tests (QSL-737): conforming records at operation-call arguments, field reads (including the exact record read), case arms, union payloads and function-call arguments. |
| Output mapping | FR-032, FR-033, FR-034, STD-003 | ✅ FR-032-AC-6, FR-033-AC-6, FR-034-AC-6 and FR-034-AC-7 through AC-9 (identity material under the request byte limit, decimal-string `u64`s; IR-274 code change C; IR-567 amended AC-7 to what admission does and split AC-8 and AC-9 out) are implemented |
| Kani | FR-029, FR-030, FR-031, FR-036, FR-037, FR-039 | 🚧 FR-029-AC-2 and FR-036 (TC-045) planned; FR-030-AC-4 and AC-5 are implemented with tagged TC-223 tests, and AC-6 is implemented with TC-443 and `compile_fail` doctests; FR-030-AC-7 retains the planned CG live cancellation-event reversal control; FR-037-AC-6 and FR-039 are implemented and backed by TC-055, whose Kani negative cases include TC-042, TC-443 and TC-449 tags |
| Temporal | FR-350 | 🚧 FR-350 and TC-461 are specified; the bridge and its executable TC-461 tests are planned in `agent-ix/filament-integration` (AD-009). |
