// SPDX-License-Identifier: AGPL-3.0-or-later
//! Construction of finite Exact test fixtures through the public bounded APIs.

use filament_exact::{
    BoundedQuantityType, Bounds, Cancel, CarriedQuantityType, CollectionType, DecimalType,
    EffectiveId, EnumShape, FieldDeclaration, Integer, IntegerInterval, Location, MapType,
    MemberId, MemberOwner, NodeKey, Origin, OriginalDeclarationKey, PathSegment, Presence,
    Quantity, Rational, RationalDomain, Role, RoundingMode, Stop, StorageBudget, StorageClass,
    UnionMember, UnitId, ValueLimits, ValueType, VariantId,
};

/// Bounds for ordinary fixture construction. Admission-specific tests supply
/// their own smaller limits to the operation under test.
pub fn bounds() -> Bounds {
    Bounds::new(
        ValueLimits {
            integer_bits: 1 << 20,
            decimal_digits: 1 << 20,
            scale_expansion: 1 << 20,
            text_input_bytes: 1 << 24,
            text_scalars: 1 << 24,
            normalized_scalars: 1 << 24,
            unit_edges: 1 << 20,
            value_occurrences: 1 << 24,
        },
        Cancel::new(),
    )
}

/// Live storage owner for fixture construction.
pub fn storage() -> StorageBudget {
    StorageBudget::new(StorageClass::Retained, 1 << 28)
}

pub fn node_key(
    package: impl Into<String>,
    path: Vec<PathSegment>,
    ordinal: u64,
) -> Result<NodeKey, Stop> {
    NodeKey::construct(package.into(), path, ordinal, &bounds(), &storage())
}

pub fn node_text(key: &NodeKey) -> String {
    key.to_identity_text(&bounds(), &storage())
        .unwrap()
        .as_str()
        .to_owned()
}

pub fn original(package: impl Into<String>, node: impl Into<String>) -> OriginalDeclarationKey {
    OriginalDeclarationKey::construct(package.into(), node.into(), &bounds(), &storage()).unwrap()
}

pub fn effective(owner: Option<EffectiveId>, original: OriginalDeclarationKey) -> EffectiveId {
    EffectiveId::construct(owner.as_ref(), original, &bounds(), &storage()).unwrap()
}

pub fn role(role: impl Into<String>) -> Role {
    Role::construct(role.into(), &bounds(), &storage()).unwrap()
}

pub fn origin(role: Role, ordinal: u64) -> Origin {
    Origin::construct(role, ordinal, &bounds(), &storage()).unwrap()
}

pub fn location(node: NodeKey, occurrence: Origin) -> Location {
    Location::construct(node, occurrence, &bounds(), &storage()).unwrap()
}

pub fn variant(owner: NodeKey, case: impl Into<String>) -> Result<VariantId, Stop> {
    VariantId::construct(owner, case.into(), &bounds(), &storage())
}

pub fn member(owner: MemberOwner, name: impl Into<String>) -> Result<MemberId, Stop> {
    MemberId::construct(owner, name.into(), &bounds(), &storage())
}

pub fn union_member(declaration: NodeKey, name: impl Into<String>) -> Result<UnionMember, Stop> {
    UnionMember::construct(declaration, name.into(), &bounds(), &storage())
}

pub fn enum_shape(ordered: bool, variants: impl IntoIterator<Item = VariantId>) -> EnumShape {
    EnumShape::construct(
        ordered,
        variants.into_iter().collect(),
        &bounds(),
        &storage(),
    )
    .unwrap()
}

pub fn compound(terms: Vec<(NodeKey, Integer)>) -> UnitId {
    UnitId::from_compound_terms(terms, &bounds(), &storage()).unwrap()
}

pub fn integer(text: &str) -> Integer {
    Integer::parse_canonical(text, &bounds(), &storage()).unwrap()
}

pub fn copy_integer(value: &Integer) -> Integer {
    value.checked_copy(&bounds(), &storage()).unwrap()
}

pub fn copy_value(value: &ValueType) -> ValueType {
    value.checked_copy(&bounds(), &storage()).unwrap()
}

pub fn copy_interval(value: &IntegerInterval) -> IntegerInterval {
    value.checked_copy(&bounds(), &storage()).unwrap()
}

pub fn interval(lower: Integer, upper: Integer) -> Result<IntegerInterval, Stop> {
    IntegerInterval::construct(lower, upper, &bounds(), &storage())
}

pub fn rational_domain(
    numerator: IntegerInterval,
    denominator: IntegerInterval,
) -> Result<RationalDomain, Stop> {
    RationalDomain::construct(numerator, denominator, &bounds(), &storage())
}

pub fn decimal_type(
    lower: Integer,
    upper: Integer,
    min_scale: u64,
    max_scale: u64,
    rounding: RoundingMode,
) -> Result<DecimalType, filament_exact::IllTyped> {
    DecimalType::from_bounds(
        lower,
        upper,
        min_scale,
        max_scale,
        rounding,
        &bounds(),
        &storage(),
    )
    .unwrap()
}

pub fn rational(numerator: Integer, denominator: Integer) -> Result<Rational, Stop> {
    Rational::from_parts(&numerator, &denominator, &bounds(), &storage())
}

pub fn rational_integer(value: Integer) -> Rational {
    rational(value, Integer::one()).unwrap()
}

pub fn field(
    member: MemberId,
    name: impl Into<String>,
    value_type: ValueType,
    presence: Presence,
) -> FieldDeclaration {
    FieldDeclaration::construct(
        member,
        name.into(),
        value_type,
        presence,
        &bounds(),
        &storage(),
    )
    .unwrap()
}

pub fn option(value: ValueType) -> ValueType {
    ValueType::option(value, &bounds(), &storage()).unwrap()
}

pub fn collection(value: CollectionType) -> ValueType {
    ValueType::collection(value, &bounds(), &storage()).unwrap()
}

pub fn map(value: MapType) -> ValueType {
    ValueType::map(value, &bounds(), &storage()).unwrap()
}

pub fn carried_quantity(value: CarriedQuantityType) -> ValueType {
    ValueType::carried_quantity(value, &bounds(), &storage()).unwrap()
}

pub fn bounded_quantity(value: BoundedQuantityType) -> ValueType {
    ValueType::bounded_quantity(value, &bounds(), &storage()).unwrap()
}

pub fn quantity_bounds(
    unit: UnitId,
    min: Option<Quantity>,
    max: Option<Quantity>,
) -> Result<BoundedQuantityType, Stop> {
    BoundedQuantityType::construct(unit, min, max, &bounds(), &storage())
}
