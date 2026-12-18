---
id: FR-019
title: "Expose a stable Rust semantic-model interface"
type: FR
relationships:
  - target: ix://agent-ix/filament-contract-ir/StR-001
    type: traces_to
---
# FR-019: Expose a stable Rust semantic-model interface

## Contract

```yaml
name: ContractIrRustApi
ownership: filament-contract-ir
crate: filament-contract-model
inputs:
  - unvalidated package values
  - validation options
  - explicit schema and canonicalization profiles
outputs:
  - immutable validated packages
  - ordered structured diagnostics
  - canonical V1 and V2 bytes and structural V2 identities
  - dependency and coverage classifications
  - fixed public conformance registries
invariants:
  - wire values remain distinct from validated semantic values
  - untrusted input has no public panic path
  - no downstream engine type appears in the public contract
```

## Description

The `filament-contract-model` crate shall expose construction, validation, dependency derivation,
V1 and V2 canonicalization, structural V2 identity reads, and coverage-classification operations
without exposing mutable internal caches or downstream engine types.

## Inputs

Owned or borrowed contract data, validation options, and explicit supported
schema/canonicalization profiles.

## Outputs

Immutable validated packages, ordered diagnostics, canonical V1 and V2 bytes, structural V2 identities,
dependency sets, and coverage classifications.

## Behavior

The stable surface is the public API of `filament_contract_model` in a
default-feature build: exactly the items the Public items table below lists.
The crate root re-exports each of them by name from its module and has no
glob (`pub use …::*`) re-export, so a `pub` item a module adds does not join
the surface unless this table lists it. The `filament-contract-ir` root crate
re-exports none of these items (FR-039); a consumer imports them from
`filament_contract_model`. The model crate's `fault-injection` feature is
test-only and outside that surface: it exposes `MappingAllocationPoint` and
`MappingExecutionControl::fail_allocation_at`, which inject one deterministic
allocation failure so the integration tests can qualify all-or-nothing output
mapping, and only this package's own dev-dependency enables it. The
cancellation surface those controls share is stable: `MappingCancellationToken`,
`MappingExecutionControl::{active, cancelled, with_token}`, `admit_controlled`
and `map_admitted_request_controlled` let a caller cancel a running mapping
through a token it owns, checked between stages.
Serde deserialization trait implementations are not part of that surface:
untrusted package JSON enters through `ContractPackage::from_json_str` or
`from_json_bytes`, while validated values remain serializable. The one exception is `Std001Code`
(FR-044), which deserializes through its validating constructor and so cannot
yield an invalid code. The certificate-only `CertificateNodeId` (FR-412) also
deserializes through its strict validating constructor and serializes its exact
recursive certificate identity shape; this does not change checked-package-v2
`CheckedNodeId` or its path-segment grammar. The serialized form of
`IntegerType` and `RationalType` (and of the integer and rational literals) is
stable public surface: their `minimum`, `maximum`, `numerator_minimum`,
`numerator_maximum`, `maximum_denominator`, `value`, `numerator` and
`denominator` members serialize as decimal strings (FR-013), the spelling FR-016
canonicalizes, and a JSON number in one of them is `invalid_wire_format`.
`IntegerType::new` takes `i128` minimum and maximum and its `minimum()` and
`maximum()` return `i128`. `RationalType::new` takes `i128` numerator bounds
and maximum denominator; its three numeric accessors return `i128`.
`ExpressionKind::IntegerLiteral.value` and
`ExpressionKind::RationalLiteral.{numerator, denominator}` hold `i128`.
These are source API changes: callers holding `i64` or `u64` arguments must
convert deliberately, and callers expecting those narrower accessor results
must widen their storage or explicitly check a narrowing conversion. The wire
remains decimal-string based. The change adds no alternate constructor.
Unvalidated JSON enters only through wire/request decoders. Validated identity,
package, declaration, expression, canonical, and coverage types keep
fields private and expose checked constructors plus immutable accessors. There
is no `From`/unchecked constructor from untrusted wire values to validated
types. `ValidationOptions::strict()` is the sole option set and cannot
disable limits, diagnostics, version preflight, or definedness.

Package parsing accepts UTF-8 `&str` and byte slices. Invalid UTF-8, unknown
object members, malformed wire shape, and wire nesting above the fixed limit are
`invalid_wire_format`. Parsing is separate from semantic validation and version
preflight precedes semantic conversion. Expression conformance requests decode
to public wire types, then explicitly validate declarations, expression nodes,
expected type, execution point, and clause-root policy. Fallible operations
return typed results. Public diagnostics carry code, severity, message, source
span, semantic path, related identities, and obligation kind. Callers never
need to parse display/debug/panic text.

Canonical APIs require the explicit closed `CanonicalProfile`, which registers
only `filament.contract.canonical-json/v1`. The V2 checked-package wire types
`CheckedPackageLockV2`, `CheckedSemanticGraphV2`, `CheckedDiagnosticsV2`,
`CheckedSourceMapEntry`, `CheckedTemporalIntervalSource`, `CheckedCapability` and structural `CheckedNodeId`
implement `filament_canonical::Encode`
(the fixed-depth ones through `FixedShape`), and those implementations are part
of the stable public surface; FR-038 owns which type takes which path and the
bytes they produce. Coverage accepts immutable traces and returns a complete report
plus ordered diagnostics. No mutable cache, global registry, filesystem path,
process handle, host-width integer, downstream engine type, or schema-library
type appears in the semantic API. Here the semantic API means the public
construction, wire decoding, semantic validation, dependency derivation,
canonicalization, and coverage-classification entrypoints and their semantic
input and result types. The separately exported conformance runner and fixture
interfaces of FR-018 and FR-020 are outside that subset; `run_corpus`
deliberately accepts filesystem paths.

The model crate root additionally exports `expected_inventory` as stable
API; it returns the sorted published construct and boundary inventory as owned
`String` values, is pure, allocates its own output and takes no host handle.
Its name, signature and output spelling are stable.

The separate, default-off `test-support` feature exposes a fixture input for
`CheckedApplicationOperation` to external test consumers. Its fallible
`from_test_fixture` constructor accepts an optional operation identity, an
optional mode with the existing closed `OperationModeKind` and a value, ordered
`CheckedArtifactRef` law definitions with the fixed `integer_division` role,
and an optional member declaration key. It constructs the operation's typed
read views from those inputs without accepting an arbitrary JSON value. A
missing identity or mode, an empty law list, or missing member declaration remains a deliberate
fixture input; a present identity or mode value and each present definition
authority and identity must be nonempty. The constructor refuses malformed
fixture shape with a typed error and yields no partial operation. Because
`CheckedNodeId` has public fields, a present member declaration must carry
a non-empty package and path and an ordinal from 0 through 9007199254740991. The feature-gated `is_test_fixture` query remains true when any optional input is
absent, and false for a value obtained by direct serde deserialization or by
the production checked-package reader. Thus a consumer can distinguish a
validated fixture's intentional absence from a non-admitted operation whose
read views are empty. This feature adds no package constructor, admission
marker, or mutation path on `ContractPackageV1` or `CheckedPackageV2`;
serialization of a fixture operation is still ordinary untrusted input to the
production reader, with all normal admission checks. The fixture exists only
to exercise typed graph-reader decisions on inputs strict package admission
refuses, including CG scalar derivation's identity, mode, law, and member
precedence controls. It is outside the default-feature stable API and cannot
alter the production reader's typed non-admitted refusal.

The model crate root exports `PUBLIC_CONSTRUCT_TAGS` and `CONFORMANCE_BOUNDARIES` as
sorted fixed-width `&'static [&'static str]` registries and retains
`DiagnosticCode::ALL` as its sorted fixed-width enum registry. Their ordering,
contents, names, and types are stable API and are inspected alongside the
other public signatures.

All recursive or collection-bearing untrusted inputs undergo fixed-limit
preflight before recursive conversion. The model crate root exports the
wire-independent `MAX_SEMANTIC_NODES: u32 = 25000`,
`MAX_SEMANTIC_DEPTH: u32 = 256`, and
`MAX_SEMANTIC_COLLECTION_ITEMS: u32 = 10000`, plus the parser guard
`MAX_WIRE_JSON_DEPTH: u32 = 576`. A complete operation input may
contain at most that many decoded semantic nodes; nested value-type or other
recursive structure may be at most that deep; and every declaration,
requirement, clause, field, variant, parameter, trace, item, or other semantic
collection may contain at most that many entries. Preflight is iterative and
occurs before recursive validation, canonicalization, or coverage.
The first node, depth, or collection path crossing a limit returns
`semantic_input_too_large` and no partial semantic result. Public decode,
validate, canonicalize, and classify calls return without panic for
the complete negative corpus.

The former pre-read candidate-identity exports of
[FR-046](./FR-046-derive-candidate-application-node-identity.md) and
[FR-048](./FR-048-derive-structural-and-group-candidates.md) are withdrawn
under FR-038-AC-367. The model crate exposes the structural `CheckedNodeId`
and the public V2 encoder and reader. A producer-supplied node ID or group
label is an identity label, not proof of admission. Only the strict reader
returns an admitted `CheckedPackageV2` after checking graph order, body,
owner, references and source correspondence. The former candidate helpers,
context and result types, along with retired V2 identity-preimage types and
`PACKAGE_DOMAIN_V2`, are absent from the required Public items inventory.
The terminal-duplicate payload of
[FR-062](../../checked_package/functional/FR-062-carry-terminal-duplicate-identities.md),
`CheckedTerminalDuplicate` and `CheckedPackageRefusal::terminal_duplicate`,
is withdrawn with the duplicate refusals it carried and is likewise absent.
Their current code exports remain an open FR-019-AC-5 discrepancy until the
IR-1141 code removal lands. The structural path segment and exact node
projection are public because a consumer must construct a producer-assigned
structural ID and may inspect the admitted graph; the refinement-internal row
is public because it is a member of the public V2 graph. The V2 wire's
`SourceOwner` is represented by the already public `CheckedNodeOwner`; the
former separate `SourceOwner` and `SourceOwnerKind` Rust types described a
retired nominal identity preimage and add no distinct consumer operation.
`CONTRACT_IR_SEMANTIC_DOMAIN` likewise belonged to the retired identity
construction path. This table names the intended public surface after
IR-1141; until its code lands, FR-019-AC-5 remains unbacked for these rows.

FR-051 specifies `CheckedPackageSourceCorrespondenceRef` and
`encode_checked_package_v2`, which are exported by the default-feature model
crate. FR-322 and FR-354 specify the exported `CheckedTermDataV2` reader
sidecar and bounded dispatch view. The sidecar has five required arrays, including
`probabilistic_claims` and `body_locations`; the `body_locations` row type
`CheckedBodySemanticLocation` holds the application `CheckedNodeId`, its
`CheckedOccurrence`, the `term_ordinal` and a `CheckedBodyLocation` whose
`CheckedBodyLocationOrigin` is the closed `function_body` origin (the function
`CheckedNodeId`, `name` and `index`) and whose path is written relative to the
previous term of the same body walk: a count of entries to remove (up) and a list
of `CheckedKeyOrdinal` to append (down), which the strict reader rebuilds in walk
order (FSpec FR-322-AC-510); the probabilistic-claim row type `CheckedProbabilisticClaim` exposes the
exact local declaration `CheckedNodeId` and declared `CheckedOccurrence`.
`ClaimForm::ProbabilisticClaim` is the planned closed graph form for that declaration.
FR-051's optional typed writer input is exported alongside the reader sidecar.
FR-038-AC-387 through FR-038-AC-389 specify the typed dimension
equivalence operand surface. Its local and dependency-package forms preserve
the distinction between a graph-local `NodeRef` and a directly selected
dependency's `DeclaredNodeId`; a package operand does not create an importing
graph node. The row below is part of the implemented inventory.
FR-353 specifies a planned associated admitted-equality read on
`CheckedPackageV2` returning FSV's opaque `AdmittedEqualityDecision`. Its exact
method signature depends on FSV IR-1223; neither the FSV type nor its hidden
mint or `ReaderSeal` is re-exported from the model crate. The existing public
`CheckedEqualityDecision` remains the raw wire carrier, not an admission
proof. The planned read is excluded from the implemented public inventory
until its code lands.
FR-052 and FR-053 specify additional public
model APIs; their owning requirements retain those API obligations, including
the planned IR-1141 structural selection controls of FR-053.
FR-038-AC-324 specifies the planned `CheckedProtocolActivation` and
`CheckedProtocolActivationRow` types and the associated
`CheckedPackageV2::protocol_activation_relation` method. They SHALL enter
the implemented Public items inventory when the reader exports them;
until then FR-038 retains the full API and behavior obligation.

The borrowed `CheckedPackageV2::protocol_role_model_member` method returns
the admitted selected-package and Port declaration text pair of FR-038-AC-463,
with no replacement identity carrier. The implemented typed refusal context is
`CheckedProtocolRefusalDetail::ModelMember` (FR-038-AC-464). The borrowed
`CheckedPackageV2::protocol_role_boundary` method returns the non-exhaustive
`CheckedProtocolBoundary` of an admitted role (FR-038-AC-564). The `CheckedProtocolRefusalDetail::ObserveOnlyBoundary` variant carries the
`action` and `boundary` of FR-038-AC-568.

The authenticated schedulability carrier of FR-038-AC-396 through
FR-038-AC-400 is implemented. The borrowed
`CheckedSchedulabilityClaimRef<'a>` and the associated
`CheckedPackageV2::schedulability_claims` read expose only admitted graph
identity, claim occurrence, closed typed claim/task field reads and the
existing typed `CheckedTerm` body, using
the exact signatures FR-038 specifies. Fields remain private and no public
constructor can mint the view. Task views use `CheckedSchedulabilityTaskRef<'a>`.
The claim view's `declaration`, `occurrence` and `body` reads borrow admitted
values. `CheckedPackageV2::schedulability_claim_rows` borrows the raw producer
identity rows, and `CheckedPackageSidecarsRef::schedulability_claims` supplies
those optional borrowed rows to the complete writer.
The closed `ClaimForm::Schedulability` variant
joins that surface with the carrier implementation. These exports are included
in the implemented public inventory. No FSL
engine, task-product certificate or task-transition identity type enters the
cycle-free model API through this read.

FR-038-AC-618 through FR-038-AC-623 add the occurrence-scoped task-set,
release and mode-switch relation views and the expanded producer row. Those
breaking public fields and accessors remain planned until implementation;
they enter the inventory only when the exact API and strict-reader behavior
land.

The borrowed monitor-plan surface of FR-038-AC-421 through FR-038-AC-430 is
implemented by the strict reader. It exposes admitted plan and ordinary entry keys,
typed bodies and premises without executing a body or minting another identity.
The associated `CheckedPackageV2::monitor_plans` and immutable reads use the
exact signatures in FR-038, including borrowed `CheckedRational` rate and
uncertainty, counter text and tick-unit identity. The required `on_gap` read
returns the same private borrowed entry-view type as the other three entries
with its exact two-parameter signature and resolved content key.
The plan's `activation_capacity` read returns the exact canonical nonnegative
decimal `&str`, including zero, without a host-width bound.

### Public items


These are the required items for the `filament_contract_model` crate root in a
default-feature build, grouped by the module that defines them. Planned
exceptions are marked in their row. An item's own
public fields, variants, associated constants and inherent methods are part
of the item and are not listed separately unless an independent public
operation has its own owning requirement, as listed below. The borrowed
protocol role member read and refusal variant documented above belong to the
already listed CheckedPackageV2 and CheckedProtocolRefusalDetail types; they
add no crate-root export.

The runtime refusal metadata types `NativeJoinLocus` and `NativeJoinLocusSource`
belong to [FR-360](../../checked_package/functional/FR-360-charge-runtime-type-projection-with-shared-budget.md).
They retain a static native form and a package, graph, input-row or unresolved
request coordinate without owning a copied node identity. Known positions
resolve directly against the original caller context; unresolved declaration
coordinates do not initiate an identity search after refusal.

`NativeJoinBudget` exports `resume` and `accounted_charge` for external driver
selection and adapter charges before allocation. These methods reuse its
existing finite counters and first-unpaid metadata; they add no second budget
type or public counter-reset surface.

| Module | Public items | Owning requirement |
| --- | --- | --- |
| `shared_reference` | types `ArtifactRef`, `LanguageRef`, `SemanticProfileRef`, `SemanticRef`, `WireRef` | shared-reference contract FR-493, FR-494 |
| `checked_package` (consuming-use locations) | types `CheckedUseLocation`, `CheckedUseLocationLocus`, `CheckedUseLocationRead`, `CheckedUseLocationReadError`, `CheckedUseLocationRoot`, `CheckedUseLocationSetupError`, `CheckedUseLocationSlot`, `CheckedUseLocations`, `CheckedUseSemanticLocation` | FR-038-AC-656 through FR-038-AC-660 |
| `checked_package` (held structural identities) | types `HeldIdRefusal`, `HeldIn`; function `resolve_held_id` | FR-038-AC-654, FR-038-AC-661, FR-038-AC-671 |
| `checked_package` (step reads) | type `StepReadSet` | FSpec FR-828 (read through the step_reads_of_clause method of the checked package) |
| `checked_package` (type invariant forms) | types `BorrowedTypeInvariantForm`, `TypeInvariantFormRow`; function `encode_checked_package_with_type_invariant_forms` (mechanical alias `encode_checked_package_v2_with_type_invariant_forms`) | FR-379-AC-1 through FR-379-AC-5 |
| `identity` | types `AnchorName`, `Clause`, `ClauseId`, `ClauseKind`, `ClauseRef`, `ContractPackage`, `DefinednessObligationKind`, `DependencyIdentity`, `DependencyKind`, `DependencyName`, `Diagnostic`, `DiagnosticCode`, `ExecutionPoint`, `ExecutionPointName`, `PackageId`, `ReferenceBody`, `Requirement`, `RequirementId`, `RequirementRef`, `RequirementRevision`, `SchemaVersion`, `SemanticIdentity`, `Severity`, `SourceDocumentId`, `SourceIdentity`, `SourceLocation`, `SourceRevision`, `SourceSpan`, `StateObservation`; trait `DependencySource` | FR-011, FR-012, STD-001 |
| `expression` | types `BooleanOperator`, `CollectionType`, `ComparisonOperator`, `DeclarationEnvironment`, `DischargedObligation`, `EnumDeclaration`, `EnumVariantDeclaration`, `Expression`, `ExpressionKind`, `FunctionParameter`, `IntegerDomain`, `IntegerType`, `NumericOperator`, `OverflowPolicy`, `PureFunctionDeclaration`, `QuantifierDomain`, `QuantifierKind`, `RationalType`, `RecordDeclaration`, `RecordFieldDeclaration`, `RecordLiteralField`, `SymbolName`, `TypeDeclaration`, `TypedExpression`, `TypedNode`, `ValueDeclaration`, `ValueDeclarationKind`, `ValueType`; constants `MAX_EXPRESSION_DEPTH`, `MAX_EXPRESSION_NODES`, `MAX_TEXT_LENGTH` | FR-013 through FR-015 |
| `canonical` | types `CanonicalBytes`, `CanonicalKind`, `CanonicalOutput`, `CanonicalProfile`; trait `CanonicalBody`; constant `CANONICAL_PROFILE` | FR-016, FR-017 |
| `coverage` | function `classify_coverage`; types `ArtifactCoverageRow`, `ArtifactId`, `ArtifactTrace`, `CoverageClass`, `CoverageReport`, `CoverageResult`, `OrphanReason`, `RequirementCoverageRow`, `TraceDepth` | FR-017 |
| `binding` | types `BoundClause`, `BoundPackage`; constants `EXECUTABLE_PROJECTION_FORMAT`, `EXECUTABLE_PROJECTION_SCHEMA` | FR-023 |
| `conformance` | functions `expected_inventory`, `run_corpus`; types `ConformanceOperation`, `FixtureResult`, `FixtureStatus`, `RunnerError`, `RunnerErrorCode`, `ToolIdentity`, `ValidationOptions`; constants `CONFORMANCE_BOUNDARIES`, `CONFORMANCE_PROTOCOL`, `CONFORMANCE_SCHEMA_ID`, `MAX_CONFORMANCE_FILE_BYTES`, `MAX_CONFORMANCE_FIXTURES`, `MAX_CONFORMANCE_TOTAL_BYTES`, `PACKAGE_SCHEMA_ID`, `PUBLIC_CONSTRUCT_TAGS` | FR-018 through FR-020 |
| `code` | types `Std001Code`, `Std001CodeError`; macro `std001_code` | FR-044, STD-001 |
| `checked_package` | types `CheckedSchedulabilityClaimRow`, `CheckedSchedulabilityClaimRef`, `CheckedSchedulabilityTaskRef`, `CheckedSchedulabilityKind`, `CheckedSchedulingPolicy`, `CheckedTaskArrival`, `CheckedTaskCriticality` | FR-038 |
| `certificate_identity` | types `CertificateNodeId`, `CertificateNodeIdError`, `CertificatePathSegment`; constant `MAX_CERTIFICATE_NODE_ORDINAL` | FR-412-AC-34 |
| `checked_package` (V2 schedulability relation rows; implemented) | types `CheckedSchedulabilityReleaseBinding`, `CheckedSchedulabilityModeSwitchBinding`, `CheckedSchedulabilityReleaseBindingRef`, `CheckedSchedulabilityModeSwitchBindingRef`; breaking fields on `CheckedSchedulabilityClaimRow` for the task set, the release bindings and the mode-switch bindings; exact accessor additions on `CheckedSchedulabilityClaimRef` and the two binding views | FR-038-AC-618 through FR-038-AC-627, FR-051 |
| `certificate_member` | type `CertificateMember` | FR-070 |
| `limits` | constants `MAX_SEMANTIC_COLLECTION_ITEMS`, `MAX_SEMANTIC_DEPTH`, `MAX_SEMANTIC_NODES`, `MAX_WIRE_JSON_DEPTH` | FR-019 |
| `output_mapping` | functions `assemble_output_package`, `map_admitted_request`, `map_admitted_request_controlled`; types `AdmittedMappingObligation`, `AdmittedMappingRequest`, `CompletedMappings`, `GeneratedOutputPackage`, `MappingCancellation`, `MappingCancellationToken`, `MappingCandidate`, `MappingCause`, `MappingCondition`, `MappingDependencyKind`, `MappingDependencyRef`, `MappingDisposition`, `MappingExecutionControl`, `MappingLimits`, `MappingRecordSource`, `MappingRequestError`, `MappingRequestErrorCode`, `MappingSourcePackageRef`, `MappingWorkBudget`, `ModelSourceSelection`, `NativeSourceSelection`, `ObservationAdequacyRef`, `ObservationAdequacyState`, `OutputByteRegion`, `OutputCapability`, `OutputGeneratorIdentity`, `OutputMappingProfile`, `OutputMappingRecord`, `OutputTargetFamily`, `ProtocolAdequacyRef`, `ProtocolAdequacyState`, `RequestedMappingObligation`, `SemanticSourceSelection`, `SourceFactState`, `StructuralObservationOutcome`, `StructuralObservationRef`, `StructuralObserverIdentity`; trait `OutputMapper`; constants `OUTPUT_MAPPING_REVISION` | FR-032 through FR-034, STD-003 |
| `checked_package` | functions `initialize_operation_catalog`, `read_checked_package`, `read_checked_package_structural`, `read_checked_package_with_budget`, `read_checked_package_with_catalog`, `read_checked_package_with_catalog_and_budget`; types `CheckedTemporalIntervalSource`, `CatalogReadError`, `CheckMode`, `CheckedArtifactLocator`, `CheckedArtifactRef`, `CheckedCapability`, `CheckedNodeId`, `CheckedNodePathSegment`, `CheckedOperandEntry`, `CheckedDependencyOperand`, `CheckedOccurrence`, `CheckedOccurrenceRole`, `CheckedPackageBudgetedDispatchResult`, `CheckedPackageDispatchResult`, `CheckedPackageEvidence`, `CheckedPackageEvidenceInsertionError`, `CheckedPackageHostAllocationFailed`, `CheckedPackageIncomplete`, `CheckedPackageLimit`, `CheckedPackageReadLimits`, `CheckedPackageRefusal`, `CheckedPackageRefusalCause`, `CheckedPackageRefusalCode`, `CheckedSelection`, `CheckedSourceMapEntry`, `CheckedSourceRef`, `CheckedSourceRegion`, `DefinitionCatalog`, `JsonPointer` | FR-038, FR-038-AC-495, FR-047 |
| `checked_package` (V2 borrowed monitor plans) | types `CheckedMonitorPlanRef`, `CheckedMonitorEntryRef`, `CheckedMonitorBufferRef`, `CheckedMonitorClock`, `CheckedMonitorClockRead`, `CheckedMonitorClockReadError`, `CheckedMonitorClockReadErrorCode`; associated bounded clock_for_claim read | FR-038 |
| `checked_package` (V2 Timed model-time read) | types `CheckedModelTimeRead`, `CheckedModelTimeReadError`, `CheckedModelTimeReadErrorCode`; associated bounded model_time_for_clause read | FR-038-AC-482 through FR-038-AC-484 |
| `checked_package` (V2 refusal locations) | type `CheckedPackageRefusalLocation`, the public record type of the refusal's loci array | FR-038-AC-368 |
| `checked_package` (checked-package reader; graph v2) | types `CheckedPackage`, `CheckedPackageLock`, `CheckedPackageReadResult`, `CheckedPackageBudgetedReadResult`, `AdmissionBinding`, `CheckedCollectionKind`, `CheckedDeclaration`, `CheckedDependencyClockSelection`, `CheckedDependencySelection`, `CheckedDiagnosticCause`, `CheckedDiagnosticCode`, `CheckedDiagnosticStage`, `CheckedDiagnosticV2`, `CheckedDiagnosticsV2`, `CheckedJson`, `CheckedJsonError`, `CheckedMemberType`, `CheckedModelField`, `CheckedModelFieldsError`, `CheckedModelObjectFields`, `CheckedModelRecordField`, `CheckedModelRecordFields`, `CheckedModelRecordFieldsError`, `CheckedModelVariantBody`, `CheckedModelVariantCase`, `CheckedVariantPayloadType`, `CheckedNodeDependenciesView`, `CheckedNodeOwner`, `CheckedNodeProjectionV2`, `CheckedPackageLockV2`, `CheckedPackageV2`, `CheckedPackageBudgetIncomplete`, `CheckedPackagePendingOutcome`, `CheckedPackageReadExhausted`, `CheckedPackageV2BudgetedReadResult`, `CheckedPackageV2ReadResult`, `CheckedProtocolActivation`, `CheckedProtocolActivationRow`, `CheckedProtocolBoundary`, `CheckedProtocolDecisionRead`, `CheckedProtocolRefusalDetail`, `CheckedSemanticGraphV2`, `CheckedSemanticGraphView`, `CheckedSemanticNodeV2`, `CheckedSemanticNodeView`; constants `CHECKED_PACKAGE`, `ACCOUNTING_IDENTITY` and mechanical alias `CHECKED_PACKAGE_V2` | FR-038, FR-040, FR-065, FR-069 |
| `checked_package` (V2 terminal rows) | types `TerminalDeclaration`, `TerminalRow` | FR-060 |
| `checked_package` (V2 selected-model population catalog) | types `CheckedModelPopulation`, `CheckedModelPopulationCatalog`, `CheckedModelPopulationCatalogError`, `CheckedModelPopulationCatalogLimitKind`, `CheckedModelPopulationCatalogLimits`, `CheckedModelPopulationCatalogLocus`, `CheckedModelPopulationMember`, `CheckedModelPopulationMemberUnresolved`, `CheckedSelectedModelPopulations` | FR-038-AC-474 through FR-038-AC-477 |
| `checked_package` (V2 Exact type projection and stage identity witnesses) | types `ExactTypeProjection`, `ExactTypeProjectionError`, `ExactTypeProjectionErrorCode`, `NativeJoinBudget`, `NativeJoinCharge`, `NativeJoinChargeKind`, `NativeJoinDeniedCharge`, `NativeJoinLocus`, `NativeJoinLocusSource`, `PackageReadDeniedCharge`, `PackageReadResource`, `PackageReadStage`, `SelectedEnumDeclarationRow`, `SelectedEnumMemberRow`, `SelectedExactDeclarationForm`, `SelectedExactDeclarationRow`, `SelectedExactFieldRow`, `SelectedExactIdentities`, `SelectedExactIdentity`, `SelectedModelEnumDeclarationRow`, `SelectedModelEnumError`, `SelectedModelEnumErrorCode`, `SelectedModelEnumMemberRow`, `SelectedModelEnumRows`, `SelectedModelEnumShapeCaseRow`, `SelectedModelEnumShapeRow`, `SelectedModelEnums`, `SelectedModelUnionCaseRow`, `SelectedModelUnionPayload`, `SelectedModelUnionRow`, `ModelUnionScope`, `SelectedOperationIdentity`, `SelectedOperationMemberError`, `SelectedOperationMemberErrorCode`, `SelectedOperationMemberRow`, `SelectedOperationMembers`, `SelectedRecordFieldView`, `SelectedRecordView`, `SelectedClockCollectionLayer`, `SelectedSourceClockRows`, `SelectedSourceCollectionRow`, `SelectedSourceEnumRow`, `SelectedSourceObjectError`, `SelectedSourceObjectErrorCode`, `SelectedSourceObjectMember`, `SelectedSourceObjectOperation`, `SelectedSourceObjectRow`, `SelectedSourceObjects`, `SelectedSourceOperationRow`, `SelectedSourceOperations`, `SelectedSourcePopulation`, `SelectedSourceRecordMemberRow`, `SelectedSourceRecordRow`, `SelectedSourceTupleRow`, `SelectedSourceUnionRow`, `SelectedSourceUnitRow`, `SelectedTupleDeclarationRow`, `SelectedTuplePositionRow`, `SelectedUnionClockPayloadRow`, `SelectedUnionMemberRow`; associated bounded source-record, source-tuple and source-enum row joins and complete views, collection row join, source-object identity row join and typed read (the source clock-place and operation-body join of FR-374 and FR-375, taking the selected source clock rows; an operation entry's parameters and a member entry's type node, member type and collection layers, FR-367-AC-8; the probabilistic identity-row join of FR-369-AC-25/26 is the join method of the V2 probabilistic typed read row below), source-operation row join and source-operation callable read, and budgeted Exact projection and refusal with fixed-size native denial coordinates. Breaking changes that ride the next contract-ir tag (FR-374, FR-375): the source-object identity row join, from_stage_rows, gains a third parameter, the selected source clock rows (an EMPTY value for a package whose identity file holds no record, tuple or union row); the exhaustive source-object error code enum gains MalformedClockPlace and TimedNodeReference; the source record member row and the tuple position row make type_node and value_type optional and gain member_type and collections; the union member row gains clock_payload (use its constructor for a union with no clock payload); QSL-2743 adds the model-union row join (with_model_union_rows, model_tuple_rows, model_union_rows, model_union_row, SelectedTypeDeclarations::unions), the NativeJoinLocusSource variants ModelTupleRow and ModelUnionRow, and the required ReachedProducerRows/SelectedMonitorClosureRows field model_unions (breaking for literal constructors; pass an empty slice for a selection without model unions) | FR-352, FR-354, FR-357-AC-10, FR-358, FR-359, FR-360, FR-374, FR-375 |
| `checked_package` (V2 selected admitted facts) | types `SelectedFactEquality`, `SelectedFactEqualityId`, `SelectedFactField`, `SelectedFactFieldId`, `SelectedFactIds`, `SelectedFactRows`, `SelectedFacts`, `SelectedFactsError`, `SelectedFactsErrorCode`; associated bounded project_selected_facts read of explicitly selected admitted model fields and equality occurrences | FR-357-AC-5 through FR-357-AC-8 |
| `checked_package` (V2 selected monitor type closure) | types `SelectedMonitorClosureRows`, `SelectedMonitorTypeClosure`, `SelectedMonitorTypeClosureError`, `SelectedMonitorTypeClosureErrorCode`; associated bounded project_selected_type_closure read over one admitted root, selected producer rows and shared native budget | FR-357-AC-1 through FR-357-AC-4 |
| `checked_package` (V2 selected monitor authority and layout context) | types `SelectedMonitorAuthorityComponent`, `SelectedMonitorAuthorityErrorCode`, `SelectedMonitorAuthorityReceipt`, `SelectedMonitorAuthorityRow`, `SelectedMonitorAuthorityRowError`, `SelectedMonitorLayoutContext`, `SelectedMonitorTimeSource` | FR-361, FR-019-AC-27 |
| `checked_package` (V2 selected type declarations) | types `SelectedTypeDeclarations`, `SelectedTypeDeclarationsError`, `SelectedTypeDimension`, `SelectedTypeModelUnit`, `SelectedTypeObject`, `SelectedTypeObjectField`, `SelectedTypeObjectOperation`, `SelectedTypeOperationParameter`, `SelectedTypeRecord`, `SelectedTypeTuple`, `SelectedTypeUnit`; shared-budget runtime projection with work and logical-storage precharge and fixed-size denial coordinates | FR-354, FR-357-AC-13, FR-359, FR-360 |
| `checked_package` (V2 nominal body fields) | type `DimensionTerm` | FR-038-AC-5 |
| `checked_package` (V2 nominal body construction and enum view) | opaque type `NominalBody` with four fallible body-shape constructors and a read-only borrowed enum-details accessor and a read-only borrowed dimension-equivalence-details accessor over the two authored operands and exact root ratio | FR-038-AC-374, FR-038-AC-375, FR-038-AC-601 |
| `checked_package` (V2 dimension-equivalence operands) | types `CheckedDimensionOperand`, `CheckedPackageNodeRef`, `CheckedDeclaredNodeId`; the NominalBody::try_dimension_equivalence typed operand input distinguishes a local node from a directly selected dependency's declared node | FR-038-AC-387 through FR-038-AC-389 |
| `checked_package` (V2 nominal reads) | module `nominal_reads` | FR-354 |
| `checked_package` (V2 typed terms) | types `ApplicationOperator`, `CheckedAbstractionField`, `CheckedAbstractionFrame`, `CheckedAbstractionObject`, `CheckedAbstractionParameter`, `CheckedAbstractionPopulation`, `CheckedCompactModelCorrespondenceMember`, `CheckedFieldScope`, `CheckedFrameModification`, `CheckedModelCorrespondenceMember`, `CheckedScopedDeletion`, `CheckedTerm`, `LiteralKind`; associated functions literal_bytes and literal_json_object construct the Bytes and JsonObject literal wire forms; the model-correspondence variant carries a shared literal-type table and indexed members; the `CheckedTerm` binding variant gains the optional binder member and the constructor binding_with_binder (FR-038-AC-595) | FR-091, FR-322, FR-349 |
| `checked_package` (V2 typed read views) | types `CheckedBindingName`, `CheckedBindingNameKind`, `CheckedLiteralRead`, `CheckedLiteralValue`, `CheckedOperationRead`, `CheckedOperationMember`, `CheckedTypeArgumentAlias`, `CheckedTypeArgumentRefusalDetail`, `CheckedFieldReadForm`, `CheckedOperationConstraint`, `CheckedOperationLeaf`, `CheckedOperationLaw`, `CheckedOperationMode`, `CheckedOperationInterval`, `CheckedOperationRational`, `CheckedIntervalEnd`, `CheckedFairnessKind`, `CheckedFairnessGranularity`, `CheckedFairnessTarget`, `CheckedGuaranteeMeasure`, `CheckedGuaranteeProgress`, `CheckedFairnessSupply`, `CheckedEnvironmentSupplies`, `CheckedEnvironmentEntry`, `CheckedCompositionComponent`, `CheckedComponentClause`, `CheckedCompositionPremise`, `LawRole`, `OperationMemberKind`, `OperationConstraintKind` | FR-349; breaking changes that ride the next contract-ir tag (FR-371 Compatibility): `CheckedOperationMember::TypeArgument` gains the field `alias`, and `CheckedPackageRefusal` gains the field `type_argument_detail`, each on an exhaustive pub type |
| `checked_package` (V2 execution point and admitted operation views) | types `CheckedApplicationOperation`, `CheckedApplicationOperationForm`, `CheckedExecutionPointError`, `CheckedExecutionPointRefusal`, `CheckedOperationAnchorBody`, `CheckedOperationFormError`, `CheckedOperationModeView`, `CheckedOperationViewError`, `OperationModeKind`, `StateClauseKind`, function `term_ordinals`; from_form on the operation writes the form and reads it back (FR-038-AC-644); its NotAdmitted refusal distinguishes absent admission from admitted absence; the point accessor returns the canonical point type from the identity module; operation views are owned by FR-038 and FR-040 | FR-011, FR-038, FR-040, FR-058, FR-066 |
| `checked_package` (V2 refinement catalog and source rows) | types `CheckedRefinementInternal`, `CheckedRefinementStepRowRegion`, `RefinementAbstractClass`, `RefinementClassCatalog`, `RefinementConcreteClass`, `RefinementDrain`, `RefinementMemoryClass`, `RefinementMemoryModel`, `RefinementTsoModel` | FR-061 |
| `checked_package` (V2 extension evidence) | types `CheckedExtensionClauseSchema`, `CheckedExtensionDefinition`, `CheckedExtensionGrammarSchema`, `CheckedExtensionNodeSchema`, `CheckedExtensionProduction`, `CheckedExtensionRefusalDetail`, `CheckedExtensionTypedNodeSchema` | FR-348 |
| `checked_package` (V2 envelope encoder) | types `CheckedPackageSidecarsRef`, `CheckedPackageSourceCorrespondenceRef`, `CheckedTermDataV2`; function `encode_checked_package` (mechanical alias `encode_checked_package_v2`) with optional borrowed sidecar input | FR-051 |
| `checked_package` (V2 temporal clock bindings) | types `ClockConfiguration`, `ClockExactNumber`, `TemporalBinding`; associated borrowed temporal_bindings read. Compensation-node row admission through this existing read is implemented; `TemporalBinding` gains the optional source_unit member (FR-038-AC-590); no new public type or accessor is introduced. | FR-322 |
| `checked_package` (V2 clock predicate part order) | function `clock_predicate_part_order`, the order of two clock predicate parts over the structural keys of their nodes, which a writer calls and the reader enforces (FR-038-AC-650) | FR-038 |
| `checked_package` (V2 slot parameter names) | function `is_slot_parameter_name`, which reports whether a value-parameter name is the reserved slot form of FSpec FR-402 "Reserved slot names" (the reader's own rule, so a checker refuses a source identifier in that form); no behavior of the reader changes. | FR-402 |
| `checked_package` (V2 temporal clause names) | type `TemporalClauseName`; associated borrowed name-row read and optional typed encoder input. The row is constructible as typed writer input and readable only as a borrowed row of a strictly admitted package. | FR-038, FR-322 |
| `checked_package` (V2 claim names) | type `ClaimNameRow`; associated borrowed name-row read, qualified-path lookup and optional typed encoder input. The row is constructible as typed writer input and readable only as a borrowed row of a strictly admitted package. `CheckedPackageSidecarsRef` gains the field claim_names and the refinement checked term gains the required field name, and `TemporalClauseName` and `ClaimNameRow` carry the required field declaration_region, and `ClaimNameRow` gains the optional field source_unit (FR-322 Hyper clause source unit), a breaking change that rides the next contract-ir tag (FR-371 Compatibility). | FR-371, FR-322 |
| `checked_package` (V2 checked-term sidecar reader) | types `CheckedCompoundEqualityUnitTerm`, `CheckedDispatchCandidate`, `CheckedDispatchCandidateTable`, `CheckedDispatchReadError`, `CheckedDispatchView`, `CheckedEffectiveId`, `CheckedEqualityDecision`, `CheckedEqualityEnumMember`, `CheckedEqualityOperandDecision`, `CheckedEqualityOperator`, `CheckedEqualitySchedule`, `CheckedEqualityTermPathStep`, `CheckedKeyOrdinal`, `CheckedOriginalDeclarationId`, `CheckedProtocolLocationReadError`, `CheckedProtocolLocation`, `CheckedProtocolLocationOrigin`, `CheckedProtocolSemanticLocation`, `CheckedBodySemanticLocation`, `CheckedBodyLocation`, `CheckedBodyLocationOrigin`, `CheckedBodyLocationRead`, `CheckedBodyLocationReadError`, `CheckedBodyLocations`, `CheckedBodyLocationCursorError`, `CheckedBodyLocationCursorErrorCode`, `CheckedBodyLocationsWithBudget`, `CheckedTraversalBudget`, `CheckedTraversalCharge`, `CheckedTraversalFootprint`, `CheckedNativeTraversalBudget`, `CheckedTraversalBudgetError`, `CheckedTraversalBudgetErrorCode`, `CheckedLiteralReadError`, `CheckedLiteralReadErrorCode`, `CheckedNodeComparisonError`, `CheckedNodeComparisonErrorCode`, `CheckedReferenceTraversalError`, `CheckedReferenceTraversalErrorCode`, `CheckedNodeOrderIndex`, `CheckedNodeOrderRank`, factory `with_checked_node_order`, `CheckedBorrowedModelField`, `CheckedBorrowedModelObjectFields`, `CheckedBorrowedModelRecordField`, `CheckedBorrowedModelRecordFields`, `CheckedMemberTypeReader`, `CheckedMemberTypeView`, `CheckedModelFieldReadError`, `CheckedModelFieldReadErrorCode`, `CheckedResolvedEqualityUnit`, `CheckedResolvedEqualityUnitForm`, `CheckedSelectedOperationWitness`, `CheckedTermDataV2`, `CheckedUnitConversionEdge`, `CheckedUnitDimensionTerm`; associated checked_term_data, dispatch_candidates, protocol_location, lazy body_locations and original-caller-funded body_locations_with_budget/body_locations_with_native_budget, node_kind_with_budget, structural_key_with_budget and visit_reference_targets_with_budget reads (FR-038-AC-665) | FR-322, FR-354 |
| `checked_package` (V2 requirement records, FR-376) | types `CapabilityKind`, `DomainKey`, `DomainKind`, `OperationContractRecord`, `OperationPopulation`, `PathConditionFrame`, `PathConditionFrameId`, `PathConditionIter`, `PathConditionView`, `RequirementExtent`, `RequirementGuard`, `RequirementItemRow`, `RequirementRecord`, `ValueValidityRecord`; associated borrowed path-condition frame read and path-condition view; functions `encode_checked_package_with_path_condition_frames` (mechanical alias `encode_checked_package_v2_with_path_condition_frames`), `encode_checked_package_with_requirement_items` (mechanical alias `encode_checked_package_v2_with_requirement_items`) | FR-376 |
| `checked_package` (V2 probabilistic claim row) | type `CheckedProbabilisticClaim` with exact typed declaration and occurrence; the sidecar has its fourth required probabilistic claims array | FR-038, FR-051 |
| `checked_package` (V2 probabilistic typed read) | types `CheckedDelayDistribution`, `CheckedDelayFamily`, `CheckedDelayQuantity`, `CheckedRandomParameter`, `CheckedReward`, `CheckedSupportValue`, `CheckedWorkload`, `CheckedWorkloadWeight`; the package methods random_parameters, rewards, workloads and delay_distributions that give the admitted FSpec FR-640 declarations by model operation or model, each keyed by its node; a source-declared node is joined to its identity row by the method join_probabilistic of SelectedSourceObjects over a NativeJoinBudget, which refuses InvalidValue at the member (the locus of SelectedSourceObjectError) or stops as Incomplete. A breaking change that rides the next contract-ir tag: the error type gains the public field locus and is no longer Copy, and its code enum, which is not non-exhaustive, gains two variants; the join method takes the source enumeration rows, the cases the support values of an enumeration entry name, before the budget | FR-369 |
| `checked_package` (V2 probabilistic claim read) | types `BoundDirection`, `CheckedProbabilisticClaimNode`, `FairnessMember`, `ProbabilisticActivation`, `ProbabilisticBound`, `ProbabilisticClaimForm`, `ProbabilisticConfidence`, `ProbabilisticEvent`, `ProbabilisticExact`, `ProbabilisticMeasure`, `ProbabilisticReachTarget`, `ProbabilisticScheduler`, `ProbabilisticWeighting`; the package method probabilistic_claims that gives the admitted claim nodes in structural node-id order | FR-377 |
| `checked_package` (V2 carried quantity form) | existing public type `ScalarTypeForm` gains the carried quantity variant; the admitted `CheckedNodeKind` and typed `CheckedTerm` body retain the unit, bounded carrier and rounding bindings of FR-038, with no new evaluation outcome export | FR-038 |
| `checked_package` (V2 bounded quantity form) | existing public `ScalarTypeForm` gains its bounded quantity variant; the admitted node kind and typed body expose its exact unit and inclusive rational minimum and maximum bindings without an evaluation outcome export | FR-038 |
| `checked_package` (V2 admitted equality read) | types `AdmittedEqualityReadError`, `AdmittedEqualityReadErrorCode`, `EqualityDimensionRole`, `EqualityFactWitness`, `EqualityOperandTypeRole`, `EqualityUnitRole`, `EqualityWitnessKind`, `SelectedEqualityApplicationRow`, `SelectedEqualityFactRow`; associated admitted_equality read requiring a caller-owned `NativeJoinBudget` and returning a FSV AdmittedEqualityDecision for witnessed Text, Enum, Quantity and Plan operands, with typed refusal for missing, duplicate, mismatched or exhausted per-fact rows; no IR re-export of the FSV type, mint or ReaderSeal | FR-353, FR-358-AC-7 |
| `checked_package` (V2 complete operation census) | types `CheckedModelOperation`, `CheckedModelOperations`, `CheckedOperationParameter`, `CheckedOperationReadError`, `CheckedOperationReadErrorCode`; associated model_operations read | FR-355 |
| `checked_package` (V2 operation effects) | types `CheckedOperationEffect`, `CheckedOperationEffectOrigin`, `CheckedOperationEffectProvenance`, `CheckedOperationEffectRef`, `CheckedOperationEffectRow`; the constructible row is typed writer input, while the private-field admitted view borrows the selected document, declaring node ID, original operation name, all four effect collections and provenance; the package has an optional borrowed operation_effects admitted-view read and the encoder sidecars have optional borrowed operation effects input. The associated borrowed raw-row operation_effect_rows read is planned until IR-1267 lands and adds no root-exported item. These represent FSpec STD-640's one carrier | FR-038, FR-354 |
| `checked_package` (V2 protocol correlation occurrences) | types `ProtocolCorrelationGroup`, `ProtocolCorrelationProvenance`, `ProtocolCorrelationReadError`, `ProtocolCorrelationRow`, `ProtocolCorrelationTable`, `UnavailableCorrelationProvenance`; function `encode_checked_package_with_protocol_correlation_occurrences` (mechanical alias `encode_checked_package_v2_with_protocol_correlation_occurrences`) | FR-038 |
| `checked_package` (protocol requirement occurrences) | function `encode_checked_package_with_protocol_requirement_occurrences` (mechanical alias `encode_checked_package_v2_with_protocol_requirement_occurrences`) | FR-038, FR-051 |
| `checked_package` (V2 operation bodies) | types `OperationBody` and `OperationBodyRow`; the constructible row is typed writer input, the package has operation_body_rows and operation_body reads over the strictly admitted carrier, and the encoder sidecars have an optional borrowed operation bodies input. These represent FSpec FR-322's operation-body carrier | FR-038 |
| `checked_package` (V2 callable read) | types `CheckedCallable`, `CheckedCallableIdentity`, `CheckedCallableRead`, `CheckedCallableReadError`, `CheckedCallableReadErrorCode`, `CheckedCallableTable`; associated source_callable, admitted monitor-entry callable and callable_table reads | FR-354 |
| `checked_package` (V2 scalar operands) | types `CheckedScalarOperand`, `CheckedScalarOperandChild`, `CheckedScalarOperandError`, `CheckedScalarOperandRange` | FR-038 |
| `checked_package` (V2 parameter declaration) | types `CheckedParameterDeclaration`, `CheckedParameterDeclarationError` | FR-038 |
| `checked_package` (V2 step relation claim) | types `CheckedStepExecution`, `CheckedStepRelationBody`, `CheckedStepRelationCapability`, `CheckedStepRelationObligationIdentity` | FR-351 |
| `checked_package` (V2 relationship end) | types `CheckedRelationshipEnd`, `CheckedRelationshipEndError`, `CheckedRelationshipEndFlags` | FR-038 |
| `checked_package` (V2 reaches population) | type `CheckedReachesPopulationError` | FR-038 |
| `checked_package` (V2 clause comparisons) | types `CheckedClauseComparison`, `CheckedComparisonClauseKind`, `CheckedComparisonError`, `CheckedComparisonObservation`, `CheckedComparisonOperand`, `CheckedComparisonOperandIdentity`, `CheckedComparisonOperandKind`, `CheckedComparisonOperator`, `CheckedComparisonPath`, `CheckedComparisonRead`, `CheckedComparisonRefusal` | FR-038 |
| `checked_package` (V2 composite operands) | types `CheckedAuthoredCompositeDomain`, `CheckedCanonicalIntegerBound`, `CheckedCompositeChildEdge`, `CheckedCompositeDomainKey`, `CheckedCompositeDomainPosition`, `CheckedCompositeOperand`, `CheckedCompositeOperandDomain`, `CheckedCompositeOperandError`, `CheckedCompositeOperands`, `CheckedCompositeOperator`, `CheckedCompositeShapeEntry`, `CheckedUnsupportedCompositeOperand` | FR-038 |
| `checked_package` (V2 rational value) | type `CheckedRational` | FR-038, FR-063 |
| `checked_package` (V2 vocabulary) | types `BoundedDomainForm`, `CheckedCapabilityDisposition`, `CheckedNodeKind`, `CheckedNodeTag`, `CheckedSelectionRole`, `ClaimForm`, `CompositeTypeForm`, `CorrespondenceForm`, `ExpressionForm`, `FunctionForm`, `HybridForm`, `ModelForm`, `ProbabilisticForm`, `ProtocolForm`, `RelationForm`, `ScalarTypeForm`, `StateForm`, `StepIdentityField`, `StepIdentityKind`, `TemporalForm`, `TimedModelForm`, `ValueForm` | FR-038, FR-040, FR-065 |
| `checked_package` (V2 lowering) | types `CompleteContractNodeV2`, `CompleteContractPackageV2`, `CompleteLoweringProfileV2`, `CompleteLoweringRecordV2`, `CompleteLoweringResultV2`, `ContractPackageDependencyV2`; constant `CONTRACT_PACKAGE_VERSION` | FR-035, FR-038 |
| `checked_package` (V2 refinement body) | types `RefinementAssume`, `RefinementEnsure`, `RefinementFairnessKind`, `RefinementField`, `RefinementGranularity`, `RefinementHistory`, `RefinementHistoryUpdate`, `RefinementKey`, `RefinementObject`, `RefinementOpen`, `RefinementPackageNodeKey`, `RefinementPopulation`, `RefinementStep`, `RefinementStepArgument`, `RefinementStepTarget` | FR-038 |
| `crate_root` | module `source_obligation` | FR-052 |
| `crate_root` | module `selected_population` | FR-053 |
| `selected_population` | function `select_population`; types `CheckedAdmittedUnboundedPopulation`, `CheckedPopulationMaximum`, `CheckedSelectedPopulation`, `CheckedSelectedPopulationOutcome`, `CheckedSelectedPopulationSelector`, `CheckedSelectedPopulationSource` | FR-053 |
| `source_obligation` | types `SourceByteRegion`, `SourceAssertionId`, `SourceAssertionProvenance`, `SourceAuthoredCriterionId`, `SourceCensusInventoryRow`, `SourceContractAuthorId`, `SourceCorrespondenceAssertion`, `SourceCorrespondenceError`, `SourceCorrespondenceRejection`, `SourceCorrespondenceRejectionReason`, `SourceCriterionSourceBinding`, `SourceDeclarationHandle`, `SourceExpressionHandle`, `SourceInventoryCancelCause`, `SourceInventoryCompleteness`, `SourceInventoryDisposition`, `SourceInventoryIdentity`, `SourceInventoryIncompleteReason`, `SourceInventoryOutcome`, `SourceInventoryOutcomeError`, `SourceInventoryOwner`, `SourceInventoryRow`, `SourceInventoryScope`, `SourceIrV2InventoryError`, `SourceMissingMappingReason`, `SourceObligationCensus`, `SourceObligationInput`, `SourceObligationRow`, `SourceObligationSite`, `SourcePendingObligationId`, `SourcePendingObligationKind`, `SourceProductionFunctionId`, `SourceProductionModuleId`, `SourceRequirementFormId`, `SourceRequirementOccurrenceId`, `SourceSemanticOccurrenceId`, `SourceTypeExhaustion`, `SourceTypeExhaustionSite`, `SourceTypeWorkDimension`, `SourceUnitHandle`; trait `SourceInventoryEnumerator`; functions `build_source_obligation_census`, `source_inventory_from_ir_v2` | FR-052-AC-1 through AC-6, FR-052-AC-12 through AC-15, FR-052-AC-17 through AC-25, FR-052-AC-28 through AC-30 (IR V2 adapter backs AC-25; the other owner adapters and composite AC-7/9/10/11 remain Planned) |
| `checked_package` (ContractPackage v1) | types `ContractBodyIncompleteV1`, `ContractBodyRefusalV1`, `ContractDependencies`, `ContractDependencyInput`, `ContractDispositionV1`, `ContractFeatureRecordV1`, `ContractGuardContextErrorV1`, `ContractGuardContextFailureCauseV1`, `ContractGuardContextFailureV1`, `ContractGuardContextViewV1`, `ContractGuardReferenceV1`, `ContractLoweredGuardContextV1`, `ContractLoweredResultV1`, `ContractLoweredScalarOperandsV1`, `ContractNodeSourcesV1`, `ContractOccurrenceKeyV1`, `ContractPackageReadResult`, `ContractPackageV1`, `ContractPackageWireV1`, `ContractPathGuardV1`, `ContractProvenanceV1`, `ContractReachedClosureV1`, `ContractReachedNodeV1`, `ContractRefusalSourcesV1`, `ContractRequestSourcesV1`, `ContractResultBoundV1`, `ContractResultContextV1`, `ContractResultViewV1`, `ContractRootViewError`, `ContractRootViewV1`, `ContractScalarOperandChildV1`, `ContractScalarOperandErrorV1`, `ContractScalarOperandV1`, `ContractScalarOperandViewV1`, `ContractScalarOwnRangeV1`, `ContractSelectedReferenceV1`, `ContractSemanticGraphV1`, `ContractSourceHandoffError`, `ContractSourceKeyV1`, `ContractSourceMapV1`, `ContractSourceV1`, `ContractUnsupportedSourceKindError`, `LoweringProfileRef` | FR-035, FR-049, FR-050, FR-054 (consumes FSL FR-062 path conditions) |

`CheckedPackage::read_with_catalog` and `CheckedPackage::read_catalog_with_budget`
return the canonical read result types for the same strict format. The
catalog, work and read-storage checks are the same as for the catalog-bound
entries of FR-038. The V2-named dispatch variants and aliases in the inventory
are mechanical caller migration surfaces for the current format only.

With the `fault-injection` feature the crate root also exports
`MappingAllocationPoint`; that item is outside the stable surface.
With the separate `test-support` feature the crate root also exports
`CheckedApplicationOperationFixture` and
`CheckedApplicationOperationFixtureError`; these items and
`CheckedApplicationOperation::{from_test_fixture,is_test_fixture}` are outside
the default-feature stable surface. Enabling both features adds the union of
their independent exports.

The same default-off `test-support` feature exposes module `test_support`
with its sole public function `author_use_locations`. It authors consuming-use
rows in downstream fixture JSON, taking a mutable fixture document and a
caller translation from an authored declaration to `CheckedNodeId`. This
fixture-only API remains outside the production semantic surface; its
implementation lives in the model crate's `tests/support/` directory and is
reached only through the feature-gated module declaration. Production source
audits exclude only proven test/dev branches, while retaining unknown
platform or production-feature branches. The shared authoritative string-edge
invocation continues to scan both complete production `src` roots.
Known-active conditional module paths are resolved; an uncertain conditional
path fails scope extraction rather than selecting a potentially wrong file.
The scope includes both direct binary files and `bin/<name>/main.rs` roots.

The public `CheckedPackageV2::lower_independent_records` method is defined on
the `CheckedPackageV2` type listed above; it is not a separate crate-root export.
The public `CheckedPackageV2::clause_execution_point` method is likewise on
that listed type; its typed error and refusal types are in the V2 execution
point row.
The public `ContractPackageV1::node` and `ContractPackageV1::term` keyed
lookups are methods on the listed `ContractPackageV1` type, not separate
crate-root exports. They expose the represented node and admitted typed body
of the lowered package, including after strict reading.
The planned FR-035 authenticated V2-source handoff on `ContractPackageWireV1`
is a method on that listed type. Its admitted result is `ContractPackageV1`;
it does not add a second package or wire type (IR-1087).

The table records the required target public surface. Planned entries are
excluded from the current compiled inventory until their owning code lands.
The current candidate-helper and identity-preimage exports are a
PLANNED/UNRUN IR-1141 removal; TC-058 retains the exact compiled-inventory
check for the final code revision. `SourceAuthoredCriterionId`
identifies a Quire-authored acceptance criterion, and
`SourceCriterionSourceBinding` records the source author's selected Quire scope
and IR source. The neutral input retains the binding; synthetic census tests verify typed
missing, foreign, and conflicting binding refusals under FR-052-AC-15.

### Structural V2 identities

`CheckedNodeId` is the public closed structural value `{package, path, ordinal}`.
The package name and declared contents are read directly from the envelope. No
identity preimage, projection, semantic digest, derived node-key helper or
old-wire admission path is exported.

## Acceptance Criteria

| ID | Criteria | Verification |
|---|---|---|
| FR-019-AC-1 | A TC-018 integration test imports `PUBLIC_CONSTRUCT_TAGS`, `CONFORMANCE_BOUNDARIES`, `DiagnosticCode::ALL`, `ConformanceOperation::ALL`, and `expected_inventory` from `filament_contract_model` and uses them to construct the published inventory. | Test (TC-018) |
| FR-019-AC-3 | `expected_inventory` equals the five prefixed registries and nothing else, strictly ascending with no duplicate. | Test (TC-018) |
| FR-019-AC-4 | A default-feature build of `filament-contract-model` exports neither `MappingAllocationPoint` nor `MappingExecutionControl::fail_allocation_at`: code naming either fails to compile without the `fault-injection` feature. | Test (TC-018) |
| FR-019-AC-5 | The `filament_contract_model` crate root has no glob re-export, and its default-feature public items are exactly those the Public items table lists as implemented at the tested revision. Entries explicitly marked planned are excluded until their owning code lands; exporting a planned item fails the inventory until its row is marked implemented. The public-item inventory fails on an added or missing implemented item; no implemented item in the table is reachable through a `filament_contract_ir` path. The retired `PACKAGE_DOMAIN_V2` export is absent. | Test (TC-058) |
| FR-019-AC-6 | The table's `CheckedArtifactRef`, `CheckedSourceRef` and `CheckedArtifactLocator` each have exactly the members `authority` and `identity`, and no `CheckedRevision` exists (FR-038 "Artifact references"). A struct literal with those two members builds for each type, while one naming a `domain`, `digest_domain` or `digest` member fails to compile. | Test (TC-018) |
| FR-019-AC-2 | The complete negative corpus executes package/expression decode, validation, canonicalization, and coverage through `catch_unwind`; exact-at-limit and one-past-limit type depth, semantic node, and semantic collection cases return the specified result with no public panic, partial result, or message parsing. | Test (TC-018) |
| FR-019-AC-7 | Public compile-time/API fixtures construct and read `IntegerType` bounds, `RationalType` numerator and denominator bounds, and integer/rational literal payloads at `i64::MAX + 1`, `u64::MAX` and the permitted i128 endpoints through signed 128-bit signatures without lossy casts; exact and one-past numeric wire boundary requests through `catch_unwind` return the specified result with no public panic or partial validated value. | Test (TC-018) |
| FR-019-AC-8 | Compile-time fixtures and public-source inspection show package and expression wire/request values are distinct from validated semantic values, validated fields are private, and no unchecked constructor or `From` conversion crosses that boundary. | Inspection (TC-018) |
| FR-019-AC-9 | An otherwise valid package or expression request with one unknown object member is refused as `invalid_wire_format`, consistently with its published schema, before it yields a validated value. | Test (TC-018) |
| FR-019-AC-10 | Public package and expression decoding, semantic validation, canonicalization, and coverage classification signatures return typed fallible results; none silently converts an invalid request into a validated value. | Inspection (TC-018) |
| FR-019-AC-11 | Each public canonicalization entrypoint requires an explicit `CanonicalProfile`, and the closed profile exposes only `filament.contract.canonical-json/v1`; omitting the profile does not compile. | Inspection (TC-018) |
| FR-019-AC-12 | A default-feature external API test imports `MAX_SEMANTIC_NODES: u32 = 25000`, `MAX_SEMANTIC_DEPTH: u32 = 256`, `MAX_SEMANTIC_COLLECTION_ITEMS: u32 = 10000`, and `MAX_WIRE_JSON_DEPTH: u32 = 576` from `filament_contract_model` and checks their exact values. | Test (TC-018) |
| FR-019-AC-13 | Public-source signature inspection finds no host handle, filesystem path, mutable cache, downstream engine type, or schema-library type in the default-feature semantic API subset defined in Behavior; it excludes the conformance runner and fixture APIs and runs on stable Rust without nightly rustdoc JSON. | Inspection (TC-018) |
| FR-019-AC-14 | With `test-support`, an external consumer constructs typed fixture operations with absent identity, mode, law definitions or member declaration, and with the identity, exact/non-exact rounding modes, foreign and conflicting division definitions, and wrong-kind/wrong-value/matching mode inputs used by the four CG FR-014-AC-18/48/50 scalar derivation controls. Typed `identity`, `mode`, `law_definitions`, and `member_declaration` reads return the authored values in order, including intentional absence; `is_test_fixture` is true in every case. No direct JSON view injection is required. | Test (TC-058) |
| FR-019-AC-15 | The test fixture constructor rejects an empty present identity, an empty present mode value, a law definition with empty authority or identity, and a present member key with an empty package or path or out-of-range ordinal by typed error without yielding an operation. A fixture with intentionally absent optional fields remains constructible and distinguishable through `is_test_fixture` from direct-serde non-admitted operations. A fixture operation cannot be supplied as an already admitted `ContractPackageV1` or `CheckedPackageV2`, and serializing it into a package wire does not bypass strict production admission or its typed refusal. | Test (TC-058) |
| FR-019-AC-16 | `test-support` is disabled by default; a default-feature external compile probe cannot import its fixture types or call its constructor or provenance query. A feature-enabled external probe can use exactly the documented fixture exports and methods, and the passive budget observer (`NativeBudgetEvent`, `NativeBudgetResource`, `with_native_budget_observer`, `with_native_allocation_class`), which exists only under `test-support`; the existing default-feature inventory, the independent `fault-injection` delta, and the absence of a model API through `filament_contract_ir` remain enforced. | Test (TC-058) |
| FR-019-AC-17 | A default-feature external consumer constructs a local `CheckedDimensionOperand` from a graph-local `CheckedNodeId` and a package operand from `CheckedPackageNodeRef` containing a `CheckedDeclaredNodeId`, passes either to `NominalBody::try_dimension_equivalence`, and observes distinct closed V2 wire forms. The public surface exposes no conversion that silently treats a package operand as a local node or mints its identity in the importing graph. The typed operand row is included in the default-feature inventory. | Test (TC-058) |
| FR-019-AC-18 | The default-feature model crate exports `ClaimForm::ProbabilisticClaim` and the public `CheckedProbabilisticClaim` row with exact typed `declaration: CheckedNodeId` and `occurrence: CheckedOccurrence` members, usable in the fourth required `CheckedTermDataV2::probabilistic_claims` array and borrowed `encode_checked_package_v2` input. A public consumer constructs nonempty rows without importing a private wire type or passing display name or source span as identity, and reads the same typed values from a strictly admitted package. The existing public-item inventory includes the row type when implementation lands. | Test (TC-058, TC-451) |
| FR-019-AC-19 | Implemented. A default-feature consumer imports `CheckedSchedulabilityClaimRef`, matches `ClaimForm::Schedulability`, and reads an admitted package through `CheckedPackageV2::schedulability_claims`. Each view borrows `&CheckedNodeId`, the exact Claim occurrence and complete `&CheckedTerm` through immutable accessors; the iterator reports the exact row count and preserves canonical claim order. It reads the occurrence's admitted task-set identity and ordered release and mode-switch binding views, retaining each exact selected-model identity, structural declaring-node identity, task name where present, and operation member. Empty binding arrays remain empty; a release-backed claim exposes its admitted release relation, while a claim with no release relation exposes none. The consumer exhaustively matches the closed kind/policy/arrival/criticality enums and reads task fields, optional response and HI-work values, optional priority and exact quantity/unit values without binding-shape validation. The public view has no fields or unchecked constructor, cannot outlive its package, and exposes no downstream engine input or raw JSON. The consumer can construct the raw row and relation-binding structs for `CheckedPackageSidecarsRef::schedulability_claims` and borrow admitted raw rows for re-encoding; raw values cannot mint authenticated views. These items are included in the implemented inventory. | Test |
| FR-019-AC-20 | A default-feature external consumer exhaustively matches `ScalarTypeForm::CarriedQuantity` in the public closed vocabulary, reads an admitted carried quantity node's exact typed unit, carrier and rounding body bindings, and distinguishes integer-carrier exact and nearest-even nodes by their structural ids. The implemented inventory includes the extended vocabulary; no evaluation outcome type enters this row. | Test (TC-058) |
| FR-019-AC-21 | A default-feature external producer constructs `CheckedOperationEffectRow` inputs and passes them as optional borrowed `CheckedPackageSidecarsRef::operation_effects` to the V2 encoder without raw JSON; the supplied provenance origin, one of `model_document_operation_frame` and `source_declaration_operation_frame`, is emitted with the supplied member identity, and `CheckedOperationEffectRef` exposes it as a closed two-variant value. A default-feature external consumer obtains `None` from `CheckedPackageV2::operation_effects` when the optional carrier is absent and borrowed `CheckedOperationEffectRef` values when present. It reads selected document, declaring `CheckedNodeId`, original operation member, four ordered typed frame-entry collections and provenance. An explicitly empty declared effect remains a present row with four empty collections. Raw input cannot be converted to an admitted view without strict package admission; the view has no public fields or unchecked constructor. The five public types and associated reads appear in the implemented inventory. The source-object row and source-operation row input types and their typed reads of FR-367 and FR-368 appear in the same inventory. | Test |
| FR-019-AC-22 | Implemented. A default-feature external consumer calls the existing `CheckedPackageV2::temporal_bindings()` read on a reader-admitted package with a temporal clause and two compensation nodes, then borrows three `TemporalBinding` rows in ascending structural `NodeRef` order. Each compensation row exposes its own exact `CheckedNodeId`, clock name and typed `ClockConfiguration`; equal model, profile and clock names do not collapse the two rows. Under a lock selection with no clock configuration, the same consumer observes admitted absence. No raw JSON, new public type or unchecked row constructor is needed. | Test (TC-058; FSpec TC-233 TB-01..TB-03) |
| FR-019-AC-23 | Implemented; evidence: `default_feature_consumer_reads_an_actual_admitted_monitor_plan` and the monitor-view compile-fail doctests. A default-feature external consumer imports CheckedMonitorPlanRef, CheckedMonitorEntryRef and CheckedMonitorBufferRef and uses CheckedPackageV2::monitor_plans and the exact typed accessor signatures of FR-038, including the nonnegative decimal activation_capacity getter. Compile controls show no public view constructor, mutable field, unchecked raw-to-admitted conversion or borrow escaping the selected package lifetime. The implemented inventory row participates in the default-feature census; no PlanId or downstream executor type is added to the model API. | Test |
| FR-019-AC-24 | planned until IR-1267 lands. A default-feature external consumer calls `CheckedPackageV2::operation_effect_rows(&self) -> Option<&[CheckedOperationEffectRow]>` only after strict package admission. It obtains `None` when the optional carrier was omitted and a borrowed, nonempty slice of the exact admitted producer rows when present, retaining row order, selected document and declaring identities, original operation members, all four ordered effect collections and provenance; an explicitly empty effect remains a present row. It passes that slice directly as `CheckedPackageSidecarsRef::operation_effects` to `encode_checked_package_v2` and strictly reads the result; the reread rows equal the original admitted rows, without JSON deserialization, reconstruction, sorting or an unchecked admission conversion. The existing `operation_effects()` authenticated-view read is unchanged and no new root-exported type enters the public inventory. | Test |
| FR-019-AC-25 | Implemented. A default-feature external producer constructs `TemporalClauseName` rows with `CheckedNodeId` declaration, non-negative occurrence ordinal and identifier name, passes them as optional borrowed `CheckedPackageSidecarsRef::temporal_clause_names` input to `encode_checked_package_v2`, and emits no raw JSON. A default-feature consumer borrows `Option<&[TemporalClauseName]>` through `CheckedPackageV2::temporal_clause_names()` after strict admission and observes two separate named occurrences of one shared clause node; it passes those same rows to the encoder and strictly rereads equal rows. The model root exports the named row type; no new node identity or unchecked admission conversion appears. | Test (TC-058; FSpec FR-322-AC-342..345) |
| FR-019-AC-26 | A default-feature consumer matches `ScalarTypeForm::BoundedQuantity` after strict admission and reads the typed unit, min and max bindings of a FSpec FR-322 bounded quantity, preserving its exact endpoints and structural identity. | Test (TC-058; FSpec FR-322-AC-384) |
| FR-019-AC-27 | A default-feature external consumer imports `SelectedMonitorAuthorityRow`, `SelectedMonitorAuthorityRowError`, `SelectedMonitorAuthorityComponent`, `SelectedMonitorTimeSource`, `SelectedMonitorAuthorityReceipt`, `SelectedMonitorAuthorityErrorCode` and `SelectedMonitorLayoutContext`, builds a row only through `try_new`, and reads `authority()` and `layout_context()` from a closure with the exact FR-361 signatures. Compile controls show no public row field, receipt or context constructor, and no borrow escaping the admitted package. The new types join the exact implemented inventory when FR-361 is implemented. | Test |
| FR-019-AC-28 | A default-feature external producer constructs `OperationBodyRow` inputs with `OperationBody::Function` or `OperationBody::NoBody` and passes them as optional borrowed `CheckedPackageSidecarsRef::operation_bodies` to the V2 encoder without raw JSON. A consumer obtains `None` from `CheckedPackageV2::operation_body_rows` when the carrier is absent, and after strict admission the exact rows, and one body by `(document, declaring, operation)` from `operation_body`. | Test |
| FR-019-AC-29 | The default-feature model crate exports `CheckedBodySemanticLocation`, `CheckedBodyLocation` and `CheckedBodyLocationOrigin`, usable in the fifth required `CheckedTermDataV2::body_locations` array and in borrowed `encode_checked_package_v2` input. A public consumer constructs a row from typed `CheckedNodeId`, `CheckedOccurrence`, `term_ordinal`, function `CheckedNodeId`, `name`, `index`, up count and down list without importing a private wire type, writes FSpec BL-01, and reads the same typed values back from the strictly admitted package; a `CheckedTermDataV2` value cannot be built without the `body_locations` member. | Test (TC-491, TC-451) |
| FR-019-AC-31 | A default-feature consumer constructs, reads with `CertificateNodeId::from_json_slice`, and writes with `CertificateNodeId::to_json_vec` identities deeper than 256 nested node segments using the exact backend-provider certificate shape. These actual JSON byte operations use stack-safe serde adapters without an undocumented depth cap; destruction of the recursive value is iterative. Conversion to and from `filament_exact::NodeKey` preserves every package, path segment, and ordinal without recursive traversal. The type refuses empty package/path and out-of-range ordinals and does not alter `CheckedNodeId` or checked-package-v2 path segments. All new items appear in the exact implemented inventory. | Test (TC-058; FR-412-AC-34) |
| FR-019-AC-30 | Implemented. A default-feature external producer constructs `CheckedSchedulabilityClaimRow` with exact fields `declaration: CheckedNodeId`, `occurrence: u64`, `task_set: Identifier`, and the release/mode-switch binding arrays and their exact row types from FR-038; it supplies those rows as `CheckedPackageSidecarsRef::schedulability_claims` without raw JSON. After strict read, the consumer obtains one borrowed view for each exact `(declaration, occurrence)` and reads `task_set`, canonical release bindings and canonical mode-switch bindings through the FR-038 accessor signatures. Compile controls forbid direct view construction, public mutable fields, unchecked conversion or a borrow escaping the package; read/encode/read retains all row fields. | Test (TC-451, TC-048) |

## Dependencies

FR-011 through FR-018 define the operations and results.
