// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Public retained and admission-derived consumers shared by read-budget proofs.
//! Every assertion runs after the measured reader call has returned.

use filament_contract_model::{
    CheckedNodeTag, CheckedPackageV2, CheckedPackageV2BudgetedReadResult,
    CompleteLoweringProfileV2, LoweringProfileRef,
};

/// Core accounting checks the complete retained outcome. Full proof additionally
/// exercises admission-derived consumers and every independent lowering root.
#[derive(Clone, Copy)]
pub(crate) enum ReadViewScope {
    Core,
    Full,
}
impl ReadViewScope {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Core => "retained-content",
            Self::Full => "derived-views-and-per-node-lowering",
        }
    }
    pub(crate) fn from_proof_mode(mode: &str) -> Self {
        match mode {
            "sample" => Self::Core,
            "full" => Self::Full,
            _ => panic!("unknown read-proof comparison mode"),
        }
    }
    pub(crate) fn admitted(self, left: &CheckedPackageV2, right: &CheckedPackageV2, label: &str) {
        match self {
            Self::Core => assert_eq!(left, right, "{label}: retained outcome"),
            Self::Full => super::assert_admitted_views_equal(left, right, label),
        }
    }
    pub(crate) fn budgeted(
        self,
        left: &CheckedPackageV2BudgetedReadResult,
        right: &CheckedPackageV2BudgetedReadResult,
        label: &str,
    ) {
        match self {
            Self::Core => assert_eq!(left, right, "{label}: complete retained outcome"),
            Self::Full => super::assert_budgeted_results_equal(left, right, label),
        }
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct OracleVisits {
    pub(crate) comparisons: usize,
    pub(crate) nodes: usize,
    pub(crate) lower_calls: usize,
}
#[cfg(test)]
thread_local! {
    static ORACLE_VISITS: std::cell::Cell<OracleVisits> = const { std::cell::Cell::new(OracleVisits {comparisons:0,nodes:0,lower_calls:0}) };
}
/// Calling-thread test observations only; never a reader budget or allocator.
#[cfg(test)]
pub(crate) fn take_oracle_visits() -> OracleVisits {
    ORACLE_VISITS.with(|visits| visits.replace(OracleVisits::default()))
}

/// Content equality excludes admission-derived model tables and lowering facts.
/// Exercise their public consumers as well as the retained document content.
pub(crate) fn assert_admitted_views_equal(
    left: &CheckedPackageV2,
    right: &CheckedPackageV2,
    label: &str,
) {
    #[cfg(test)]
    {
        let mut value = take_oracle_visits();
        value.comparisons += 1;
        ORACLE_VISITS.with(|visits| visits.set(value));
    }
    assert_eq!(
        left, right,
        "{label}: retained content and selected documents"
    );
    assert_eq!(left.graph(), right.graph(), "{label}: wire graph");
    assert_eq!(
        left.resolved_graph(),
        right.resolved_graph(),
        "{label}: resolved graph"
    );
    assert_eq!(left.source_map(), right.source_map(), "{label}: source map");
    assert_eq!(
        left.diagnostics(),
        right.diagnostics(),
        "{label}: diagnostics"
    );
    assert_eq!(
        left.selected_model_packages().collect::<Vec<_>>(),
        right.selected_model_packages().collect::<Vec<_>>(),
        "{label}: selected models"
    );
    assert_eq!(
        left.selected_model_population_catalog_bounded(
            &filament_contract_model::exact_fixture::bounds(),
            &filament_contract_model::exact_fixture::storage()
        ),
        right.selected_model_population_catalog_bounded(
            &filament_contract_model::exact_fixture::bounds(),
            &filament_contract_model::exact_fixture::storage()
        ),
        "{label}: retained model populations"
    );
    let profile = CompleteLoweringProfileV2 {
        reference: LoweringProfileRef {
            authority: "filament".into(),
            identity: "complete-v1".into(),
        },
        required_source_selections: Vec::new(),
        supported_tags: CheckedNodeTag::ALL.iter().copied().collect(),
        require_bounds: false,
    };
    assert!(
        !left.resolved_graph().nodes.is_empty(),
        "{label}: genuine graph"
    );
    for node in &left.resolved_graph().nodes {
        let id = &node.node_id;
        assert_eq!(
            left.node_kind(id),
            right.node_kind(id),
            "{label}: kind {id:?}"
        );
        assert_eq!(left.term(id), right.term(id), "{label}: term {id:?}");
        assert_eq!(
            left.model_record_fields(id),
            right.model_record_fields(id),
            "{label}: model fields {id:?}"
        );
        assert_eq!(
            left.model_object_fields(id),
            right.model_object_fields(id),
            "{label}: object fields {id:?}"
        );
        let left_bounds = filament_contract_model::exact_fixture::bounds();
        let right_bounds = filament_contract_model::exact_fixture::bounds();
        let left_storage = filament_exact::StorageBudget::new(
            filament_exact::StorageClass::Workspace,
            u64::MAX,
        );
        let right_storage = filament_exact::StorageBudget::new(
            filament_exact::StorageClass::Workspace,
            u64::MAX,
        );
        let left_operations = left.model_operations_bounded(id, &left_bounds, &left_storage);
        let right_operations = right.model_operations_bounded(id, &right_bounds, &right_storage);
        assert_eq!(
            left_operations,
            right_operations,
            "{label}: retained model operations {id:?}"
        );
        #[cfg(test)]
        ORACLE_VISITS.with(|visits| {
            let mut value = visits.replace(OracleVisits::default());
            value.nodes += 1;
            value.lower_calls += 2;
            visits.set(value);
        });
        let request = std::slice::from_ref(id);
        let expected = left
            .lower(
                request,
                &profile,
                &filament_contract_model::exact_fixture::bounds(),
                &filament_exact::StorageBudget::new(
                    filament_exact::StorageClass::Workspace,
                    u64::MAX,
                ),
            )
            .expect("unbounded test lowering");
        let actual = right
            .lower(
                request,
                &profile,
                &filament_contract_model::exact_fixture::bounds(),
                &filament_exact::StorageBudget::new(
                    filament_exact::StorageClass::Workspace,
                    u64::MAX,
                ),
            )
            .expect("unbounded test lowering");
        assert_eq!(
            expected.records.len(),
            1,
            "{label}: one lowering record per node"
        );
        assert_eq!(actual, expected, "{label}: lowering {id:?}");
        assert_eq!(
            actual.package.canonical_bytes(),
            expected.package.canonical_bytes(),
            "{label}: lowered bytes {id:?}"
        );
    }
}

pub(crate) fn assert_budgeted_results_equal(
    left: &CheckedPackageV2BudgetedReadResult,
    right: &CheckedPackageV2BudgetedReadResult,
    label: &str,
) {
    assert_eq!(left, right, "{label}: complete typed outcome");
    if let (
        CheckedPackageV2BudgetedReadResult::Admitted(left),
        CheckedPackageV2BudgetedReadResult::Admitted(right),
    ) = (left, right)
    {
        assert_admitted_views_equal(left, right, label);
    }
}
