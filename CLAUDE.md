# filament-contract-ir

Cycle-free semantic contract model and bounded-Kani interface for assurance tooling.

## Hash / digest / pin antipattern: do not introduce

Hashes, digests, SHAs, pins, checksum catalogs and records that track files, versions or
tools are an antipattern, and they have been removed from this repository. Do not
introduce any new use of them. If you find one, remove it as part of the change. Package versions live in Cargo.toml / package.json and their lockfiles only;
reports name the app version they ran. Library crates must not exact-pin (`=`) shared
ecosystem crates such as serde and serde_json: an exact pin propagates to every consumer and a
lockfile cannot override it.

## Commands

```bash
make fmt            # format with rustfmt
make fmt-check      # verify formatting (CI gate)
make lint           # clippy with -D warnings
make spec           # validate and cover all Quire artifacts
make release-check  # run all local release gates
make test           # cargo test
make build          # release build
make clean          # cargo clean
make deny           # all cargo-deny policy checks
make ci             # all local release gates
make use-local      # patch first-party git deps (ix-trace-rs, filament-canonical, filament-verification-contracts, filament-walk) to sibling checkouts via a gitignored .cargo/config.toml; snapshots Cargo.lock to .cargo/Cargo.lock.pre-local; fails if cargo metadata fails or a patch is unused
make use-remote     # delete the patch config and restore Cargo.lock from that snapshot (no snapshot: lock untouched)
```

## Safety scaffolding

- `deny.toml` allow-lists licenses and denies unknown registries/git sources
- Workspace Clippy lints deny undocumented unsafe blocks in every member crate.
- `rustfmt.toml` uses stable-channel 100-character formatting. CI fails on drift.

## Layout

```
crates/filament-contract-model/ # cycle-free semantic substrate and sole model source
src/lib.rs             # bounded-Kani crate root; model API lives in filament-contract-model
src/bin/               # conformance runner
tests/fixtures/        # test data (Kani playback, native rule model)
spec/                  # requirements artifacts
scripts/               # local tooling
```

`filament-contract-model` must not acquire FSL, observation, protocol, TL, or
`filament-contract-ir` dependencies. Bounded-Kani integrations belong in the root
package so the production graph remains acyclic. All Cargo gates must use
`--workspace`; a root-package-only result is incomplete.
