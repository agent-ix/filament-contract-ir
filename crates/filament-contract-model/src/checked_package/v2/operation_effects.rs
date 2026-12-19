// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Selected model operation effects carried by the checked package (TC-977).

use super::identity::is_identifier;
use super::model_fields::RetainedModels;
use super::model_members::{
    DeclarationForm, DomainModel, FieldBearingTypeDecl, OperationDecl, Owner, member_name,
};
use super::native_join_budget::PackageReadStage;
use super::source_object::is_source_declared_object_type;
use super::stage_storage::{self, Path, Refusal, Site};
use super::structural::typed_anchor_body;
use super::{
    CheckedFieldScope, CheckedFrameModification, CheckedNodeId, CheckedNodeKind, CheckedNodeOwner,
    CheckedPackageWireV2, CheckedScopedDeletion, CheckedTerm, StateForm, WorkMeter,
};
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::{
    CheckedPackageRefusalCause as Cause, CheckedPackageRefusalCode as Code,
};
use filament_canonical::{Encode, Error, FixedShape, Sink, Writer};
use serde::{Deserialize, Deserializer, Serialize};

/// The four complete grants of one selected model operation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedOperationEffect {
    /// Field and relationship grants in canonical order.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub modifies: Vec<CheckedFrameModification>,
    /// Object types whose instances the operation may create.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub creates: Vec<CheckedNodeId>,
    /// Object types whose instances the operation may delete.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub deletes: Vec<CheckedNodeId>,
    /// Receiver and parameter scoped deletion grants.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub deletes_scoped: Vec<CheckedScopedDeletion>,
}

/// The admitted source of an operation's declared effect; it matches the
/// owner kind of the declaring node.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(rename_all = "snake_case")]
pub enum CheckedOperationEffectOrigin {
    /// The selected document's operation frame of a model-owned declaring node.
    ModelDocumentOperationFrame,
    /// The operation frame of a source-declared object type.
    SourceDeclarationOperationFrame,
}

/// Source member identity and origin supplied with an effect row.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(deny_unknown_fields)]
pub struct CheckedOperationEffectProvenance {
    /// Origin of the declared effect.
    pub origin: CheckedOperationEffectOrigin,
    /// Original identity of the operation member.
    pub member: Box<str>,
}

/// A producer-constructible operation effect row; admission validates its claims.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedOperationEffectRow {
    /// Selected document identity, or the `SourceOwner` identity of a
    /// source-declared declaring type.
    pub document: Box<str>,
    /// Structural ID of the declaring model object, process or state machine,
    /// or of the declaring source-declared object type.
    pub declaring: CheckedNodeId,
    /// Original operation name on that declaring node.
    pub operation: Box<str>,
    /// Complete frame lift, including intentionally empty effects.
    pub effect: CheckedOperationEffect,
    /// Member identity and origin.
    pub provenance: CheckedOperationEffectProvenance,
}

/// A borrowed row from a fully admitted checked package.
#[derive(Clone, Copy, Debug)]
pub struct CheckedOperationEffectRef<'a> {
    row: &'a CheckedOperationEffectRow,
}

impl<'a> CheckedOperationEffectRef<'a> {
    pub(super) fn admitted(row: &'a CheckedOperationEffectRow) -> Self {
        Self { row }
    }

    /// Selected document identity.
    pub fn document(self) -> &'a str {
        &self.row.document
    }

    /// Structural declaring node.
    pub fn declaring(self) -> &'a CheckedNodeId {
        &self.row.declaring
    }

    /// Original operation name.
    pub fn operation(self) -> &'a str {
        &self.row.operation
    }

    /// All four admitted frame grants in their canonical order.
    pub fn effect(self) -> &'a CheckedOperationEffect {
        &self.row.effect
    }

    /// Fixed origin and original member identity.
    pub fn provenance(self) -> &'a CheckedOperationEffectProvenance {
        &self.row.provenance
    }
}

// A defaulted optional envelope field must reject explicit JSON null. Deserializing
// the present value as Vec rather than Option preserves that distinction.
pub(super) fn present_rows<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

impl Encode for CheckedOperationEffect {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        super::encode::elements(writer, "modifies", &self.modifies)?;
        super::encode::elements(writer, "creates", &self.creates)?;
        super::encode::elements(writer, "deletes", &self.deletes)?;
        super::encode::member(writer, "deletes_scoped", &self.deletes_scoped)?;
        writer.end_object()
    }
}

impl Encode for CheckedOperationEffectRow {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        super::encode::member(writer, "document", self.document.as_ref())?;
        super::encode::encoded(writer, "declaring", &self.declaring)?;
        super::encode::member(writer, "operation", self.operation.as_ref())?;
        super::encode::encoded(writer, "effect", &self.effect)?;
        super::encode::member(writer, "provenance", &self.provenance)?;
        writer.end_object()
    }
}

impl super::CheckedPackageV2 {
    /// One validated carrier row keyed by its selected source declaration.
    pub(super) fn selected_operation_effect(
        &self,
        document: &str,
        declaring: &CheckedNodeId,
        operation: &str,
    ) -> Option<&CheckedOperationEffectRow> {
        let rows = self.wire.operation_effects.as_ref()?;
        let index = rows
            .binary_search_by(|row| {
                (
                    row.document.as_ref(),
                    &row.declaring,
                    row.operation.as_ref(),
                )
                    .cmp(&(document, declaring, operation))
            })
            .ok()?;
        rows.get(index)
    }
}

const STAGE_FORM: &str = "operation_effects";

fn rows_at() -> Path<'static> {
    Path::root().key("operation_effects")
}

fn site(row: usize, at: Path<'static>) -> Site<'static> {
    Site::new(PackageReadStage::OperationEffects, row, STAGE_FORM, at)
}

/// A refusal about the value at `at`, in row `row`, its diagnostic charged
/// before it is built.
fn fail(
    meter: &mut WorkMeter,
    row: usize,
    code: Code,
    cause: Option<Cause>,
    at: Path<'static>,
) -> ValidationFailure {
    let refusal = Refusal::new(code, at);
    let refusal = match cause {
        Some(cause) => refusal.because(cause),
        None => refusal,
    };
    stage_storage::refuse(meter, &site(row, at), refusal)
}

fn malformed(meter: &mut WorkMeter, row: usize, at: Path<'static>) -> ValidationFailure {
    fail(meter, row, Code::MalformedWire, None, at)
}

fn refused(
    meter: &mut WorkMeter,
    row: usize,
    code: Code,
    cause: Cause,
    at: Path<'static>,
) -> ValidationFailure {
    fail(meter, row, code, Some(cause), at)
}

fn modification_key(entry: &CheckedFrameModification) -> (&CheckedNodeId, &str, &str) {
    match entry {
        CheckedFrameModification::Relationship { declaration } => (declaration, "", ""),
        CheckedFrameModification::Field {
            declaration,
            name,
            scope,
        } => (
            declaration,
            name,
            match scope {
                CheckedFieldScope::EveryObject => "every-object",
                CheckedFieldScope::Receiver => "receiver",
            },
        ),
    }
}

fn scoped_key(entry: &CheckedScopedDeletion) -> (u8, &str) {
    match entry {
        CheckedScopedDeletion::Receiver => (0, ""),
        CheckedScopedDeletion::Parameter { name } => (1, name),
    }
}

fn first_repeat<K: Ord>(
    meter: &mut WorkMeter,
    row: usize,
    keys: impl ExactSizeIterator<Item = K>,
) -> Result<Option<usize>, ValidationFailure> {
    stage_storage::first_repeat(meter, &site(row, rows_at()), keys)
}

fn check_shape(
    row: &CheckedOperationEffectRow,
    meter: &mut WorkMeter,
    index: usize,
) -> Result<(), ValidationFailure> {
    let at = rows_at().index(index);
    if row.document.is_empty() {
        return Err(malformed(meter, index, at.key("document")));
    }
    if !is_identifier(&row.operation) {
        return Err(malformed(meter, index, at.key("operation")));
    }
    if row.provenance.member.is_empty() {
        return Err(malformed(meter, index, at.key("provenance").key("member")));
    }
    let effect_at = at.key("effect");
    let repeat = first_repeat(
        meter,
        index,
        row.effect.modifies.iter().map(modification_key),
    )?;
    for (position, entry) in row.effect.modifies.iter().enumerate() {
        let list = effect_at.key("modifies");
        stage_storage::work(meter, &site(index, list.index(position)), 1)?;
        if let CheckedFrameModification::Field { name, .. } = entry {
            if !is_identifier(name) {
                return Err(malformed(meter, index, list));
            }
        }
        if repeat == Some(position) {
            return Err(malformed(meter, index, list));
        }
    }
    for (name, entries) in [
        ("creates", &row.effect.creates),
        ("deletes", &row.effect.deletes),
    ] {
        let list = effect_at.key(name);
        let repeat = first_repeat(meter, index, entries.iter())?;
        for position in 0..entries.len() {
            stage_storage::work(meter, &site(index, list.index(position)), 1)?;
            if repeat == Some(position) {
                return Err(malformed(meter, index, list));
            }
        }
    }
    let list = effect_at.key("deletes_scoped");
    let repeat = first_repeat(
        meter,
        index,
        row.effect.deletes_scoped.iter().map(scoped_key),
    )?;
    for (position, entry) in row.effect.deletes_scoped.iter().enumerate() {
        stage_storage::work(meter, &site(index, list.index(position)), 1)?;
        if let CheckedScopedDeletion::Parameter { name } = entry {
            if !is_identifier(name) {
                return Err(malformed(meter, index, list));
            }
        }
        if repeat == Some(position) {
            return Err(malformed(meter, index, list));
        }
    }
    Ok(())
}

pub(super) fn own_operation<'a>(
    declared: &'a FieldBearingTypeDecl,
    name: &str,
) -> Option<&'a OperationDecl> {
    declared
        .operations
        .iter()
        .find(|operation| member_name(&operation.identity) == name)
}

/// Refuses a row at `locus`: the one shape of refusal [`join_member`] raises.
pub(super) type Refuse<'f> =
    dyn FnMut(&mut WorkMeter, Code, Cause, Path<'static>) -> ValidationFailure + 'f;

/// The FR-322 joins every per-operation carrier row makes for its
/// `(document, declaring, operation)` key: the selected document, the admitted
/// declaring node of that document, and an operation member that node itself
/// declares. `at` is the row's position, and each refusal is built by `refuse`
/// so the caller's carrier names its own locus.
pub(super) fn join_member<'m>(
    models: &'m RetainedModels,
    document: &str,
    declaring: &CheckedNodeId,
    operation: &str,
    at: Path<'static>,
    meter: &mut WorkMeter,
    refuse: &mut Refuse<'_>,
) -> Result<(Owner<'m>, &'m OperationDecl), ValidationFailure> {
    let selected = |identity: &str| {
        models
            .selected_models()
            .iter()
            .any(|model| model.identity.as_ref() == identity)
    };
    if !selected(document) {
        return Err(refuse(
            meter,
            Code::MissingDeclaration,
            Cause::MissingSelection,
            at.key("document"),
        ));
    }
    if !selected(&declaring.package) {
        return Err(refuse(
            meter,
            Code::InvalidPackage,
            Cause::InvalidValue,
            at.key("declaring"),
        ));
    }
    let Some(owner) = models.owner_by_key(declaring) else {
        return Err(refuse(
            meter,
            Code::MissingDeclaration,
            Cause::MissingName,
            at.key("declaring"),
        ));
    };
    if !matches!(
        owner.form,
        DeclarationForm::ObjectType | DeclarationForm::Process | DeclarationForm::StateMachine
    ) {
        return Err(refuse(
            meter,
            Code::IllTyped,
            Cause::OperatorIneligible,
            at.key("declaring"),
        ));
    }
    if owner.package.identity.as_ref() != document {
        return Err(refuse(
            meter,
            Code::InvalidPackage,
            Cause::InvalidValue,
            at.key("document"),
        ));
    }
    let Some(declared) = owner.package.object_types.get(owner.node) else {
        return Err(refuse(
            meter,
            Code::IllTyped,
            Cause::OperatorIneligible,
            at.key("declaring"),
        ));
    };
    match own_operation(declared, operation) {
        Some(operation) => Ok((owner, operation)),
        None => Err(refuse(
            meter,
            Code::IllTyped,
            Cause::OperatorIneligible,
            at.key("operation"),
        )),
    }
}

fn validate_effect_entries(
    row: &CheckedOperationEffectRow,
    operation: &OperationDecl,
    models: &RetainedModels,
    selection: usize,
    declaring_form: DeclarationForm,
    meter: &mut WorkMeter,
    index: usize,
) -> Result<(), ValidationFailure> {
    let effect_at = rows_at().index(index).key("effect");
    for (position, entry) in row.effect.modifies.iter().enumerate() {
        let entry_at = effect_at.key("modifies").index(position);
        let (declaration, field) = match entry {
            CheckedFrameModification::Relationship { declaration } => (declaration, None),
            CheckedFrameModification::Field {
                declaration,
                name,
                scope,
            } => {
                if *scope == CheckedFieldScope::Receiver
                    && declaring_form != DeclarationForm::ObjectType
                {
                    return Err(refused(
                        meter,
                        index,
                        Code::InvalidModelBinding,
                        Cause::MalformedDeclaration,
                        entry_at,
                    ));
                }
                (declaration, Some(name.as_ref()))
            }
        };
        let Some(entry_owner) = models.owner_by_key(declaration) else {
            return Err(refused(
                meter,
                index,
                Code::MissingDeclaration,
                Cause::MissingName,
                entry_at.key("declaration"),
            ));
        };
        if entry_owner.selection != selection {
            return Err(refused(
                meter,
                index,
                Code::MissingDeclaration,
                Cause::MissingName,
                entry_at.key("declaration"),
            ));
        }
        match field {
            None if entry_owner.form == DeclarationForm::Relationship => {}
            Some(name)
                if matches!(
                    entry_owner.form,
                    DeclarationForm::ObjectType
                        | DeclarationForm::RecordValueType
                        | DeclarationForm::Process
                        | DeclarationForm::StateMachine
                ) =>
            {
                if !entry_owner
                    .package
                    .fields
                    .exposed_names(entry_owner.node)
                    .is_some_and(|names| {
                        names
                            .binary_search_by(|exposed| exposed.as_ref().cmp(name))
                            .is_ok()
                    })
                {
                    return Err(refused(
                        meter,
                        index,
                        Code::MissingDeclaration,
                        Cause::MissingName,
                        entry_at.key("name"),
                    ));
                }
            }
            _ => {
                return Err(refused(
                    meter,
                    index,
                    Code::InvalidModelBinding,
                    Cause::MalformedDeclaration,
                    entry_at,
                ));
            }
        }
    }
    for (kind, entries) in [
        ("creates", &row.effect.creates),
        ("deletes", &row.effect.deletes),
    ] {
        for (position, entry) in entries.iter().enumerate() {
            let entry_at = effect_at.key(kind).index(position);
            let Some(entry_owner) = models.owner_by_key(entry) else {
                return Err(refused(
                    meter,
                    index,
                    Code::MissingDeclaration,
                    Cause::MissingName,
                    entry_at,
                ));
            };
            if entry_owner.selection != selection
                || !matches!(
                    entry_owner.form,
                    DeclarationForm::ObjectType | DeclarationForm::Process
                )
            {
                return Err(refused(
                    meter,
                    index,
                    Code::InvalidModelBinding,
                    Cause::MalformedDeclaration,
                    entry_at,
                ));
            }
        }
    }
    for (position, entry) in row.effect.deletes_scoped.iter().enumerate() {
        let entry_at = effect_at.key("deletes_scoped").index(position);
        match entry {
            CheckedScopedDeletion::Receiver if declaring_form != DeclarationForm::ObjectType => {
                return Err(refused(
                    meter,
                    index,
                    Code::InvalidModelBinding,
                    Cause::MalformedDeclaration,
                    entry_at,
                ));
            }
            CheckedScopedDeletion::Parameter { name }
                if !operation
                    .parameters
                    .iter()
                    .any(|parameter| parameter.name.as_deref() == Some(name.as_ref())) =>
            {
                return Err(refused(
                    meter,
                    index,
                    Code::MissingDeclaration,
                    Cause::MissingName,
                    entry_at.key("name"),
                ));
            }
            _ => {}
        }
    }
    let ordered_modifies = row
        .effect
        .modifies
        .windows(2)
        .all(|pair| modification_key(&pair[0]) < modification_key(&pair[1]));
    if !ordered_modifies {
        return Err(fail(
            meter,
            index,
            Code::InvalidSemanticGraph,
            None,
            effect_at.key("modifies"),
        ));
    }
    for (kind, entries) in [
        ("creates", &row.effect.creates),
        ("deletes", &row.effect.deletes),
    ] {
        if !entries.windows(2).all(|pair| pair[0] < pair[1]) {
            return Err(fail(
                meter,
                index,
                Code::InvalidSemanticGraph,
                None,
                effect_at.key(kind),
            ));
        }
    }
    if !row
        .effect
        .deletes_scoped
        .windows(2)
        .all(|pair| scoped_key(&pair[0]) < scoped_key(&pair[1]))
    {
        return Err(fail(
            meter,
            index,
            Code::InvalidSemanticGraph,
            None,
            effect_at.key("deletes_scoped"),
        ));
    }
    Ok(())
}

/// A name that is `head`, or `head/tail`, compared as that text without
/// building it.
#[derive(Clone, Copy, Debug)]
struct Joined<'a>(&'a str, Option<&'a str>);

impl Joined<'_> {
    fn bytes(&self) -> impl Iterator<Item = u8> + '_ {
        self.0.bytes().chain(
            self.1
                .into_iter()
                .flat_map(|tail| std::iter::once(b'/').chain(tail.bytes())),
        )
    }
}

impl PartialEq for Joined<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.bytes().eq(other.bytes())
    }
}

impl Eq for Joined<'_> {}

impl PartialOrd for Joined<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Joined<'_> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.bytes().cmp(other.bytes())
    }
}

/// A modification grant as the source frame spells it: a kind, the member's
/// name and a scope.
type Grant<'a> = (&'static str, Joined<'a>, &'static str);

/// Sorts and de-duplicates a table, as a set compares.
fn as_set<T: Ord>(table: &mut Vec<T>) {
    table.sort_unstable();
    table.dedup();
}

fn compare_source_frame(
    row: &CheckedOperationEffectRow,
    operation: &OperationDecl,
    models: &RetainedModels,
    source: &DomainModel,
    meter: &mut WorkMeter,
    index: usize,
) -> Result<(), ValidationFailure> {
    let effect_at = rows_at().index(index).key("effect");
    let at = site(index, effect_at);
    let mismatch = |meter: &mut WorkMeter, member: &'static str| {
        refused(
            meter,
            index,
            Code::InvalidPackage,
            Cause::InvalidValue,
            effect_at.key(member),
        )
    };
    let frame = &operation.frame;
    let mut actual_modifies: stage_storage::ScratchVec<Grant<'_>> =
        stage_storage::scratch_vec(meter, &at, row.effect.modifies.len())?;
    for entry in &row.effect.modifies {
        match entry {
            CheckedFrameModification::Relationship { declaration } => {
                let Some((_, original, _)) = models.selected_declaration(declaration) else {
                    continue;
                };
                actual_modifies.push(("relationship", Joined(original, None), "every-object"));
            }
            CheckedFrameModification::Field {
                declaration,
                name,
                scope,
            } => {
                let Some((_, original, _)) = models.selected_declaration(declaration) else {
                    continue;
                };
                actual_modifies.push((
                    "field",
                    Joined(original, Some(name)),
                    match scope {
                        CheckedFieldScope::EveryObject => "every-object",
                        CheckedFieldScope::Receiver => "receiver",
                    },
                ));
            }
        }
    }
    as_set(&mut actual_modifies);
    let mut expected_modifies: stage_storage::ScratchVec<Grant<'_>> = stage_storage::scratch_vec(
        meter,
        &at,
        frame
            .modifies
            .len()
            .saturating_add(frame.modifies_receiver.len()),
    )?;
    for original in &frame.modifies {
        let original: &str = original.as_ref();
        let kind = if source.relationships.contains_key(original) {
            "relationship"
        } else {
            "field"
        };
        expected_modifies.push((kind, Joined(original, None), "every-object"));
    }
    for original in &frame.modifies_receiver {
        expected_modifies.push(("field", Joined(original.as_ref(), None), "receiver"));
    }
    as_set(&mut expected_modifies);
    if actual_modifies != expected_modifies {
        return Err(mismatch(meter, "modifies"));
    }
    for (kind, entries, expected) in [
        ("creates", &row.effect.creates, &frame.creates),
        ("deletes", &row.effect.deletes, &frame.deletes),
    ] {
        let mut actual: stage_storage::ScratchVec<&str> = stage_storage::scratch_vec(meter, &at, entries.len())?;
        actual.extend(entries.iter().filter_map(|id| {
            models
                .selected_declaration(id)
                .map(|(_, original, _)| original)
        }));
        as_set(&mut actual);
        let mut wanted: stage_storage::ScratchVec<&str> = stage_storage::scratch_vec(meter, &at, expected.len())?;
        wanted.extend(expected.iter().map(|name| -> &str { name.as_ref() }));
        as_set(&mut wanted);
        if actual != wanted {
            return Err(mismatch(meter, kind));
        }
    }
    let mut actual_scoped: stage_storage::ScratchVec<(u8, &str)> =
        stage_storage::scratch_vec(meter, &at, row.effect.deletes_scoped.len())?;
    actual_scoped.extend(row.effect.deletes_scoped.iter().map(scoped_key));
    as_set(&mut actual_scoped);
    let mut expected_scoped: stage_storage::ScratchVec<(u8, &str)> = stage_storage::scratch_vec(
        meter,
        &at,
        frame
            .deletes_parameters
            .len()
            .saturating_add(usize::from(frame.deletes_receiver)),
    )?;
    expected_scoped.extend(
        frame
            .deletes_parameters
            .iter()
            .map(|name| (1, name.as_ref())),
    );
    if frame.deletes_receiver {
        expected_scoped.push((0, ""));
    }
    as_set(&mut expected_scoped);
    if actual_scoped != expected_scoped {
        return Err(mismatch(meter, "deletes_scoped"));
    }
    Ok(())
}

/// The `(document, declaring, operation)` key of a per-operation carrier row.
pub(super) type Key<'a> = (&'a str, &'a CheckedNodeId, &'a str);

pub(super) fn key_of<'a>(
    document: &'a str,
    declaring: &'a CheckedNodeId,
    operation: &'a str,
) -> Key<'a> {
    (document, declaring, operation)
}

/// Every row's key with its position, sorted, on a table charged at `site`.
pub(super) fn sorted_keys<'a>(
    meter: &mut WorkMeter,
    site: &Site<'_>,
    keys: impl ExactSizeIterator<Item = Key<'a>>,
) -> Result<stage_storage::ScratchVec<(Key<'a>, usize)>, ValidationFailure> {
    let mut covered = stage_storage::scratch_vec(meter, site, keys.len())?;
    covered.extend(keys.enumerate().map(|(position, key)| (key, position)));
    covered.sort_unstable();
    Ok(covered)
}

/// The least position of a row whose key an earlier row already holds.
pub(super) fn first_repeated(covered: &[(Key<'_>, usize)]) -> Option<usize> {
    covered
        .windows(2)
        .filter(|pair| pair[0].0 == pair[1].0)
        .map(|pair| pair[1].1)
        .min()
}

/// Whether a selected object type, process or state machine declares an
/// operation member that no key of `covered` names.
pub(super) fn has_uncovered_operation(
    models: &RetainedModels,
    covered: &[(Key<'_>, usize)],
) -> bool {
    for (key, declaration) in models.selected_declarations() {
        if !matches!(
            declaration.form,
            DeclarationForm::ObjectType | DeclarationForm::Process | DeclarationForm::StateMachine
        ) {
            continue;
        }
        let Some(owner) = models.owner_by_key(key) else {
            continue;
        };
        let Some(declared) = owner.package.object_types.get(owner.node) else {
            continue;
        };
        for operation in &declared.operations {
            let probe: Key<'_> = (
                owner.package.identity.as_ref(),
                key,
                member_name(&operation.identity),
            );
            if covered
                .binary_search_by(|(held, _)| held.cmp(&probe))
                .is_err()
            {
                return true;
            }
        }
    }
    false
}

/// The positions of the graph's nodes by structural id, ascending.
type NodePositions<'a> = stage_storage::ScratchVec<(&'a CheckedNodeId, usize)>;

/// The operation anchors that name a source-declared context, as
/// `(context, operation, frame)` ascending.
type SourceAnchors<'a> = stage_storage::ScratchVec<(&'a CheckedNodeId, &'a str, &'a CheckedNodeId)>;

/// What the source-row checks of FR-365 read.
struct SourceJoin<'a, Body> {
    wire: &'a CheckedPackageWireV2<Body>,
    kinds: &'a [CheckedNodeKind],
    terms: &'a [CheckedTerm],
    positions: NodePositions<'a>,
    anchors: SourceAnchors<'a>,
}

impl<'a, Body> SourceJoin<'a, Body> {
    fn build(
        wire: &'a CheckedPackageWireV2<Body>,
        kinds: &'a [CheckedNodeKind],
        terms: &'a [CheckedTerm],
        meter: &mut WorkMeter,
    ) -> Result<Self, ValidationFailure> {
        let nodes = &wire.semantic_graph.nodes;
        let mut positions: NodePositions<'a> =
            stage_storage::scratch_vec(meter, &site(0, rows_at()), nodes.len())?;
        positions.extend(
            nodes
                .iter()
                .enumerate()
                .map(|(position, node)| (&node.node_id, position)),
        );
        positions.sort_unstable();
        let anchor_count = kinds
            .iter()
            .filter(|kind| **kind == CheckedNodeKind::State(StateForm::OperationAnchor))
            .count();
        let mut anchors: SourceAnchors<'a> =
            stage_storage::scratch_vec(meter, &site(0, rows_at()), anchor_count)?;
        for (position, kind) in kinds.iter().enumerate() {
            if *kind != CheckedNodeKind::State(StateForm::OperationAnchor) {
                continue;
            }
            if let Some(body) = terms.get(position).and_then(typed_anchor_body) {
                anchors.push((body.context, body.operation, body.frame));
            }
        }
        anchors.sort_unstable();
        Ok(Self {
            wire,
            kinds,
            terms,
            positions,
            anchors,
        })
    }

    fn position(&self, id: &CheckedNodeId) -> Option<usize> {
        self.positions
            .binary_search_by(|(held, _)| (*held).cmp(id))
            .ok()
            .map(|found| self.positions[found].1)
    }

    /// The declaring node and its position when `id` names a source-declared
    /// object type.
    fn source_type(&self, id: &CheckedNodeId) -> Option<&'a super::CheckedSemanticNodeV2<Body>> {
        let position = self.position(id)?;
        let node = self.wire.semantic_graph.nodes.get(position)?;
        is_source_declared_object_type(node, *self.kinds.get(position)?).then_some(node)
    }

    /// The frames of the anchors that name `operation` on `declaring`.
    fn frames<'s>(
        &'s self,
        declaring: &'s CheckedNodeId,
        operation: &'s str,
    ) -> impl Iterator<Item = &'a CheckedNodeId> + 's {
        let start = self
            .anchors
            .partition_point(|(context, name, _)| (*context, *name) < (declaring, operation));
        self.anchors[start..]
            .iter()
            .take_while(move |(context, name, _)| *context == declaring && *name == operation)
            .map(|(_, _, frame)| *frame)
    }
}

/// FR-365 over one row whose origin is `source_declaration_operation_frame`.
/// Each refusal has the code, cause and locus of the matching model-row check.
// The string comparisons check a row's wire `provenance.member` against `<type>::<operation>`.
#[ix_trace_rs::string_edge]
fn validate_source_row<Body>(
    row: &CheckedOperationEffectRow,
    join: &SourceJoin<'_, Body>,
    meter: &mut WorkMeter,
    index: usize,
) -> Result<(), ValidationFailure> {
    let at = rows_at().index(index);
    let Some(declaring) = join.source_type(&row.declaring) else {
        return Err(match join.position(&row.declaring) {
            Some(_) => refused(
                meter,
                index,
                Code::InvalidPackage,
                Cause::InvalidValue,
                at.key("provenance").key("origin"),
            ),
            None => refused(
                meter,
                index,
                Code::MissingDeclaration,
                Cause::MissingName,
                at.key("declaring"),
            ),
        });
    };
    let Some(CheckedNodeOwner::Source { identity, .. }) = declaring.owner.as_ref() else {
        return Err(refused(
            meter,
            index,
            Code::InvalidPackage,
            Cause::InvalidValue,
            at.key("declaring"),
        ));
    };
    if row.document != *identity {
        return Err(refused(
            meter,
            index,
            Code::InvalidPackage,
            Cause::InvalidValue,
            at.key("document"),
        ));
    }
    let type_name = declaring
        .declaration
        .as_ref()
        .and_then(|declaration| declaration.qualified_name.last());
    let member_matches = type_name.is_some_and(|name| {
        row.provenance
            .member
            .strip_prefix(name.as_ref())
            .and_then(|rest| rest.strip_prefix("::"))
            == Some(row.operation.as_ref())
    });
    if !member_matches {
        return Err(refused(
            meter,
            index,
            Code::InvalidPackage,
            Cause::InvalidValue,
            at.key("provenance").key("member"),
        ));
    }
    let effect_at = at.key("effect");
    for frame in join.frames(&row.declaring, &row.operation) {
        stage_storage::work(meter, &site(index, effect_at), 1)?;
        let Some(CheckedTerm::Frame {
            modifies,
            creates,
            deletes,
            deletes_scoped,
        }) = join
            .position(frame)
            .and_then(|position| join.terms.get(position))
        else {
            continue;
        };
        let effect = &row.effect;
        let member = if effect.modifies != *modifies {
            Some("modifies")
        } else if effect.creates != *creates {
            Some("creates")
        } else if effect.deletes != *deletes {
            Some("deletes")
        } else if effect.deletes_scoped != *deletes_scoped {
            Some("deletes_scoped")
        } else {
            None
        };
        if let Some(member) = member {
            return Err(refused(
                meter,
                index,
                Code::InvalidPackage,
                Cause::InvalidValue,
                effect_at.key(member),
            ));
        }
    }
    Ok(())
}

/// Validate a present carrier against selected declarations and the selected
/// document's parsed operation frames before exposing any borrowed row. A row
/// whose declaring node is a source-declared object type is joined to that
/// node instead (FR-365); a package with no such node and no source-origin
/// row is read exactly as before.
pub(super) fn validate<Body>(
    rows: Option<&[CheckedOperationEffectRow]>,
    wire: &CheckedPackageWireV2<Body>,
    kinds: &[CheckedNodeKind],
    terms: &[CheckedTerm],
    models: &RetainedModels,
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    let Some(rows) = rows else {
        return Ok(());
    };
    if rows.is_empty() {
        return Err(malformed(meter, 0, rows_at()));
    }
    let source_aware = rows.iter().any(|row| {
        row.provenance.origin == CheckedOperationEffectOrigin::SourceDeclarationOperationFrame
    }) || wire
        .semantic_graph
        .nodes
        .iter()
        .zip(kinds)
        .any(|(node, kind)| is_source_declared_object_type(node, *kind));
    let join = if source_aware {
        Some(SourceJoin::build(wire, kinds, terms, meter)?)
    } else {
        None
    };
    // The first row that repeats an earlier row's operation, and the sorted
    // table the final coverage check searches.
    let covered = sorted_keys(
        meter,
        &site(0, rows_at()),
        rows.iter()
            .map(|row| key_of(&row.document, &row.declaring, &row.operation)),
    )?;
    let repeated = first_repeated(&covered);
    let mut previous: Option<Key<'_>> = None;
    for (index, row) in rows.iter().enumerate() {
        let at = rows_at().index(index);
        stage_storage::work(meter, &site(index, at), 1)?;
        check_shape(row, meter, index)?;
        let source_origin =
            row.provenance.origin == CheckedOperationEffectOrigin::SourceDeclarationOperationFrame;
        match &join {
            Some(join) if source_origin => validate_source_row(row, join, meter, index)?,
            Some(join) if join.source_type(&row.declaring).is_some() => {
                return Err(refused(
                    meter,
                    index,
                    Code::InvalidPackage,
                    Cause::InvalidValue,
                    at.key("provenance").key("origin"),
                ));
            }
            _ => validate_model_row(row, models, meter, index)?,
        }
        if repeated == Some(index) {
            return Err(refused(
                meter,
                index,
                Code::InvalidPackage,
                Cause::ConflictingDefinition,
                at,
            ));
        }
        let key = key_of(&row.document, &row.declaring, &row.operation);
        if previous.is_some_and(|earlier| earlier >= key) {
            return Err(refused(
                meter,
                index,
                Code::InvalidPackage,
                Cause::InvalidValue,
                at,
            ));
        }
        previous = Some(key);
    }
    if has_uncovered_operation(models, &covered) {
        return Err(refused(
            meter,
            0,
            Code::InvalidPackage,
            Cause::InvalidValue,
            rows_at(),
        ));
    }
    Ok(())
}

/// The model-row checks of one row: the selected document, declaring node,
/// operation member, provenance, entries and source frame.
fn validate_model_row(
    row: &CheckedOperationEffectRow,
    models: &RetainedModels,
    meter: &mut WorkMeter,
    index: usize,
) -> Result<(), ValidationFailure> {
    let at = rows_at().index(index);
    let (owner, operation) = join_member(
        models,
        &row.document,
        &row.declaring,
        &row.operation,
        at,
        meter,
        &mut |meter, code, cause, locus| refused(meter, index, code, cause, locus),
    )?;
    if row.provenance.member != operation.identity {
        return Err(refused(
            meter,
            index,
            Code::InvalidPackage,
            Cause::InvalidValue,
            at.key("provenance").key("member"),
        ));
    }
    validate_effect_entries(
        row,
        operation,
        models,
        owner.selection,
        owner.form,
        meter,
        index,
    )?;
    compare_source_frame(row, operation, models, owner.package, meter, index)
}
