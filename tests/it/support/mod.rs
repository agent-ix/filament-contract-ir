// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Shared fixtures and helpers for the merged `it` integration test binary.
//!
//! Each submodule used to be duplicated (via `#[path = "support/…"]`) into
//! every integration-test binary that needed it, so each binary linked its
//! own private copy. Now there is exactly one copy per submodule, shared by
//! every test module declared in `tests/it/main.rs`.

pub mod cargo_graph;
pub mod checked_package;
pub mod corpus;
pub mod fspec_text_inputs;
pub mod funding_replay;
pub mod production_scope;

use crate::read_and_account as fixture_read;
