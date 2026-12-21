// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! The identity texts one package read shares: each distinct package name and
//! path name the package document holds, once.

use super::read_charge::{self, Site};
use super::NativeJoinBudget;
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::arc_str_bytes;
use filament_canonical::{Document, Node, NodeRef};
use ix_trace_rs::implements;
use std::sync::Arc;

/// The shared texts of one read, sorted, one block each, and the lease of the
/// table's own block, released when the table drops at the end of the read.
/// Each text's storage stays with the read: a text is shared by the retained
/// node IDs that name it.
#[derive(Debug, Default)]
pub(in crate::checked_package) struct NameTable {
    names: Box<[Arc<str>]>,
    _lease: Option<filament_exact::StorageLease>,
}

impl NameTable {
    /// The table of `document`'s identity texts. The walk stack, the sort
    /// list, the slice and every block are charged at `site` before they are
    /// requested.
    #[implements("FR-038-AC-651")]
    pub(super) fn build(
        document: &Document,
        budget: &mut NativeJoinBudget,
        site: Site,
    ) -> Result<Self, ValidationFailure> {
        let mut pending = super::stage_storage::ScratchVec::default();
        let mut count = 0_usize;
        each_text(document, budget, site, &mut pending, &mut |_| {
            count = count.saturating_add(1);
        })?;
        let mut texts = read_charge::with_capacity(budget, site, count)?;
        each_text(document, budget, site, &mut pending, &mut |text| {
            texts.push(text);
        })?;
        texts.sort_unstable();
        texts.dedup();
        // Filled to its capacity, so boxing it requests nothing.
        let mut names = read_charge::with_capacity(budget, site, texts.len())?;
        for text in texts {
            read_charge::charge(budget, site, arc_str_bytes(text.len()) as u128)?;
            names.push(Arc::<str>::from(text));
        }
        let (names, lease) = names.into_parts();
        Ok(Self {
            names: names.into_boxed_slice(),
            _lease: lease,
        })
    }

    /// The table of `document`'s identity texts using direct bounded storage.
    #[implements("FR-038-AC-651")]
    pub(super) fn build_bounded(
        document: &Document,
        context: &mut super::ReadContext<'_>,
        site: Site,
    ) -> Result<Self, ValidationFailure> {
        let mut pending = Vec::new();
        let mut texts = Vec::new();
        let built = (|| {
            let mut count = 0_usize;
            each_text_bounded(document, context, site, &mut pending, &mut |_| {
                count = count.saturating_add(1);
            })?;
            let text_bytes = read_charge::allocation_size::<&str>(count)?;
            if !context.reserve_read(text_bytes as u128) {
                return Err(super::budgeted_read::denial(context));
            }
            if texts.try_reserve_exact(count).is_err() {
                super::read_charge::ReadStorage::release(context, text_bytes as u64);
                return Err(read_charge::allocation_failed(text_bytes));
            }
            each_text_bounded(document, context, site, &mut pending, &mut |text| {
                texts.push(text);
            })?;
            texts.sort_unstable();
            texts.dedup();
            let mut bytes = read_charge::allocation_size::<Arc<str>>(texts.len())? as u128;
            for text in &texts {
                bytes = bytes.saturating_add(arc_str_bytes(text.len()) as u128);
            }
            context
                .reserve_read(bytes)
                .then_some(())
                .ok_or_else(|| super::budgeted_read::denial(context))?;
            let lease = context
                .take_read_allocation(u64::try_from(bytes).unwrap_or(u64::MAX));
            let mut names = Vec::new();
            if names.try_reserve_exact(texts.len()).is_err() {
                return Err(read_charge::allocation_failed(
                    usize::try_from(bytes).unwrap_or(usize::MAX),
                ));
            }
            for text in texts.iter().copied() {
                names.push(Arc::<str>::from(text));
            }
            Ok(Self {
                names: names.into_boxed_slice(),
                _lease: Some(lease),
            })
        })();
        let pending_bytes = read_charge::allocation_size::<NodeRef<'_>>(pending.capacity())?;
        let texts_bytes = read_charge::allocation_size::<&str>(texts.capacity())?;
        super::read_charge::ReadStorage::release(
            context,
            (pending_bytes as u64).saturating_add(texts_bytes as u64),
        );
        built
    }

    /// The shared block holding `text`, when the table has one.
    pub(super) fn find(&self, text: &str) -> Option<Arc<str>> {
        let found = self
            .names
            .binary_search_by(|name| (**name).cmp(text))
            .ok()?;
        self.names.get(found).map(Arc::clone)
    }

    pub(super) fn into_lease(self) -> Option<filament_exact::StorageLease> {
        self._lease
    }
}

fn each_text_bounded<'d>(
    document: &'d Document,
    context: &mut super::ReadContext<'_>,
    site: Site,
    pending: &mut Vec<NodeRef<'d>>,
    found: &mut dyn FnMut(&'d str),
) -> Result<(), ValidationFailure> {
    pending.clear();
    read_charge::push_charged(context, site, pending, document.root())?;
    while let Some(node) = pending.pop() {
        match node.node() {
            Node::Array(items) => {
                for item in items {
                    if matches!(item.node(), Node::Array(_) | Node::Object(_)) {
                        read_charge::push_charged(context, site, pending, item)?;
                    }
                }
            }
            Node::Object(members) => {
                for (name, value) in members {
                    match (name, value.node()) {
                        (
                            "package" | "schema_version" | "node_tag" | "semantic_form"
                            | "recursion_group",
                            Node::String(text),
                        ) => found(text),
                        ("path", Node::Array(items)) => {
                            for item in items {
                                match item.node() {
                                    Node::String(text) => found(text),
                                    Node::Array(_) | Node::Object(_) => {
                                        read_charge::push_charged(context, site, pending, item)?;
                                    }
                                    _ => {}
                                }
                            }
                        }
                        (_, Node::Array(_) | Node::Object(_)) => {
                            read_charge::push_charged(context, site, pending, value)?;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Calls `found` with every identity text of `document`, walking it from an
/// explicit stack of its containers.
#[ix_trace_rs::string_edge]
fn each_text<'d>(
    document: &'d Document,
    budget: &mut NativeJoinBudget,
    site: Site,
    pending: &mut super::stage_storage::ScratchVec<NodeRef<'d>>,
    found: &mut dyn FnMut(&'d str),
) -> Result<(), ValidationFailure> {
    pending.clear();
    read_charge::push(budget, site, pending, document.root())?;
    while let Some(node) = pending.pop() {
        match node.node() {
            Node::Array(items) => {
                for item in items {
                    if matches!(item.node(), Node::Array(_) | Node::Object(_)) {
                        read_charge::push(budget, site, pending, item)?;
                    }
                }
            }
            Node::Object(members) => {
                for (name, value) in members {
                    match (name, value.node()) {
                        (
                            "package" | "schema_version" | "node_tag" | "semantic_form"
                            | "recursion_group",
                            Node::String(text),
                        ) => found(text),
                        ("path", Node::Array(items)) => {
                            for item in items {
                                match item.node() {
                                    Node::String(text) => found(text),
                                    Node::Array(_) | Node::Object(_) => {
                                        read_charge::push(budget, site, pending, item)?;
                                    }
                                    _ => {}
                                }
                            }
                        }
                        (_, Node::Array(_) | Node::Object(_)) => {
                            read_charge::push(budget, site, pending, value)?;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checked_package::common::storage_probe::{is_storage_failure, smallest_unstopped};
    use crate::PackageReadStage;
    use ix_trace_rs::trace;

    fn site() -> Site {
        Site::new(PackageReadStage::WireDecode, 0, "name_table")
    }

    /// A read that builds the table and then refuses leaves the caller's
    /// budget holding none.
    #[trace("TC-472", "FR-038-AC-651")]
    #[test]
    fn a_budget_holds_no_name_table_after_a_refused_read() {
        let bytes = serde_json::to_vec(&serde_json::json!({
            "contract_version": crate::CHECKED_PACKAGE_V2,
            "name": "local",
            "node_tag": "value",
        }))
        .expect("bytes");
        let mut budget = NativeJoinBudget::unlimited();
        let read = crate::CheckedPackageV2::read_with_budget(
            &bytes,
            crate::CheckedPackageReadLimits::bounded(),
            &crate::CheckedPackageEvidence::default(),
            &mut budget,
        );
        assert!(
            matches!(read, crate::CheckedPackageV2BudgetedReadResult::Refused(_)),
            "{read:?}"
        );
        assert_eq!(budget.known_name("value"), None);
    }

    /// The table holds each identity text once and finds only those, holds
    /// its storage live until the read ends, stops under a storage bound below
    /// that need, and walks a deep document without recursion.
    #[trace("TC-472", "FR-038-AC-651")]
    #[test]
    fn the_table_holds_each_identity_text_once_and_keeps_its_storage_live() {
        let depth = 20_000;
        let id = r#"{"ordinal":0,"package":"p","path":["a","a",{"package":"q"}]}"#;
        let bytes = format!(
            r#"{{"deep":{}{id}{},"node_tag":"value","other":"ignored"}}"#,
            "[".repeat(depth),
            "]".repeat(depth),
        );
        let document = filament_canonical::read(bytes.as_bytes(), u64::MAX).expect("document");
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(256 * 1024)
                .spawn_scoped(scope, || {
                    let run = |limit| {
                        let mut budget = NativeJoinBudget::new(u64::MAX, limit);
                        budget.begin_read_storage();
                        let table = NameTable::build(&document, &mut budget, site());
                        (table, budget)
                    };
                    let (table, budget) = run(u64::MAX);
                    let table = table.expect("table");
                    let held = budget.read_allocation_mark();
                    assert!(held > 0);
                    let block = table
                        ._lease
                        .as_ref()
                        .map_or(0, filament_exact::StorageLease::bytes);
                    assert!(block > 0);
                    assert_eq!(budget.storage().live(), held + block);
                    assert_eq!(budget.visits(), 0);
                    let texts: Vec<&str> = table.names.iter().map(|name| &**name).collect();
                    assert_eq!(texts, ["a", "p", "q", "value"]);
                    let first = table.find("a").expect("held");
                    assert!(Arc::ptr_eq(&first, &table.find("a").expect("held")));
                    assert_eq!(table.find("ignored"), None);
                    let storage = budget.storage().clone();
                    drop(table);
                    assert_eq!(
                        storage.live(),
                        held,
                        "the table's block is released with it"
                    );
                    drop(budget);
                    assert_eq!(storage.live(), 0);

                    let needed = smallest_unstopped(|limit| {
                        run(limit).0.as_ref().is_err_and(is_storage_failure)
                    });
                    assert!(needed >= held);
                    let (table, budget) = run(needed);
                    table.expect("the smallest admitting bound builds the table");
                    drop(budget);
                    let (table, budget) = run(needed - 1);
                    assert!(table.as_ref().is_err_and(is_storage_failure));
                    assert_eq!(budget.denial_locus(), Some(site().locus()));
                    let storage = budget.storage().clone();
                    drop(table);
                    drop(budget);
                    assert_eq!(storage.live(), 0);
                })
                .expect("small-stack thread")
                .join()
                .expect("the walk does not recurse");
        });
    }
}
