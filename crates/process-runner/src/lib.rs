#![deny(unsafe_code)]
//! Bounded child execution for proof tools and provider hosts.

pub mod managed;
#[cfg(feature = "unix-launch")]
pub mod proof;
pub mod version;

#[cfg(feature = "unix-launch")]
pub mod confined_phase;
#[cfg(feature = "unix-launch")]
pub mod launch;
#[cfg(feature = "unix-launch")]
pub mod memory;
#[cfg(feature = "unix-launch")]
pub mod owners;
#[cfg(feature = "unix-launch")]
pub mod process;
#[cfg(feature = "unix-launch")]
pub mod root_scope;
#[cfg(feature = "unix-launch")]
pub mod root_worker;
#[cfg(feature = "unix-launch")]
mod root_worker_output;
#[cfg(feature = "unix-launch")]
mod scope_gate;
#[cfg(feature = "unix-launch")]
mod scope_gate_wire;
