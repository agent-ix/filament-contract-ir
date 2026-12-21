// SPDX-License-Identifier: AGPL-3.0-or-later
//! Bounded borrowed nominal reads for FR-354. Identity payloads originate in
//! the FSL stage; a caller-created row alone grants no producer authority.

use super::super::native_join_storage::{LeasedVec, check_text_bytes};
use super::super::{
    CheckedDeclaration, CheckedNodeId, CheckedNodeOwner, CheckedNodePathSegment, CheckedPackageV2,
    CheckedSemanticNodeV2, CheckedTerm, NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource,
};
use super::{CheckedRational, DimensionTerm, NominalBodyKind};
use filament_exact::{Bounds, NodeKey, Stop, StorageBudget, UnitId};

/// A producer-issued identity with its closed nominal form.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NominalIdentity<'a> {
    /// A declared unit, never a derived compound-unit identity.
    Unit(&'a UnitId),
    /// An enum declaration.
    Enum(&'a NodeKey),
}

/// A FSL-stage declaration row carrying canonical IR selection facts.
/// The owner and original declaration are compared with the admitted node;
/// no identity is derived from their display spelling.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NominalDeclarationRow<'a> {
    /// Selected structural node.
    pub node: &'a CheckedNodeId,
    /// Selected source/document owner.
    pub owner: &'a CheckedNodeOwner,
    /// Original declaration selected by the producer.
    pub declaration: &'a CheckedDeclaration,
    /// Opaque Exact identity issued by that producer.
    pub identity: NominalIdentity<'a>,
}

/// A FSL-stage member row tied to one selected enum and case.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EnumMemberRow<'a> {
    /// Admitted enum-value node.
    pub node: &'a CheckedNodeId,
    /// Selected declaring enum node.
    pub declaration: &'a CheckedNodeId,
    /// Producer-selected case, not an identity inferred from a name.
    pub case: &'a str,
    /// Producer-issued enum member key.
    pub identity: &'a NodeKey,
}

/// Stable reason a nominal read cannot return a complete view.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NominalReadCode {
    /// The selected structural node is absent.
    MissingNode,
    /// Required FSL-stage identity evidence is absent.
    MissingWitness,
    /// A row names a different owner, declaration or enum case.
    ForeignWitness,
    /// Repeated nodes or competing Exact identities are not unique.
    ConflictingWitness,
    /// The selected admitted form has no faithful nominal read.
    UnsupportedForm,
    /// A dimension, target or selected conversion closure is absent.
    UnresolvedConversion,
    /// The join stage's discrete visit limit was reached.
    LimitReached,
    /// The original execution bounds stopped the read.
    Stopped,
}

/// A typed refusal with the first failing node locus.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("nominal read {code:?} at {node:?}")]
pub struct NominalReadError<'a> {
    /// Stable closed refusal code.
    pub code: NominalReadCode,
    /// First selected or referenced node that could not be read.
    pub node: &'a CheckedNodeId,
    /// Original value, cancellation or physical stop.
    pub stop: Option<filament_exact::Stop>,
}

/// Result of a bounded nominal read, preserving execution stops as a distinct
/// outcome from semantic refusal.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum NominalReadBoundedError<'a> {
    /// The requested nominal view is missing or disagrees with admission.
    #[error(transparent)]
    Refused(NominalReadError<'a>),
    /// Kernel value, cancellation, or storage bounds stopped the read.
    #[error("nominal read stopped: {0:?}")]
    Stopped(Stop),
}

fn bounded_nominal_error<'a>(mut error: NominalReadError<'a>) -> NominalReadBoundedError<'a> {
    match error.stop.take() {
        Some(stop) => NominalReadBoundedError::Stopped(stop),
        None => NominalReadBoundedError::Refused(error),
    }
}

enum BudgetOwner<'b> {
    Legacy(&'b mut NativeJoinBudget),
    Bounded {
        bounds: &'b Bounds,
        storage: &'b StorageBudget,
    },
}

struct Budget<'b> {
    owner: BudgetOwner<'b>,
}
impl Budget<'_> {
    fn native(budget: &mut NativeJoinBudget) -> Budget<'_> {
        budget.begin();
        Budget {
            owner: BudgetOwner::Legacy(budget),
        }
    }

    fn bounded(bounds: &Bounds, storage: &StorageBudget) -> Budget<'_> {
        Budget {
            owner: BudgetOwner::Bounded { bounds, storage },
        }
    }

    fn bounds(&self) -> &Bounds {
        match &self.owner {
            BudgetOwner::Legacy(native) => native.bounds(),
            BudgetOwner::Bounded { bounds, .. } => bounds,
        }
    }

    fn storage(&self) -> &StorageBudget {
        match &self.owner {
            BudgetOwner::Legacy(native) => native.storage(),
            BudgetOwner::Bounded { storage, .. } => storage,
        }
    }

    fn graph_locus(&mut self, position: usize) {
        if let BudgetOwner::Legacy(native) = &mut self.owner {
            if native.active_locus().is_some() {
                native.set_active_locus(Some(NativeJoinLocus {
                    source: NativeJoinLocusSource::GraphNode(position),
                    form: "selected_unit_definition",
                }));
            }
        }
    }

    fn vector<T>(&self) -> LeasedVec<T> {
        LeasedVec::with_capacity(self.storage(), 0).expect("an empty vector owns no storage")
    }

    fn stopped<'a>(&self, node: &'a CheckedNodeId, stop: Stop) -> NominalReadError<'a> {
        NominalReadError {
            code: NominalReadCode::Stopped,
            node,
            stop: Some(stop),
        }
    }

    fn error<'a>(&self, code: NominalReadCode, node: &'a CheckedNodeId) -> NominalReadError<'a> {
        let stop = match &self.owner {
            BudgetOwner::Legacy(native) => native.read_stop().cloned(),
            BudgetOwner::Bounded { .. } => None,
        };
        NominalReadError {
            code: if stop.is_some() {
                NominalReadCode::Stopped
            } else {
                code
            },
            node,
            stop,
        }
    }
    fn charge<'a>(
        &mut self,
        amount: usize,
        node: &'a CheckedNodeId,
    ) -> Result<(), NominalReadError<'a>> {
        if let BudgetOwner::Bounded { bounds, .. } = &self.owner {
            bounds
                .poll()
                .map_err(|stop| self.stopped(node, stop))?;
            return Ok(());
        }
        let failed = match &mut self.owner {
            BudgetOwner::Legacy(native) => {
                let amount = u128::try_from(amount).unwrap_or(u128::MAX);
                !native.poll_read() || !native.visit(amount)
            }
            BudgetOwner::Bounded { .. } => unreachable!("bounded owner returned above"),
        };
        if failed {
            return Err(self.error(NominalReadCode::LimitReached, node));
        }
        Ok(())
    }
    fn text<'a>(
        &mut self,
        text: &str,
        node: &'a CheckedNodeId,
    ) -> Result<(), NominalReadError<'a>> {
        check_text_bytes(self.bounds(), text.len()).map_err(|stop| self.stopped(node, stop))
    }
    fn identity<'a>(&mut self, root: &'a CheckedNodeId) -> Result<(), NominalReadError<'a>> {
        let mut pending = self.vector();
        pending
            .push(root)
            .map_err(|stop| self.stopped(root, stop))?;
        while let Some(node) = pending.pop() {
            self.charge(1, root)?;
            check_text_bytes(self.bounds(), node.package.len())
                .map_err(|stop| self.stopped(root, stop))?;
            for segment in &node.path {
                self.charge(1, root)?;
                match segment {
                    CheckedNodePathSegment::Name(name) => {
                        check_text_bytes(self.bounds(), name.len())
                            .map_err(|stop| self.stopped(root, stop))?
                    }
                    CheckedNodePathSegment::Node(child) => {
                        pending
                            .push(child)
                            .map_err(|stop| self.stopped(root, stop))?;
                    }
                    CheckedNodePathSegment::Index(_)
                    | CheckedNodePathSegment::Operand(_)
                    | CheckedNodePathSegment::Dependency { .. } => {}
                }
            }
        }
        Ok(())
    }
    fn node<'a>(
        &mut self,
        package: &'a CheckedPackageV2,
        id: &'a CheckedNodeId,
    ) -> Result<&'a CheckedSemanticNodeV2, NominalReadError<'a>> {
        self.node_with_position(package, id).map(|(_, node)| node)
    }

    fn node_with_position<'a>(
        &mut self,
        package: &'a CheckedPackageV2,
        id: &'a CheckedNodeId,
    ) -> Result<(usize, &'a CheckedSemanticNodeV2), NominalReadError<'a>> {
        // Identity work is reserved before comparing the key in the retained index.
        self.identity(id)?;
        let (position, node) = package
            .node_with_position(id)
            .ok_or_else(|| self.error(NominalReadCode::MissingNode, id))?;
        self.graph_locus(position);
        Ok((position, node))
    }
}

/// One unit's admitted conversion edge. All semantic values are borrowed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnitRead<'a> {
    /// Canonical admitted unit node, including owner and original declaration.
    pub node: &'a CheckedSemanticNodeV2,
    /// Producer-issued declared identity.
    pub identity: &'a UnitId,
    /// Admitted dimension node.
    pub dimension: &'a CheckedSemanticNodeV2,
    /// Whether the admitted dimension is declared as a base.
    pub dimension_base: bool,
    /// Canonical dimension powers, also empty for a dimensionless derived dimension.
    pub dimension_terms: &'a [DimensionTerm],
    /// Admitted target node, absent only for a root unit.
    pub target: Option<&'a CheckedSemanticNodeV2>,
    /// Exact conversion scale borrowed from the canonical body.
    pub scale: &'a CheckedRational,
    /// Exact conversion offset borrowed from the canonical body.
    pub offset: &'a CheckedRational,
}

/// One canonical dimension in the selected units' transitive dimension closure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DimensionRead<'a> {
    /// Admitted dimension node with original owner and declaration.
    pub node: &'a CheckedSemanticNodeV2,
    /// Whether this dimension was declared as a base.
    pub base: bool,
    /// Canonical powers, borrowed without rebuilding the dimension expression.
    pub terms: &'a [DimensionTerm],
}

/// A complete selected unit closure, not a second unit graph implementation.
#[derive(Debug, Eq, PartialEq)]
pub struct UnitDefinitionRead<'a> {
    /// Units in the caller's selected order; every target has a witnessed row.
    pub units: LeasedVec<UnitRead<'a>>,
    /// Complete dimension dependency closure, in first-encounter order.
    pub dimensions: LeasedVec<DimensionRead<'a>>,
}

/// A selected enum member in its admitted authored position.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EnumMemberRead<'a> {
    /// Canonical admitted member node.
    pub node: &'a CheckedSemanticNodeV2,
    /// Producer-issued member identity.
    pub identity: &'a NodeKey,
    /// Case borrowed from the admitted declaration, in authored order.
    pub case: &'a str,
    /// Zero-based authored member position.
    pub position: usize,
}

/// One selected enum's canonical declaration and complete witnessed members.
#[derive(Debug, Eq, PartialEq)]
pub struct EnumRead<'a> {
    /// Canonical admitted declaration node.
    pub node: &'a CheckedSemanticNodeV2,
    /// Producer-issued declaration identity.
    pub identity: &'a NodeKey,
    /// Admitted ordering flag.
    pub ordered: bool,
    /// Every declared member, in its admitted authored order.
    pub members: LeasedVec<EnumMemberRead<'a>>,
}

fn declaration<'a>(
    package: &'a CheckedPackageV2,
    row: &NominalDeclarationRow<'a>,
    budget: &mut Budget<'_>,
) -> Result<&'a CheckedSemanticNodeV2, NominalReadError<'a>> {
    let node = budget.node(package, row.node)?;
    budget.charge(1, row.node)?;
    match row.owner {
        CheckedNodeOwner::Source {
            authority,
            identity,
        } => {
            budget.text(authority, row.node)?;
            budget.text(identity, row.node)?;
        }
        CheckedNodeOwner::Model { identity, node } => {
            budget.text(identity, row.node)?;
            budget.text(node, row.node)?;
        }
        CheckedNodeOwner::ModelRoot { identity } => budget.text(identity, row.node)?,
    }
    for segment in &row.declaration.qualified_name {
        budget.charge(1, row.node)?;
        budget.text(segment, row.node)?;
    }
    // Nominal source bodies are retained as typed terms. Model-owned nominal
    // forms that need a different retained producer join refuse below.
    if !matches!(node.owner, Some(CheckedNodeOwner::Source { .. })) {
        return Err(budget.error(NominalReadCode::UnsupportedForm, row.node));
    }
    if node.owner.as_ref() != Some(row.owner) || node.declaration.as_ref() != Some(row.declaration)
    {
        return Err(budget.error(NominalReadCode::ForeignWitness, row.node));
    }
    Ok(node)
}

impl CheckedPackageV2 {
    /// Read a complete selected unit conversion closure from FSL-stage rows.
    ///
    /// Every requested unit needs a unique row, and every target must
    /// occur exactly once; roots retain `None`, not an invented self edge.
    /// Opaque Exact identities remain producer facts, as FR-352 specifies.
    /// The caller budget limits traversal visits; temporary collections lease storage from its owner.
    pub fn read_unit_definition<'a>(
        &'a self,
        requested: &'a [CheckedNodeId],
        rows: &'a [NominalDeclarationRow<'a>],
        native_budget: &mut NativeJoinBudget,
    ) -> Result<UnitDefinitionRead<'a>, NominalReadError<'a>> {
        let mut budget = Budget::native(native_budget);
        self.read_unit_definition_inner(requested, rows, None, None, &mut budget)
    }

    /// Read a complete selected unit conversion closure under kernel bounds
    /// and the caller's live storage owner, without a work counter.
    pub fn read_unit_definition_bounded<'a>(
        &'a self,
        requested: &'a [CheckedNodeId],
        rows: &'a [NominalDeclarationRow<'a>],
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<UnitDefinitionRead<'a>, NominalReadBoundedError<'a>> {
        bounds.poll().map_err(NominalReadBoundedError::Stopped)?;
        let mut budget = Budget::bounded(bounds, storage);
        self.read_unit_definition_inner(requested, rows, None, None, &mut budget)
            .map_err(bounded_nominal_error)
    }

    pub(crate) fn read_unit_definition_runtime<'a>(
        &'a self,
        requested: &'a [CheckedNodeId],
        rows: &'a [NominalDeclarationRow<'a>],
        positions: &[usize],
        dimension_positions: &mut LeasedVec<usize>,
        native_budget: &mut NativeJoinBudget,
    ) -> Result<UnitDefinitionRead<'a>, NominalReadError<'a>> {
        let mut budget = Budget::native(native_budget);
        self.read_unit_definition_inner(
            requested,
            rows,
            Some(positions),
            Some(dimension_positions),
            &mut budget,
        )
    }

    pub(crate) fn read_unit_definition_runtime_bounded<'a>(
        &'a self,
        requested: &'a [CheckedNodeId],
        rows: &'a [NominalDeclarationRow<'a>],
        positions: &[usize],
        dimension_positions: &mut LeasedVec<usize>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<UnitDefinitionRead<'a>, NominalReadBoundedError<'a>> {
        bounds.poll().map_err(NominalReadBoundedError::Stopped)?;
        let mut budget = Budget::bounded(bounds, storage);
        self.read_unit_definition_inner(
            requested,
            rows,
            Some(positions),
            Some(dimension_positions),
            &mut budget,
        )
        .map_err(bounded_nominal_error)
    }

    fn read_unit_definition_inner<'a>(
        &'a self,
        requested: &'a [CheckedNodeId],
        rows: &'a [NominalDeclarationRow<'a>],
        positions: Option<&[usize]>,
        mut dimension_positions: Option<&mut LeasedVec<usize>>,
        budget: &mut Budget<'_>,
    ) -> Result<UnitDefinitionRead<'a>, NominalReadError<'a>> {
        if let Some(position) = positions.and_then(|positions| positions.first()) {
            budget.graph_locus(*position);
        }
        let mut pending = budget.vector();
        let mut units = budget.vector();
        let mut nodes = budget.vector();
        let mut identities = budget.vector();
        for (index, row) in rows.iter().enumerate() {
            if let Some(position) = positions.and_then(|positions| positions.get(index)) {
                budget.graph_locus(*position);
            }
            budget.charge(1, row.node)?;
            let node = declaration(self, row, budget)?;
            let NominalIdentity::Unit(identity @ UnitId::Declared(key)) = row.identity else {
                return Err(budget.error(NominalReadCode::UnsupportedForm, row.node));
            };

            if !nodes
                .insert_unique(row.node)
                .map_err(|stop| budget.stopped(row.node, stop))?
            {
                return Err(budget.error(NominalReadCode::ConflictingWitness, row.node));
            }

            if !identities
                .insert_unique(key)
                .map_err(|stop| budget.stopped(row.node, stop))?
            {
                return Err(budget.error(NominalReadCode::ConflictingWitness, row.node));
            }
            let CheckedTerm::NominalBody(body) = &node.body else {
                return Err(budget.error(NominalReadCode::UnsupportedForm, row.node));
            };
            let NominalBodyKind::Unit {
                dimension_node_id,
                target_unit_node_id,
                scale,
                offset,
            } = &body.kind
            else {
                return Err(budget.error(NominalReadCode::UnsupportedForm, row.node));
            };
            let (dimension_position, dimension) =
                budget.node_with_position(self, dimension_node_id)?;
            let CheckedTerm::NominalBody(dimension_body) = &dimension.body else {
                return Err(budget.error(NominalReadCode::UnresolvedConversion, dimension_node_id));
            };
            let NominalBodyKind::Dimension {
                base: dimension_base,
                terms: dimension_terms,
            } = &dimension_body.kind
            else {
                return Err(budget.error(NominalReadCode::UnresolvedConversion, dimension_node_id));
            };
            budget.charge(dimension_terms.len(), dimension_node_id)?;
            let target = target_unit_node_id
                .as_ref()
                .map(|id| budget.node(self, id))
                .transpose()?;
            budget.graph_locus(dimension_position);

            pending
                .push((dimension_position, dimension))
                .map_err(|stop| budget.stopped(row.node, stop))?;
            if let Some(position) = positions.and_then(|positions| positions.get(index)) {
                budget.graph_locus(*position);
            }

            units
                .push(UnitRead {
                    node,
                    identity,
                    dimension,
                    dimension_base: *dimension_base,
                    dimension_terms,
                    target,
                    scale,
                    offset,
                })
                .map_err(|stop| budget.stopped(row.node, stop))?;
        }
        let mut requests = budget.vector();
        for (index, id) in requested.iter().enumerate() {
            if let Some(position) = positions.and_then(|positions| positions.get(index)) {
                budget.graph_locus(*position);
            }
            budget.identity(id)?;

            if !requests
                .insert_unique(id)
                .map_err(|stop| budget.stopped(id, stop))?
            {
                return Err(budget.error(NominalReadCode::ConflictingWitness, id));
            }
            if !nodes.binary_search(&id).is_ok() {
                return Err(budget.error(NominalReadCode::MissingWitness, id));
            }
        }
        for (index, row) in rows.iter().enumerate() {
            if let Some(position) = positions.and_then(|positions| positions.get(index)) {
                budget.graph_locus(*position);
            }
            budget.charge(1, row.node)?;
            if !requests.binary_search(&row.node).is_ok() {
                return Err(budget.error(NominalReadCode::ForeignWitness, row.node));
            }
        }
        // Admission checks conversion consistency/cycles. This read additionally
        // requires a witnessed selected row for every retained target.
        for (index, unit) in units.iter().enumerate() {
            if let Some(position) = positions.and_then(|positions| positions.get(index)) {
                budget.graph_locus(*position);
            }
            budget.charge(1, &unit.node.node_id)?;
            if let Some(target) = unit.target {
                if !nodes.binary_search(&&target.node_id).is_ok() {
                    return Err(budget.error(NominalReadCode::MissingWitness, &target.node_id));
                }
            }
        }
        let mut dimensions = budget.vector();
        let mut seen = budget.vector();
        let mut next = 0;
        while let Some((position, dimension)) = pending.get(next).copied() {
            budget.graph_locus(position);
            next += 1;
            budget.identity(&dimension.node_id)?;

            if !seen
                .insert_unique(&dimension.node_id)
                .map_err(|stop| budget.stopped(&dimension.node_id, stop))?
            {
                continue;
            }
            let CheckedTerm::NominalBody(body) = &dimension.body else {
                return Err(budget.error(NominalReadCode::UnresolvedConversion, &dimension.node_id));
            };
            let NominalBodyKind::Dimension { base, terms } = &body.kind else {
                return Err(budget.error(NominalReadCode::UnresolvedConversion, &dimension.node_id));
            };
            for term in terms {
                // A child lookup changes the active coordinate; each sibling term
                // starts again at its already-reserved parent dimension position.
                budget.graph_locus(position);
                budget.charge(1, &dimension.node_id)?;
                budget.text(&term.exponent, &dimension.node_id)?;
                let (child_position, child) =
                    budget.node_with_position(self, &term.dimension_node_id)?;

                pending
                    .push((child_position, child))
                    .map_err(|stop| budget.stopped(&dimension.node_id, stop))?;
            }
            budget.graph_locus(position);
            if let Some(metadata) = dimension_positions.as_mut() {
                metadata
                    .push(position)
                    .map_err(|stop| budget.stopped(&dimension.node_id, stop))?;
            }

            dimensions
                .push(DimensionRead {
                    node: dimension,
                    base: *base,
                    terms,
                })
                .map_err(|stop| budget.stopped(&dimension.node_id, stop))?;
        }
        Ok(UnitDefinitionRead { units, dimensions })
    }

    /// Read one enum and all its witnessed members in canonical authored order.
    /// Missing, competing and foreign-case rows refuse before returning a view.
    pub fn read_enum_index<'a>(
        &'a self,
        selected: &NominalDeclarationRow<'a>,
        rows: &'a [EnumMemberRow<'a>],
        native_budget: &mut NativeJoinBudget,
    ) -> Result<EnumRead<'a>, NominalReadError<'a>> {
        let mut budget = Budget::native(native_budget);
        self.read_enum_index_inner(selected, rows, &mut budget)
    }

    fn read_enum_index_inner<'a>(
        &'a self,
        selected: &NominalDeclarationRow<'a>,
        rows: &'a [EnumMemberRow<'a>],
        budget: &mut Budget<'_>,
    ) -> Result<EnumRead<'a>, NominalReadError<'a>> {
        let node = declaration(self, selected, budget)?;
        let NominalIdentity::Enum(identity) = selected.identity else {
            return Err(budget.error(NominalReadCode::UnsupportedForm, selected.node));
        };
        let CheckedTerm::NominalBody(body) = &node.body else {
            return Err(budget.error(NominalReadCode::UnsupportedForm, selected.node));
        };
        let Some((ordered, cases)) = body.enum_details() else {
            return Err(budget.error(NominalReadCode::UnsupportedForm, selected.node));
        };
        let mut members = budget.vector();
        let mut nodes = budget.vector();
        let mut keys = budget.vector();
        for row in rows {
            budget.identity(row.declaration)?;
            budget.charge(1, row.node)?;
            budget.text(row.case, row.node)?;
            let mut declared = false;
            for case in cases {
                budget.charge(1, row.node)?;
                budget.text(case, row.node)?;
                declared |= case.as_ref() == row.case;
            }
            if row.declaration != selected.node || !declared {
                return Err(budget.error(NominalReadCode::ForeignWitness, row.node));
            }
            if !nodes
                .insert_unique(row.node)
                .map_err(|stop| budget.stopped(row.node, stop))?
                || !keys
                    .insert_unique(row.identity)
                    .map_err(|stop| budget.stopped(row.node, stop))?
                || row.identity == identity
            {
                return Err(budget.error(NominalReadCode::ConflictingWitness, row.node));
            }
            let member = budget.node(self, row.node)?;
            let CheckedTerm::Literal {
                type_id,
                value_kind: crate::LiteralKind::Enum,
                value,
            } = &member.body
            else {
                return Err(budget.error(NominalReadCode::UnsupportedForm, row.node));
            };
            if type_id != selected.node || value.as_str() != Some(row.case) {
                return Err(budget.error(NominalReadCode::ForeignWitness, row.node));
            }
        }
        for (position, case) in cases.iter().enumerate() {
            let mut matched = None;
            for row in rows {
                budget.charge(1, &node.node_id)?;
                if row.case == case.as_ref() {
                    if matched.is_some() {
                        return Err(budget.error(NominalReadCode::ConflictingWitness, row.node));
                    }
                    matched = Some(row);
                }
            }
            let row = matched
                .ok_or_else(|| budget.error(NominalReadCode::MissingWitness, &node.node_id))?;
            let member = budget.node(self, row.node)?;
            members
                .push(EnumMemberRead {
                    node: member,
                    identity: row.identity,
                    case,
                    position,
                })
                .map_err(|stop| budget.stopped(row.node, stop))?;
        }
        Ok(EnumRead {
            node,
            identity,
            ordered,
            members,
        })
    }

    /// Read one enum and its witnessed members under kernel bounds and the
    /// caller's live storage owner, without a work counter.
    pub fn read_enum_index_bounded<'a>(
        &'a self,
        selected: &NominalDeclarationRow<'a>,
        rows: &'a [EnumMemberRow<'a>],
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<EnumRead<'a>, NominalReadBoundedError<'a>> {
        bounds.poll().map_err(NominalReadBoundedError::Stopped)?;
        let mut budget = Budget::bounded(bounds, storage);
        self.read_enum_index_inner(selected, rows, &mut budget)
            .map_err(bounded_nominal_error)
    }
}

#[cfg(test)]
mod bounded_nominal_read_tests {
    use super::*;

    #[test]
    fn bounded_nominal_entries_keep_refusal_and_stop_distinct() {
        let package = crate::checked_package::v2::composite_operands::tests::package();
        let node = package
            .node_ids_ascending()
            .next()
            .expect("fixture package has a graph node")
            .clone();
        let storage = crate::exact_fixture::storage();
        let bounds = crate::exact_fixture::bounds();
        let requested = [node.clone()];
        let missing = package
            .read_unit_definition_bounded(&requested, &[], &bounds, &storage)
            .expect_err("requested unit requires a declaration row");
        assert!(matches!(
            missing,
            NominalReadBoundedError::Refused(NominalReadError {
                code: NominalReadCode::MissingWitness,
                ..
            })
        ));

        let owner = CheckedNodeOwner::ModelRoot {
            identity: "document".into(),
        };
        let declaration = CheckedDeclaration {
            qualified_name: vec![],
        };
        let key = crate::exact_fixture::node_key(
            "bounded-nominal-test",
            vec![filament_exact::PathSegment::Text("enum".into())],
            0,
        )
        .unwrap();
        let selected = NominalDeclarationRow {
            node: &node,
            owner: &owner,
            declaration: &declaration,
            identity: NominalIdentity::Enum(&key),
        };
        let missing_enum = package
            .read_enum_index_bounded(&selected, &[], &bounds, &storage)
            .expect_err("fixture node is not a declared nominal source enum");
        assert!(matches!(
            missing_enum,
            NominalReadBoundedError::Refused(NominalReadError { .. })
        ));

        let stopped_bounds = crate::exact_fixture::bounds();
        stopped_bounds
            .cancel()
            .cancel(filament_exact::CancelCause::Requested);
        assert!(matches!(
            package.read_unit_definition_bounded(&[], &[], &stopped_bounds, &storage),
            Err(NominalReadBoundedError::Stopped(Stop::Cancelled { .. }))
        ));
        assert!(matches!(
            package.read_enum_index_bounded(&selected, &[], &stopped_bounds, &storage),
            Err(NominalReadBoundedError::Stopped(Stop::Cancelled { .. }))
        ));
    }
}
