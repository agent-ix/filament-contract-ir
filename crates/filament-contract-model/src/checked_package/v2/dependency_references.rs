//! FR-322 `dependency_reference`: binding each `dependency_selections` entry
//! to the dependency package the caller supplies, and checking each
//! `{term: "dependency_reference", package, node}` term against it.
//!
//! Two stages, in the reader's first-refusal order:
//!
//! 1. [`admit_dependencies`], in the lock stage: every entry, in lock order,
//!    must have a package supplied under its name with the same package name;
//!    absence or a nonmatching name refuses `missing_import` /
//!    `missing-selection` at the entry.
//!    This runs before any node is read, so before any `dependency_reference`
//!    check.
//! 2. [`DependencyReferences::walk_admitted`] in step 7 of the operation stage
//!    and strict contract-package intake: a
//!    term is checked at its place in its node's pre-order walk, wherever it
//!    stands, by `missing-selection` (`missing_declaration`), `missing-name`
//!    (`missing_declaration`) and `operator-ineligible` (`ill_typed`), in
//!    that order.
//!
//! The term stands only as argument 0 of a `filament.op.function.call`
//! application and names a `function` declaration of the dependency whose
//! signature types are package-independent: no node in the transitive
//! closure of the signature type nodes carries a `declaration` or a
//! `ModelOwner`. The signature takes the function node's own
//! `semantic_type` (the result type) and the `semantic_type` of each
//! `value`/`parameter` node referenced by its body's `parameters` binding.
//! The closure follows those type nodes' `dependencies`; a `model` or
//! `relation` node is a `ModelOwner` carrier.
//!
//! Documented limits, inherited from the reader's operation stage (see
//! `operations.rs`): a call's `result_type` and `semantic_type` are not
//! compared with the dependency function's result type (FR-322's `return:0`),
//! and the number and types of a call's arguments are not compared with the
//! function's parameters. What is checked is that the callee names a declared
//! `function` node of the supplied dependency whose signature is
//! package-independent.

use super::model_members::{Budget, SortedMap};
use super::native_join_budget::PackageReadStage;
use super::read_charge::ReadStorage;
use super::stage_storage::ScratchVec;
use super::stage_storage::{self, Path, Refusal, Site};
use super::{
    CheckedDependencySelection, CheckedNodeKind, CheckedNodeTag, CheckedPackageV2, CheckedTerm,
    RawSemanticNodeV2 as CheckedSemanticNodeV2, ReadContext, ValueForm,
};
use crate::checked_package::common::{count, Step as PointerStep, Trail, ValidationFailure};
use crate::checked_package::evidence::CheckedPackageEvidence;
use crate::checked_package::shared::{
    CheckedNodeId, CheckedNodePathSegment, CheckedPackageRefusalCause, CheckedPackageRefusalCode,
    ForeignNodeKey, JsonPointer, NodeKeyProbe,
};
use ix_trace_rs::implements;

/// The form of every request the dependency checks make.
const F: &str = "dependencies";

/// The operation whose callee (argument 0) a `dependency_reference` may be.
const FUNCTION_CALL_OPERATION: &str = "filament.op.function.call";

/// One supplied dependency, with an index of its graph built once when the
/// lock stage binds it.
#[derive(Debug)]
pub(super) struct SuppliedDependency<'e> {
    identity: &'e str,
    package: &'e CheckedPackageV2,
    /// The package's node ids with their positions, sorted by id.
    index: Vec<(&'e CheckedNodeId, usize)>,
}

impl SuppliedDependency<'_> {
    /// The position of the graph node with this id.
    fn position(&self, id: &CheckedNodeId) -> Option<usize> {
        let after = self.index.partition_point(|row| row.0 <= id);
        let row = self.index.get(after.checked_sub(1)?)?;
        (row.0 == id).then_some(row.1)
    }
}

/// `table` filled with the node ids of `package`'s graph and their
/// positions, sorted by id. It holds the graph's node count already, so
/// filling it allocates nothing.
fn fill_table<'e>(
    package: &'e CheckedPackageV2,
    mut table: Vec<(&'e CheckedNodeId, usize)>,
) -> Vec<(&'e CheckedNodeId, usize)> {
    table.extend(
        package
            .resolved_graph()
            .nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position)),
    );
    table.sort_unstable_by(|a, b| a.0.cmp(b.0).then(a.1.cmp(&b.1)));
    table
}

impl SuppliedDependency<'_> {
    /// The position of the node `id` names in this dependency's graph. The
    /// dependency's own ids hold index segments of its graph; an importing
    /// document names those as `{package, node}` dependency positions of this
    /// dependency, and a local index segment names no node here.
    fn position_of(&self, id: &CheckedNodeId) -> Option<usize> {
        // A local index segment, or a position of another dependency, names
        // no node here. The lookup reads the rest in place.
        if id.path.iter().any(|segment| match segment {
            CheckedNodePathSegment::Dependency { package, .. } => package.as_ref() != self.identity,
            CheckedNodePathSegment::Index(_) => true,
            _ => false,
        }) {
            return None;
        }
        let key = ForeignNodeKey::new(id, self.identity);
        let probe = &key as &dyn NodeKeyProbe;
        let first = self
            .index
            .partition_point(|row| (row.0 as &dyn NodeKeyProbe).cmp(probe).is_lt());
        self.index
            .get(first)
            .filter(|row| (row.0 as &dyn NodeKeyProbe).cmp(probe).is_eq())
            .map(|row| row.1)
    }
}

/// The dependency packages the caller supplied, one per
/// `dependency_selections` entry and in the same order.
#[derive(Debug, Default)]
pub(super) struct SuppliedDependencies<'e> {
    packages: Vec<SuppliedDependency<'e>>,
}

/// One selected graph's structural tokens and corresponding node positions.
type SelectedStructuralGraph<'e> = (&'e str, &'e CheckedPackageV2, ScratchVec<(usize, usize)>);

/// Per-read cross-document equality lookup. Tokens are interned across all
/// selected graphs and the importing graph from shallow structural descriptors.
pub(super) struct StructuralImportIndex<'e> {
    importer: ScratchVec<usize>,
    /// Each selected package, with its `(token, position)` pairs in token order.
    selected: ScratchVec<SelectedStructuralGraph<'e>>,
}

impl<'e> StructuralImportIndex<'e> {
    pub(super) fn lookup(
        &self,
        package: &str,
        importing_position: usize,
    ) -> Option<(usize, &'e CheckedPackageV2)> {
        let token = self.importer.get(importing_position)?;
        self.selected
            .iter()
            .find(|(identity, _, _)| *identity == package)
            .and_then(|(_, selected, positions)| {
                let at = positions
                    .binary_search_by_key(token, |(held, _)| *held)
                    .ok()?;
                Some((positions[at].1, *selected))
            })
    }
}

impl<'e> SuppliedDependencies<'e> {
    pub(super) fn packages(
        &self,
        cx: &mut ReadContext,
    ) -> Result<ScratchVec<&'e CheckedPackageV2>, ValidationFailure> {
        let mut packages = cx.vec(self.packages.len())?;
        packages.extend(self.packages.iter().map(|entry| entry.package));
        Ok(packages)
    }
    /// Whether a directly selected package holds the node `id`: a
    /// component composition's subject or clause in a component package.
    pub(super) fn holds_node(&self, id: &CheckedNodeId) -> bool {
        self.packages
            .iter()
            .any(|supplied| supplied.position_of(id).is_some())
    }

    /// The node `id` of the directly selected package `package`: the package
    /// and the node's position in it.
    pub(super) fn selected_node(
        &self,
        package: &str,
        id: &CheckedNodeId,
    ) -> Option<(&'e CheckedPackageV2, usize)> {
        let supplied = self.resolve(package)?;
        Some((supplied.package, supplied.position_of(id)?))
    }

    /// The admitted directly selected package with this exact identity.
    pub(super) fn selected_package(&self, package: &str) -> Option<&'e CheckedPackageV2> {
        self.resolve(package).map(|entry| entry.package)
    }

    /// Build one bounded lookup for imported nodes, sharing compact tokens
    /// across all selected packages and the importing graph.
    pub(super) fn structural_import_index(
        &self,
        importer_keys: &[std::sync::Arc<CheckedNodeId>],
        cx: &mut ReadContext,
    ) -> Result<StructuralImportIndex<'e>, ValidationFailure> {
        // One order over the importer and every selected graph, so equal keys
        // of different documents share a token. The tables below are plain
        // integers, so the order itself ends with this call.
        let mut lists: ScratchVec<&[std::sync::Arc<CheckedNodeId>]> =
            cx.vec(self.packages.len() + 1)?;
        lists.push(importer_keys);
        lists.extend(
            self.packages
                .iter()
                .map(|package| package.package.structural_keys.as_slice()),
        );
        let ranks = cx
            .structural_ranks(&lists)?
            .expect("reader rebuilt each key of every selected graph");
        let mut importer = cx.vec(importer_keys.len())?;
        for key in importer_keys {
            importer.push(
                ranks
                    .rank_index(key)
                    .expect("reader rebuilt each importer key"),
            );
        }
        cx.charge(count(importer.len()), || {
            JsonPointer::root().key("semantic_graph").key("nodes")
        })?;
        let mut selected = cx.vec(self.packages.len())?;
        for package in &self.packages {
            let keys = &package.package.structural_keys;
            let mut positions = cx.vec(keys.len())?;
            for (position, key) in keys.iter().enumerate() {
                let token = ranks
                    .rank_index(key)
                    .expect("admitted dependency has rebuilt keys");
                positions.push((token, position));
            }
            positions.sort_unstable();
            cx.charge(count(positions.len()), || {
                JsonPointer::root().key("lock").key("dependency_selections")
            })?;
            selected.push((package.identity, package.package, positions));
        }
        Ok(StructuralImportIndex { importer, selected })
    }
    /// Index already admitted, selection-matched packages for another closed
    /// reader that shares FR-322 dependency-reference semantics.
    pub(super) fn from_admitted(
        selections: &'e [CheckedDependencySelection],
        admitted: impl Fn(&str) -> Option<&'e CheckedPackageV2>,
    ) -> Result<Self, usize> {
        let mut packages = Vec::with_capacity(selections.len());
        for (position, selection) in selections.iter().enumerate() {
            let Some(package) = admitted(selection.identity.as_ref()) else {
                return Err(position);
            };
            let index = fill_table(
                package,
                Vec::with_capacity(package.resolved_graph().nodes.len()),
            );
            packages.push(SuppliedDependency {
                identity: &selection.identity,
                package,
                index,
            });
        }
        Ok(Self { packages })
    }

    /// The package supplied for this exact dependency identity.
    fn resolve(&self, package: &str) -> Option<&SuppliedDependency<'e>> {
        self.packages
            .iter()
            .find(|supplied| supplied.identity == package)
    }
}

#[derive(Clone, Copy)]
struct SelectionPath {
    parent: Option<usize>,
    index: usize,
    /// The entry of the importing lock this path descends from.
    root: usize,
}

fn selection_pointer(root: &Path<'_>, paths: &[SelectionPath], path: usize) -> JsonPointer {
    let mut indices = Vec::new();
    let mut cursor = Some(path);
    while let Some(position) = cursor {
        let node = &paths[position];
        indices.push(node.index);
        cursor = node.parent;
    }
    indices.into_iter().rev().fold(root.build(), |at, index| {
        at.key("lock").key("dependency_selections").index(index)
    })
}

/// Checks the recursive closure without copying it into every admitted package.
/// The input packages are aligned with the importing lock's direct selections.
///
/// Entries are checked depth first, in lock order, and the first one that names
/// the importing package `importer`, or reaches a package unequal to the one an
/// earlier entry reached under the same identity, refuses.
#[implements("FR-038-AC-293", "FR-038-AC-637", "FR-038-AC-639", "FR-035-AC-18")]
pub(super) fn check_derived_closure<'a>(
    importer: &str,
    selections: &'a [CheckedDependencySelection],
    packages: &[&'a CheckedPackageV2],
    root: Path<'_>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let mut budget = Budget::lock(cx, "dependency_selections");
    if let ([selection], [package]) = (selections, packages) {
        if selection.identity.as_ref() != importer && package.closure_index.get(importer).is_none()
        {
            // The admitted child checked its own closure on its own read, so
            // that closure holds one value per name and not the child's name.
            // With the importer absent too, one entry can neither close a
            // cycle nor conflict.
            budget.charge_at_position(
                1,
                F,
                root.key("lock").key("dependency_selections").index(0),
            )?;
            return Ok(());
        }
    }
    let mut paths: Vec<SelectionPath> = budget.vec(selections.len(), F)?;
    let mut pending: Vec<(&CheckedDependencySelection, &CheckedPackageV2, usize)> =
        budget.vec(selections.len(), F)?;
    for (index, (selection, package)) in selections.iter().zip(packages).enumerate().rev() {
        budget.set_index(index);
        budget.push(
            &mut paths,
            SelectionPath {
                parent: None,
                index,
                root: index,
            },
            F,
        )?;
        pending.push((selection, *package, paths.len() - 1));
    }
    let mut seen: SortedMap<&str, (&CheckedPackageV2, usize)> = SortedMap::new();
    while let Some((selection, package, path)) = pending.pop() {
        let entry = paths[path].root;
        budget.set_index(entry);
        budget.charge_at(1, F, || selection_pointer(&root, &paths, path))?;
        if selection.identity.as_ref() == importer {
            return Err(ValidationFailure::refused_because(
                CheckedPackageRefusalCode::InvalidPackage,
                selection_pointer(&root, &paths, path),
                CheckedPackageRefusalCause::DefinitionCycle,
            ));
        }
        if let Some((prior_package, prior_path)) = seen.get(selection.identity.as_ref()) {
            if prior_package.wire != package.wire {
                let mut refusal = ValidationFailure::refused_because(
                    CheckedPackageRefusalCode::InvalidPackage,
                    selection_pointer(&root, &paths, *prior_path),
                    CheckedPackageRefusalCause::ConflictingDefinition,
                );
                if let ValidationFailure::Refused(ref mut value) = refusal {
                    value.push_path(selection_pointer(&root, &paths, path));
                }
                return Err(refusal);
            }
            // Equal wire values can be admitted against different packages.
            // Only a repeat whose closure matches the walked one is skipped;
            // any other is walked to the entry that refuses it.
            if package
                .closure_index
                .agrees_with(&prior_package.closure_index, || {
                    budget.charge_at(1, F, || selection_pointer(&root, &paths, path))
                })?
            {
                continue;
            }
        } else {
            seen.insert(&mut budget, selection.identity.as_ref(), (package, path), F)?;
        }
        for (index, (child_selection, child_package)) in package
            .lock()
            .dependency_selections
            .iter()
            .zip(&package.direct_dependencies)
            .enumerate()
            .rev()
        {
            budget.push(
                &mut paths,
                SelectionPath {
                    parent: Some(path),
                    index,
                    root: entry,
                },
                F,
            )?;
            budget.push(
                &mut pending,
                (child_selection, child_package.as_ref(), paths.len() - 1),
                F,
            )?;
        }
    }
    Ok(())
}

/// Binds every selection entry to the package `evidence` supplies for its
/// identity. The first entry, in lock order, that is unsupplied or does not
/// bind refuses. Indexing each bound package's graph is charged to `cx`
/// once, at the entry, one unit per node.
pub(super) fn admit_dependencies<'e>(
    selections: &'e [CheckedDependencySelection],
    evidence: &'e CheckedPackageEvidence,
    cx: &mut ReadContext,
) -> Result<SuppliedDependencies<'e>, ValidationFailure> {
    let at = |index: usize| {
        Path::root()
            .key("lock")
            .key("dependency_selections")
            .index(index)
    };
    let mut packages = Budget::lock(cx, "dependency_selections").vec(selections.len(), F)?;
    for (index, entry) in selections.iter().enumerate() {
        let package = match evidence.dependency_package(&entry.identity) {
            Some(package) if package.name() == entry.identity.as_ref() => package,
            _ => {
                let path = at(index);
                return Err(stage_storage::refuse(
                    cx,
                    &Site::new(PackageReadStage::Lock, index, F, path),
                    Refusal::new(CheckedPackageRefusalCode::MissingImport, path)
                        .because(CheckedPackageRefusalCause::MissingSelection),
                ));
            }
        };
        let mut budget = Budget::lock(cx, "dependency_selections");
        let nodes = &package.resolved_graph().nodes;
        budget.set_index(index);
        budget.charge_at_position(count(nodes.len()), F, at(index))?;
        let table = budget.vec(nodes.len(), F)?;
        packages.push(SuppliedDependency {
            identity: &entry.identity,
            package,
            index: fill_table(package, table),
        });
    }
    Ok(SuppliedDependencies { packages })
}

/// The node whose terms are being checked.
#[derive(Clone, Copy)]
pub(super) struct Referrer<'a> {
    pub(super) node: &'a CheckedSemanticNodeV2,
    pub(super) position: usize,
}

impl Referrer<'_> {
    fn refuse(
        self,
        code: CheckedPackageRefusalCode,
        cause: CheckedPackageRefusalCause,
        at: &Place<'_>,
        member: Option<&str>,
        budget: &mut Budget<'_, '_>,
        form: &'static str,
    ) -> ValidationFailure {
        let (count, _) = at.layout(member);
        let reader = budget.reader_budget(form);
        let bytes = count.saturating_mul(std::mem::size_of::<PointerStep<'_>>());
        if super::read_charge::ReadStorage::reserve(
            reader,
            bytes as u128,
            super::read_charge::Site::new(PackageReadStage::Graph, self.position, form)
                .form("diagnostic"),
        )
        .is_err()
        {
            return reader.denial();
        }
        let steps = at.flat_steps(member, count);
        let path = super::stage_storage::Position::from(Trail::Base(&steps));
        let cx = budget.reader_budget(form);
        stage_storage::refuse(
            cx,
            &Site::new(PackageReadStage::Graph, self.position, form, path),
            Refusal::new(code, path)
                .because(cause)
                .at_node(&self.node.node_id),
        )
    }
}

/// Everything a `dependency_reference` check reads besides the referencing
/// node.
#[derive(Clone, Copy)]
pub(super) struct DependencyReferences<'a> {
    supplied: &'a SuppliedDependencies<'a>,
}

impl<'a> DependencyReferences<'a> {
    pub(super) fn new(supplied: &'a SuppliedDependencies<'a>) -> Self {
        Self { supplied }
    }

    /// Checks an already admitted body without selecting terms by wire keys.
    pub(super) fn walk_admitted(
        self,
        referrer: Referrer<'_>,
        root: &CheckedTerm,
        cx: &mut ReadContext,
    ) -> Result<(), ValidationFailure> {
        walk_body(referrer, root, cx, |term, at, callee, budget, form| {
            if let CheckedTerm::DependencyReference { package, node } = term {
                self.check_parts(referrer, package, node, at, callee, budget, form)?;
            }
            Ok(())
        })
    }
}

fn walk_body(
    referrer: Referrer<'_>,
    root: &CheckedTerm,
    cx: &mut ReadContext,
    mut visit: impl FnMut(
        &CheckedTerm,
        &Place<'_>,
        bool,
        &mut Budget<'_, '_>,
        &'static str,
    ) -> Result<(), ValidationFailure>,
) -> Result<(), ValidationFailure> {
    let form =
        CheckedNodeTag::from_wire(&referrer.node.node_tag).map_or("", CheckedNodeTag::as_wire);
    // The walk keeps nothing: its step chain and worklist, and every block
    // they grew through, are scratch released when the walk ends.
    let scratch = cx.read_allocation_mark();
    let mut budget = Budget::node(cx, referrer.position);
    // A term stands at a step of a chain that leads back to the node's
    // body; the pointer is built from it only when a refusal needs it.
    let mut steps: Vec<Step> = budget.vec(1, form)?;
    steps.push(Step {
        parent: None,
        segment: Segment::Body,
    });
    let mut pending: Vec<(&CheckedTerm, usize, bool)> = budget.vec(1, form)?;
    pending.push((root, 0, false));
    while let Some((term, step, is_callee)) = pending.pop() {
        let at = Place {
            steps: &steps,
            step,
            position: referrer.position,
        };
        visit(term, &at, is_callee, &mut budget, form)?;
        match term {
            CheckedTerm::Application {
                operation,
                arguments,
                ..
            } => {
                let calls_function = operation.identity() == Some(FUNCTION_CALL_OPERATION);
                for (index, child) in arguments.iter().enumerate().rev() {
                    let child_step = steps.len();
                    budget.push(
                        &mut steps,
                        Step {
                            parent: Some(step),
                            segment: Segment::Arguments(index),
                        },
                        form,
                    )?;
                    budget.push(
                        &mut pending,
                        (child, child_step, index == 0 && calls_function),
                        form,
                    )?;
                }
            }
            CheckedTerm::Aggregate { members, .. } => {
                push_members(&mut budget, &mut steps, &mut pending, step, members, form)?;
            }
            CheckedTerm::OperationAnchorBody(body) => {
                push_members(
                    &mut budget,
                    &mut steps,
                    &mut pending,
                    step,
                    &body.members,
                    form,
                )?;
            }
            CheckedTerm::Binding { value, .. } => {
                let child_step = steps.len();
                budget.push(
                    &mut steps,
                    Step {
                        parent: Some(step),
                        segment: Segment::Value,
                    },
                    form,
                )?;
                budget.push(&mut pending, (value, child_step, false), form)?;
            }
            CheckedTerm::Literal { .. }
            | CheckedTerm::Reference { .. }
            | CheckedTerm::DependencyReference { .. }
            | CheckedTerm::Frame { .. }
            | CheckedTerm::AbstractionRelation { .. }
            | CheckedTerm::ModelCorrespondence { .. }
            | CheckedTerm::ImplementationGuarantee { .. }
            | CheckedTerm::ComponentComposition { .. }
            | CheckedTerm::StepRead { .. }
            | CheckedTerm::StepIdentityType { .. }
            | CheckedTerm::Refinement { .. }
            | CheckedTerm::ExtensionForm { .. }
            | CheckedTerm::NominalBody(_) => {}
        }
    }
    cx.release_read_scratch(scratch);
    Ok(())
}

/// Validate every value reference to a slots application in one node body.
#[implements("FSpec-FR-772-AC-5")]
pub(super) fn walk_slot_uses(
    referrer: Referrer<'_>,
    root: &CheckedTerm,
    operation_accepts_slots: bool,
    mut eligible: impl FnMut(&CheckedNodeId, bool) -> Option<bool>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    walk_body(referrer, root, cx, |term, at, _, budget, form| {
        let CheckedTerm::Reference { target } = term else {
            return Ok(());
        };
        at.charge(1, budget, form)?;
        let root_operand = at.root_operand();
        let legal_argument = root_operand == Some(0) && operation_accepts_slots;
        if eligible(target, legal_argument) != Some(false) {
            return Ok(());
        }
        Err(referrer.refuse(
            CheckedPackageRefusalCode::IllTyped,
            CheckedPackageRefusalCause::OperatorIneligible,
            at,
            root_operand.is_none().then_some("target"),
            budget,
            form,
        ))
    })
}

impl DependencyReferences<'_> {
    #[allow(clippy::too_many_arguments)]
    fn check_parts(
        self,
        referrer: Referrer<'_>,
        package: &str,
        node: &CheckedNodeId,
        at: &Place<'_>,
        is_callee: bool,
        budget: &mut Budget<'_, '_>,
        form: &'static str,
    ) -> Result<(), ValidationFailure> {
        let Some(supplied) = self.supplied.resolve(package) else {
            return Err(referrer.refuse(
                CheckedPackageRefusalCode::MissingDeclaration,
                CheckedPackageRefusalCause::MissingSelection,
                at,
                Some("package"),
                budget,
                form,
            ));
        };
        let dependency = supplied.package;
        // The lookup is one unit, charged at the term.
        at.charge(1, budget, form)?;
        let target = supplied
            .position(node)
            .and_then(|position| Some((position, dependency.resolved_graph().nodes.get(position)?)))
            .filter(|(_, target)| target.declaration.is_some());
        let Some((position, _)) = target else {
            return Err(referrer.refuse(
                CheckedPackageRefusalCode::MissingDeclaration,
                CheckedPackageRefusalCause::MissingName,
                at,
                Some("node"),
                budget,
                form,
            ));
        };
        let is_function = dependency
            .node_kinds()
            .get(position)
            .is_some_and(|kind| kind.tag() == CheckedNodeTag::Function);
        if is_callee && is_function {
            let closure = signature_closure(supplied, position, budget, form)?;
            // The closure walk is charged at the term: one unit per node
            // visited, including each parameter node.
            at.charge(closure.work, budget, form)?;
            if closure.independent {
                return Ok(());
            }
        }
        Err(referrer.refuse(
            CheckedPackageRefusalCode::IllTyped,
            CheckedPackageRefusalCause::OperatorIneligible,
            at,
            None,
            budget,
            form,
        ))
    }
}

/// One step from a term to the term it stands in.
#[derive(Clone, Copy)]
struct Step {
    parent: Option<usize>,
    segment: Segment,
}

#[derive(Clone, Copy)]
enum Segment {
    Body,
    Arguments(usize),
    Members(usize),
    Value,
}

/// Where a term stands in its node.
struct Place<'p> {
    steps: &'p [Step],
    step: usize,
    position: usize,
}

impl Place<'_> {
    fn root_operand(&self) -> Option<usize> {
        match self.steps.get(self.step)? {
            Step {
                parent: Some(0),
                segment: Segment::Arguments(index),
            } => Some(*index),
            _ => None,
        }
    }

    /// Count the flat borrowed steps and pointer bytes without constructing
    /// either diagnostic allocation.
    fn layout(&self, member: Option<&str>) -> (usize, usize) {
        let mut count = 3_usize;
        let mut bytes = Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(self.position)
            .pointer_len();
        let mut cursor = Some(self.step);
        while let Some(at) = cursor {
            let Some(step) = self.steps.get(at) else {
                break;
            };
            let (parts, path) = match step.segment {
                Segment::Body => (1, Path::root().key("body")),
                Segment::Arguments(index) => (2, Path::root().key("arguments").index(index)),
                Segment::Members(index) => (2, Path::root().key("members").index(index)),
                Segment::Value => (1, Path::root().key("value")),
            };
            count = count.saturating_add(parts);
            bytes = bytes.saturating_add(path.pointer_len());
            cursor = step.parent;
        }
        if let Some(member) = member {
            count = count.saturating_add(1);
            bytes = bytes.saturating_add(Path::root().key(member).pointer_len());
        }
        (count, bytes)
    }

    /// One exact-capacity scratch block, already reserved as part of the pending
    /// diagnostic. Reversing the leaf-first chain needs no second worklist.
    fn flat_steps<'a>(&self, member: Option<&'a str>, count: usize) -> Vec<PointerStep<'a>> {
        let mut steps = Vec::with_capacity(count);
        let mut cursor = Some(self.step);
        while let Some(at) = cursor {
            let Some(step) = self.steps.get(at) else {
                break;
            };
            match step.segment {
                Segment::Body => steps.push(PointerStep::Key("body")),
                Segment::Arguments(index) => {
                    steps.push(PointerStep::Index(index));
                    steps.push(PointerStep::Key("arguments"));
                }
                Segment::Members(index) => {
                    steps.push(PointerStep::Index(index));
                    steps.push(PointerStep::Key("members"));
                }
                Segment::Value => steps.push(PointerStep::Key("value")),
            }
            cursor = step.parent;
        }
        steps.extend([
            PointerStep::Index(self.position),
            PointerStep::Key("nodes"),
            PointerStep::Key("semantic_graph"),
        ]);
        steps.reverse();
        if let Some(member) = member {
            steps.push(PointerStep::Key(member));
        }
        debug_assert_eq!(steps.len(), count);
        steps
    }

    /// Charge the strict reader's discrete work limit before constructing a
    /// failed row's diagnostic pointer.
    fn charge(
        &self,
        work: u64,
        budget: &mut Budget<'_, '_>,
        form: &'static str,
    ) -> Result<(), ValidationFailure> {
        let reader = budget.reader_budget(form);
        match reader.charge(work, JsonPointer::root) {
            Ok(()) => Ok(()),
            Err(ValidationFailure::Incomplete(mut incomplete)) => {
                let (count, pointer) = self.layout(None);
                let bytes = count
                    .saturating_mul(std::mem::size_of::<PointerStep<'_>>())
                    .saturating_add(pointer)
                    .saturating_add(std::mem::size_of::<crate::checked_package::shared::CheckedPackageIncomplete>());
                let site = super::read_charge::Site::new(
                    PackageReadStage::Graph,
                    self.position,
                    form,
                )
                .form("diagnostic");
                if super::read_charge::ReadStorage::reserve(reader, bytes as u128, site).is_err() {
                    return Err(super::read_charge::ReadStorage::denial(reader));
                }
                let steps = self.flat_steps(None, count);
                incomplete.path = Some(
                    super::stage_storage::Position::from(Trail::Base(&steps)).build(),
                );
                Err(ValidationFailure::Incomplete(incomplete))
            }
            Err(other) => Err(other),
        }
    }
}

/// Queues `members` for the walk, last first, so they pop in order.
fn push_members<'t>(
    budget: &mut Budget<'_, '_>,
    steps: &mut Vec<Step>,
    pending: &mut Vec<(&'t CheckedTerm, usize, bool)>,
    parent: usize,
    members: &'t [CheckedTerm],
    form: &'static str,
) -> Result<(), ValidationFailure> {
    for (index, child) in members.iter().enumerate().rev() {
        let child_step = steps.len();
        budget.push(
            steps,
            Step {
                parent: Some(parent),
                segment: Segment::Members(index),
            },
            form,
        )?;
        budget.push(pending, (child, child_step, false), form)?;
    }
    Ok(())
}

/// The outcome of walking a function's signature closure and the work it
/// took.
struct Closure {
    independent: bool,
    work: u64,
}

/// Implements: FR-322. No node in the transitive closure of the function's signature
/// type nodes carries a `declaration` or a `ModelOwner`.
fn signature_closure(
    supplied: &SuppliedDependency<'_>,
    function: usize,
    budget: &mut Budget<'_, '_>,
    form: &'static str,
) -> Result<Closure, ValidationFailure> {
    let nodes = &supplied.package.resolved_graph().nodes;
    let kinds = supplied.package.node_kinds();
    let node_of = |id: &CheckedNodeId| {
        let position = supplied.position(id)?;
        Some((position, nodes.get(position)?, *kinds.get(position)?))
    };
    let Some(function) = nodes.get(function) else {
        return Ok(Closure {
            independent: false,
            work: 1,
        });
    };
    let mut work = 1_u64;
    let mut pending: Vec<&CheckedNodeId> = Vec::new();
    budget.push(&mut pending, &function.semantic_type, form)?;
    let members = match &function.body {
        CheckedTerm::Aggregate { members, .. } => Some(members.as_slice()),
        _ => None,
    };
    let parameters = members.and_then(|members| match members.first()? {
        CheckedTerm::Binding { name, value, .. }
            if name.internal_kind() == super::TermBindingName::Parameters =>
        {
            Some(value.as_ref())
        }
        _ => None,
    });
    if let Some(parameters) = parameters {
        let CheckedTerm::Aggregate {
            members: entries, ..
        } = parameters
        else {
            return Ok(Closure {
                independent: false,
                work,
            });
        };
        for entry in entries {
            let Some((_, node, CheckedNodeKind::Value(ValueForm::Parameter))) = (match entry {
                CheckedTerm::Reference { target } => Some(target),
                _ => None,
            })
            .and_then(node_of) else {
                return Ok(Closure {
                    independent: false,
                    work,
                });
            };
            work = work.saturating_add(1);
            budget.push(&mut pending, &node.semantic_type, form)?;
        }
    }
    // Each node is visited once; the table holds a flag per graph position.
    let mut seen: Vec<bool> = budget.vec(nodes.len(), form)?;
    seen.resize(nodes.len(), false);
    while let Some(id) = pending.pop() {
        let Some((position, node, kind)) = node_of(id) else {
            continue;
        };
        if std::mem::replace(&mut seen[position], true) {
            continue;
        }
        work = work.saturating_add(1);
        if carries_declaration_or_owner(node, kind) {
            return Ok(Closure {
                independent: false,
                work,
            });
        }
        for dependency in &node.dependencies {
            budget.push(&mut pending, dependency, form)?;
        }
    }
    Ok(Closure {
        independent: true,
        work,
    })
}

/// Whether a node is package-dependent: it carries a `declaration`, or it is
/// keyed by a `ModelOwner` (a `model` or `relation` node, or a nominal
/// nominal declaration owned by a domain package).
fn carries_declaration_or_owner<Body>(
    node: &super::CheckedSemanticNodeV2<Body>,
    kind: CheckedNodeKind,
) -> bool {
    node.declaration.is_some()
        || matches!(kind.tag(), CheckedNodeTag::Model | CheckedNodeTag::Relation)
        || matches!(
            node.owner.as_ref(),
            Some(super::CheckedNodeOwner::Model { .. })
        )
}

/// Selected package/key pairs retained in an admitted body's dependency
/// references, in document pre-order.
pub(super) fn selected_reference_targets(body: &CheckedTerm) -> Vec<(Box<str>, CheckedNodeId)> {
    let mut selected = Vec::new();
    let mut pending = vec![body];
    while let Some(term) = pending.pop() {
        match term {
            CheckedTerm::DependencyReference { package, node } => {
                selected.push((package.clone(), node.clone()));
            }
            CheckedTerm::Application { arguments, .. } => pending.extend(arguments.iter().rev()),
            CheckedTerm::Aggregate { members, .. } => pending.extend(members.iter().rev()),
            CheckedTerm::OperationAnchorBody(body) => pending.extend(body.members.iter().rev()),
            CheckedTerm::Binding { value, .. } => pending.push(value),
            CheckedTerm::Literal { .. }
            | CheckedTerm::Reference { .. }
            | CheckedTerm::Frame { .. }
            | CheckedTerm::AbstractionRelation { .. }
            | CheckedTerm::ModelCorrespondence { .. }
            | CheckedTerm::ImplementationGuarantee { .. }
            | CheckedTerm::ComponentComposition { .. }
            | CheckedTerm::StepRead { .. }
            | CheckedTerm::StepIdentityType { .. }
            | CheckedTerm::Refinement { .. }
            | CheckedTerm::ExtensionForm { .. }
            | CheckedTerm::NominalBody(_) => {}
        }
    }
    selected
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checked_package::shared::CheckedPackageLimit;
    use crate::checked_package::v2::composite_operands::tests::package;
    use crate::checked_package::v2::{smallest_allowance, PackageReadStage, TermBindingName};
    use crate::{NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource, NativeJoinVisitDenial};
    use filament_exact::{PhysicalStop, Stop};
    use ix_trace_rs::trace;

    /// What one run did under `allowance` bytes of live read storage.
    pub(super) struct Run {
        pub(super) failure: Option<ValidationFailure>,
        pub(super) locus: Option<NativeJoinLocus>,
    }

    impl Run {
        pub(super) fn ok(&self) -> bool {
            self.failure.is_none()
        }

        /// The run stopped at the live storage bound.
        pub(super) fn workspace_limited(&self) -> bool {
            matches!(
                self.failure,
                Some(ValidationFailure::Stopped(Stop::Physical(
                    PhysicalStop::WorkspaceLimit { .. }
                )))
            )
        }
    }

    pub(super) fn run(
        allowance: u64,
        body: impl FnOnce(&mut ReadContext) -> Result<(), ValidationFailure>,
    ) -> Run {
        let mut budget = NativeJoinBudget::new(u64::MAX, allowance);
        let storage = budget.storage().clone();
        let failure = {
            let mut cx = ReadContext::over(&mut budget);
            body(&mut cx).err()
        };
        let locus = budget.denial_locus();
        drop(budget);
        assert_eq!(storage.live(), 0, "nothing stays live after the read");
        Run { failure, locus }
    }

    /// The run succeeds without a limit, succeeds at the smallest allowance
    /// that admits it, and any smaller allowance stops at the typed storage
    /// bound at `locus` with nothing left live.
    fn assert_bounded(
        locus: impl Fn(&NativeJoinLocus) -> bool,
        body: impl Fn(&mut ReadContext) -> Result<(), ValidationFailure>,
    ) {
        assert!(
            run(u64::MAX, &body).ok(),
            "the run succeeds without a limit"
        );
        let needed = smallest_allowance(|allowance| run(allowance, &body).ok());
        assert!(needed > 0, "the run holds live storage");
        let short = run(needed - 1, &body);
        assert!(short.workspace_limited(), "short: {:?}", short.failure);
        assert!(
            short.locus.as_ref().is_some_and(locus),
            "stopped at {:?}",
            short.locus
        );
        for allowance in (0..needed).step_by(7) {
            let stopped = run(allowance, &body);
            assert!(
                stopped.workspace_limited(),
                "allowance {allowance}: {:?}",
                stopped.failure
            );
        }
    }

    fn lock_locus(locus: &NativeJoinLocus) -> bool {
        locus.form == F
            && matches!(
                locus.source,
                NativeJoinLocusSource::PackageRead(PackageReadStage::Lock, _)
            )
    }

    fn selection(identity: &str) -> CheckedDependencySelection {
        CheckedDependencySelection {
            identity: identity.into(),
        }
    }

    /// The dependency-identity table and the admission list reserve live
    /// storage before they are made.
    #[trace("TC-472", "FR-038-AC-502")]
    #[test]
    fn tc_472_dependency_admission_reserves_live_storage_before_allocating() {
        let dependency = package();
        let name = dependency.name().to_owned();
        let mut evidence = CheckedPackageEvidence::new();
        evidence
            .insert_dependency_package(name.as_str(), dependency)
            .expect("supplied");
        let selections = [selection(&name)];
        assert_bounded(lock_locus, |cx| {
            admit_dependencies(&selections, &evidence, cx).map(drop)
        });
    }

    /// The derived-closure worklists and the identity table they search
    /// reserve live storage before they grow.
    #[trace("TC-472", "FR-038-AC-502")]
    #[test]
    fn tc_472_derived_closure_reserves_live_storage_before_allocating() {
        let dependency = package();
        let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];
        let selections: Vec<_> = names.iter().map(|name| selection(name)).collect();
        let packages: Vec<&CheckedPackageV2> = names.iter().map(|_| &dependency).collect();
        assert_bounded(lock_locus, |cx| {
            check_derived_closure("importer", &selections, &packages, Path::root(), cx)
        });
    }

    /// The same fast path retains the contract-package caller's nonempty root
    /// and the first refused visit, whatever the storage bound.
    #[ix_trace_rs::trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn derived_closure_work_denial_preserves_nonempty_root_and_first_visit() {
        let dependency = package();
        let selections = [selection(dependency.name())];
        let packages = [&dependency];
        let root = Path::root().key("package").key("source");
        let observe = |storage| {
            let mut budget = NativeJoinBudget::new(0, storage);
            let failure = check_derived_closure(
                "importer",
                &selections,
                &packages,
                root,
                &mut ReadContext::over(&mut budget),
            )
            .expect_err("the first visit is denied");
            (failure, budget)
        };
        let (ample, budget) = observe(u64::MAX);
        let ValidationFailure::Incomplete(incomplete) = &ample else {
            panic!("visit limit: {ample:?}");
        };
        assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
        assert_eq!(
            incomplete.path.as_ref().map(JsonPointer::as_str),
            Some("/package/source/lock/dependency_selections/0")
        );
        let first = budget.visit_denial().expect("first visit denial");
        assert_eq!(first, NativeJoinVisitDenial { visits: 1 });
        assert_eq!(budget.visits(), 0);
        let locus = budget.denial_locus().expect("original lock locus");
        assert_eq!(
            locus.source,
            NativeJoinLocusSource::PackageRead(PackageReadStage::Lock, 0)
        );
        assert_eq!(locus.form, F);
        // The visit limit is discrete: the denial and its pointer do not
        // depend on the storage bound.
        for storage in [0, 1, 64] {
            let (denied, denied_budget) = observe(storage);
            assert_eq!(denied, ample, "storage {storage}");
            assert_eq!(denied_budget.visit_denial(), Some(first));
            assert_eq!(denied_budget.denial_locus(), Some(locus));
            assert_eq!(denied_budget.read_allocation_mark(), 0);
        }
    }

    /// The signature closure's worklist and flags reserve live storage at the
    /// referring node, whichever node's closure is walked.
    #[trace("TC-472", "FR-038-AC-502")]
    #[test]
    fn tc_472_signature_closure_reserves_live_storage_before_allocating() {
        let dependency = package();
        let mut evidence = CheckedPackageEvidence::new();
        evidence
            .insert_dependency_package(dependency.name(), package())
            .expect("supplied");
        let selections = [selection(dependency.name())];
        let nodes = dependency.resolved_graph().nodes.len();
        let mut walked = 0;
        for function in 0..nodes {
            let supplied = {
                let mut cx = ReadContext::new(u64::MAX);
                admit_dependencies(&selections, &evidence, &mut cx).expect("admits")
            };
            let Some(entry) = supplied.packages.first() else {
                panic!("one package is supplied");
            };
            let closure = |cx: &mut ReadContext| {
                let mut budget = Budget::node(cx, 3);
                signature_closure(entry, function, &mut budget, "dependency").map(drop)
            };
            assert!(run(u64::MAX, closure).ok(), "node {function}");
            if smallest_allowance(|allowance| run(allowance, closure).ok()) == 0 {
                continue;
            }
            walked += 1;
            assert_bounded(
                |locus| {
                    locus.form == "dependency"
                        && matches!(
                            locus.source,
                            NativeJoinLocusSource::PackageRead(PackageReadStage::Graph, 3)
                        )
                },
                closure,
            );
        }
        assert!(walked > 0, "some closure holds live storage");
        let _ = TermBindingName::Parameters;
    }

    /// The term walk's step chain and worklist reserve live storage before
    /// they grow.
    #[trace("TC-472", "FR-038-AC-502")]
    #[test]
    fn tc_472_the_term_walk_reserves_live_storage_before_allocating() {
        let dependency = package();
        let node = dependency.resolved_graph().nodes[0].to_raw();
        let target = dependency.resolved_graph().nodes[0].node_id.clone();
        let leaf = || CheckedTerm::Reference {
            target: target.clone(),
        };
        let term = CheckedTerm::Aggregate {
            members: (0..9)
                .map(|at| CheckedTerm::Aggregate {
                    members: (0..=at).map(|_| leaf()).collect(),
                    temporal_profile: None,
                })
                .collect(),
            temporal_profile: None,
        };
        let supplied = SuppliedDependencies::default();
        assert_bounded(
            |locus| {
                matches!(
                    locus.source,
                    NativeJoinLocusSource::PackageRead(PackageReadStage::Graph, 5)
                )
            },
            |cx| {
                DependencyReferences::new(&supplied).walk_admitted(
                    Referrer {
                        node: &node,
                        position: 5,
                    },
                    &term,
                    cx,
                )
            },
        );
    }
}

#[cfg(test)]
mod allocation_tests {
    use super::{
        admit_dependencies, CheckedDependencySelection, CheckedPackageEvidence, ReadContext,
    };
    use crate::checked_package::common::ValidationFailure;
    use crate::checked_package::shared::{
        CheckedPackageLimit, CheckedPackageRefusalCause, CheckedPackageRefusalCode, JsonPointer,
    };
    use crate::checked_package::v2::native_join_budget::{
        NativeJoinBudget, NativeJoinLocusSource, NativeJoinVisitDenial, PackageReadStage,
    };
    use crate::checked_package::v2::{smallest_allowance, workspace_limited};

    #[ix_trace_rs::trace("TC-472", "FR-038-AC-511", "FR-038-AC-512")]
    #[test]
    fn missing_dependency_refusal_reserves_its_diagnostic_at_the_storage_bound() {
        let selections = [CheckedDependencySelection {
            identity: "test/absent".into(),
        }];
        let evidence = CheckedPackageEvidence::new();
        let observe = |limit| {
            let mut budget = NativeJoinBudget::new(u64::MAX, limit);
            let failure = {
                let mut cx = ReadContext::over(&mut budget);
                admit_dependencies(&selections, &evidence, &mut cx)
                    .expect_err("the first dependency is absent")
            };
            let storage = budget.storage().clone();
            (failure, budget, storage)
        };
        let (ample, budget, storage) = observe(u64::MAX);
        assert!(
            budget.read_allocation_mark() > 0,
            "the refusal is held live"
        );
        drop(budget);
        assert_eq!(storage.live(), 0, "the refusal releases its storage");
        let ValidationFailure::Refused(refusal) = &ample else {
            panic!("the ample read retains its semantic refusal: {ample:?}");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingImport);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::MissingSelection)
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(JsonPointer::as_str),
            Some("/lock/dependency_selections/0")
        );
        let needed = smallest_allowance(|limit| observe(limit).0 == ample);
        assert!(needed > 0);
        let (exact, _, _) = observe(needed);
        assert_eq!(exact, ample, "the smallest allowance keeps the refusal");
        let (short, short_budget, short_storage) = observe(needed - 1);
        let (repeated, _, _) = observe(needed - 1);
        assert_eq!(short, repeated, "the same refused reservation repeats");
        assert!(
            workspace_limited(&short),
            "one byte short stops at the bound: {short:?}"
        );
        let locus = short_budget
            .denial_locus()
            .expect("the denied reservation has a locus");
        assert!(matches!(
            locus.source,
            NativeJoinLocusSource::PackageRead(PackageReadStage::Lock, _)
        ));
        drop(short_budget);
        assert_eq!(short_storage.live(), 0);
    }

    #[ix_trace_rs::trace("TC-472", "FR-038-AC-511", "FR-038-AC-512")]
    #[test]
    fn reference_refusal_reserves_its_diagnostic_and_preserves_caller_state() {
        use super::{DependencyReferences, Referrer, SuppliedDependencies};
        use crate::checked_package::v2::composite_operands::tests::package;
        let package = package();
        let node = package.resolved_graph().nodes[0].to_raw();
        let term = super::CheckedTerm::DependencyReference {
            package: "test/unselected".into(),
            node: node.node_id.clone(),
        };
        let supplied = SuppliedDependencies::default();
        let observe = |limit| {
            let mut budget = NativeJoinBudget::new(100, limit);
            assert!(budget.visit(3), "prior visits");
            let visits = budget.visits();
            let failure = {
                let mut cx = ReadContext::over(&mut budget);
                DependencyReferences::new(&supplied)
                    .walk_admitted(
                        Referrer {
                            node: &node,
                            position: 5,
                        },
                        &term,
                        &mut cx,
                    )
                    .expect_err("the package was not selected")
            };
            assert_eq!(
                budget.visits(),
                visits,
                "the semantic refusal adds no visits"
            );
            let storage = budget.storage().clone();
            (failure, budget, storage)
        };
        let (ample, budget, storage) = observe(u64::MAX);
        assert!(
            budget.read_allocation_mark() > 0,
            "the refusal is held live"
        );
        drop(budget);
        assert_eq!(storage.live(), 0);
        let ValidationFailure::Refused(refusal) = &ample else {
            panic!("semantic refusal: {ample:?}");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::MissingSelection)
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(JsonPointer::as_str),
            Some("/semantic_graph/nodes/5/body/package")
        );
        assert_eq!(refusal.locus.as_ref(), Some(&node.node_id));
        let needed = smallest_allowance(|limit| observe(limit).0 == ample);
        let (exact, _, _) = observe(needed);
        assert_eq!(exact, ample);
        let (short, short_budget, short_storage) = observe(needed - 1);
        let (repeat, _, _) = observe(needed - 1);
        assert_eq!(short, repeat);
        assert!(
            workspace_limited(&short),
            "a short payload cannot produce a refusal: {short:?}"
        );
        drop(short_budget);
        assert_eq!(short_storage.live(), 0);
        let walk_blocks = std::mem::size_of::<super::Step>()
            + std::mem::size_of::<(&super::CheckedTerm, usize, bool)>();
        let (scratch_denied, _, _) = observe(u64::try_from(walk_blocks).expect("bounded") - 1);
        assert!(
            workspace_limited(&scratch_denied),
            "a scratch denial is the storage stop: {scratch_denied:?}"
        );
    }

    #[ix_trace_rs::trace("TC-472", "FR-038-AC-511", "FR-038-AC-512")]
    #[test]
    fn reference_visit_denial_keeps_its_first_visit_and_reserves_its_pointer() {
        use super::{Budget, Place, Segment, Step};
        let steps = [
            Step {
                parent: None,
                segment: Segment::Body,
            },
            Step {
                parent: Some(0),
                segment: Segment::Arguments(2),
            },
            Step {
                parent: Some(1),
                segment: Segment::Value,
            },
        ];
        let at = Place {
            steps: &steps,
            step: 2,
            position: 5,
        };
        let observe = |limit| {
            let mut budget = NativeJoinBudget::new(0, limit);
            let failure = {
                let mut cx = ReadContext::over(&mut budget);
                let mut source = Budget::node(&mut cx, 5);
                at.charge(7, &mut source, "expression")
                    .expect_err("the visit limit is exhausted")
            };
            (failure, budget)
        };
        let (ample, budget) = observe(u64::MAX);
        let first = budget.visit_denial().expect("first refused visit");
        assert_eq!(first, NativeJoinVisitDenial { visits: 7 });
        let locus = budget.denial_locus().expect("visit locus");
        assert_eq!(
            (locus.source, locus.form),
            (
                NativeJoinLocusSource::PackageRead(PackageReadStage::Graph, 5),
                "expression"
            )
        );
        let ValidationFailure::Incomplete(incomplete) = &ample else {
            panic!("visit limit: {ample:?}");
        };
        assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
        assert_eq!(
            incomplete.path.as_ref().map(JsonPointer::as_str),
            Some("/semantic_graph/nodes/5/body/arguments/2/value")
        );
        let needed = smallest_allowance(|limit| observe(limit).0 == ample);
        let (exact, exact_budget) = observe(needed);
        assert_eq!(exact, ample);
        assert_eq!(exact_budget.visit_denial(), Some(first));
        let (short, short_budget) = observe(needed - 1);
        let (repeat, _) = observe(needed - 1);
        assert_eq!(short, repeat);
        assert!(
            workspace_limited(&short),
            "a short pointer is the storage stop: {short:?}"
        );
        assert_eq!(short_budget.visit_denial(), Some(first));
        assert_eq!(short_budget.denial_locus(), Some(locus));
    }
}
