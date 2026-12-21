// SPDX-License-Identifier: AGPL-3.0-or-later
//! FR-352: atomic package-local validation of every retained identity channel.

use super::super::model_members::DeclarationForm;
use super::super::native_join_storage as storage;
use super::super::{
    BoundedDomainForm, CheckedNodeId, CheckedNodeKind, CheckedNodeOwner, CheckedPackageV2,
    CheckedTerm, CompositeTypeForm, ScalarTypeForm,
};
use super::{
    ExactTypeProjectionError, ExactTypeProjectionErrorCode, SelectedExactIdentities,
    SelectedExactIdentity, SelectedSourceUnitRow, SelectedTupleDeclarationRow,
    ProjectionBudget, charge_native_text_pair, charge_source_union_text, check_native_text,
    exact_collection_kind, selected_declaration_error, selected_declaration_error_budgeted,
    poll_projection_step, witness_error, witness_error_with_budget,
};
use filament_exact::{NodeKey, UnitId};

impl SelectedExactIdentities {
    pub(super) fn check_binding(
        &self,
        package: &CheckedPackageV2,
        budget: &mut ProjectionBudget<'_>,
        at: &CheckedNodeId,
    ) -> Result<(), ExactTypeProjectionError> {
        check_package_binding(self.binding.as_ref(), package, budget, at)
    }

    fn join_locus<'a>(&'a self, package: &'a CheckedPackageV2) -> Option<&'a CheckedNodeId> {
        self.declarations
            .keys()
            .next()
            .or_else(|| self.fields.first().map(|row| &row.record_node))
            .or_else(|| self.admitted_tuples.keys().next())
            .or_else(|| self.admitted_source_units.keys().next())
            .or_else(|| self.source_unions.keys().next())
            .or_else(|| self.source_records.keys().next())
            .or_else(|| self.source_tuples.keys().next())
            .or_else(|| self.source_enums.keys().next())
            .or_else(|| self.source_collections.keys().next())
            .or_else(|| package.node_ids_ascending().next())
    }

    /// Join model-tuple and source-unit producer rows to their admitted facts.
    ///
    /// The slices and receiver are borrowed. Every retained copy holds a storage lease;
    /// a failed operation returns no extension. Opaque identities remain claims
    /// of the selecting producer, not identities authenticated by this API.
    fn with_admitted_type_rows_core(
        &self,
        package: &CheckedPackageV2,
        tuple_rows: &[SelectedTupleDeclarationRow],
        source_unit_rows: &[SelectedSourceUnitRow],
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<Self, ExactTypeProjectionError> {
        let Some(at) = tuple_rows
            .first()
            .map(|row| &row.structural_node)
            .or_else(|| source_unit_rows.first().map(|row| &row.structural_node))
            .or_else(|| self.join_locus(package))
        else {
            return self.empty_source_join(package, budget);
        };
        budget.begin();
        (|| {
            self.check_binding(package, budget, at)?;
            let mut selected = self.clone();
            if selected.binding.is_none() {
                selected.binding = package.admission_binding.clone();
            }
            for (index, row) in tuple_rows.iter().enumerate() {
                validate_admitted_tuple(package, row, budget)?;
                let id = &row.structural_node;
                for prior in &tuple_rows[..index] {
                    poll_projection_step(budget, id, id, "admitted_tuple_input_uniqueness", 1)?;
                    if prior.structural_node == row.structural_node {
                        return Err(witness_error_with_budget(
                            id,
                            ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                            budget,
                        ));
                    }
                }
                if let Some(prior) = selected.admitted_tuples.get(id) {
                    poll_projection_step(budget, id, id, "admitted_tuple_existing", 1)?;
                    check_native_text(budget, &row.selected_document)?;
                    check_native_text(budget, &row.original_identity)?;
                    if prior == row {
                        selected.check_handle(&row.node_key, id, Some(id), budget)?;
                        continue;
                    }
                    return Err(witness_error_with_budget(
                        id,
                        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                        budget,
                    ));
                }
                selected.check_handle(&row.node_key, id, None, budget)?;
                let mut edited = selected
                    .admitted_tuples
                    .edit_bounded(budget.bounds(), budget.storage())
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                let (row, lease) = storage::RowCopy::new(budget.storage())
                    .and_then(|copy| copy.tuple(row))
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                edited
                    .insert_leased_bounded(row, lease, budget.bounds(), budget.storage())
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                selected.admitted_tuples = edited
                    .publish_bounded(budget.bounds(), budget.storage())
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            }
            for (index, row) in source_unit_rows.iter().enumerate() {
                validate_admitted_source_unit(package, row, budget)?;
                let id = &row.structural_node;
                let UnitId::Declared(key) = &row.unit_id else {
                    return Err(witness_error_with_budget(
                        id,
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                        budget,
                    ));
                };
                for prior in &source_unit_rows[..index] {
                    poll_projection_step(budget, id, id, "admitted_unit_input_uniqueness", 1)?;
                    if prior.structural_node == row.structural_node {
                        return Err(witness_error_with_budget(
                            id,
                            ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                            budget,
                        ));
                    }
                }
                if let Some(prior) = selected.admitted_source_units.get(id) {
                    poll_projection_step(budget, id, id, "admitted_unit_existing", 1)?;
                    check_native_text(budget, &row.source_authority)?;
                    check_native_text(budget, &row.source_identity)?;
                    for part in &row.qualified_declaration {
                        poll_projection_step(budget, id, id, "admitted_unit_existing", 1)?;
                        check_native_text(budget, part)?;
                    }
                    if prior == row {
                        selected.check_handle(key, id, Some(id), budget)?;
                        continue;
                    }
                    return Err(witness_error_with_budget(
                        id,
                        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                        budget,
                    ));
                }
                selected.check_handle(key, id, None, budget)?;
                let mut edited = selected
                    .admitted_source_units
                    .edit_bounded(budget.bounds(), budget.storage())
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                let (row, lease) = storage::RowCopy::new(budget.storage())
                    .and_then(|copy| copy.unit(row))
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                edited
                    .insert_leased_bounded(row, lease, budget.bounds(), budget.storage())
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                selected.admitted_source_units = edited
                    .publish_bounded(budget.bounds(), budget.storage())
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            }
            Ok(selected)
        })()
    }

    /// Join model-tuple and source-unit producer rows under the caller's shared budget.
    pub fn with_admitted_type_rows(
        &self,
        package: &CheckedPackageV2,
        tuple_rows: &[SelectedTupleDeclarationRow],
        source_unit_rows: &[SelectedSourceUnitRow],
        budget: &mut super::super::NativeJoinBudget,
    ) -> Result<Self, ExactTypeProjectionError> {
        let mut projection = ProjectionBudget::over_native(budget);
        self.with_admitted_type_rows_core(package, tuple_rows, source_unit_rows, &mut projection)
    }

    /// Join model-tuple and source-unit rows under caller value and storage bounds.
    pub fn with_admitted_type_rows_bounded(
        &self,
        package: &CheckedPackageV2,
        tuple_rows: &[SelectedTupleDeclarationRow],
        source_unit_rows: &[SelectedSourceUnitRow],
        bounds: &filament_exact::Bounds,
        storage: &filament_exact::StorageBudget,
    ) -> Result<Self, super::ExactTypeProjectionBoundedError> {
        let mut budget = super::bounded_projection_budget(bounds, storage);
        self.with_admitted_type_rows_core(package, tuple_rows, source_unit_rows, &mut budget)
            .map_err(super::bounded_projection_error)
    }

    /// Validate every retained row and the package-derived completeness domain.
    ///
    /// Checks binding, supplied contents and then completeness, in that order.
    /// Success preserves the full witness; a refusal never mutates the input.
    /// The same caller-owned budget covers all native validation and copies.
    fn validate_and_rebind_core(
        &self,
        package: &CheckedPackageV2,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<Self, ExactTypeProjectionError> {
        let Some(at) = self.join_locus(package) else {
            return self.empty_source_join(package, budget);
        };
        budget.begin();
        (|| {
            self.check_binding(package, budget, at)?;
            self.validate_contents(package, budget, at)?;
            self.validate_completeness(package, budget)?;
            let mut rebound = self.clone();
            if rebound.binding.is_none() {
                rebound.binding = package.admission_binding.clone();
            }
            Ok(rebound)
        })()
    }

    /// Validate every retained row and the package-derived completeness domain under kernel bounds.
    ///
    /// A validation refusal and a kernel stop remain distinct outcomes. The
    /// input witness is unchanged on either outcome.
    pub fn validate_and_rebind_bounded(
        &self,
        package: &CheckedPackageV2,
        bounds: &filament_exact::Bounds,
        storage: &filament_exact::StorageBudget,
    ) -> Result<Self, super::ExactTypeProjectionBoundedError> {
        let mut budget = super::bounded_projection_budget(bounds, storage);
        self.validate_and_rebind_core(package, &mut budget)
            .map_err(super::bounded_projection_error)
    }

    pub(super) fn check_handle(
        &self,
        key: &NodeKey,
        at: &CheckedNodeId,
        own: Option<&CheckedNodeId>,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<(), ExactTypeProjectionError> {
        let mut compare = |node: &CheckedNodeId, candidate: &NodeKey| {
            poll_projection_step(budget, at, node, "identity_handle_owner", 1)?;
            if own != Some(node) && candidate == key {
                Err(witness_error_with_budget(
                    at,
                    ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                    budget,
                ))
            } else {
                Ok(())
            }
        };
        for row in self.declarations.values() {
            match &row.exact_identity {
                SelectedExactIdentity::Record(candidate)
                | SelectedExactIdentity::Union(candidate)
                | SelectedExactIdentity::DeclaredUnit(UnitId::Declared(candidate)) => {
                    compare(&row.structural_node, candidate)?
                }
                SelectedExactIdentity::Object(_)
                | SelectedExactIdentity::DeclaredUnit(UnitId::Compound(_)) => {}
            }
        }
        for row in self.admitted_tuples.values() {
            compare(&row.structural_node, &row.node_key)?;
        }
        for row in self.admitted_source_units.values() {
            if let UnitId::Declared(candidate) = &row.unit_id {
                compare(&row.structural_node, candidate)?;
            }
        }
        for row in self.source_unions.values() {
            compare(&row.structural_node, &row.type_handle)?;
        }
        for row in self.source_records.values() {
            compare(&row.structural_node, &row.record_key)?;
        }
        for row in self.source_tuples.values() {
            compare(&row.structural_node, &row.type_handle)?;
        }
        for row in self.source_enums.values() {
            compare(&row.declaration.structural_node, &row.declaration.node_key)?;
        }
        for row in self.model_unions.values() {
            compare(&row.structural_node, &row.type_handle)?;
            compare(&row.structural_node, &row.settled_key)?;
        }
        for row in self.model_enum_shapes.values() {
            compare(&row.structural_node, &row.node_key)?;
            for case in &row.cases {
                compare(&case.structural_node, &case.member_key)?;
            }
        }
        Ok(())
    }

    /// Check only owned declaration handles, not valid member/type references.
    pub(super) fn check_admitted_handle(
        &self,
        key: &NodeKey,
        at: &CheckedNodeId,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<(), ExactTypeProjectionError> {
        for (id, row) in self.model_unions.iter() {
            poll_projection_step(budget, at, id, "source_admitted_handle_owner", 1)?;
            if &row.type_handle == key || &row.settled_key == key {
                return Err(binding_error(
                    at,
                    ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                    budget,
                ));
            }
        }
        for row in self.model_enum_shapes.values() {
            poll_projection_step(
                budget,
                at,
                &row.structural_node,
                "source_model_enum_handle_owner",
                1,
            )?;
            if &row.node_key == key {
                return Err(binding_error(
                    at,
                    ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                    budget,
                ));
            }
            for case in &row.cases {
                poll_projection_step(
                    budget,
                    at,
                    &case.structural_node,
                    "source_model_enum_handle_owner",
                    1,
                )?;
                if &case.member_key == key {
                    return Err(binding_error(
                        at,
                        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                        budget,
                    ));
                }
            }
        }
        for (id, row) in self.admitted_tuples.iter() {
            poll_projection_step(budget, at, id, "source_admitted_handle_owner", 1)?;
            if &row.node_key == key {
                return Err(binding_error(
                    at,
                    ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                    budget,
                ));
            }
        }
        for (id, row) in self.admitted_source_units.iter() {
            poll_projection_step(budget, at, id, "source_admitted_handle_owner", 1)?;
            let UnitId::Declared(candidate) = &row.unit_id else {
                return Err(binding_error(
                    id,
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    budget,
                ));
            };
            if candidate == key {
                return Err(binding_error(
                    at,
                    ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                    budget,
                ));
            }
        }
        Ok(())
    }

    fn validate_contents(
        &self,
        package: &CheckedPackageV2,
        budget: &mut ProjectionBudget<'_>,
        _at: &CheckedNodeId,
    ) -> Result<(), ExactTypeProjectionError> {
        // Existing acquisition paths own the complete native row checks. Only
        // temporary, fully precharged copies are passed to these paths; no
        // reconstructed subset is ever returned as a complete witness.
        let mut declarations = storage::LeasedVec::with_capacity(budget.storage(), 0)
            .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
        for (id, row) in self.declarations.iter() {
            check_row_key(id, &row.structural_node, budget)?;
            poll_projection_step(
                budget,
                &row.structural_node,
                &row.structural_node,
                "recheck_declaration",
                1,
            )?;
            if let SelectedExactIdentity::Object(id) = &row.exact_identity {
                storage::preflight_effective(id, budget, &row.structural_node)?;
            }
            let (row, lease) = storage::copy_declaration_row(row, budget.storage())
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            declarations
                .push((row, Some(lease)))
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
        }
        let mut fields = storage::LeasedVec::with_capacity(budget.storage(), 0)
            .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
        for row in self.fields.iter() {
            poll_projection_step(
                budget,
                &row.record_node,
                &row.record_node,
                "recheck_field",
                1,
            )?;
            let (row, lease) = storage::copy_field_row(row, budget.storage())
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            fields
                .push((row, Some(lease)))
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
        }
        {
            let (declarations, _declaration_storage) = declarations.into_parts();
            let (fields, _field_storage) = fields.into_parts();
            Self::admit_stage_rows(package, declarations, fields, budget)?;
        }
        for row in self.declarations.values() {
            match &row.exact_identity {
                SelectedExactIdentity::Record(key)
                | SelectedExactIdentity::Union(key)
                | SelectedExactIdentity::DeclaredUnit(UnitId::Declared(key)) => self.check_handle(
                    key,
                    &row.structural_node,
                    Some(&row.structural_node),
                    budget,
                )?,
                SelectedExactIdentity::Object(_)
                | SelectedExactIdentity::DeclaredUnit(UnitId::Compound(_)) => {}
            }
        }
        for (id, row) in self.admitted_tuples.iter() {
            check_row_key(id, &row.structural_node, budget)?;
            validate_admitted_tuple(package, row, budget)?;
            self.check_handle(
                &row.node_key,
                &row.structural_node,
                Some(&row.structural_node),
                budget,
            )?;
        }
        for (id, row) in self.admitted_source_units.iter() {
            check_row_key(id, &row.structural_node, budget)?;
            validate_admitted_source_unit(package, row, budget)?;
            let UnitId::Declared(key) = &row.unit_id else {
                unreachable!("validated declared unit")
            };
            self.check_handle(
                key,
                &row.structural_node,
                Some(&row.structural_node),
                budget,
            )?;
        }
        if !self.source_unions.is_empty() {
            let mut scratch = self.clone();
            scratch.source_unions = Default::default();
            for (id, row) in self.source_unions.iter() {
                check_row_key(id, &row.structural_node, budget)?;
                charge_source_union_text(package, row, budget)?;
                for member in &row.members {
                    for value in member.payload.iter() {
                        storage::preflight_value_type(value, budget, &row.structural_node)?;
                    }
                }
                self.check_handle(
                    &row.type_handle,
                    &row.structural_node,
                    Some(&row.structural_node),
                    budget,
                )?;
            }
            scratch.with_source_union_claims(package, self.source_unions.claims(), budget)?;
        }
        if !self.source_records.is_empty() {
            let mut scratch = self.clone();
            scratch.source_records = Default::default();
            for (id, row) in self.source_records.iter() {
                check_row_key(id, &row.structural_node, budget)?;
                for member in &row.members {
                    if let Some(value_type) = &member.value_type {
                        storage::preflight_value_type(value_type, budget, &row.structural_node)?;
                    }
                }
                self.check_handle(
                    &row.record_key,
                    &row.structural_node,
                    Some(&row.structural_node),
                    budget,
                )?;
            }
            scratch.with_source_record_claims(package, self.source_records.claims(), budget)?;
        }
        if !self.source_tuples.is_empty() {
            let mut scratch = self.clone();
            scratch.source_tuples = Default::default();
            for (id, row) in self.source_tuples.iter() {
                check_row_key(id, &row.structural_node, budget)?;
                for position in &row.positions {
                    if let Some(value_type) = &position.value_type {
                        storage::preflight_value_type(value_type, budget, &row.structural_node)?;
                    }
                }
                self.check_handle(
                    &row.type_handle,
                    &row.structural_node,
                    Some(&row.structural_node),
                    budget,
                )?;
            }
            scratch.with_source_tuple_claims(package, self.source_tuples.claims(), budget)?;
        }
        if !self.source_enums.is_empty() {
            let mut scratch = self.clone();
            scratch.source_enums = Default::default();
            for (id, row) in self.source_enums.iter() {
                check_row_key(id, &row.declaration.structural_node, budget)?;
                for variant in row.declaration.shape.variants() {
                    poll_projection_step(
                        budget,
                        &row.declaration.structural_node,
                        &row.declaration.structural_node,
                        "enum_validation_shape",
                        2,
                    )?;
                    check_native_text(budget, variant.case())?;
                }
                self.check_handle(
                    &row.declaration.node_key,
                    &row.declaration.structural_node,
                    Some(&row.declaration.structural_node),
                    budget,
                )?;
            }
            scratch.with_source_enum_claims(package, self.source_enums.claims(), budget)?;
        }
        // Model-union rows: every retained row is re-validated against the
        // package and these identities (node, owner document, census, case
        // checks, payload correspondence) through the same validator the join
        // uses, so no row survives validation that the join would refuse.
        for (index, (id, row)) in self.model_unions.iter().enumerate() {
            check_row_key(id, &row.structural_node, budget)?;
            poll_projection_step(budget, id, id, "recheck_model_union", 1)?;
            self.validate_union_row(package, index, row, |_| Ok(()), budget)?;
        }
        if !self.source_collections.is_empty() {
            let mut scratch = self.clone();
            scratch.source_collections = Default::default();
            for (id, row) in self.source_collections.iter() {
                check_row_key(id, &row.structural_node, budget)?;
                storage::preflight_value_type(&row.value_type, budget, &row.structural_node)?;
            }
            scratch.with_indexed_source_collection_claims(
                package,
                self.source_collections.claims().enumerate(),
                budget,
            )?;
        }
        Ok(())
    }

    fn validate_completeness(
        &self,
        package: &CheckedPackageV2,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<(), ExactTypeProjectionError> {
        // Required rows are derived below from admitted tables, never from the
        // number of rows retained by this witness.
        self.complete_selected_documents(package, budget)?;
        // Declarations, including model-owned units, share one ascending
        // structural order before any effective-field obligation.
        for id in package.node_ids_ascending() {
            poll_projection_step(budget, id, id, "complete_declaration_candidate", 1)?;
            if package
                .models
                .selected_declaration(id)
                .is_some_and(|(_, _, form)| {
                    matches!(
                        form,
                        DeclarationForm::RecordValueType | DeclarationForm::ObjectType
                    )
                })
            {
                require(
                    self.declarations.contains_key(id),
                    id,
                    "selected_declaration",
                    budget,
                )?;
            } else if package.node_kind(id)
                == Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Unit))
                && matches!(
                    package.node(id).and_then(|node| node.owner.as_ref()),
                    Some(CheckedNodeOwner::Model { .. })
                )
            {
                require(
                    self.declarations.contains_key(id),
                    id,
                    "selected_model_unit",
                    budget,
                )?;
            }
        }
        for (id, declaration) in package.models.selected_declarations() {
            poll_projection_step(budget, id, id, "complete_record_candidate", 1)?;
            if declaration.form != DeclarationForm::RecordValueType {
                continue;
            }
            poll_projection_step(budget, id, id, "complete_record_fields", 1)?;
            let (ambiguous, fields) =
                package.models.selected_record_fields(id).ok_or_else(|| {
                    witness_error(
                        id,
                        ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                        budget,
                    )
                })?;
            if ambiguous.is_some() {
                return Err(witness_error(
                    id,
                    ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                    budget,
                ));
            }
            for field in fields {
                poll_projection_step(budget, id, id, "complete_effective_field", 1)?;
                let mut found = false;
                for row in self.fields.iter() {
                    charge_native_text_pair(
                        budget,
                        id,
                        "complete_field_identity",
                        &row.field_original_identity,
                        field.identity,
                    )?;
                    found |= &row.record_node == id
                        && row.field_original_identity.as_ref() == field.identity;
                }
                require(found, id, "selected_effective_field", budget)?;
            }
        }
        for (id, declaration) in package.models.selected_declarations() {
            poll_projection_step(budget, id, id, "complete_tuple_candidate", 1)?;
            if declaration.form == DeclarationForm::TupleValueType {
                poll_projection_step(budget, id, id, "complete_admitted_tuple", 1)?;
                require(
                    self.admitted_tuples.contains_key(id),
                    id,
                    "selected_model_tuple",
                    budget,
                )?;
            }
        }
        // Every union-family node of the selected documents has its row.
        for (id, declaration) in package.models.selected_declarations() {
            poll_projection_step(budget, id, id, "complete_union_candidate", 1)?;
            if declaration.form == DeclarationForm::VariantType
                && package.models.variant_family(id) == Some("union")
            {
                poll_projection_step(budget, id, id, "complete_model_union", 1)?;
                require(
                    self.model_unions.contains_key(id),
                    id,
                    "selected_model_union",
                    budget,
                )?;
            }
        }
        for id in package.node_ids_ascending() {
            poll_projection_step(budget, id, id, "complete_unit_candidate", 1)?;
            if package.node_kind(id) == Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Unit)) {
                poll_projection_step(budget, id, id, "complete_declared_unit", 1)?;
                match package.node(id).and_then(|node| node.owner.as_ref()) {
                    Some(CheckedNodeOwner::Source { .. }) => require(
                        self.admitted_source_units.contains_key(id),
                        id,
                        "selected_source_unit",
                        budget,
                    )?,
                    Some(CheckedNodeOwner::Model { .. }) => require(
                        self.declarations.contains_key(id),
                        id,
                        "selected_model_unit",
                        budget,
                    )?,
                    Some(CheckedNodeOwner::ModelRoot { .. }) | None => {
                        return Err(witness_error(
                            id,
                            ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                            budget,
                        ));
                    }
                }
            }
        }
        for family in 0..5 {
            for id in package.node_ids_ascending() {
                poll_projection_step(budget, id, id, "complete_source_type", 1)?;
                let node = package
                    .node(id)
                    .ok_or_else(|| selected_declaration_error(package, id, budget))?;
                let source = matches!(node.owner, Some(CheckedNodeOwner::Source { .. }));
                let kind = package.node_kind(id);
                let (required, found, form) = match family {
                    0 => (
                        source
                            && kind
                                == Some(CheckedNodeKind::CompositeType(CompositeTypeForm::Union)),
                        self.source_unions.contains_key(id),
                        "selected_source_union",
                    ),
                    1 => (
                        source
                            && kind
                                == Some(CheckedNodeKind::CompositeType(CompositeTypeForm::Record)),
                        self.source_records.contains_key(id),
                        "selected_source_record",
                    ),
                    2 => (
                        source
                            && kind
                                == Some(CheckedNodeKind::CompositeType(CompositeTypeForm::Tuple)),
                        self.source_tuples.contains_key(id),
                        "selected_source_tuple",
                    ),
                    3 => (
                        source && kind == Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Enum)),
                        self.source_enums.contains_key(id),
                        "selected_source_enum",
                    ),
                    _ => (
                        is_collection(package, id),
                        self.source_collections.contains_key(id),
                        "selected_collection",
                    ),
                };
                if required && !(family == 4 && helper_collection_base(package, id, budget)?) {
                    require(found, id, form, budget)?;
                }
            }
        }
        Ok(())
    }

    fn complete_selected_documents(
        &self,
        package: &CheckedPackageV2,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<(), ExactTypeProjectionError> {
        for (selection, model) in package.models.selected_models().iter().enumerate() {
            let at = package
                .node_ids_ascending()
                .next()
                .expect("admitted graph is nonempty");
            poll_projection_step(budget, at, at, "complete_selected_model_candidate", 1)?;
            let root = package
                .resolved_graph()
                .nodes
                .get(model.root)
                .map(|node| &node.node_id)
                .ok_or_else(|| {
                    witness_error(
                        package
                            .node_ids_ascending()
                            .next()
                            .expect("admitted graph is nonempty"),
                        ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                        budget,
                    )
                })?;
            if let Some(original) = model
                .processes
                .iter()
                .chain(model.state_machines.iter())
                .chain(model.persistence_interfaces.iter())
                .chain(model.event_types.keys())
                .next()
            {
                poll_projection_step(budget, root, root, "complete_unsupported_identity_type", 1)?;
                let at = selected_original_locus(package, selection, root, original, budget)?
                    .unwrap_or(root);
                return Err(witness_error(
                    at,
                    ExactTypeProjectionErrorCode::UnsupportedExactType,
                    budget,
                ));
            }
            for original in model
                .record_types
                .keys()
                .chain(model.object_types.keys())
                .chain(model.tuple_types.keys())
                .chain(model.units.keys())
            {
                poll_projection_step(budget, root, root, "complete_selected_document", 1)?;
                let emitted_node =
                    selected_original_locus(package, selection, root, original, budget)?;
                let mut emitted = emitted_node.is_some();
                if model
                    .object_types
                    .get(original)
                    .is_some_and(|declaration| declaration.interface)
                {
                    return Err(witness_error(
                        emitted_node.unwrap_or(root),
                        ExactTypeProjectionErrorCode::UnsupportedExactType,
                        budget,
                    ));
                }
                if model.units.contains_key(original) {
                    for id in package.node_ids_ascending() {
                        poll_projection_step(budget, root, id, "complete_selected_unit", 1)?;
                        if let Some(CheckedNodeOwner::Model { identity, node }) =
                            package.node(id).and_then(|node| node.owner.as_ref())
                        {
                            charge_native_text_pair(
                                budget,
                                id,
                                "complete_model_unit_owner",
                                identity,
                                &model.identity,
                            )?;
                            charge_native_text_pair(
                                budget,
                                id,
                                "complete_model_unit_original",
                                node,
                                original,
                            )?;
                            emitted |= identity == &model.identity
                                && node == original
                                && package.node_kind(id)
                                    == Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Unit));
                        }
                    }
                }
                if !emitted {
                    return Err(witness_error(
                        root,
                        ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                        budget,
                    ));
                }
            }
            // A union-family variant is complete when its model-union row is
            // (`selected_model_union`, below); any other selected variant has no
            // complete-witness acquisition.
            for original in model.variant_types.keys() {
                poll_projection_step(budget, root, root, "complete_selected_variant", 1)?;
                let located = selected_original_locus(package, selection, root, original, budget)?;
                if located.is_some_and(|node| package.models.variant_family(node) == Some("union"))
                {
                    continue;
                }
                return Err(witness_error(
                    located.unwrap_or(root),
                    ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                    budget,
                ));
            }
        }
        Ok(())
    }
}

fn require(
    found: bool,
    at: &CheckedNodeId,
    form: &'static str,
    budget: &mut ProjectionBudget<'_>,
) -> Result<(), ExactTypeProjectionError> {
    if found {
        return Ok(());
    }
    Err(super::exact_diagnostic(
        budget,
        ExactTypeProjectionErrorCode::IncompleteIdentityWitness,
        at,
        Some(at),
        super::ExactDiagnosticForm::Literal(form),
    ))
}

fn validate_admitted_tuple(
    package: &CheckedPackageV2,
    row: &SelectedTupleDeclarationRow,
    budget: &mut ProjectionBudget<'_>,
) -> Result<(), ExactTypeProjectionError> {
    let id = &row.structural_node;
    poll_projection_step(budget, id, id, "admitted_tuple_row", 1)?;
    let Some((document, original, form)) = package.models.selected_declaration(id) else {
        return Err(if package.node(id).is_some() {
            witness_error_with_budget(
                id,
                ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                budget,
            )
        } else {
            selected_declaration_error_budgeted(package, id, id, budget)
        });
    };
    charge_native_text_pair(
        budget,
        id,
        "admitted_tuple_document",
        document,
        &row.selected_document,
    )?;
    charge_native_text_pair(
        budget,
        id,
        "admitted_tuple_original",
        original,
        &row.original_identity,
    )?;
    if form != DeclarationForm::TupleValueType
        || document != row.selected_document.as_ref()
        || original != row.original_identity.as_ref()
    {
        return Err(witness_error_with_budget(
            id,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
            budget,
        ));
    }
    Ok(())
}

fn validate_admitted_source_unit(
    package: &CheckedPackageV2,
    row: &SelectedSourceUnitRow,
    budget: &mut ProjectionBudget<'_>,
) -> Result<(), ExactTypeProjectionError> {
    let id = &row.structural_node;
    poll_projection_step(budget, id, id, "admitted_source_unit_row", 1)?;
    let Some(node) = package.node(id) else {
        return Err(selected_declaration_error_budgeted(package, id, id, budget));
    };
    let mut selected_source = false;
    for source in &package.lock().sources {
        poll_projection_step(budget, id, id, "admitted_source_unit_source", 1)?;
        charge_native_text_pair(
            budget,
            id,
            "admitted_source_unit_source",
            &source.authority,
            &row.source_authority,
        )?;
        charge_native_text_pair(
            budget,
            id,
            "admitted_source_unit_source",
            &source.identity,
            &row.source_identity,
        )?;
        selected_source |=
            source.authority == row.source_authority && source.identity == row.source_identity;
    }
    let mut matching_declaration = false;
    if let Some(declaration) = &node.declaration {
        if declaration.qualified_name.len() == row.qualified_declaration.len() {
            matching_declaration = true;
            for (expected, supplied) in declaration
                .qualified_name
                .iter()
                .zip(&row.qualified_declaration)
            {
                charge_native_text_pair(
                    budget,
                    id,
                    "admitted_source_unit_declaration",
                    expected,
                    supplied,
                )?;
                matching_declaration &= expected == supplied;
            }
        }
    }
    let matching_owner = if let Some(CheckedNodeOwner::Source {
        authority,
        identity,
    }) = &node.owner
    {
        charge_native_text_pair(
            budget,
            id,
            "admitted_source_unit_owner",
            authority,
            &row.source_authority,
        )?;
        charge_native_text_pair(
            budget,
            id,
            "admitted_source_unit_owner",
            identity,
            &row.source_identity,
        )?;
        authority == &row.source_authority && identity == &row.source_identity
    } else {
        false
    };
    if package.node_kind(id) != Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Unit))
        || !selected_source
        || !matching_owner
        || !matching_declaration
        || !matches!(row.unit_id, UnitId::Declared(_))
    {
        return Err(witness_error_with_budget(
            id,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
            budget,
        ));
    }
    Ok(())
}

fn is_collection(package: &CheckedPackageV2, id: &CheckedNodeId) -> bool {
    match package.node_kind(id) {
        Some(CheckedNodeKind::CompositeType(form)) => exact_collection_kind(form).is_some(),
        Some(CheckedNodeKind::BoundedDomain(BoundedDomainForm::CollectionBounds)) => true,
        _ => false,
    }
}

fn helper_collection_base(
    package: &CheckedPackageV2,
    id: &CheckedNodeId,
    budget: &mut ProjectionBudget<'_>,
) -> Result<bool, ExactTypeProjectionError> {
    let mut helper = false;
    for other in package.node_ids_ascending() {
        poll_projection_step(budget, id, other, "collection_base_wrapper", 1)?;
        helper |= package.node_kind(other)
            == Some(CheckedNodeKind::BoundedDomain(
                BoundedDomainForm::CollectionBounds,
            ))
            && package
                .node(other)
                .is_some_and(|node| &node.semantic_type == id);
    }
    if !helper {
        return Ok(false);
    }
    for other in package.node_ids_ascending() {
        poll_projection_step(budget, id, other, "collection_base_use", 1)?;
        let node = package
            .node(other)
            .ok_or_else(|| selected_declaration_error(package, other, budget))?;
        if other == id {
            continue;
        }
        let bounded = package.node_kind(other)
            == Some(CheckedNodeKind::BoundedDomain(
                BoundedDomainForm::CollectionBounds,
            ));
        if &node.semantic_type == id {
            if bounded {
                helper = true;
            } else {
                return Ok(false);
            }
        }
        if let Some(term) = package.term(other) {
            if term_uses_type(term, id, budget, other)? {
                return Ok(false);
            }
        }
    }
    Ok(helper)
}

fn term_uses_type(
    term: &CheckedTerm,
    target: &CheckedNodeId,
    budget: &mut ProjectionBudget<'_>,
    at: &CheckedNodeId,
) -> Result<bool, ExactTypeProjectionError> {
    let mut pending = storage::LeasedVec::with_capacity(budget.storage(), 1)
        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
    pending
        .push(term)
        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
    while let Some(term) = pending.pop() {
        poll_projection_step(budget, at, at, "collection_type_use", 1)?;
        match term {
            CheckedTerm::Reference { target: id } => {
                if id == target {
                    return Ok(true);
                }
            }
            CheckedTerm::Literal { type_id, .. } => {
                if type_id == target {
                    return Ok(true);
                }
            }
            CheckedTerm::Binding { value, .. } => {
                pending
                    .push(value)
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            }
            CheckedTerm::Aggregate { members, .. }
            | CheckedTerm::Application {
                arguments: members, ..
            } => {
                if let CheckedTerm::Application {
                    result_type,
                    operation,
                    ..
                } = term
                {
                    if result_type == target {
                        return Ok(true);
                    }
                    poll_projection_step(budget, at, at, "collection_operation_type_use", 1)?;
                    let declaration = operation.member_declaration().map_err(|_| {
                        witness_error(
                            at,
                            ExactTypeProjectionErrorCode::UnsupportedExactType,
                            budget,
                        )
                    })?;
                    if declaration == Some(target) {
                        return Ok(true);
                    }
                }
                for member in members.iter().rev() {
                    poll_projection_step(budget, at, at, "collection_use_child", 1)?;

                    pending
                        .push(member)
                        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                }
            }
            CheckedTerm::OperationAnchorBody(body) => {
                for member in body.members.iter().rev() {
                    poll_projection_step(budget, at, at, "collection_use_child", 1)?;

                    pending
                        .push(member)
                        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                }
            }
            CheckedTerm::ExtensionForm { clauses, .. } => {
                for clause in clauses.iter().rev() {
                    poll_projection_step(budget, at, at, "collection_use_child", 1)?;

                    pending
                        .push(clause)
                        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                }
            }
            CheckedTerm::DependencyReference { .. }
            | CheckedTerm::Frame { .. }
            | CheckedTerm::AbstractionRelation { .. }
            | CheckedTerm::ModelCorrespondence { .. }
            | CheckedTerm::ImplementationGuarantee { .. }
            | CheckedTerm::ComponentComposition { .. }
            | CheckedTerm::StepRead { .. }
            | CheckedTerm::StepIdentityType { .. }
            | CheckedTerm::Refinement { .. }
            | CheckedTerm::NominalBody(_) => {}
        }
    }
    Ok(false)
}

fn check_row_key(
    id: &CheckedNodeId,
    supplied: &CheckedNodeId,
    budget: &mut ProjectionBudget<'_>,
) -> Result<(), ExactTypeProjectionError> {
    poll_projection_step(budget, id, id, "identity_row_key", 1)?;
    if id != supplied {
        return Err(witness_error(
            id,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
            budget,
        ));
    }
    Ok(())
}

pub(super) fn check_package_binding(
    binding: Option<&super::super::AdmissionBinding>,
    package: &CheckedPackageV2,
    budget: &mut ProjectionBudget<'_>,
    at: &CheckedNodeId,
) -> Result<(), ExactTypeProjectionError> {
    poll_projection_step(budget, at, at, "identity_package_binding", 1)?;
    let Some(target_binding) = package.admission_binding.as_ref() else {
        return Err(binding_error(
            at,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
            budget,
        ));
    };
    if binding.is_some_and(|binding| binding != target_binding) {
        return Err(binding_error(
            at,
            ExactTypeProjectionErrorCode::ForeignNode,
            budget,
        ));
    }
    poll_projection_step(budget, at, at, "identity_admitted_buffers", 7)?;
    if !target_binding.retains(package) {
        return Err(binding_error(
            at,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
            budget,
        ));
    }
    Ok(())
}

fn selected_original_locus<'a>(
    package: &'a CheckedPackageV2,
    selection: usize,
    root: &CheckedNodeId,
    original: &str,
    budget: &mut ProjectionBudget<'_>,
) -> Result<Option<&'a CheckedNodeId>, ExactTypeProjectionError> {
    let mut found = None;
    for (id, declaration) in package.models.selected_declarations() {
        poll_projection_step(budget, root, id, "complete_selected_original", 1)?;
        charge_native_text_pair(
            budget,
            root,
            "complete_selected_original",
            &declaration.node,
            original,
        )?;
        if declaration.selection == selection && declaration.node.as_ref() == original {
            found = Some(id);
        }
    }
    Ok(found)
}

fn binding_error(
    at: &CheckedNodeId,
    code: ExactTypeProjectionErrorCode,
    budget: &mut ProjectionBudget<'_>,
) -> ExactTypeProjectionError {
    witness_error_with_budget(at, code, budget)
}

#[cfg(test)]
impl SelectedExactIdentities {
    /// A copy bound to no admission whose retained row for `row`'s node is
    /// `row`, as a witness assembled outside the joins would hold it.
    pub(in crate::checked_package::v2) fn unbound_with_model_union_row_for_tests(
        &self,
        row: super::model_union::SelectedModelUnionRow,
    ) -> Self {
        let mut copy = self.clone();
        copy.binding = None;
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = filament_exact::StorageBudget::new(
            filament_exact::StorageClass::Workspace,
            u64::MAX,
        );
        let mut edited = copy
            .model_unions
            .edit_bounded(&bounds, &storage)
            .unwrap();
        edited.insert_bounded(row, &bounds, &storage).unwrap();
        copy.model_unions = edited.publish_bounded(&bounds, &storage).unwrap();
        copy
    }
}

#[cfg(test)]
mod tests {
    use super::super::{SelectedExactDeclarationForm, SelectedExactDeclarationRow};
    use super::*;
    use ix_trace_rs::trace;
    use std::sync::Arc;

    #[trace("TC-467", "FR-352-AC-24", "FR-352-AC-26")]
    #[test]
    fn complete_identity_witness_rechecks_each_original_admitted_fact_buffer() {
        let (package, ids) = super::super::super::relationship_end::tests::admitted();
        let object = &ids[&'a'];
        let (document, original, _) = package.models.selected_declaration(object).unwrap();
        let bounds = crate::exact_fixture::bounds();
        let storage = crate::exact_fixture::storage();
        let mut budget = ProjectionBudget::new(&bounds, &storage);
        let selected = SelectedExactIdentities::from_stage_rows_core(
            &package,
            [SelectedExactDeclarationRow::new(
                object.clone(),
                document,
                SelectedExactDeclarationForm::ObjectType,
                original,
                SelectedExactIdentity::Object(crate::exact_fixture::effective(
                    None,
                    crate::exact_fixture::original(document, original),
                )),
            )],
            [],
            &mut budget,
        )
        .unwrap();
        assert_eq!(
            selected.validate_and_rebind_bounded(&package.clone(), &bounds, &storage),
            Ok(selected.clone())
        );
        for changed in 0..9 {
            let mut stale = package.clone();
            let position = stale.node_position(object).expect("indexed node");
            match changed {
                0 => {
                    std::sync::Arc::make_mut(&mut stale.wire)
                        .semantic_graph
                        .nodes[position]
                        .owner = None
                }
                1 => {
                    *Arc::make_mut(&mut stale.models) = Default::default();
                }
                2 => {
                    Arc::make_mut(&mut stale.kinds)[position] =
                        CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean)
                }
                3 => {
                    std::sync::Arc::make_mut(&mut stale.wire)
                        .semantic_graph
                        .nodes[position]
                        .body = CheckedTerm::Reference {
                        target: ids[&'1'].clone(),
                    }
                }
                4 => {
                    *Arc::make_mut(&mut stale.node_index) =
                        crate::checked_package::PositionIndex::default();
                }
                5 => {
                    *Arc::make_mut(&mut stale.source_index) =
                        crate::checked_package::PositionIndex::default()
                }
                6 => Arc::make_mut(&mut stale.selected_documents).clear(),
                7 => {
                    Arc::make_mut(&mut stale.wire).lock.sources[0].identity =
                        "changed-source".into()
                }
                8 => {
                    std::sync::Arc::make_mut(&mut stale.wire)
                        .semantic_graph
                        .nodes[position]
                        .semantic_type = ids[&'1'].clone()
                }
                _ => unreachable!(),
            }
            for witness in [&selected, &SelectedExactIdentities::empty()] {
                let live_before = storage.live();
                let result = witness.validate_and_rebind_bounded(&stale, &bounds, &storage);
                let error = match result {
                    Err(super::super::ExactTypeProjectionBoundedError::Refused(error)) => error,
                    other => panic!("expected identity refusal, got {other:?}"),
                };
                assert_eq!(
                    error.code,
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    "buffer {changed}"
                );
                drop(error);
                assert_eq!(storage.live(), live_before);
                assert_eq!(
                    witness
                        .with_admitted_type_rows_bounded(
                            &stale,
                            &[],
                            &[],
                            &bounds,
                            &storage,
                        )
                        .unwrap_err(),
                    super::super::ExactTypeProjectionBoundedError::Refused(
                        ExactTypeProjectionError {
                            code: ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                            ..
                        }
                    )
                );
            }
        }
    }

    #[test]
    fn validate_and_rebind_bounded_distinguishes_refusal_from_stop() {
        let (package, ids) = super::super::super::relationship_end::tests::admitted();
        let object = &ids[&'a'];
        let (document, original, _) = package.models.selected_declaration(object).unwrap();
        let bounds = crate::exact_fixture::bounds();
        let storage = crate::exact_fixture::storage();
        let mut budget = ProjectionBudget::new(&bounds, &storage);
        let selected = SelectedExactIdentities::from_stage_rows_core(
            &package,
            [SelectedExactDeclarationRow::new(
                object.clone(),
                document,
                SelectedExactDeclarationForm::ObjectType,
                original,
                SelectedExactIdentity::Object(crate::exact_fixture::effective(
                    None,
                    crate::exact_fixture::original(document, original),
                )),
            )],
            [],
            &mut budget,
        )
        .unwrap();
        let cancelled = crate::exact_fixture::bounds();
        cancelled
            .cancel()
            .cancel(filament_exact::CancelCause::Requested);
        assert!(matches!(
            selected.validate_and_rebind_bounded(&package, &cancelled, &storage),
            Err(super::super::ExactTypeProjectionBoundedError::Stopped(
                filament_exact::Stop::Cancelled {
                    cause: filament_exact::CancelCause::Requested
                }
            ))
        ));
        let mut stale = package.clone();
        *Arc::make_mut(&mut stale.models) = Default::default();
        assert!(matches!(
            selected.validate_and_rebind_bounded(&stale, &crate::exact_fixture::bounds(), &storage),
            Err(super::super::ExactTypeProjectionBoundedError::Refused(_))
        ));
    }
    #[trace("TC-467", "FR-352-AC-24", "FR-352-AC-26")]
    #[test]
    fn complete_identity_witness_checks_contents_before_completeness() {
        let (package, ids) = super::super::super::relationship_end::tests::admitted();
        let object = &ids[&'a'];
        let (document, original, _) = package.models.selected_declaration(object).unwrap();
        let row = SelectedExactDeclarationRow::new(
            object.clone(),
            document,
            SelectedExactDeclarationForm::ObjectType,
            original,
            SelectedExactIdentity::Object(crate::exact_fixture::effective(
                None,
                crate::exact_fixture::original(document, original),
            )),
        );
        let bounds = crate::exact_fixture::bounds();
        let storage = crate::exact_fixture::storage();
        let mut projection_budget = ProjectionBudget::new(&bounds, &storage);
        let valid = SelectedExactIdentities::from_stage_rows_core(
            &package,
            [row.clone()],
            [],
            &mut projection_budget,
        )
        .unwrap();
        let mut wrong_form = valid.clone();
        let mut wrong = row.clone();
        wrong.form = SelectedExactDeclarationForm::DeclaredUnit;
        let mut rows = storage::LeasedVec::with_capacity(&storage, 1).unwrap();
        let lease = storage.reserve(storage::declaration_owned_bytes(&wrong)).unwrap();
        rows.push(wrong).unwrap();
        rows.retain_payload(lease);
        wrong_form.declarations = super::super::DeclarationRows(
            storage::RetainedRows::publish_bounded(rows, &bounds, &storage).unwrap(),
        );
        assert!(matches!(
            wrong_form.validate_and_rebind_bounded(&package, &bounds, &storage),
            Err(super::super::ExactTypeProjectionBoundedError::Refused(
                ExactTypeProjectionError {
                    code: ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    ..
                }
            ))
        ));
        let mut two_defects = valid.clone();
        let mut foreign = row;
        foreign.structural_node.package = "unselected".into();
        let at = foreign.structural_node.clone();
        let mut rows = storage::LeasedVec::with_capacity(&storage, 1).unwrap();
        let lease = storage.reserve(storage::declaration_owned_bytes(&foreign)).unwrap();
        rows.push(foreign).unwrap();
        rows.retain_payload(lease);
        two_defects.declarations = super::super::DeclarationRows(
            storage::RetainedRows::publish_bounded(rows, &bounds, &storage).unwrap(),
        );
        let before = two_defects.clone();
        let error = match two_defects.validate_and_rebind_bounded(&package, &bounds, &storage) {
            Err(super::super::ExactTypeProjectionBoundedError::Refused(error)) => error,
            other => panic!("expected foreign-node refusal, got {other:?}"),
        };
        assert_eq!(
            error.code,
            ExactTypeProjectionErrorCode::ForeignNode,
            "supplied foreign row precedes missing admitted object"
        );
        assert_eq!(error.at.as_deref(), Some(&at));
        drop(error);
        assert_eq!(two_defects, before);
    }
}
