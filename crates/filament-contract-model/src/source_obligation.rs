// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! FR-052 typed source-obligation input and owner enumeration boundary.
//!
//! Owner outcomes retain enumerator state, while the census deterministically
//! evaluates four synthetic or owner-issued inventories and authored assertions.
//! The IR V2 adapter traverses an admitted graph here; external owner traversal
//! remains the responsibility of each external owner's adapter.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use crate::{
    CheckedNodeId, CheckedOccurrence, CheckedPackageIncomplete, CheckedPackageRefusal,
    CheckedPackageV2, CheckedPackageV2ReadResult, SourceIdentity,
};

/// The owner whose inventory rows an outcome carries.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum SourceInventoryOwner {
    /// Quire's selected authored acceptance criteria.
    Quire,
    /// Contract IR V2 semantic graph and source occurrences.
    IrV2,
    /// FSL checked requirements and native pending obligations.
    Fsl,
    /// Selected `quire-code-rs` modules and functions.
    QuireCodeRs,
}

/// The named scope an owner reports rows for.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum SourceInventoryScope {
    /// Every authored criterion in the selected Quire corpus and obligation scope.
    QuireSelectedAuthoredCriteria,
    /// Every semantic node and source occurrence in the selected V2 graph.
    IrV2SemanticGraphAndOccurrences,
    /// Every checked requirement and native pending obligation for the request.
    FslCheckedRequirementsAndPendingObligations,
    /// Every selected production module and function fact.
    QuireCodeRsProductionModulesAndFunctions,
}

impl SourceInventoryScope {
    /// The only owner that can enumerate this named scope.
    pub const fn owner(self) -> SourceInventoryOwner {
        match self {
            Self::QuireSelectedAuthoredCriteria => SourceInventoryOwner::Quire,
            Self::IrV2SemanticGraphAndOccurrences => SourceInventoryOwner::IrV2,
            Self::FslCheckedRequirementsAndPendingObligations => SourceInventoryOwner::Fsl,
            Self::QuireCodeRsProductionModulesAndFunctions => SourceInventoryOwner::QuireCodeRs,
        }
    }
}

/// A cancellation reason reported by an owner that actually accepts cancellation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceInventoryCancelCause {
    /// Explicit cancellation was requested.
    Requested,
    /// The owner's deadline expired.
    Deadline,
}

/// Typed cause explaining why owner enumeration did not exhaust its scope.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SourceInventoryIncompleteReason {
    /// Enumeration stopped before normal exhaustion.
    EarlyStop {
        /// Owner whose enumeration stopped.
        owner: SourceInventoryOwner,
    },
    /// The owner's selected input could not be parsed.
    ParseFailed {
        /// Owner whose selected input failed to parse.
        owner: SourceInventoryOwner,
        /// Owner-native parse cause retained by the adapter.
        cause: Box<str>,
    },
    /// The owner request failed.
    RequestFailed {
        /// Owner whose request failed.
        owner: SourceInventoryOwner,
        /// Owner-native request cause retained by the adapter.
        cause: Box<str>,
    },
    /// FSL's type work stopped at its first unaffordable charge.
    TypeWorkExhausted(Box<SourceTypeExhaustion>),
    /// FSL reported unfinished type admission for a native declaration handle.
    ///
    /// Produced only by FSL's composed-lane inventory; the spine inventory
    /// (FSL FR-514) has no such stop. Removed under IR-1304 once the
    /// composed lane is deleted (QSL-868, QSL-830).
    TypeAdmissionUnfinished {
        /// Native declaration handle whose type admission did not complete.
        declaration: SourceDeclarationHandle,
    },
    /// A selected production module was unavailable or could not be parsed.
    ModuleUnavailable {
        /// Selected module that was unavailable.
        module: SourceProductionModuleId,
        /// Owner-native module cause retained by the adapter.
        cause: Box<str>,
    },
    /// The admitted IR V2 reader stopped at its first exhausted limit.
    IrV2ReadLimit(CheckedPackageIncomplete),
    /// An owner with a native cancellation path stopped.
    Cancelled {
        /// Owner whose enumeration was cancelled.
        owner: SourceInventoryOwner,
        /// Native cancellation distinction retained without a dependency on the owner.
        cause: SourceInventoryCancelCause,
    },
}

impl SourceInventoryIncompleteReason {
    /// The owner to which this stop cause belongs.
    pub const fn owner(&self) -> SourceInventoryOwner {
        match self {
            Self::EarlyStop { owner }
            | Self::ParseFailed { owner, .. }
            | Self::RequestFailed { owner, .. }
            | Self::Cancelled { owner, .. } => *owner,
            Self::TypeWorkExhausted(_) | Self::TypeAdmissionUnfinished { .. } => {
                SourceInventoryOwner::Fsl
            }
            Self::ModuleUnavailable { .. } => SourceInventoryOwner::QuireCodeRs,
            Self::IrV2ReadLimit(_) => SourceInventoryOwner::IrV2,
        }
    }
}

/// FSL's native type-work capacity, without a dependency on FSL.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum SourceTypeWorkDimension {
    /// Inspected or copied bytes.
    Bytes,
    /// Entered declarations.
    Declarations,
    /// Syntax visits and boundary probes.
    Expressions,
    /// Type constraints and lookups.
    Constraints,
    /// Dependency visits.
    Edges,
    /// Reserved normalization work.
    Normalization,
    /// Retained records.
    Records,
    /// Maximum inspected depth.
    Depth,
}

/// FSL declaration handle projected into the selected binding namespace.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct SourceDeclarationHandle(pub usize);

/// FSL unit handle projected into the selected binding namespace.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct SourceUnitHandle(pub usize);

/// FSL expression handle projected from the original unit.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct SourceExpressionHandle(pub usize);

/// Exact native locus of a pending FSL obligation or exhausted charge.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct SourceObligationSite {
    /// Handle in the selected binding namespace.
    pub declaration: SourceDeclarationHandle,
    /// Handle in that namespace's units.
    pub unit: SourceUnitHandle,
    /// Unit-local expression handle, when present.
    pub expression: Option<SourceExpressionHandle>,
    /// Inclusive start byte of the original source span.
    pub start: usize,
    /// Exclusive end byte of the original source span.
    pub end: usize,
}

/// Source region of a FSL limit, including its source document identity.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct SourceByteRegion {
    /// Authority of the exact original source document.
    pub authority: Box<str>,
    /// Identity of that document under the authority.
    pub identity: Box<str>,
    /// Inclusive byte offset in that document.
    pub start: u64,
    /// Exclusive byte offset in that document.
    pub end: u64,
}

/// Native site and source region retained independently when FSL reports them.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct SourceTypeExhaustionSite {
    /// Native handles and unit-relative span, when the owner reports them.
    pub native: Option<SourceObligationSite>,
    /// Exact source document and byte region, when available.
    pub region: Option<SourceByteRegion>,
}

/// FSL's first unaffordable type-work charge, retaining only measured fields.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct SourceTypeExhaustion {
    /// Exact owner-native stage name, when reported.
    pub stage: Option<Box<str>>,
    /// Exact FR-255 setting name that raises the limit, when reported.
    pub setting: Option<Box<str>>,
    /// Exhausted capacity.
    pub dimension: SourceTypeWorkDimension,
    /// Effective capacity limit.
    pub limit: u64,
    /// Counter value that reached the limit, when reported.
    pub observed: Option<u128>,
    /// Successfully charged usage or prior depth, when reported.
    pub prior: Option<u128>,
    /// Unpaid increment or requested depth, when reported.
    pub requested: Option<u128>,
    /// Native site and source region where work stopped, when known.
    pub site: SourceTypeExhaustionSite,
}

/// FSL checked requirement occurrence: structural node plus native role and ordinal.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct SourceRequirementOccurrenceId {
    /// Structural identity of the checked requirement node.
    pub node: CheckedNodeId,
    /// FSL origin role, without restricting its native vocabulary.
    pub role: Box<str>,
    /// FSL origin ordinal.
    pub ordinal: u64,
}

/// Identity of an S2 requirement form before a checked requirement node exists.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct SourceRequirementFormId {
    /// Position among this unit's requirement forms in source order.
    pub ordinal: u64,
    /// Declared form name, when the form has one.
    pub declared_name: Option<Box<str>>,
}

/// FSL's native pending-obligation kind and any target it carries.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum SourcePendingObligationKind {
    /// Presence of an optional value.
    Presence,
    /// Arithmetic result range.
    ArithmeticRange,
    /// Nonzero divisor.
    Nonzero,
    /// Sum projection range.
    SumProjection,
    /// Every intermediate sum prefix.
    SumPrefixes,
    /// Totality of the exact callee declaration.
    PredicateTotal { target: SourceDeclarationHandle },
    /// Exact FR-057 capability label admitted by FSL.
    CapabilityKind(Box<str>),
    /// Runtime graph closure.
    GraphClosure,
    /// Runtime invocation context.
    InvocationContext,
    /// Runtime capture input.
    CaptureInput,
}

/// Identity of a FSL pending obligation from its exact native site and kind.
/// Identical site and kind values denote one inventory identity.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct SourcePendingObligationId {
    /// The native declaration, unit, expression, and span.
    pub site: SourceObligationSite,
    /// The native kind, including a predicate target when present.
    pub kind: SourcePendingObligationKind,
}

/// A production module identity supplied by the native code owner adapter.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SourceProductionModuleId(Box<str>);

impl SourceProductionModuleId {
    /// Retain the owner-native module key without interpreting it.
    pub fn new(value: impl Into<Box<str>>) -> Self {
        Self(value.into())
    }

    /// Borrow the owner-native module key.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SourceProductionModuleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A production function identity scoped by its owning module.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SourceProductionFunctionId {
    module: SourceProductionModuleId,
    function: Box<str>,
}

impl SourceProductionFunctionId {
    /// Retain owner-native module and function keys.
    pub fn new(module: SourceProductionModuleId, function: impl Into<Box<str>>) -> Self {
        Self {
            module,
            function: function.into(),
        }
    }

    /// Borrow this function's module identity.
    pub fn module(&self) -> &SourceProductionModuleId {
        &self.module
    }

    /// Borrow the owner-native function key.
    pub fn function(&self) -> &str {
        &self.function
    }
}

/// One IR V2 source occurrence, retaining its native node and occurrence keys.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct SourceSemanticOccurrenceId {
    node: CheckedNodeId,
    occurrence: CheckedOccurrence,
}

impl SourceSemanticOccurrenceId {
    /// Retain native IR V2 node and occurrence identities.
    pub fn new(node: CheckedNodeId, occurrence: CheckedOccurrence) -> Self {
        Self { node, occurrence }
    }

    /// Borrow the native semantic node identity.
    pub fn node(&self) -> &CheckedNodeId {
        &self.node
    }

    /// Borrow the native source occurrence identity.
    pub fn occurrence(&self) -> &CheckedOccurrence {
        &self.occurrence
    }
}

/// Quire's authored criterion within an obligation declaration and scoped document.
/// This identity is independent of a formal Contract IR clause.
///
/// ```compile_fail,E0308
/// use filament_contract_model::source_obligation::SourceAuthoredCriterionId;
/// use filament_contract_model::{ClauseId, ClauseRef, PackageId, RequirementId, RequirementRef, RequirementRevision};
/// let clause = ClauseRef::new(
///     RequirementRef::new(PackageId::new("pkg").unwrap(), RequirementId::new("REQ_a").unwrap(), RequirementRevision::new(1).unwrap()),
///     ClauseId::new("AC_1").unwrap(),
/// );
/// let _: SourceAuthoredCriterionId = clause;
/// ```
///
/// ```compile_fail,E0277
/// use filament_contract_model::source_obligation::SourceAuthoredCriterionId;
/// use filament_contract_model::{ClauseId, ClauseRef, PackageId, RequirementId, RequirementRef, RequirementRevision};
/// let clause = ClauseRef::new(
///     RequirementRef::new(PackageId::new("pkg").unwrap(), RequirementId::new("REQ_a").unwrap(), RequirementRevision::new(1).unwrap()),
///     ClauseId::new("AC_1").unwrap(),
/// );
/// let _: SourceAuthoredCriterionId = SourceAuthoredCriterionId::from(clause);
/// ```
///
/// ```compile_fail,E0277
/// use filament_contract_model::source_obligation::SourceAuthoredCriterionId;
/// use filament_contract_model::{ClauseId, ClauseRef, PackageId, RequirementId, RequirementRef, RequirementRevision};
/// let clause = ClauseRef::new(
///     RequirementRef::new(PackageId::new("pkg").unwrap(), RequirementId::new("REQ_a").unwrap(), RequirementRevision::new(1).unwrap()),
///     ClauseId::new("AC_1").unwrap(),
/// );
/// let _: SourceAuthoredCriterionId = clause.into();
/// ```
///
/// ```compile_fail,E0308
/// use filament_contract_model::source_obligation::{SourceAuthoredCriterionId, SourceRequirementOccurrenceId};
/// use filament_contract_model::{CheckedNodeId, CheckedNodePathSegment};
/// let requirement = SourceRequirementOccurrenceId { node: CheckedNodeId { package: "pkg".into(), path: vec![CheckedNodePathSegment::Name("claim".into())], ordinal: 0 }, role: "claim".into(), ordinal: 0 };
/// let _: SourceAuthoredCriterionId = requirement;
/// ```
///
/// ```compile_fail,E0277
/// use filament_contract_model::source_obligation::{SourceAuthoredCriterionId, SourceRequirementOccurrenceId};
/// use filament_contract_model::{CheckedNodeId, CheckedNodePathSegment};
/// let requirement = SourceRequirementOccurrenceId { node: CheckedNodeId { package: "pkg".into(), path: vec![CheckedNodePathSegment::Name("claim".into())], ordinal: 0 }, role: "claim".into(), ordinal: 0 };
/// let _: SourceAuthoredCriterionId = SourceAuthoredCriterionId::from(requirement);
/// ```
///
/// ```compile_fail,E0277
/// use filament_contract_model::source_obligation::{SourceAuthoredCriterionId, SourceRequirementOccurrenceId};
/// use filament_contract_model::{CheckedNodeId, CheckedNodePathSegment};
/// let requirement = SourceRequirementOccurrenceId { node: CheckedNodeId { package: "pkg".into(), path: vec![CheckedNodePathSegment::Name("claim".into())], ordinal: 0 }, role: "claim".into(), ordinal: 0 };
/// let _: SourceAuthoredCriterionId = requirement.into();
/// ```
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SourceAuthoredCriterionId {
    obligation_declaration: Box<str>,
    scoped_document: Box<str>,
    criterion_id: Box<str>,
}

impl SourceAuthoredCriterionId {
    /// Retain the three Quire-authored identity components without interpreting them.
    pub fn new(
        obligation_declaration: impl Into<Box<str>>,
        scoped_document: impl Into<Box<str>>,
        criterion_id: impl Into<Box<str>>,
    ) -> Self {
        Self {
            obligation_declaration: obligation_declaration.into(),
            scoped_document: scoped_document.into(),
            criterion_id: criterion_id.into(),
        }
    }

    /// Borrow the declared obligation source.
    pub fn obligation_declaration(&self) -> &str {
        &self.obligation_declaration
    }
    /// Borrow the document path relative to the selected scope.
    pub fn scoped_document(&self) -> &str {
        &self.scoped_document
    }
    /// Borrow the authored criterion identifier.
    pub fn criterion_id(&self) -> &str {
        &self.criterion_id
    }
}

/// Typed identity of an item in an owner inventory.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum SourceInventoryIdentity {
    /// A Quire-authored acceptance criterion.
    Criterion(SourceAuthoredCriterionId),
    /// A complete checked requirement record reported by FSL.
    RequirementRecord(SourceRequirementOccurrenceId),
    /// A partial S2 requirement form reported by FSL before a checked node exists.
    RequirementForm(SourceRequirementFormId),
    /// A semantic node from the selected IR V2 graph.
    SemanticNode {
        /// Native checked-node identity.
        identity: CheckedNodeId,
        /// Checked semantic type key carried by the node.
        semantic_type: CheckedNodeId,
    },
    /// A source occurrence from the selected IR V2 graph.
    SemanticOccurrence(SourceSemanticOccurrenceId),
    /// A native FSL pending-obligation identity.
    PendingObligation(SourcePendingObligationId),
    /// A selected production module.
    ProductionModule(SourceProductionModuleId),
    /// A selected production function.
    ProductionFunction(SourceProductionFunctionId),
}

impl SourceInventoryIdentity {
    fn owner(&self) -> SourceInventoryOwner {
        match self {
            Self::Criterion(_) => SourceInventoryOwner::Quire,
            Self::SemanticNode { .. } | Self::SemanticOccurrence(_) => SourceInventoryOwner::IrV2,
            Self::RequirementRecord(_) | Self::RequirementForm(_) | Self::PendingObligation(_) => {
                SourceInventoryOwner::Fsl
            }
            Self::ProductionModule(_) | Self::ProductionFunction(_) => {
                SourceInventoryOwner::QuireCodeRs
            }
        }
    }
}

/// One owner-reported item with its selected-source provenance.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceInventoryRow {
    owner: SourceInventoryOwner,
    source: SourceIdentity,
    identity: SourceInventoryIdentity,
}

impl SourceInventoryRow {
    /// Retain a native owner identity and the selected source it reports.
    pub fn new(source: SourceIdentity, identity: SourceInventoryIdentity) -> Self {
        Self {
            owner: identity.owner(),
            source,
            identity,
        }
    }

    /// Return the owner implied by the typed identity.
    pub const fn owner(&self) -> SourceInventoryOwner {
        self.owner
    }

    /// Borrow the source reported for this row.
    pub fn source(&self) -> &SourceIdentity {
        &self.source
    }

    /// Borrow this row's typed owner identity.
    pub fn identity(&self) -> &SourceInventoryIdentity {
        &self.identity
    }
}

/// The terminal state issued by an owner enumerator after normal end or stop.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SourceInventoryCompleteness {
    /// The owner enumerator reached the normal end of its selected scope.
    Complete,
    /// The owner enumerator stopped with its original typed cause.
    Incomplete(SourceInventoryIncompleteReason),
}

/// A selected owner enumerator or typed adapter. Implementations must draw
/// rows from the selected native owner object and report its own observed count.
/// A model type cannot authenticate an external owner's traversal; that
/// obligation is checked against the owner's full output in the owner crate.
pub trait SourceInventoryEnumerator {
    /// Selected source whose native output is being traversed.
    fn source(&self) -> &SourceIdentity;
    /// Native owner of the selected output.
    fn owner(&self) -> SourceInventoryOwner;
    /// Whole named scope being traversed.
    fn scope(&self) -> SourceInventoryScope;
    /// The next native row, normal end, or original typed stop cause.
    fn next_row(&mut self) -> Result<Option<SourceInventoryRow>, SourceInventoryIncompleteReason>;
    /// Number of rows the owner observed, including rows emitted before a stop.
    fn observed_count(&self) -> usize;
}

/// A structurally inconsistent owner enumeration cannot become an outcome.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum SourceInventoryOutcomeError {
    /// The owner and named scope cannot describe the same inventory.
    #[error("inventory owner does not own its scope")]
    OwnerScopeMismatch,
    /// A retained row belongs to another owner.
    #[error("inventory row belongs to another owner")]
    RowOwnerMismatch,
    /// A retained row names a different selected source.
    #[error("inventory row names another source")]
    RowSourceMismatch,
    /// A completed FSL inventory cannot contain a pre-check requirement form.
    #[error("complete FSL inventory contains a requirement form")]
    RequirementFormInComplete,
    /// The stopped owner differs from the selected owner.
    #[error("inventory stop cause belongs to another owner")]
    StopOwnerMismatch,
    /// The owner's observed count differs from the rows retained by the model.
    #[error("inventory observed count differs from retained row count")]
    ObservedCountMismatch { observed: usize, retained: usize },
    /// The model could not retain the next owner-emitted row.
    #[error("inventory row allocation failed")]
    AllocationFailed,
}

/// One owner-issued terminal outcome. Its fields are private so a caller
/// cannot turn a caller-supplied row vector or absent stop cause into `Complete`.
/// A default-feature consumer can build an outcome through the enumerator and
/// inspect it through its public accessors:
///
/// ```
/// use filament_contract_model::source_obligation::{
///     SourceInventoryCompleteness, SourceInventoryEnumerator, SourceInventoryIncompleteReason,
///     SourceInventoryOutcome, SourceInventoryOwner, SourceInventoryRow, SourceInventoryScope,
/// };
/// use filament_contract_model::{SourceDocumentId, SourceIdentity, SourceRevision};
///
/// struct Empty(SourceIdentity);
/// impl SourceInventoryEnumerator for Empty {
///     fn source(&self) -> &SourceIdentity { &self.0 }
///     fn owner(&self) -> SourceInventoryOwner { SourceInventoryOwner::Fsl }
///     fn scope(&self) -> SourceInventoryScope {
///         SourceInventoryScope::FslCheckedRequirementsAndPendingObligations
///     }
///     fn next_row(&mut self) -> Result<Option<SourceInventoryRow>, SourceInventoryIncompleteReason> {
///         Ok(None)
///     }
///     fn observed_count(&self) -> usize { 0 }
/// }
/// let source = SourceIdentity::new(
///     SourceDocumentId::new("selected").expect("document"),
///     SourceRevision::new(1).expect("revision"),
/// );
/// let outcome = SourceInventoryOutcome::from_enumerator(Empty(source.clone())).expect("end");
/// assert_eq!(outcome.source(), &source);
/// assert!(outcome.items().is_empty());
/// assert_eq!(outcome.observed_count(), 0);
/// assert_eq!(outcome.completeness(), &SourceInventoryCompleteness::Complete);
/// ```
///
/// Direct reads of rows and count, and a caller-authored struct literal,
/// respectively fail at Rust's privacy boundary:
///
/// ```compile_fail,E0616
/// use filament_contract_model::source_obligation::SourceInventoryOutcome;
/// fn forbidden(outcome: &SourceInventoryOutcome) { let _ = &outcome.items; }
/// ```
///
/// ```compile_fail,E0616
/// use filament_contract_model::source_obligation::SourceInventoryOutcome;
/// fn forbidden(outcome: &SourceInventoryOutcome) { let _ = outcome.observed_count; }
/// ```
///
/// ```compile_fail,E0451
/// use filament_contract_model::source_obligation::{
///     SourceInventoryCompleteness, SourceInventoryOutcome, SourceInventoryOwner,
///     SourceInventoryScope,
/// };
/// use filament_contract_model::{SourceDocumentId, SourceIdentity, SourceRevision};
/// let source = SourceIdentity::new(
///     SourceDocumentId::new("selected").expect("document"),
///     SourceRevision::new(1).expect("revision"),
/// );
/// let _ = SourceInventoryOutcome {
///     owner: SourceInventoryOwner::Fsl,
///     source,
///     scope: SourceInventoryScope::FslCheckedRequirementsAndPendingObligations,
///     items: vec![],
///     observed_count: 0,
///     completeness: SourceInventoryCompleteness::Complete,
/// };
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceInventoryOutcome {
    owner: SourceInventoryOwner,
    source: SourceIdentity,
    scope: SourceInventoryScope,
    items: Vec<SourceInventoryRow>,
    observed_count: usize,
    completeness: SourceInventoryCompleteness,
}

impl SourceInventoryOutcome {
    /// Drive the selected native enumerator to its terminal branch and retain
    /// exactly the rows it emitted. `Complete` follows only from `Ok(None)`.
    pub fn from_enumerator(
        mut enumerator: impl SourceInventoryEnumerator,
    ) -> Result<Self, SourceInventoryOutcomeError> {
        let owner = enumerator.owner();
        let scope = enumerator.scope();
        if scope.owner() != owner {
            return Err(SourceInventoryOutcomeError::OwnerScopeMismatch);
        }
        let source = enumerator.source().clone();
        let mut items = Vec::new();
        let completeness = loop {
            match enumerator.next_row() {
                Ok(Some(row)) => {
                    if row.owner() != owner {
                        return Err(SourceInventoryOutcomeError::RowOwnerMismatch);
                    }
                    if row.source() != &source {
                        return Err(SourceInventoryOutcomeError::RowSourceMismatch);
                    }
                    items
                        .try_reserve(1)
                        .map_err(|_| SourceInventoryOutcomeError::AllocationFailed)?;
                    items.push(row);
                }
                Ok(None) => {
                    if items.iter().any(|row: &SourceInventoryRow| {
                        matches!(row.identity(), SourceInventoryIdentity::RequirementForm(_))
                    }) {
                        return Err(SourceInventoryOutcomeError::RequirementFormInComplete);
                    }
                    break SourceInventoryCompleteness::Complete;
                }
                Err(cause) => {
                    if cause.owner() != owner {
                        return Err(SourceInventoryOutcomeError::StopOwnerMismatch);
                    }
                    break SourceInventoryCompleteness::Incomplete(cause);
                }
            }
        };
        let observed_count = enumerator.observed_count();
        if observed_count != items.len() {
            return Err(SourceInventoryOutcomeError::ObservedCountMismatch {
                observed: observed_count,
                retained: items.len(),
            });
        }
        Ok(Self {
            owner,
            source,
            scope,
            items,
            observed_count,
            completeness,
        })
    }

    /// Return the owner of this terminal outcome.
    pub const fn owner(&self) -> SourceInventoryOwner {
        self.owner
    }

    /// Borrow the selected source.
    pub fn source(&self) -> &SourceIdentity {
        &self.source
    }

    /// Return the complete named scope.
    pub const fn scope(&self) -> SourceInventoryScope {
        self.scope
    }

    /// Borrow every retained owner-emitted row, including rows before a stop.
    pub fn items(&self) -> &[SourceInventoryRow] {
        &self.items
    }

    /// Return the owner's observed row count, validated against retained rows.
    pub const fn observed_count(&self) -> usize {
        self.observed_count
    }

    /// Borrow the owner-issued terminal state.
    pub fn completeness(&self) -> &SourceInventoryCompleteness {
        &self.completeness
    }
}

/// A selected IR V2 reader result could not become a structurally valid inventory.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum SourceIrV2InventoryError {
    /// The IR V2 reader refused the selected artifact; no inventory was issued.
    #[error("selected IR V2 package was refused")]
    Refused(Box<CheckedPackageRefusal>),
    /// The owner's emitted rows were structurally inconsistent or could not be retained.
    #[error(transparent)]
    Outcome(#[from] SourceInventoryOutcomeError),
    /// The IR V2 reader's operation catalog is unreadable; no inventory was issued.
    #[error("the IR V2 reader's operation catalog is unreadable: {0}")]
    CatalogUnavailable(crate::CatalogReadError),
    /// The host refused an allocation the IR V2 read needed; the package was
    /// not judged and no inventory was issued.
    #[error("the host refused an allocation of the IR V2 read")]
    HostAllocationFailed(crate::CheckedPackageHostAllocationFailed),
    /// The reader stopped before issuing a checked package or inventory.
    #[error("the selected IR V2 read stopped: {0:?}")]
    Stopped(filament_exact::Stop),
}

/// Enumerate the complete selected IR V2 graph from the owner's reader result.
///
/// An admitted package yields one row for every node and every source occurrence.
/// A reader limit yields a typed `Incomplete` outcome with no invented rows, and
/// a refusal returns a typed error without an outcome. The caller supplies the
/// selected source identity; its cross-owner binding is checked by the census.
pub fn source_inventory_from_ir_v2(
    source: SourceIdentity,
    read: CheckedPackageV2ReadResult,
) -> Result<SourceInventoryOutcome, SourceIrV2InventoryError> {
    let input = match read {
        CheckedPackageV2ReadResult::Admitted(package) => IrV2InventoryInput::Admitted(package),
        CheckedPackageV2ReadResult::Incomplete(cause) => {
            IrV2InventoryInput::Incomplete(Some(cause))
        }
        CheckedPackageV2ReadResult::Refused(refusal) => {
            return Err(SourceIrV2InventoryError::Refused(Box::new(refusal)))
        }
        CheckedPackageV2ReadResult::CatalogUnavailable(error) => {
            return Err(SourceIrV2InventoryError::CatalogUnavailable(error))
        }
        CheckedPackageV2ReadResult::HostAllocationFailed(failure) => {
            return Err(SourceIrV2InventoryError::HostAllocationFailed(failure))
        }
        CheckedPackageV2ReadResult::Stopped(stop) => {
            return Err(SourceIrV2InventoryError::Stopped(stop))
        }
    };
    SourceInventoryOutcome::from_enumerator(IrV2InventoryEnumerator {
        source,
        input,
        node_index: 0,
        next_occurrence: None,
        observed_count: 0,
    })
    .map_err(Into::into)
}

enum IrV2InventoryInput {
    Admitted(Box<CheckedPackageV2>),
    Incomplete(Option<CheckedPackageIncomplete>),
}

struct IrV2InventoryEnumerator {
    source: SourceIdentity,
    input: IrV2InventoryInput,
    node_index: usize,
    next_occurrence: Option<usize>,
    observed_count: usize,
}

impl SourceInventoryEnumerator for IrV2InventoryEnumerator {
    fn source(&self) -> &SourceIdentity {
        &self.source
    }

    fn owner(&self) -> SourceInventoryOwner {
        SourceInventoryOwner::IrV2
    }

    fn scope(&self) -> SourceInventoryScope {
        SourceInventoryScope::IrV2SemanticGraphAndOccurrences
    }

    fn next_row(&mut self) -> Result<Option<SourceInventoryRow>, SourceInventoryIncompleteReason> {
        let package = match &mut self.input {
            IrV2InventoryInput::Admitted(package) => package,
            IrV2InventoryInput::Incomplete(cause) => {
                return match cause.take() {
                    Some(cause) => Err(SourceInventoryIncompleteReason::IrV2ReadLimit(cause)),
                    None => Ok(None),
                };
            }
        };
        loop {
            let Some(node) = package.resolved_graph().nodes.get(self.node_index) else {
                return Ok(None);
            };
            let identity = match self.next_occurrence {
                None => {
                    self.next_occurrence = Some(0);
                    SourceInventoryIdentity::SemanticNode {
                        identity: node.node_id.clone(),
                        semantic_type: node.semantic_type.clone(),
                    }
                }
                Some(position) => match node.occurrences.get(position) {
                    Some(occurrence) => {
                        self.next_occurrence = Some(position + 1);
                        SourceInventoryIdentity::SemanticOccurrence(
                            SourceSemanticOccurrenceId::new(
                                node.node_id.clone(),
                                occurrence.clone(),
                            ),
                        )
                    }
                    None => {
                        self.node_index += 1;
                        self.next_occurrence = None;
                        continue;
                    }
                },
            };
            self.observed_count += 1;
            return Ok(Some(SourceInventoryRow::new(self.source.clone(), identity)));
        }
    }

    fn observed_count(&self) -> usize {
        self.observed_count
    }
}

/// Stable identity assigned by the source-contract author to one assertion.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SourceAssertionId(Box<str>);

impl SourceAssertionId {
    /// Retain the author's assertion key without parsing it.
    pub fn new(value: impl Into<Box<str>>) -> Self {
        Self(value.into())
    }

    /// Borrow the owner's assertion key.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Identity of a source-contract author in the selected source provenance.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SourceContractAuthorId(Box<str>);

impl SourceContractAuthorId {
    /// Retain the author's native identity without parsing it.
    pub fn new(value: impl Into<Box<str>>) -> Self {
        Self(value.into())
    }

    /// Borrow the author's native key.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The source-contract author's explicit link from a selected Quire scope to an IR source.
/// This records provenance; matching labels do not authenticate equal source bytes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceCriterionSourceBinding {
    quire_corpus: Box<str>,
    traceability_model: Box<str>,
    obligation_scope: Box<str>,
    source: SourceIdentity,
    author: SourceContractAuthorId,
}

impl SourceCriterionSourceBinding {
    /// Retain the selected corpus, validated model, declared scope, source, and author.
    pub fn new(
        quire_corpus: impl Into<Box<str>>,
        traceability_model: impl Into<Box<str>>,
        obligation_scope: impl Into<Box<str>>,
        source: SourceIdentity,
        author: SourceContractAuthorId,
    ) -> Self {
        Self {
            quire_corpus: quire_corpus.into(),
            traceability_model: traceability_model.into(),
            obligation_scope: obligation_scope.into(),
            source,
            author,
        }
    }

    /// Borrow the selected Quire corpus identity.
    pub fn quire_corpus(&self) -> &str {
        &self.quire_corpus
    }
    /// Borrow the selected validated traceability model identity.
    pub fn traceability_model(&self) -> &str {
        &self.traceability_model
    }
    /// Borrow the selected obligation declaration scope.
    pub fn obligation_scope(&self) -> &str {
        &self.obligation_scope
    }
    /// Borrow the source selected by the source-contract author.
    pub fn source(&self) -> &SourceIdentity {
        &self.source
    }
    /// Borrow the source-contract author identity.
    pub fn author(&self) -> &SourceContractAuthorId {
        &self.author
    }
}

/// Provenance attached to a source-contract assertion.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct SourceAssertionProvenance {
    /// Source selection to which the author attached this assertion.
    pub source: SourceIdentity,
    /// Source-contract author identity.
    pub author: SourceContractAuthorId,
}

/// An explicit many-to-many source-contract assertion.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceCorrespondenceAssertion {
    id: SourceAssertionId,
    source: SourceIdentity,
    criterion: SourceAuthoredCriterionId,
    occurrence: SourceSemanticOccurrenceId,
    production_function: Option<SourceProductionFunctionId>,
    provenance: SourceAssertionProvenance,
}

impl SourceCorrespondenceAssertion {
    /// Construct an explicit criterion-to-occurrence assertion.
    ///
    /// `production_function: None` records the author's explicit absence of a
    /// production function for this occurrence.
    pub fn new(
        id: SourceAssertionId,
        source: SourceIdentity,
        criterion: SourceAuthoredCriterionId,
        occurrence: SourceSemanticOccurrenceId,
        production_function: Option<SourceProductionFunctionId>,
        provenance: SourceAssertionProvenance,
    ) -> Self {
        Self {
            id,
            source,
            criterion,
            occurrence,
            production_function,
            provenance,
        }
    }

    /// Borrow the author's stable assertion identity.
    pub fn id(&self) -> &SourceAssertionId {
        &self.id
    }
    /// Borrow the source named by this assertion.
    pub fn source(&self) -> &SourceIdentity {
        &self.source
    }
    /// Borrow the criterion endpoint.
    pub fn criterion(&self) -> &SourceAuthoredCriterionId {
        &self.criterion
    }
    /// Borrow the semantic occurrence endpoint.
    pub fn occurrence(&self) -> &SourceSemanticOccurrenceId {
        &self.occurrence
    }
    /// Borrow the explicit production function, if present.
    pub fn production_function(&self) -> Option<&SourceProductionFunctionId> {
        self.production_function.as_ref()
    }
    /// Borrow the original source-contract provenance.
    pub fn provenance(&self) -> &SourceAssertionProvenance {
        &self.provenance
    }
}

/// Four optional owner outcomes and authored assertions for one source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceObligationInput {
    source: SourceIdentity,
    criterion_source_binding: Option<SourceCriterionSourceBinding>,
    quire: Option<SourceInventoryOutcome>,
    ir_v2: Option<SourceInventoryOutcome>,
    fsl: Option<SourceInventoryOutcome>,
    quire_code_rs: Option<SourceInventoryOutcome>,
    assertions: Vec<SourceCorrespondenceAssertion>,
}

impl SourceObligationInput {
    /// Retain the selected source, optional owner outcomes, and authored assertions.
    pub fn new(
        source: SourceIdentity,
        criterion_source_binding: Option<SourceCriterionSourceBinding>,
        quire: Option<SourceInventoryOutcome>,
        ir_v2: Option<SourceInventoryOutcome>,
        fsl: Option<SourceInventoryOutcome>,
        quire_code_rs: Option<SourceInventoryOutcome>,
        assertions: Vec<SourceCorrespondenceAssertion>,
    ) -> Self {
        Self {
            source,
            criterion_source_binding,
            quire,
            ir_v2,
            fsl,
            quire_code_rs,
            assertions,
        }
    }

    /// Borrow the selected source.
    pub fn source(&self) -> &SourceIdentity {
        &self.source
    }

    /// Borrow the explicit Quire-selection-to-source binding, if supplied.
    pub fn criterion_source_binding(&self) -> Option<&SourceCriterionSourceBinding> {
        self.criterion_source_binding.as_ref()
    }

    /// Borrow the Quire outcome, if supplied.
    pub fn quire(&self) -> Option<&SourceInventoryOutcome> {
        self.quire.as_ref()
    }

    /// Borrow the IR V2 outcome, if supplied.
    pub fn ir_v2(&self) -> Option<&SourceInventoryOutcome> {
        self.ir_v2.as_ref()
    }

    /// Borrow the FSL outcome, if supplied.
    pub fn fsl(&self) -> Option<&SourceInventoryOutcome> {
        self.fsl.as_ref()
    }

    /// Borrow the `quire-code-rs` outcome, if supplied.
    pub fn quire_code_rs(&self) -> Option<&SourceInventoryOutcome> {
        self.quire_code_rs.as_ref()
    }

    /// Borrow the authored assertions without accepting or rejecting them.
    pub fn assertions(&self) -> &[SourceCorrespondenceAssertion] {
        &self.assertions
    }
}

/// Why an inventoried entity has no accepted production mapping.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum SourceMissingMappingReason {
    /// No accepted authored mapping names the entity.
    NoAuthoredMapping,
    /// An accepted assertion explicitly has no production function.
    ExplicitNoProductionFunction,
}

/// Disposition of one distinct owner inventory row.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum SourceInventoryDisposition {
    /// An accepted relation maps this entity to a production function.
    Mapped,
    /// The entity remains inventoried without a production mapping.
    ZeroMappings(SourceMissingMappingReason),
    /// One node key has differing semantic facts.
    ConflictingIdentity,
}

/// One owner row retained in the census with its disposition.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceCensusInventoryRow {
    row: SourceInventoryRow,
    disposition: SourceInventoryDisposition,
}

impl SourceCensusInventoryRow {
    /// Borrow the owner row.
    pub fn row(&self) -> &SourceInventoryRow {
        &self.row
    }
    /// Return its disposition.
    pub const fn disposition(&self) -> SourceInventoryDisposition {
        self.disposition
    }
}

/// Reason an authored assertion was rejected.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum SourceCorrespondenceRejectionReason {
    /// Assertion or provenance names another source.
    ForeignSource,
    /// Criterion is absent from Quire's inventory.
    DanglingCriterion,
    /// Occurrence or its unconflicted node is absent.
    DanglingOccurrence,
    /// Function or its module is absent.
    DanglingProductionSymbol,
    /// One assertion ID names differing relation facts.
    ConflictingRelation,
    /// One assertion ID or relation names differing provenance.
    ConflictingProvenance,
}

/// Rejected authored assertion with its original fields.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceCorrespondenceRejection {
    assertion: SourceCorrespondenceAssertion,
    reason: SourceCorrespondenceRejectionReason,
}

impl SourceCorrespondenceRejection {
    /// Borrow the original assertion.
    pub fn assertion(&self) -> &SourceCorrespondenceAssertion {
        &self.assertion
    }
    /// Return its rejection reason.
    pub const fn reason(&self) -> SourceCorrespondenceRejectionReason {
        self.reason
    }
}

/// One accepted authored relation.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct SourceObligationRow {
    criterion: SourceAuthoredCriterionId,
    occurrence: SourceSemanticOccurrenceId,
    production_function: Option<SourceProductionFunctionId>,
    provenance: SourceAssertionProvenance,
}

impl SourceObligationRow {
    /// Borrow the authored criterion.
    pub fn criterion(&self) -> &SourceAuthoredCriterionId {
        &self.criterion
    }
    /// Borrow the semantic occurrence.
    pub fn occurrence(&self) -> &SourceSemanticOccurrenceId {
        &self.occurrence
    }
    /// Borrow the production function when present.
    pub fn production_function(&self) -> Option<&SourceProductionFunctionId> {
        self.production_function.as_ref()
    }
    /// Borrow the authored provenance.
    pub fn provenance(&self) -> &SourceAssertionProvenance {
        &self.provenance
    }
}

/// Immutable census over four complete owner outcomes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceObligationCensus {
    source: SourceIdentity,
    criterion_source_binding: SourceCriterionSourceBinding,
    inventory_rows: Vec<SourceCensusInventoryRow>,
    correspondence_rows: Vec<SourceObligationRow>,
    rejected_assertions: Vec<SourceCorrespondenceRejection>,
}

impl SourceObligationCensus {
    /// Borrow the selected source.
    pub fn source(&self) -> &SourceIdentity {
        &self.source
    }
    /// Borrow the source author's Quire selection binding.
    pub fn criterion_source_binding(&self) -> &SourceCriterionSourceBinding {
        &self.criterion_source_binding
    }
    /// Borrow every distinct owner row.
    pub fn inventory_rows(&self) -> &[SourceCensusInventoryRow] {
        &self.inventory_rows
    }
    /// Borrow accepted relations.
    pub fn correspondence_rows(&self) -> &[SourceObligationRow] {
        &self.correspondence_rows
    }
    /// Borrow rejected assertions.
    pub fn rejected_assertions(&self) -> &[SourceCorrespondenceRejection] {
        &self.rejected_assertions
    }
}

/// A required owner outcome or Quire binding cannot establish the census.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum SourceCorrespondenceError {
    /// No Quire selection binding was supplied.
    #[error("missing criterion source binding")]
    MissingCriterionSourceBinding,
    /// Binding names another source.
    #[error("foreign criterion source binding")]
    ForeignCriterionSourceBinding {
        expected: SourceIdentity,
        observed: SourceIdentity,
    },
    /// Binding scope disagrees with an authored criterion.
    #[error("conflicting criterion source binding")]
    ConflictingCriterionSourceBinding {
        binding_scope: Box<str>,
        criterion: SourceAuthoredCriterionId,
    },
    /// No outcome was supplied at this owner position.
    #[error("missing {owner:?} inventory")]
    MissingOwnerInventory { owner: SourceInventoryOwner },
    /// Outcome ended before normal exhaustion.
    #[error("incomplete {owner:?} inventory")]
    IncompleteOwnerInventory {
        owner: SourceInventoryOwner,
        cause: SourceInventoryIncompleteReason,
    },
    /// Outcome names another selected source.
    #[error("{owner:?} inventory source mismatch")]
    InventorySourceMismatch {
        owner: SourceInventoryOwner,
        expected: SourceIdentity,
        observed: SourceIdentity,
    },
    /// Outcome belongs to a different owner position.
    #[error("{owner:?} inventory scope mismatch")]
    InventoryScopeMismatch {
        owner: SourceInventoryOwner,
        expected: SourceInventoryScope,
        observed: SourceInventoryScope,
    },
}

fn census_owner_rows(
    owner: SourceInventoryOwner,
    source: &SourceIdentity,
    outcome: Option<SourceInventoryOutcome>,
) -> Result<Vec<SourceInventoryRow>, SourceCorrespondenceError> {
    let outcome = outcome.ok_or(SourceCorrespondenceError::MissingOwnerInventory { owner })?;
    let expected = match owner {
        SourceInventoryOwner::Quire => SourceInventoryScope::QuireSelectedAuthoredCriteria,
        SourceInventoryOwner::IrV2 => SourceInventoryScope::IrV2SemanticGraphAndOccurrences,
        SourceInventoryOwner::Fsl => {
            SourceInventoryScope::FslCheckedRequirementsAndPendingObligations
        }
        SourceInventoryOwner::QuireCodeRs => {
            SourceInventoryScope::QuireCodeRsProductionModulesAndFunctions
        }
    };
    if outcome.owner != owner || outcome.scope != expected {
        return Err(SourceCorrespondenceError::InventoryScopeMismatch {
            owner,
            expected,
            observed: outcome.scope,
        });
    }
    if &outcome.source != source {
        return Err(SourceCorrespondenceError::InventorySourceMismatch {
            owner,
            expected: source.clone(),
            observed: outcome.source,
        });
    }
    if let SourceInventoryCompleteness::Incomplete(cause) = outcome.completeness {
        return Err(SourceCorrespondenceError::IncompleteOwnerInventory { owner, cause });
    }
    Ok(outcome.items)
}

fn assertion_key(
    a: &SourceCorrespondenceAssertion,
) -> (
    &SourceAssertionId,
    &SourceIdentity,
    &SourceAuthoredCriterionId,
    &SourceSemanticOccurrenceId,
    &Option<SourceProductionFunctionId>,
    &SourceAssertionProvenance,
) {
    (
        &a.id,
        &a.source,
        &a.criterion,
        &a.occurrence,
        &a.production_function,
        &a.provenance,
    )
}

fn checked_census_positions(
    input: SourceObligationInput,
) -> Result<
    (
        SourceIdentity,
        SourceCriterionSourceBinding,
        Vec<SourceInventoryRow>,
        Vec<SourceCorrespondenceAssertion>,
    ),
    SourceCorrespondenceError,
> {
    let binding = input
        .criterion_source_binding
        .ok_or(SourceCorrespondenceError::MissingCriterionSourceBinding)?;
    if binding.source != input.source {
        return Err(SourceCorrespondenceError::ForeignCriterionSourceBinding {
            expected: input.source,
            observed: binding.source,
        });
    }
    let mut rows = census_owner_rows(SourceInventoryOwner::Quire, &input.source, input.quire)?;
    let first_conflict = rows
        .iter()
        .filter_map(|r| match &r.identity {
            SourceInventoryIdentity::Criterion(c)
                if c.obligation_declaration() != binding.obligation_scope() =>
            {
                Some(c)
            }
            SourceInventoryIdentity::Criterion(_) => None,
            SourceInventoryIdentity::RequirementRecord(_)
            | SourceInventoryIdentity::RequirementForm(_)
            | SourceInventoryIdentity::SemanticNode { .. }
            | SourceInventoryIdentity::SemanticOccurrence(_)
            | SourceInventoryIdentity::PendingObligation(_)
            | SourceInventoryIdentity::ProductionModule(_)
            | SourceInventoryIdentity::ProductionFunction(_) => None,
        })
        .min();
    if let Some(criterion) = first_conflict {
        return Err(
            SourceCorrespondenceError::ConflictingCriterionSourceBinding {
                binding_scope: binding.obligation_scope.clone(),
                criterion: criterion.clone(),
            },
        );
    }
    rows.extend(census_owner_rows(
        SourceInventoryOwner::IrV2,
        &input.source,
        input.ir_v2,
    )?);
    rows.extend(census_owner_rows(
        SourceInventoryOwner::Fsl,
        &input.source,
        input.fsl,
    )?);
    rows.extend(census_owner_rows(
        SourceInventoryOwner::QuireCodeRs,
        &input.source,
        input.quire_code_rs,
    )?);

    order_inventory_rows(&mut rows);
    Ok((input.source, binding, rows, input.assertions))
}

fn order_inventory_rows(rows: &mut Vec<SourceInventoryRow>) {
    rows.sort_by(|a, b| (&a.owner, &a.identity).cmp(&(&b.owner, &b.identity)));
    rows.dedup();
}

fn census_endpoints(
    rows: &[SourceInventoryRow],
) -> (
    BTreeSet<CheckedNodeId>,
    BTreeSet<SourceAuthoredCriterionId>,
    BTreeSet<SourceSemanticOccurrenceId>,
    BTreeSet<SourceProductionFunctionId>,
) {
    let mut node_facts: BTreeMap<&CheckedNodeId, BTreeSet<&CheckedNodeId>> = BTreeMap::new();
    for row in rows {
        if let SourceInventoryIdentity::SemanticNode {
            identity,
            semantic_type,
        } = &row.identity
        {
            node_facts
                .entry(identity)
                .or_default()
                .insert(semantic_type);
        }
    }
    let conflicting_nodes: BTreeSet<_> = node_facts
        .iter()
        .filter_map(|(n, facts)| (facts.len() > 1).then_some((*n).clone()))
        .collect();
    let nodes: BTreeSet<_> = node_facts
        .keys()
        .filter(|n| !conflicting_nodes.contains::<CheckedNodeId>(n))
        .map(|n| (*n).clone())
        .collect();
    let criteria: BTreeSet<_> = rows
        .iter()
        .filter_map(|r| match &r.identity {
            SourceInventoryIdentity::Criterion(c) => Some(c.clone()),
            SourceInventoryIdentity::RequirementRecord(_)
            | SourceInventoryIdentity::RequirementForm(_)
            | SourceInventoryIdentity::SemanticNode { .. }
            | SourceInventoryIdentity::SemanticOccurrence(_)
            | SourceInventoryIdentity::PendingObligation(_)
            | SourceInventoryIdentity::ProductionModule(_)
            | SourceInventoryIdentity::ProductionFunction(_) => None,
        })
        .collect();
    let occurrences: BTreeSet<_> = rows
        .iter()
        .filter_map(|r| match &r.identity {
            SourceInventoryIdentity::SemanticOccurrence(o) if nodes.contains(o.node()) => {
                Some(o.clone())
            }
            SourceInventoryIdentity::SemanticOccurrence(_)
            | SourceInventoryIdentity::Criterion(_)
            | SourceInventoryIdentity::RequirementRecord(_)
            | SourceInventoryIdentity::RequirementForm(_)
            | SourceInventoryIdentity::SemanticNode { .. }
            | SourceInventoryIdentity::PendingObligation(_)
            | SourceInventoryIdentity::ProductionModule(_)
            | SourceInventoryIdentity::ProductionFunction(_) => None,
        })
        .collect();
    let modules: BTreeSet<_> = rows
        .iter()
        .filter_map(|r| match &r.identity {
            SourceInventoryIdentity::ProductionModule(m) => Some(m.clone()),
            SourceInventoryIdentity::Criterion(_)
            | SourceInventoryIdentity::RequirementRecord(_)
            | SourceInventoryIdentity::RequirementForm(_)
            | SourceInventoryIdentity::SemanticNode { .. }
            | SourceInventoryIdentity::SemanticOccurrence(_)
            | SourceInventoryIdentity::PendingObligation(_)
            | SourceInventoryIdentity::ProductionFunction(_) => None,
        })
        .collect();
    let functions: BTreeSet<_> = rows
        .iter()
        .filter_map(|r| match &r.identity {
            SourceInventoryIdentity::ProductionFunction(f) if modules.contains(f.module()) => {
                Some(f.clone())
            }
            SourceInventoryIdentity::ProductionFunction(_)
            | SourceInventoryIdentity::Criterion(_)
            | SourceInventoryIdentity::RequirementRecord(_)
            | SourceInventoryIdentity::RequirementForm(_)
            | SourceInventoryIdentity::SemanticNode { .. }
            | SourceInventoryIdentity::SemanticOccurrence(_)
            | SourceInventoryIdentity::PendingObligation(_)
            | SourceInventoryIdentity::ProductionModule(_) => None,
        })
        .collect();

    (conflicting_nodes, criteria, occurrences, functions)
}

fn process_census_assertions(
    assertions: Vec<SourceCorrespondenceAssertion>,
    source: &SourceIdentity,
    criteria: &BTreeSet<SourceAuthoredCriterionId>,
    occurrences: &BTreeSet<SourceSemanticOccurrenceId>,
    functions: &BTreeSet<SourceProductionFunctionId>,
) -> (Vec<SourceObligationRow>, Vec<SourceCorrespondenceRejection>) {
    let mut by_id: BTreeMap<SourceAssertionId, Vec<SourceCorrespondenceAssertion>> =
        BTreeMap::new();
    for a in assertions {
        by_id.entry(a.id.clone()).or_default().push(a);
    }
    let mut candidates = Vec::new();
    let mut rejected = Vec::new();
    for (_, mut group) in by_id {
        group.sort_by(|a, b| assertion_key(a).cmp(&assertion_key(b)));
        group.dedup();
        let relations: BTreeSet<_> = group
            .iter()
            .map(|a| {
                (
                    &a.source,
                    &a.criterion,
                    &a.occurrence,
                    &a.production_function,
                )
            })
            .collect();
        let provenances: BTreeSet<_> = group.iter().map(|a| &a.provenance).collect();
        let group_reason = if relations.len() > 1 {
            Some(SourceCorrespondenceRejectionReason::ConflictingRelation)
        } else if provenances.len() > 1 {
            Some(SourceCorrespondenceRejectionReason::ConflictingProvenance)
        } else {
            None
        };
        for assertion in group {
            let reason = group_reason.or_else(|| {
                if &assertion.source != source || &assertion.provenance.source != source {
                    Some(SourceCorrespondenceRejectionReason::ForeignSource)
                } else if !criteria.contains(&assertion.criterion) {
                    Some(SourceCorrespondenceRejectionReason::DanglingCriterion)
                } else if !occurrences.contains(&assertion.occurrence) {
                    Some(SourceCorrespondenceRejectionReason::DanglingOccurrence)
                } else if assertion
                    .production_function
                    .as_ref()
                    .is_some_and(|f| !functions.contains(f))
                {
                    Some(SourceCorrespondenceRejectionReason::DanglingProductionSymbol)
                } else {
                    None
                }
            });
            if let Some(reason) = reason {
                rejected.push(SourceCorrespondenceRejection { assertion, reason });
            } else {
                candidates.push(assertion);
            }
        }
    }
    let mut by_relation: BTreeMap<
        (
            SourceAuthoredCriterionId,
            SourceSemanticOccurrenceId,
            Option<SourceProductionFunctionId>,
        ),
        Vec<SourceCorrespondenceAssertion>,
    > = BTreeMap::new();
    for a in candidates {
        by_relation
            .entry((
                a.criterion.clone(),
                a.occurrence.clone(),
                a.production_function.clone(),
            ))
            .or_default()
            .push(a);
    }
    let mut accepted = Vec::new();
    for (_, group) in by_relation {
        if group
            .iter()
            .map(|a| &a.provenance)
            .collect::<BTreeSet<_>>()
            .len()
            > 1
        {
            rejected.extend(
                group
                    .into_iter()
                    .map(|assertion| SourceCorrespondenceRejection {
                        assertion,
                        reason: SourceCorrespondenceRejectionReason::ConflictingProvenance,
                    }),
            );
        } else if let Some(a) = group.into_iter().next() {
            accepted.push(SourceObligationRow {
                criterion: a.criterion,
                occurrence: a.occurrence,
                production_function: a.production_function,
                provenance: a.provenance,
            });
        }
    }
    order_census_results(&mut accepted, &mut rejected);

    (accepted, rejected)
}

fn order_census_results(
    accepted: &mut [SourceObligationRow],
    rejected: &mut [SourceCorrespondenceRejection],
) {
    accepted.sort();
    rejected.sort_by(|a, b| {
        (assertion_key(&a.assertion), a.reason).cmp(&(assertion_key(&b.assertion), b.reason))
    });
}

fn census_dispositions(
    rows: Vec<SourceInventoryRow>,
    accepted: &[SourceObligationRow],
    conflicting_nodes: &BTreeSet<CheckedNodeId>,
) -> Vec<SourceCensusInventoryRow> {
    let mapped_criteria: BTreeSet<_> = accepted.iter().map(|r| &r.criterion).collect();
    let mapped_occurrences: BTreeSet<_> = accepted
        .iter()
        .filter(|r| r.production_function.is_some())
        .map(|r| &r.occurrence)
        .collect();
    let absent_occurrences: BTreeSet<_> = accepted
        .iter()
        .filter(|r| r.production_function.is_none())
        .map(|r| &r.occurrence)
        .collect();
    let mapped_functions: BTreeSet<_> = accepted
        .iter()
        .filter_map(|r| r.production_function.as_ref())
        .collect();
    let mapped_modules: BTreeSet<_> = mapped_functions.iter().map(|f| f.module()).collect();
    let mapped_nodes: BTreeSet<_> = mapped_occurrences.iter().map(|o| o.node()).collect();
    let absent_nodes: BTreeSet<_> = absent_occurrences.iter().map(|o| o.node()).collect();
    rows.into_iter()
        .map(|row| {
            let disposition = match &row.identity {
                SourceInventoryIdentity::Criterion(c) => {
                    if mapped_criteria.contains(c) {
                        SourceInventoryDisposition::Mapped
                    } else {
                        SourceInventoryDisposition::ZeroMappings(
                            SourceMissingMappingReason::NoAuthoredMapping,
                        )
                    }
                }
                SourceInventoryIdentity::SemanticNode { identity, .. } => {
                    if conflicting_nodes.contains(identity) {
                        SourceInventoryDisposition::ConflictingIdentity
                    } else if mapped_nodes.contains(identity) {
                        SourceInventoryDisposition::Mapped
                    } else if absent_nodes.contains(identity) {
                        SourceInventoryDisposition::ZeroMappings(
                            SourceMissingMappingReason::ExplicitNoProductionFunction,
                        )
                    } else {
                        SourceInventoryDisposition::ZeroMappings(
                            SourceMissingMappingReason::NoAuthoredMapping,
                        )
                    }
                }
                SourceInventoryIdentity::SemanticOccurrence(o) => {
                    if mapped_occurrences.contains(o) {
                        SourceInventoryDisposition::Mapped
                    } else if absent_occurrences.contains(o) {
                        SourceInventoryDisposition::ZeroMappings(
                            SourceMissingMappingReason::ExplicitNoProductionFunction,
                        )
                    } else {
                        SourceInventoryDisposition::ZeroMappings(
                            SourceMissingMappingReason::NoAuthoredMapping,
                        )
                    }
                }
                SourceInventoryIdentity::ProductionModule(m) => {
                    if mapped_modules.contains(m) {
                        SourceInventoryDisposition::Mapped
                    } else {
                        SourceInventoryDisposition::ZeroMappings(
                            SourceMissingMappingReason::NoAuthoredMapping,
                        )
                    }
                }
                SourceInventoryIdentity::ProductionFunction(f) => {
                    if mapped_functions.contains(f) {
                        SourceInventoryDisposition::Mapped
                    } else {
                        SourceInventoryDisposition::ZeroMappings(
                            SourceMissingMappingReason::NoAuthoredMapping,
                        )
                    }
                }
                SourceInventoryIdentity::RequirementRecord(_)
                | SourceInventoryIdentity::RequirementForm(_)
                | SourceInventoryIdentity::PendingObligation(_) => {
                    SourceInventoryDisposition::ZeroMappings(
                        SourceMissingMappingReason::NoAuthoredMapping,
                    )
                }
            };
            SourceCensusInventoryRow { row, disposition }
        })
        .collect()
}

/// Build the ordered source census from four complete outcomes and authored assertions.
pub fn build_source_obligation_census(
    input: SourceObligationInput,
) -> Result<SourceObligationCensus, SourceCorrespondenceError> {
    let (source, binding, rows, assertions) = checked_census_positions(input)?;
    let (conflicting_nodes, criteria, occurrences, functions) = census_endpoints(&rows);
    let (accepted, rejected) =
        process_census_assertions(assertions, &source, &criteria, &occurrences, &functions);
    let inventory_rows = census_dispositions(rows, &accepted, &conflicting_nodes);
    Ok(SourceObligationCensus {
        source,
        criterion_source_binding: binding,
        inventory_rows,
        correspondence_rows: accepted,
        rejected_assertions: rejected,
    })
}
