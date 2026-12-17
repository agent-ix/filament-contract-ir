// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Single integration-test binary (IR-236) for the root crate.
//!
//! The ordinary `tests/*.rs` files are modules here, so this crate builds and
//! links `filament-contract-model` once for the default integration-test suite
//! instead of once per file.
//! The FSL-dependent selected-population test has an explicit conformance lane.
//! `tests/support/` moved to `tests/it/support/` and
//! is now a single shared module (`crate::support::*`) instead of a
//! `#[path = "support/…"]` copy compiled into each of several binaries.

mod complete_identity_witness;
mod native_join_budget;
mod support;

mod application_node_identity;

mod admitted_guard_context;
mod admitted_result_context;
mod admitted_scalar_operands;
mod canonical_v1_filament_canonical;
mod canonicalization;
mod checked_package_evidence_insertion;
mod checked_package_v2_abstraction_relation;
mod checked_package_v2_adr002_members;
mod checked_package_v2_artifact_refs;
mod checked_package_v2_body_walk;
mod checked_package_v2_budgeted_equivalence;
mod checked_package_v2_budgeted_read;
mod checked_package_v2_canonical_encoding;
mod checked_package_v2_catalog_words;
mod checked_package_v2_catalogue_differential;
mod checked_package_v2_check_mode;
mod checked_package_v2_claim_names;
mod checked_package_v2_claim_terminal;
mod checked_package_v2_comparison_operands;
mod checked_package_v2_composite_operands;
mod checked_package_v2_dependency_clock_selections;
mod checked_package_v2_dependency_reference;
mod checked_package_v2_dependency_selections;
mod checked_package_v2_derived_reference;
mod checked_package_v2_dimension_equivalence;
mod checked_package_v2_enum_order;
mod checked_package_v2_envelope;
mod checked_package_v2_flat_wire;
mod checked_package_v2_frame_bodies;
mod checked_package_v2_frame_entries;
mod checked_package_v2_funded_literals;
mod checked_package_v2_funded_order;
mod checked_package_v2_funded_references;
mod checked_package_v2_graph_read_storage;
mod checked_package_v2_guarantee_composition;
mod checked_package_v2_identity_digests;
mod checked_package_v2_ieee_admission;
mod checked_package_v2_literal_bodies;
mod checked_package_v2_lowering;
mod checked_package_v2_map_type;
mod checked_package_v2_model_fields;
mod checked_package_v2_model_members;
mod checked_package_v2_model_root;
mod checked_package_v2_monitor_plan;
mod checked_package_v2_node_map;
mod checked_package_v2_nominal_api;
mod checked_package_v2_operand_families;
mod checked_package_v2_operation_arguments;
mod checked_package_v2_operation_effects;
mod checked_package_v2_owners;
mod checked_package_v2_parameters;
mod checked_package_v2_probabilistic;
mod checked_package_v2_probabilistic_claim;
mod checked_package_v2_probabilistic_delay;
mod checked_package_v2_protocol_body;
mod checked_package_v2_protocol_reference;
mod checked_package_v2_reader;
mod checked_package_v2_recursive_leaves;
mod checked_package_v2_refinement;
mod checked_package_v2_require_bounds;
mod checked_package_v2_scalar_claim;
mod checked_package_v2_schedulability;
mod checked_package_v2_source_objects;
mod checked_package_v2_stage_read_storage;
mod checked_package_v2_step_order;
mod checked_package_v2_structural_keys;
mod checked_package_v2_temporal;
mod checked_package_v2_term_data_writer;
mod checked_package_v2_typed_terms;
mod checked_package_v2_union;
mod checked_package_v2_use_location_roots;
mod checked_package_v2_use_locations;
mod checked_package_v2_wire_check_storage;
mod checked_package_v2_wire_vector_guard;
mod complete_v1_checked_package;
mod complete_v1_contract_package;
#[cfg(feature = "conformance-cli")]
mod conformance;
#[cfg(feature = "conformance-cli")]
mod conformance_mismatch_independence;
mod cycle_free_model;
mod default_mapping_surface;
mod exact_projection_limits;
mod executable_binding;
mod expression;
mod fr014_recheck;
mod fr019_api;
mod identity;
mod integration;
mod ir_wirev1_nominal_body;
mod kani_outcome_construction;
mod kani_outcome_tc223;
mod kani_shared;
mod lock_coherence;
mod nfr003_invalid_input;
mod output_mapping;
mod public_interface;
mod source_obligation;
#[cfg(feature = "conformance-cli")]
mod source_obligation_filament;
mod source_obligation_ir_v2;
mod std001_code;
mod string_edge_gate;

mod nominal_reads;

mod checked_package_v2_whole_read_accounting;

#[path = "support/fspec_read_proof.rs"]
mod fspec_read_proof;
use fspec_read_proof::read_and_account;

fn measure_fspec_read_requests(read: impl FnOnce()) -> u64 {
    allocation_counter::measure(read).bytes_total
}

fn without_fspec_instrumentation<T>(operation: impl FnOnce() -> T) -> T {
    let mut result = None;
    allocation_counter::opt_out(|| {
        result = Some(std::panic::catch_unwind(std::panic::AssertUnwindSafe(
            operation,
        )));
    });
    match result.expect("instrumentation runs once") {
        Ok(value) => value,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}
