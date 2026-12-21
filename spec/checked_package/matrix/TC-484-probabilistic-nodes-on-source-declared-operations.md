---
id: TC-484
title: "Probabilistic nodes on source-declared operations"
type: TC
relationships:
  - target: ix://agent-ix/filament-contract-ir/FR-369
    type: verifies
---
# TC-484: Probabilistic nodes on source-declared operations

## Description

Verify the probabilistic join of operation references whose `declaring` node is a source-declared object type: the strict read's kind, timed-root and reward-function checks and the identity-row join's operation, parameter, workload and reward-parameter checks (FR-369-AC-25, FR-369-AC-26; FSpec FR-640-AC-6, FR-640-AC-7). Steps 1 (admission and typed read), 2 and 4 verify the strict-read halves FR-369-AC-27 and FR-369-AC-28; steps 3, 5 and 6 and the golden pair are the identity-row join (`SelectedSourceObjects::join_probabilistic`, QSL-2645).

The golden pair is a checked-in fixture directory (`tests/fixtures/qsl-2645-golden`) holding FR-369-AC-25's package and the expected typed read of its declarations. The test reads the package, compares the typed read with the golden one, and compares the reward function's id with the declared-node id `{package, ["Other", "poke", "reward", "cost"], 0}` the test builds itself, so a reader that resolves the reward through another node, keys it by an ordinal, or drops it from the typed read fails.

## Test Procedure

1. Read FR-369-AC-25's golden package, admit its source-object identity rows and run the join; take the typed read and compare it with the golden typed read; build the reward function's declared-node id and compare it with the function the reward names.
2. Edit a `declaring` to a source `relation`/`population` node; read a variant whose source model has no `dense` time member.
3. Over the admitted package, edit the `operation` to `nudge`, the `parameter` to `j`, a support value to `4`, and drop `O::step` from the workload; join each. Over a package whose entry `p` is typed by a source enumeration with the cases `ACTIVE` and `DONE`, join a support literal naming `DONE` (admitted), a case the enumeration lacks, a case of another enumeration and a literal typed at another enumeration (each refused `InvalidValue` at the literal), and the same literal with the enumeration absent from the enumeration rows (refused at the literal's `type` member).
4. Over the admitted package, rewrite the reward function's `declaration` to `["Other", "poke", "reward", "load"]`, `["Other", "step", "reward", "cost"]` and `["O", "poke", "reward", "cost"]`, each time rewriting the function's `node_id` path and the reward's `expression` target to match; rewrite its `clause` to `"precondition"`; add a second `lock.sources` row and give the function that source's `SourceOwner`, its `declaration` source-map region naming the second source; read each strictly.
5. Over the admitted package, give the reward function the parameter `j` (read by the body) in place of `k`, and no parameter with the constant body `1`; rewrite the reward's `operation` to `nudge`; join each. Read the variant with `Other::poke` declared `poke(x: Clock, k: Int[1, 3])` (identity-row entry `parameters` `x` clock, `k` data; `clock_parameters` `["x"]`) with the reward function listing `x` then `k`, and with it listing `k` alone; join each.
6. Count the join's visits for step 1's package independently of the reader: one visit per node met, per operation reference joined, per operation entry read, per parameter entry of the operation read, per supertype edge read, per support value checked, per reward function parameter compared and per caller text compared, for an enumeration-typed entry one per enumeration row met and one per case compared (the second case of an enumeration costs one more visit than the first), and for a workload one per lookup element met. Measure the join's peak live storage from the owner independently of the visits. Join with a visit limit one short of those counts and with a storage bound one byte short of the peak, and with a bound that cannot hold the failure pointer; read the visit count after a join that succeeds and the owner's live bytes once the join's result and temporaries are dropped.

## Expected Results

- Step 1: admitted by both stages; each declaration keyed by its node; the typed read equals the golden one, the reward `cost` with value type `Int[1, 3]` and the function whose id equals the built declared-node id.
- Step 2: `invalid_package`/`invalid-value` at `declaring`, at the strict read.
- Step 3: `invalid_package`/`invalid-value` at the edited member, at the identity-row join; for the `operation` and the `parameter` the `value` of the literal, the member the strict read names for the same edit over a selected model's node (the test derives it from that refusal).
- Step 3, enumeration entry `p` typed by a source enumeration with the cases `ACTIVE` and `DONE`: a literal typed at the enumeration naming `DONE` is admitted; a case the enumeration lacks, a case of another enumeration and a literal typed at another enumeration each refuse `invalid_package`/`invalid-value` at the literal (`.../members/0/members/0/value`); the enumeration absent from the enumeration rows refuses `invalid_package`/`invalid-value` at the literal's `/type`. The visits are one for each enumeration row met and one for each case compared: a literal naming the second case costs one visit more than one naming the first, rows behind the enumeration's row cost nothing, and every visit limit short of the total stops the join as `Incomplete`.
- Step 4: the owner join admits each package (the second source is lock-selected and its region names it); the probabilistic strict read refuses each `invalid_package`/`invalid-value` at the reward's `/body/members/4/value/target`.
- Step 5: the two parameter edits each `invalid_package`/`invalid-value` at the reward's `/body/members/4/value/target`, and the `nudge` edit at the reward's `operation`, at the identity-row join. The `Clock` variant listing `x` then `k` is admitted; listing `k` alone refuses at the reward's `/body/members/4/value/target` at the identity-row join.
- Step 6: with the full count the join returns `Ok(())` and its visit count equals the independent count; one visit short it stops the join with `Incomplete` at the first member whose visit the limit denies and adds no visit, so a join that skips the reward's parameter visits or its lookups returns `Ok(())` and fails the test; a storage bound one byte short of the peak returns `Stop::Physical(WorkspaceLimit)` with nothing left live, and a bound that cannot hold the failure pointer returns the typed storage stop with no locus. After the join's result and temporaries drop, the owner is back to its prior live bytes.
