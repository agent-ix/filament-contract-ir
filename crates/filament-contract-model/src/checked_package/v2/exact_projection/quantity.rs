// SPDX-License-Identifier: AGPL-3.0-or-later
//! Bounded reads of checked carrier types and inclusive quantity intervals.

use super::{
    bound_text, charge_work, check_native_text, exact_diagnostic, typed_aggregate, typed_binding,
    typed_reference, BoundedDomainForm, CheckedNodeId, CheckedNodeKind, CheckedNodeOwner,
    CheckedPackageV2, ExactDiagnosticForm, ExactTypeProjectionError, ExactTypeProjectionErrorCode,
    LiteralKind, NumericDomain, ProjectionBudget, ScalarTypeForm, SelectedExactIdentities,
    SelectedExactIdentity,
};
use filament_exact::{
    BoundedQuantityType, CarriedQuantityType, Integer, Quantity, QuantityCarrier, Rational,
    RoundingMode, UnitId, ValueType,
};
use ix_trace_rs::implements;

impl CheckedPackageV2 {
    #[implements("FR-352-AC-5", "FR-352-AC-50")]
    pub(super) fn project_quantity_unit<'a>(
        &self,
        requested: &CheckedNodeId,
        unit_node: &CheckedNodeId,
        identities: &'a SelectedExactIdentities,
        work: &mut ProjectionBudget<'_>,
    ) -> Result<&'a UnitId, ExactTypeProjectionError> {
        charge_work(requested, unit_node, "quantity_unit", work)?;
        let refuse = |work: &mut ProjectionBudget<'_>, code| {
            exact_diagnostic(
                work,
                code,
                requested,
                Some(unit_node),
                self.node(unit_node)
                    .map_or(ExactDiagnosticForm::Literal("unknown_node"), |node| {
                        ExactDiagnosticForm::Node(&node.node_tag, &node.semantic_form)
                    }),
            )
        };
        let Some(node) = self.node(unit_node) else {
            return Err(refuse(
                work,
                ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
            ));
        };
        if self.node_kind(unit_node) != Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Unit)) {
            return Err(refuse(
                work,
                ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
            ));
        }
        identities.check_binding(self, work, unit_node)?;
        let unit = if matches!(node.owner, Some(CheckedNodeOwner::Source { .. })) {
            &identities
                .admitted_source_units
                .get(unit_node)
                .ok_or_else(|| {
                    refuse(
                        work,
                        ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                    )
                })?
                .unit_id
        } else {
            let identity = identities
                .declaration_identity(self, unit_node)
                .map_err(|code| refuse(work, code))?;
            let SelectedExactIdentity::DeclaredUnit(unit) = identity else {
                return Err(refuse(
                    work,
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                ));
            };
            unit
        };
        if unit.declared_key().is_none() {
            return Err(refuse(
                work,
                ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
            ));
        }
        Ok(unit)
    }

    #[implements("FR-352-AC-50")]
    pub(super) fn project_carried_quantity(
        &self,
        requested: &CheckedNodeId,
        type_id: &CheckedNodeId,
        identities: &SelectedExactIdentities,
        work: &mut ProjectionBudget<'_>,
    ) -> Result<ValueType, ExactTypeProjectionError> {
        let unsupported = |work: &mut ProjectionBudget<'_>| {
            exact_diagnostic(
                work,
                ExactTypeProjectionErrorCode::UnsupportedExactType,
                requested,
                Some(type_id),
                ExactDiagnosticForm::Literal("scalar_type/carried_quantity"),
            )
        };
        let Some([unit, carrier, rounding]) = self.term(type_id).and_then(typed_aggregate) else {
            return Err(unsupported(work));
        };
        let unit = typed_binding(unit, "unit")
            .and_then(typed_reference)
            .ok_or_else(|| unsupported(work))?;
        let unit = self.project_quantity_unit(requested, unit, identities, work)?;
        let carrier = typed_binding(carrier, "carrier")
            .and_then(typed_reference)
            .ok_or_else(|| unsupported(work))?;
        let rounding =
            bound_text(rounding, "rounding", LiteralKind::Text).ok_or_else(|| unsupported(work))?;
        check_native_text(work, rounding)?;
        let rounding = RoundingMode::from_code(rounding).ok_or_else(|| unsupported(work))?;
        charge_work(requested, carrier, "quantity_carrier", work)?;
        let Some(CheckedNodeKind::BoundedDomain(
            form @ (BoundedDomainForm::IntegerRange
            | BoundedDomainForm::DecimalRange
            | BoundedDomainForm::RationalRange),
        )) = self.node_kind(carrier)
        else {
            return Err(unsupported(work));
        };
        let carrier = match self.project_numeric_domain(requested, carrier, form, work)? {
            NumericDomain::Integer(domain) => QuantityCarrier::Integer { domain, rounding },
            NumericDomain::Decimal(domain) if domain.rounding() == rounding => {
                QuantityCarrier::Decimal(domain)
            }
            NumericDomain::Rational(domain) if rounding == RoundingMode::Exact => {
                QuantityCarrier::Rational(domain)
            }
            _ => return Err(unsupported(work)),
        };
        ValueType::carried_quantity(
            CarriedQuantityType::new(unit.clone(), carrier),
            work.bounds(),
            work.storage(),
        )
        .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))
    }

    #[implements("FR-352-AC-50")]
    pub(super) fn project_bounded_quantity(
        &self,
        requested: &CheckedNodeId,
        type_id: &CheckedNodeId,
        identities: &SelectedExactIdentities,
        work: &mut ProjectionBudget<'_>,
    ) -> Result<ValueType, ExactTypeProjectionError> {
        let unsupported = |work: &mut ProjectionBudget<'_>| {
            exact_diagnostic(
                work,
                ExactTypeProjectionErrorCode::UnsupportedExactType,
                requested,
                Some(type_id),
                ExactDiagnosticForm::Literal("scalar_type/bounded_quantity"),
            )
        };
        let Some([unit, minimum, maximum]) = self.term(type_id).and_then(typed_aggregate) else {
            return Err(unsupported(work));
        };
        let unit = typed_binding(unit, "unit")
            .and_then(typed_reference)
            .ok_or_else(|| unsupported(work))?;
        let unit = self.project_quantity_unit(requested, unit, identities, work)?;
        let minimum =
            bound_text(minimum, "min", LiteralKind::Rational).ok_or_else(|| unsupported(work))?;
        let maximum =
            bound_text(maximum, "max", LiteralKind::Rational).ok_or_else(|| unsupported(work))?;
        let minimum = Quantity::new(project_magnitude(minimum, work)?, unit.clone());
        let maximum = Quantity::new(project_magnitude(maximum, work)?, unit.clone());
        let bounded = BoundedQuantityType::construct(
            unit.clone(),
            Some(minimum),
            Some(maximum),
            work.bounds(),
            work.storage(),
        )
        .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
        ValueType::bounded_quantity(bounded, work.bounds(), work.storage())
            .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))
    }
}

fn project_magnitude(
    text: &str,
    work: &ProjectionBudget<'_>,
) -> Result<Rational, ExactTypeProjectionError> {
    check_native_text(work, text)?;
    let (numerator, denominator) = text.split_once('/').unwrap_or((text, "1"));
    let parse = |part| Integer::parse_canonical(part, work.bounds(), work.storage());
    let magnitude = || {
        let numerator = parse(numerator)?;
        let denominator = parse(denominator)?;
        Rational::from_parts(&numerator, &denominator, work.bounds(), work.storage())
    };
    magnitude().map_err(|stop| ExactTypeProjectionError::stopped(work, stop))
}
