// SPDX-License-Identifier: AGPL-3.0-or-later
//! Test-only copy of the per-graph structural order the reader built before
//! it adopted filament-exact's shared rank table: the oracle of FR-038-AC-673
//! for rank order and for the reservation sequence the ranks must not exceed.
//! Its requests are those of the removed `read_charge` calls, each presented
//! to a recorder with the table it grows before it is made.

#![allow(dead_code)]

use super::{CheckedNodeId, CheckedNodePathSegment, ValidationFailure};
use std::sync::Arc;

/// The smallest capacity a charged list grows to (`read_charge`'s policy).
const MINIMUM_CAPACITY: usize = 4;

/// The tables of the old order, in the order it first requests them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum OracleTable {
    Pointers,
    Entries,
    Worklist,
    Positions,
    Stack,
}

type Charge<'c> = dyn FnMut(OracleTable, usize) -> Result<(), ValidationFailure> + 'c;

fn with_capacity<T>(
    charge: &mut Charge<'_>,
    table: OracleTable,
    count: usize,
) -> Result<Vec<T>, ValidationFailure> {
    charge(table, count * std::mem::size_of::<T>())?;
    Ok(Vec::with_capacity(count))
}

fn push<T>(
    charge: &mut Charge<'_>,
    table: OracleTable,
    list: &mut Vec<T>,
    item: T,
) -> Result<(), ValidationFailure> {
    let needed = list.len() + 1;
    if needed > list.capacity() {
        let target = needed
            .max(list.capacity().saturating_mul(2))
            .max(MINIMUM_CAPACITY);
        charge(table, target * std::mem::size_of::<T>())?;
        list.reserve_exact(target - list.len());
    }
    list.push(item);
    Ok(())
}

/// The sentinel of a pointer-table slot whose key has no entry yet.
const NO_ENTRY: usize = usize::MAX;

struct OrderEntry<'k> {
    key: &'k CheckedNodeId,
    parent: Option<usize>,
    left: Option<usize>,
    right: Option<usize>,
    size: usize,
    priority: u64,
}

/// The structural order of the resolved keys of one or more graphs, in
/// `CheckedNodeId::cmp` order, built once and charged once.
///
/// Equal keys, whichever document built them, share one entry, so an entry is
/// an equality token; the entries' positions in the order are dense ranks. A
/// key is found by its `Arc`'s address in a sorted pointer table and an
/// arbitrary resolved ID by descending the order, so no lookup allocates. The
/// order is a balanced tree whose entries enter children before parents, so a
/// parent's comparison reads the positions of its operands and never walks a
/// shared operand spine, whatever the depth.
///
/// Every table is charged to the budget's read storage before it is made: the
/// pointer table (`16` bytes a key), the entries, the worklist and the rank
/// table. Implements: FR-038 "Budget-charged strict read", stage `NodeIndex`.
pub(super) struct StructuralOrder<'k> {
    entries: Vec<OrderEntry<'k>>,
    /// Key addresses in ascending order, with the entry of each.
    pointers: Vec<(*const CheckedNodeId, usize)>,
    root: Option<usize>,
    random: u64,
    /// The position of each entry in the order.
    positions: Vec<usize>,
}

impl<'k> StructuralOrder<'k> {
    /// Orders every key of `lists`, and every operand reachable from them,
    /// charging at the node-index stage's table index 0. `None` when an
    /// operand is not itself one of the listed keys.
    pub(super) fn build(
        lists: &[&'k [Arc<CheckedNodeId>]],
        charge: &mut Charge<'_>,
    ) -> Result<Option<Self>, ValidationFailure> {
        let total = lists.iter().map(|list| list.len()).sum();
        let mut pointers: Vec<(*const CheckedNodeId, usize)> =
            with_capacity(charge, OracleTable::Pointers, total)?;
        for list in lists {
            pointers.extend(list.iter().map(|key| (Arc::as_ptr(key), NO_ENTRY)));
        }
        pointers.sort_unstable_by_key(|(pointer, _)| *pointer);
        pointers.dedup_by_key(|(pointer, _)| *pointer);
        let entries = with_capacity(charge, OracleTable::Entries, pointers.len())?;
        let mut order = Self {
            entries,
            pointers,
            root: None,
            random: 0x9e37_79b9_7f4a_7c15,
            positions: Vec::new(),
        };
        let mut pending: Vec<(&'k CheckedNodeId, bool)> = Vec::new();
        for root in lists.iter().flat_map(|list| list.iter()) {
            push(
                charge,
                OracleTable::Worklist,
                &mut pending,
                (root.as_ref(), false),
            )?;
            while let Some((key, finish)) = pending.pop() {
                let Some(slot) = order.slot(std::ptr::from_ref(key)) else {
                    return Ok(None);
                };
                if order.pointers[slot].1 != NO_ENTRY {
                    continue;
                }
                if finish {
                    let Some(entry) = order.insert(key) else {
                        return Ok(None);
                    };
                    order.pointers[slot].1 = entry;
                } else {
                    push(charge, OracleTable::Worklist, &mut pending, (key, true))?;
                    for segment in key.path.iter().rev() {
                        if let CheckedNodePathSegment::Node(child) = segment {
                            push(
                                charge,
                                OracleTable::Worklist,
                                &mut pending,
                                (child.as_ref(), false),
                            )?;
                        }
                    }
                }
            }
        }
        charge(
            OracleTable::Positions,
            order.entries.len() * std::mem::size_of::<usize>(),
        )?;
        order.positions = vec![0usize; order.entries.len()];
        let mut stack: Vec<usize> = Vec::new();
        let (mut at, mut next) = (order.root, 0usize);
        while at.is_some() || !stack.is_empty() {
            while let Some(current) = at {
                push(charge, OracleTable::Stack, &mut stack, current)?;
                at = order.entries[current].left;
            }
            let Some(current) = stack.pop() else { break };
            order.positions[current] = next;
            next += 1;
            at = order.entries[current].right;
        }
        Ok(Some(order))
    }

    /// [`Self::build`] with every request admitted.
    pub(super) fn build_unmetered(lists: &[&'k [Arc<CheckedNodeId>]]) -> Option<Self> {
        Self::build(lists, &mut |_, _| Ok(())).ok().flatten()
    }

    /// The equality token of a key built into the order: keys that are equal
    /// share one, in whichever document they were built.
    pub(super) fn token(&self, key: &Arc<CheckedNodeId>) -> Option<usize> {
        let slot = self.slot(Arc::as_ptr(key))?;
        Some(self.pointers[slot].1).filter(|entry| *entry != NO_ENTRY)
    }

    /// The dense rank of a key built into the order, in `CheckedNodeId::cmp`
    /// order: equal keys share a rank.
    pub(super) fn rank(&self, key: &Arc<CheckedNodeId>) -> Option<usize> {
        self.positions.get(self.token(key)?).copied()
    }

    #[allow(dead_code)] // Consumed by the graph validators' import index.
    /// The token of a resolved ID equal to a key of the order, found without
    /// allocating, or `None` when no key equals it or an operand of it is not
    /// a key of the order.
    pub(super) fn find(&self, id: &CheckedNodeId) -> Option<usize> {
        let mut at = self.root;
        while let Some(current) = at {
            at = match self.compare(id, self.entries[current].key)? {
                std::cmp::Ordering::Equal => return Some(current),
                std::cmp::Ordering::Less => self.entries[current].left,
                std::cmp::Ordering::Greater => self.entries[current].right,
            };
        }
        None
    }

    fn slot(&self, address: *const CheckedNodeId) -> Option<usize> {
        self.pointers
            .binary_search_by_key(&address, |(pointer, _)| *pointer)
            .ok()
    }

    fn entry_of(&self, operand: &Arc<CheckedNodeId>) -> Option<usize> {
        let slot = self.slot(Arc::as_ptr(operand))?;
        Some(self.pointers[slot].1).filter(|entry| *entry != NO_ENTRY)
    }

    fn size(&self, index: Option<usize>) -> usize {
        index.map_or(0, |at| self.entries[at].size)
    }

    fn position(&self, mut at: usize) -> usize {
        let mut position = self.size(self.entries[at].left);
        while let Some(parent) = self.entries[at].parent {
            if self.entries[parent].right == Some(at) {
                position += self.size(self.entries[parent].left) + 1;
            }
            at = parent;
        }
        position
    }

    /// `CheckedNodeId::cmp`, reading operand order from the tree. `None` when
    /// an operand of either ID is not in the order yet.
    fn compare(&self, left: &CheckedNodeId, right: &CheckedNodeId) -> Option<std::cmp::Ordering> {
        use std::cmp::Ordering;
        let package = left.package.cmp(&right.package);
        if package != Ordering::Equal {
            return Some(package);
        }
        for (a, b) in left.path.iter().zip(&right.path) {
            let order = match (a, b) {
                (CheckedNodePathSegment::Name(a), CheckedNodePathSegment::Name(b)) => a.cmp(b),
                (CheckedNodePathSegment::Index(a), CheckedNodePathSegment::Index(b))
                | (CheckedNodePathSegment::Operand(a), CheckedNodePathSegment::Operand(b)) => {
                    a.cmp(b)
                }
                (CheckedNodePathSegment::Node(a), CheckedNodePathSegment::Node(b)) => {
                    let (a, b) = (self.entry_of(a)?, self.entry_of(b)?);
                    self.position(a).cmp(&self.position(b))
                }
                (CheckedNodePathSegment::Name(_), _) => Ordering::Less,
                (_, CheckedNodePathSegment::Name(_)) => Ordering::Greater,
                (CheckedNodePathSegment::Index(_), _) => Ordering::Less,
                (CheckedNodePathSegment::Operand(_), CheckedNodePathSegment::Index(_)) => {
                    Ordering::Greater
                }
                (CheckedNodePathSegment::Operand(_), _) => Ordering::Less,
                (
                    CheckedNodePathSegment::Dependency {
                        package: a,
                        node: x,
                    },
                    CheckedNodePathSegment::Dependency {
                        package: b,
                        node: y,
                    },
                ) => a.cmp(b).then(x.cmp(y)),
                (CheckedNodePathSegment::Dependency { .. }, CheckedNodePathSegment::Node(_)) => {
                    Ordering::Less
                }
                (CheckedNodePathSegment::Dependency { .. }, _) => Ordering::Greater,
                (CheckedNodePathSegment::Node(_), _) => Ordering::Greater,
            };
            if order != Ordering::Equal {
                return Some(order);
            }
        }
        Some(
            left.path
                .len()
                .cmp(&right.path.len())
                .then_with(|| left.ordinal.cmp(&right.ordinal)),
        )
    }

    fn rotate_up(&mut self, child: usize) {
        let Some(parent) = self.entries[child].parent else {
            return;
        };
        let grand = self.entries[parent].parent;
        if self.entries[parent].left == Some(child) {
            let moved = self.entries[child].right;
            self.entries[parent].left = moved;
            if let Some(moved) = moved {
                self.entries[moved].parent = Some(parent);
            }
            self.entries[child].right = Some(parent);
        } else {
            let moved = self.entries[child].left;
            self.entries[parent].right = moved;
            if let Some(moved) = moved {
                self.entries[moved].parent = Some(parent);
            }
            self.entries[child].left = Some(parent);
        }
        self.entries[parent].parent = Some(child);
        self.entries[child].parent = grand;
        if let Some(grand) = grand {
            if self.entries[grand].left == Some(parent) {
                self.entries[grand].left = Some(child);
            } else {
                self.entries[grand].right = Some(child);
            }
        } else {
            self.root = Some(child);
        }
        self.entries[parent].size =
            1 + self.size(self.entries[parent].left) + self.size(self.entries[parent].right);
        self.entries[child].size =
            1 + self.size(self.entries[child].left) + self.size(self.entries[child].right);
    }

    /// Enters `key`, or returns the entry of the key equal to it. `None` when
    /// an operand has no entry yet.
    fn insert(&mut self, key: &'k CheckedNodeId) -> Option<usize> {
        use std::cmp::Ordering;
        let mut parent = None;
        let mut at = self.root;
        let mut side = Ordering::Equal;
        while let Some(current) = at {
            side = self.compare(key, self.entries[current].key)?;
            if side == Ordering::Equal {
                return Some(current);
            }
            parent = Some(current);
            at = if side == Ordering::Less {
                self.entries[current].left
            } else {
                self.entries[current].right
            };
        }
        // The priority is for tree balance only; it never identifies a
        // package, file or tool, and it does not affect structural order.
        self.random = self
            .random
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let index = self.entries.len();
        self.entries.push(OrderEntry {
            key,
            parent,
            left: None,
            right: None,
            size: 1,
            priority: self.random,
        });
        if let Some(parent) = parent {
            if side == Ordering::Less {
                self.entries[parent].left = Some(index);
            } else {
                self.entries[parent].right = Some(index);
            }
            let mut ancestor = Some(parent);
            while let Some(current) = ancestor {
                self.entries[current].size += 1;
                ancestor = self.entries[current].parent;
            }
        } else {
            self.root = Some(index);
        }
        while let Some(parent) = self.entries[index].parent {
            if self.entries[index].priority <= self.entries[parent].priority {
                break;
            }
            self.rotate_up(index);
        }
        Some(index)
    }
}
