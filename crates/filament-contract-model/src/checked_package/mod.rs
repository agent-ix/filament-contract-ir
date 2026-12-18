//! FSpec I04 checked-package consumption.
//!
//! - [`shared`] holds the version-neutral limits, refusal/incomplete
//!   outcomes, and locked-artifact vocabulary the reader and its lowering
//!   pipeline both use.
//! - `terms` is the shared iterative walk over the terms of a body, on the
//!   `filament-walk` crate's heap stack: every walk of the reader over a term enters
//!   it in document pre-order and never recurses on the call stack; the V2
//!   reader separately refuses JSON nesting at its fixed 128-container cap.
//! - [`v2`] owns the legacy V2 codec and the V3 accounting-bound envelope
//!   over the same checked graph, identity validation and per-item lowering.
//! - [`dispatch`] reads untrusted bytes by exact `contract_version` and
//!   refuses an unsupported version with a
//!   typed [`CheckedPackageRefusalCode::UnknownContractVersion`] code.

mod common;
mod definition_catalog;
mod dispatch;
mod evidence;
mod selected_population;
mod shared;
mod terms;
mod v2;

pub use definition_catalog::DefinitionCatalog;
pub use dispatch::*;
pub use evidence::*;
pub use selected_population::*;
pub use shared::*;
pub use v2::*;
