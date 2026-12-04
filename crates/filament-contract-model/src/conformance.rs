use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
    sync::mpsc::{self, Sender},
    thread::JoinHandle,
};

use jsonschema::{Draft, JSONSchema};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::{
    classify_coverage, ArtifactId, ArtifactTrace, CanonicalOutput, CanonicalProfile, ClauseRef,
    ContractPackage, Diagnostic, DiagnosticCode, ReferenceBody, RequirementRef, SourceSpan,
    MAX_SEMANTIC_COLLECTION_ITEMS, MAX_SEMANTIC_DEPTH, MAX_SEMANTIC_NODES, MAX_WIRE_JSON_DEPTH,
};

pub const CONFORMANCE_PROTOCOL: &str = "filament.contract.conformance-jsonl/v1";
pub const PACKAGE_SCHEMA_ID: &str =
    "https://agent-ix.github.io/filament-contract-ir/schemas/contract-package-reference-v1.schema.json";
pub const CONFORMANCE_SCHEMA_ID: &str =
    "https://agent-ix.github.io/filament-contract-ir/schemas/contract-conformance-fixture-v1.schema.json";
pub const MAX_CONFORMANCE_FILE_BYTES: u64 = 16_777_216;
pub const MAX_CONFORMANCE_TOTAL_BYTES: u64 = 67_108_864;
pub const MAX_CONFORMANCE_FIXTURES: u32 = 10_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ValidationOptions {
    strict: bool,
}

impl ValidationOptions {
    pub const fn strict() -> Self {
        Self { strict: true }
    }

    pub const fn is_strict(self) -> bool {
        self.strict
    }
}

pub const PUBLIC_CONSTRUCT_TAGS: &[&str] = &[
    "artifact.depth.deep",
    "artifact.depth.shallow",
    "clause_kind.assertion",
    "clause_kind.case",
    "clause_kind.information",
    "clause_kind.invariant",
    "clause_kind.postcondition",
    "clause_kind.precondition",
    "coverage.class.deep",
    "coverage.class.orphaned",
    "coverage.class.shallow",
    "coverage.class.uncovered",
    "declaration.enum",
    "declaration.function",
    "declaration.input",
    "declaration.record",
    "declaration.state",
    "dependency.kind.enum_variant",
    "dependency.kind.field",
    "dependency.kind.input",
    "dependency.kind.pure_function",
    "dependency.kind.state",
    "execution.handler",
    "execution.initialization",
    "execution.post",
    "execution.pre",
    "expression.boolean",
    "expression.boolean_literal",
    "expression.boolean_not",
    "expression.call",
    "expression.collection_literal",
    "expression.compare",
    "expression.enum_literal",
    "expression.field_access",
    "expression.index",
    "expression.integer_literal",
    "expression.is_present",
    "expression.length",
    "expression.local_reference",
    "expression.numeric",
    "expression.numeric_negate",
    "expression.option_none",
    "expression.option_some",
    "expression.quantifier",
    "expression.rational_literal",
    "expression.record_literal",
    "expression.text_literal",
    "expression.unwrap",
    "expression.value_reference",
    "reference_body.composite",
    "reference_body.literal",
    "reference_body.reference",
    "type.boolean",
    "type.collection",
    "type.enum",
    "type.integer",
    "type.option",
    "type.rational",
    "type.record",
    "type.text",
];

pub const CONFORMANCE_BOUNDARIES: &[&str] = &[
    "artifact.cross_package",
    "artifact.duplicate",
    "artifact.missing",
    "artifact.stale",
    "canonical.escape_controls",
    "canonical.resource_failure",
    "canonical.semantic_set_order",
    "canonical.sequence_order",
    "collection.declared_maximum",
    "collection.declared_out_of_range",
    "collection.maximum",
    "collection.minimum",
    "collection.over_maximum",
    "expression.depth.maximum",
    "expression.depth.over_maximum",
    "expression.nodes.maximum",
    "expression.nodes.over_maximum",
    "integer.maximum",
    "integer.minimum",
    "integer.out_of_range",
    "rational.maximum_denominator",
    "rational.normalized",
    "rational.zero_denominator",
    "revision.current",
    "revision.stale",
    "schema.1_1",
    "schema.unknown_major",
    "schema.unsupported_minor",
    "schema.zero_major",
    "semantic.nodes.maximum",
    "semantic.nodes.over_maximum",
    "semantic_collection.maximum",
    "semantic_collection.over_maximum",
    "source_span.minimum",
    "source_span.reversed",
    "text.maximum",
    "text.over_maximum",
    "type.depth.maximum",
    "type.depth.over_maximum",
    "wire.depth.maximum",
    "wire.depth.over_maximum",
];

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConformanceOperation {
    Package,
    Expression,
    Coverage,
}

impl ConformanceOperation {
    pub const ALL: &'static [Self] = &[Self::Package, Self::Expression, Self::Coverage];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Package => "package",
            Self::Expression => "expression",
            Self::Coverage => "coverage",
        }
    }

    const fn input_definition(self) -> &'static str {
        match self {
            Self::Package => "packageInput",
            Self::Expression => "expressionOperationInput",
            Self::Coverage => "coverageInput",
        }
    }

    const fn expectation_definition(self) -> &'static str {
        match self {
            Self::Package => "packageExpectation",
            Self::Expression => "expressionExpectation",
            Self::Coverage => "coverageExpectation",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunnerErrorCode {
    InvalidInvocation,
    InvalidCorpus,
    UnsupportedProfile,
    UnsafePath,
    FixtureIo,
    ResourceExhausted,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct RunnerError {
    protocol: &'static str,
    code: RunnerErrorCode,
    path: String,
    detail: &'static str,
}

impl RunnerError {
    pub fn new(code: RunnerErrorCode, path: impl Into<String>, detail: &'static str) -> Self {
        Self {
            protocol: CONFORMANCE_PROTOCOL,
            code,
            path: path.into(),
            detail,
        }
    }

    pub const fn code(&self) -> RunnerErrorCode {
        self.code
    }
}

#[derive(Clone, Debug)]
struct Fixture {
    id: String,
    operation: ConformanceOperation,
    input: String,
    expectation: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ToolIdentity {
    crate_version: &'static str,
    package_schema_path: &'static str,
    canonical_profile: &'static str,
    runner_protocol: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FixtureStatus {
    Match,
    Mismatch,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct FixtureResult {
    protocol: &'static str,
    corpus_id: String,
    fixture_id: String,
    operation: ConformanceOperation,
    status: FixtureStatus,
    mismatch_kinds: Vec<&'static str>,
    covers: Vec<String>,
    trace_ids: Vec<String>,
    actual: Value,
    tool: ToolIdentity,
}

impl FixtureResult {
    pub const fn status(&self) -> FixtureStatus {
        self.status
    }
}

struct LoadedFixture {
    fixture: Fixture,
    input: Value,
    expected: Value,
}

struct ReadBudget {
    consumed: u64,
}

struct SchemaValidationRequest {
    schema_name: String,
    error_path: String,
    instance: Value,
    response: Sender<Result<Value, RunnerError>>,
}

struct SchemaWorker {
    sender: Option<Sender<SchemaValidationRequest>>,
    handle: Option<JoinHandle<()>>,
}

impl SchemaWorker {
    fn named(schema: Value) -> Result<Self, RunnerError> {
        Self::spawn(move || compile_named_schemas(&schema))
    }

    fn whole(
        schema: Value,
        schema_name: &'static str,
        error_path: &'static str,
    ) -> Result<Self, RunnerError> {
        Self::spawn(move || {
            let compiled = JSONSchema::options()
                .with_draft(Draft::Draft7)
                .compile(&schema)
                .map_err(|_| {
                    RunnerError::new(
                        RunnerErrorCode::InvalidCorpus,
                        error_path,
                        "schema cannot be compiled",
                    )
                })?;
            Ok(BTreeMap::from([(schema_name.to_owned(), compiled)]))
        })
    }

    fn spawn<F>(compiler: F) -> Result<Self, RunnerError>
    where
        F: FnOnce() -> Result<BTreeMap<String, JSONSchema>, RunnerError> + Send + 'static,
    {
        let (sender, receiver) = mpsc::channel::<SchemaValidationRequest>();
        let (ready_sender, ready_receiver) = mpsc::sync_channel(1);
        let handle = std::thread::Builder::new()
            .name("filament-schema-worker".to_owned())
            .stack_size(16 * 1024 * 1024)
            .spawn(move || {
                let schemas = match compiler() {
                    Ok(schemas) => {
                        let _ = ready_sender.send(Ok(()));
                        schemas
                    }
                    Err(error) => {
                        let _ = ready_sender.send(Err(error));
                        return;
                    }
                };
                for request in receiver {
                    let result = match schemas.get(&request.schema_name) {
                        Some(schema) if schema.is_valid(&request.instance) => Ok(request.instance),
                        Some(_) => Err(RunnerError::new(
                            RunnerErrorCode::InvalidCorpus,
                            request.error_path,
                            "instance does not match schema",
                        )),
                        None => Err(RunnerError::new(
                            RunnerErrorCode::InvalidCorpus,
                            "conformance_schema",
                            "named schema definition is absent",
                        )),
                    };
                    let _ = request.response.send(result);
                }
            })
            .map_err(|_| {
                RunnerError::new(
                    RunnerErrorCode::ResourceExhausted,
                    "schema_validation",
                    "schema validation thread cannot be created",
                )
            })?;
        match ready_receiver.recv() {
            Ok(Ok(())) => Ok(Self {
                sender: Some(sender),
                handle: Some(handle),
            }),
            Ok(Err(error)) => {
                let _ = handle.join();
                Err(error)
            }
            Err(_) => {
                let _ = handle.join();
                Err(RunnerError::new(
                    RunnerErrorCode::ResourceExhausted,
                    "schema_validation",
                    "schema validation thread terminated unexpectedly",
                ))
            }
        }
    }

    fn validate(
        &self,
        schema_name: &str,
        error_path: impl Into<String>,
        instance: Value,
    ) -> Result<Value, RunnerError> {
        let error_path = error_path.into();
        ensure_bounded_json_depth(&instance, &error_path)?;
        let (response, result) = mpsc::channel();
        self.sender
            .as_ref()
            .ok_or_else(|| {
                RunnerError::new(
                    RunnerErrorCode::ResourceExhausted,
                    "schema_validation",
                    "schema validation worker is unavailable",
                )
            })?
            .send(SchemaValidationRequest {
                schema_name: schema_name.to_owned(),
                error_path,
                instance,
                response,
            })
            .map_err(|_| {
                RunnerError::new(
                    RunnerErrorCode::ResourceExhausted,
                    "schema_validation",
                    "schema validation worker terminated unexpectedly",
                )
            })?;
        result.recv().map_err(|_| {
            RunnerError::new(
                RunnerErrorCode::ResourceExhausted,
                "schema_validation",
                "schema validation worker terminated unexpectedly",
            )
        })?
    }
}

impl Drop for SchemaWorker {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl ReadBudget {
    const fn new() -> Self {
        Self { consumed: 0 }
    }

    fn ensure_available(&self, additional: u64, field: &str) -> Result<(), RunnerError> {
        if !matches!(
            self.consumed.checked_add(additional),
            Some(total) if total <= MAX_CONFORMANCE_TOTAL_BYTES
        ) {
            Err(RunnerError::new(
                RunnerErrorCode::ResourceExhausted,
                field,
                "corpus exceeds aggregate byte limit",
            ))
        } else {
            Ok(())
        }
    }

    fn consume(&mut self, additional: u64, field: &str) -> Result<(), RunnerError> {
        self.ensure_available(additional, field)?;
        self.consumed += additional;
        Ok(())
    }
}

pub fn expected_inventory() -> Vec<String> {
    let mut inventory = Vec::new();
    inventory.extend(
        PUBLIC_CONSTRUCT_TAGS
            .iter()
            .map(|tag| format!("construct:{tag}")),
    );
    inventory.extend(
        DiagnosticCode::ALL
            .iter()
            .map(|code| format!("diagnostic:{}", code.as_str())),
    );
    inventory.extend([
        "obligation:option_presence".to_owned(),
        "obligation:non_zero_divisor".to_owned(),
        "obligation:index_in_bounds".to_owned(),
        "obligation:checked_range".to_owned(),
    ]);
    inventory.extend(
        CONFORMANCE_BOUNDARIES
            .iter()
            .map(|boundary| format!("boundary:{boundary}")),
    );
    inventory.extend(
        ConformanceOperation::ALL
            .iter()
            .map(|operation| format!("operation:{}", operation.as_str())),
    );
    inventory.sort();
    inventory
}

const PACKAGE_SCHEMA_FILE: &str = "contract-package-reference-v1.schema.json";
const CONFORMANCE_SCHEMA_FILE: &str = "contract-conformance-fixture-v1.schema.json";
const PACKAGE_SCHEMA_PATH: &str = "schemas/contract-package-reference-v1.schema.json";

/// Runs every fixture of the corpus directory at `path` against the fixture
/// and package schemas in the `schemas` directory.
///
/// The corpus is the directory itself: each `inputs/<id>.json` is one fixture,
/// its operation is the `<id>` prefix before the first `-`, and its
/// expectation is `expectations/<id>.json`. Any other entry in `inputs/` or
/// `expectations/` is refused. Each result's coverage tokens are the ones the
/// fixture is observed to exercise, and the union over the corpus must equal
/// [`expected_inventory`].
pub fn run_corpus(path: &Path, schemas: &Path) -> Result<Vec<FixtureResult>, RunnerError> {
    let root = path
        .canonicalize()
        .map_err(|_| RunnerError::new(RunnerErrorCode::FixtureIo, "corpus", "corpus unreadable"))?;
    let corpus_id = root
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| is_identifier(name))
        .ok_or_else(|| {
            RunnerError::new(
                RunnerErrorCode::InvalidCorpus,
                "corpus",
                "corpus directory name is not an identifier",
            )
        })?
        .to_owned();
    let schemas = schemas.canonicalize().map_err(|_| {
        RunnerError::new(RunnerErrorCode::FixtureIo, "schemas", "schemas unreadable")
    })?;
    let mut read_budget = ReadBudget::new();
    let conformance_schema_bytes = read_relative(
        &schemas,
        CONFORMANCE_SCHEMA_FILE,
        "conformance_schema",
        &mut read_budget,
    )?;
    let conformance_schema: Value = parse_json(
        &conformance_schema_bytes,
        "conformance_schema",
        "schema JSON is malformed",
    )?;
    require_schema_identity(
        &conformance_schema,
        CONFORMANCE_SCHEMA_ID,
        "conformance_schema",
    )?;
    validate_complete_schema(&conformance_schema, "conformance_schema")?;
    let conformance_validator = SchemaWorker::named(conformance_schema)?;
    let package_schema_bytes = read_relative(
        &schemas,
        PACKAGE_SCHEMA_FILE,
        "package_schema",
        &mut read_budget,
    )?;
    let package_schema: Value = parse_json(
        &package_schema_bytes,
        "package_schema",
        "schema JSON is malformed",
    )?;
    require_schema_identity(&package_schema, PACKAGE_SCHEMA_ID, "package_schema")?;
    validate_complete_schema(&package_schema, "package_schema")?;
    let package_validator = SchemaWorker::whole(package_schema, "package", "package_schema")?;
    let fixtures = enumerate_fixtures(&root)?;
    let trace_registry = trace_registry()?;

    let mut loaded = Vec::with_capacity(fixtures.len());
    for fixture in fixtures {
        let input_path = format!("fixtures.{}.input", fixture.id);
        let expectation_path = format!("fixtures.{}.expectation", fixture.id);
        let input_bytes = read_relative(&root, &fixture.input, &input_path, &mut read_budget)?;
        let expectation_bytes = read_relative(
            &root,
            &fixture.expectation,
            &expectation_path,
            &mut read_budget,
        )?;
        let input: Value = parse_json(&input_bytes, &input_path, "fixture JSON is malformed")?;
        let mut expected: Value = parse_json(
            &expectation_bytes,
            &expectation_path,
            "expectation JSON is malformed",
        )?;
        let input = conformance_validator.validate(
            fixture.operation.input_definition(),
            input_path,
            input,
        )?;
        expected = conformance_validator.validate(
            fixture.operation.expectation_definition(),
            expectation_path,
            expected,
        )?;
        expand_canonical_paths(&root, &mut expected, &mut read_budget)?;
        loaded.push(LoadedFixture {
            fixture,
            input,
            expected,
        });
    }

    let tool = ToolIdentity {
        crate_version: env!("CARGO_PKG_VERSION"),
        package_schema_path: PACKAGE_SCHEMA_PATH,
        canonical_profile: crate::CANONICAL_PROFILE,
        runner_protocol: CONFORMANCE_PROTOCOL,
    };
    let mut covered = BTreeSet::new();
    let results = loaded
        .into_iter()
        .map(|loaded| {
            let operation = loaded.fixture.operation;
            let execution_input = loaded.input.clone();
            let actual = std::thread::Builder::new()
                .name("filament-fixture-execution".to_owned())
                .stack_size(16 * 1024 * 1024)
                .spawn(move || execute(operation, execution_input))
                .map_err(|_| {
                    RunnerError::new(
                        RunnerErrorCode::ResourceExhausted,
                        "fixture_execution",
                        "fixture execution thread cannot be created",
                    )
                })?
                .join()
                .map_err(|_| {
                    RunnerError::new(
                        RunnerErrorCode::ResourceExhausted,
                        "fixture_execution",
                        "fixture execution thread terminated unexpectedly",
                    )
                })?;
            validate_successful_package_schema(
                operation,
                &loaded.input,
                &actual,
                &package_validator,
                &conformance_validator,
                &loaded.fixture.id,
            )?;
            let (covers, trace_ids) =
                observed_traces(&trace_registry, operation, &loaded.input, &actual);
            covered.extend(covers.iter().cloned());
            let mismatch_kinds = mismatch_kinds(&actual, &loaded.expected);
            Ok(FixtureResult {
                protocol: CONFORMANCE_PROTOCOL,
                corpus_id: corpus_id.clone(),
                fixture_id: loaded.fixture.id,
                operation,
                status: if mismatch_kinds.is_empty() {
                    FixtureStatus::Match
                } else {
                    FixtureStatus::Mismatch
                },
                mismatch_kinds,
                covers,
                trace_ids,
                actual,
                tool: tool.clone(),
            })
        })
        .collect::<Result<Vec<_>, RunnerError>>()?;
    if covered.into_iter().collect::<Vec<_>>() != expected_inventory() {
        return Err(RunnerError::new(
            RunnerErrorCode::InvalidCorpus,
            "fixtures.covers",
            "observed coverage union differs from inventory",
        ));
    }
    Ok(results)
}

fn is_identifier(text: &str) -> bool {
    let mut characters = text.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && characters.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
        })
}

fn fixture_ids(dir: &Path, field: &'static str) -> Result<Vec<String>, RunnerError> {
    let entries = fs::read_dir(dir)
        .map_err(|_| RunnerError::new(RunnerErrorCode::FixtureIo, field, "directory unreadable"))?;
    let mut ids = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| {
            RunnerError::new(RunnerErrorCode::FixtureIo, field, "directory unreadable")
        })?;
        let name = entry.file_name();
        let id = name
            .to_str()
            .and_then(|name| name.strip_suffix(".json"))
            .ok_or_else(|| {
                RunnerError::new(
                    RunnerErrorCode::InvalidCorpus,
                    field,
                    "entry is not a UTF-8 .json fixture file",
                )
            })?
            .to_owned();
        ids.push(id);
        if ids.len() > MAX_CONFORMANCE_FIXTURES as usize {
            return Err(RunnerError::new(
                RunnerErrorCode::ResourceExhausted,
                "fixtures",
                "fixture count exceeds limit",
            ));
        }
    }
    ids.sort();
    Ok(ids)
}

fn enumerate_fixtures(root: &Path) -> Result<Vec<Fixture>, RunnerError> {
    let ids = fixture_ids(&root.join("inputs"), "inputs")?;
    if ids.is_empty() {
        return Err(RunnerError::new(
            RunnerErrorCode::InvalidCorpus,
            "fixtures",
            "corpus has no fixtures",
        ));
    }
    if let Some(orphan) = fixture_ids(&root.join("expectations"), "expectations")?
        .into_iter()
        .find(|id| ids.binary_search(id).is_err())
    {
        return Err(RunnerError::new(
            RunnerErrorCode::InvalidCorpus,
            format!("fixtures.{orphan}"),
            "expectation has no input",
        ));
    }
    ids.into_iter()
        .map(|id| {
            let operation = id
                .split_once('-')
                .and_then(|(prefix, _)| {
                    ConformanceOperation::ALL
                        .iter()
                        .copied()
                        .find(|operation| operation.as_str() == prefix)
                })
                .filter(|_| is_identifier(&id))
                .ok_or_else(|| {
                    RunnerError::new(
                        RunnerErrorCode::InvalidCorpus,
                        format!("fixtures.{id}"),
                        "fixture name does not start with a known operation",
                    )
                })?;
            Ok(Fixture {
                input: format!("inputs/{id}.json"),
                expectation: format!("expectations/{id}.json"),
                id,
                operation,
            })
        })
        .collect()
}

fn observed_traces(
    registry: &TraceRegistry,
    operation: ConformanceOperation,
    input: &Value,
    actual: &Value,
) -> (Vec<String>, Vec<String>) {
    let mut covers = Vec::new();
    let mut trace_ids = BTreeSet::new();
    for token in observed_coverage(operation, input, actual) {
        if let Some(targets) = registry.get(&(operation.as_str().to_owned(), token.clone())) {
            trace_ids.extend(targets.iter().cloned());
            covers.push(token);
        }
    }
    (covers, trace_ids.into_iter().collect())
}

fn validate_successful_package_schema(
    operation: ConformanceOperation,
    input: &Value,
    actual: &Value,
    package_validator: &SchemaWorker,
    conformance_validator: &SchemaWorker,
    fixture_id: &str,
) -> Result<(), RunnerError> {
    if !operation_succeeded(operation, actual) {
        return Ok(());
    }
    let package = match operation {
        ConformanceOperation::Package if input.get("document_json").is_some() => {
            let document = input
                .get("document_json")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    RunnerError::new(
                        RunnerErrorCode::InvalidCorpus,
                        format!("fixtures.{fixture_id}.input.document_json"),
                        "successful raw package input is malformed",
                    )
                })?;
            parse_json(document.as_bytes(), "package", "package JSON is malformed")?
        }
        ConformanceOperation::Package => input.get("package").unwrap_or(input).clone(),
        ConformanceOperation::Coverage => input.get("package").cloned().ok_or_else(|| {
            RunnerError::new(
                RunnerErrorCode::InvalidCorpus,
                format!("fixtures.{fixture_id}.input.package"),
                "successful operation has no package input",
            )
        })?,
        ConformanceOperation::Expression => {
            // A plain input was checked against `expressionInput` on load; a
            // `document_json` one was not, so its document is checked here.
            if let Some(document) = input.get("document_json").and_then(Value::as_str) {
                let document: Value = parse_json(
                    document.as_bytes(),
                    format!("fixtures.{fixture_id}.input.document_json"),
                    "successful raw expression input is malformed",
                )?;
                conformance_validator.validate(
                    "expressionInput",
                    format!("fixtures.{fixture_id}.input.document_json"),
                    document,
                )?;
            }
            return Ok(());
        }
    };
    let path = format!("fixtures.{fixture_id}.input.package");
    package_validator
        .validate("package", path, package)
        .map(|_| ())
}

fn operation_succeeded(operation: ConformanceOperation, actual: &Value) -> bool {
    actual.get("valid").and_then(Value::as_bool) == Some(true)
        || (operation == ConformanceOperation::Coverage
            && actual.get("coverage").is_some_and(|value| !value.is_null()))
}

fn parse_json<T: DeserializeOwned>(
    bytes: &[u8],
    path: impl Into<String>,
    malformed_detail: &'static str,
) -> Result<T, RunnerError> {
    let path = path.into();
    if crate::limits::json_nesting_exceeds(bytes, MAX_WIRE_JSON_DEPTH) {
        return Err(RunnerError::new(
            RunnerErrorCode::ResourceExhausted,
            path,
            "JSON nesting exceeds decode limit",
        ));
    }
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    deserializer.disable_recursion_limit();
    T::deserialize(serde_stacker::Deserializer::new(&mut deserializer))
        .map_err(|_| RunnerError::new(RunnerErrorCode::InvalidCorpus, path, malformed_detail))
}

#[ix_trace_rs::string_edge]
fn relative_path(path: &str) -> Option<PathBuf> {
    let path = Path::new(path);
    let valid = !path.as_os_str().is_empty()
        && !path.is_absolute()
        && path.components().all(|component| {
            matches!(component, Component::Normal(_))
                && !component.as_os_str().is_empty()
                && component.as_os_str() != "."
                && component.as_os_str() != ".."
        });
    valid.then(|| path.to_path_buf())
}

fn read_relative(
    root: &Path,
    relative: &str,
    field: &str,
    budget: &mut ReadBudget,
) -> Result<Vec<u8>, RunnerError> {
    let relative = relative_path(relative)
        .ok_or_else(|| RunnerError::new(RunnerErrorCode::UnsafePath, field, "path is unsafe"))?;
    let joined = root.join(relative);
    let resolved = joined
        .canonicalize()
        .map_err(|_| RunnerError::new(RunnerErrorCode::FixtureIo, field, "fixture unreadable"))?;
    if !resolved.starts_with(root) {
        return Err(RunnerError::new(
            RunnerErrorCode::UnsafePath,
            field,
            "path escapes corpus root",
        ));
    }
    let before = fs::metadata(&resolved)
        .map_err(|_| RunnerError::new(RunnerErrorCode::FixtureIo, field, "fixture unreadable"))?;
    if !before.is_file() {
        return Err(RunnerError::new(
            RunnerErrorCode::FixtureIo,
            field,
            "fixture is not a regular file",
        ));
    }
    if before.len() > MAX_CONFORMANCE_FILE_BYTES {
        return Err(RunnerError::new(
            RunnerErrorCode::ResourceExhausted,
            field,
            "fixture exceeds byte limit",
        ));
    }
    budget.ensure_available(before.len(), field)?;
    let bytes = fs::read(&resolved)
        .map_err(|_| RunnerError::new(RunnerErrorCode::FixtureIo, field, "fixture unreadable"))?;
    if bytes.len() as u64 > MAX_CONFORMANCE_FILE_BYTES {
        return Err(RunnerError::new(
            RunnerErrorCode::ResourceExhausted,
            field,
            "fixture exceeds byte limit",
        ));
    }
    let after = fs::metadata(&resolved)
        .map_err(|_| RunnerError::new(RunnerErrorCode::FixtureIo, field, "fixture unreadable"))?;
    if bytes.len() as u64 != before.len()
        || before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
    {
        return Err(RunnerError::new(
            RunnerErrorCode::FixtureIo,
            field,
            "fixture changed during preload",
        ));
    }
    budget.consume(bytes.len() as u64, field)?;
    Ok(bytes)
}

fn compile_named_schemas(schema: &Value) -> Result<BTreeMap<String, JSONSchema>, RunnerError> {
    let definitions = schema.get("definitions").cloned().ok_or_else(|| {
        RunnerError::new(
            RunnerErrorCode::InvalidCorpus,
            "conformance_schema",
            "schema definitions are absent",
        )
    })?;
    let mut names = Vec::new();
    for operation in ConformanceOperation::ALL {
        names.push(operation.input_definition());
        names.push(operation.expectation_definition());
    }
    // The strict expression request, which a `document_json` input is checked
    // against when it succeeds.
    names.push("expressionInput");
    let mut compiled = BTreeMap::new();
    for name in names {
        let wrapper = json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "$ref": format!("#/definitions/{name}"),
            "definitions": definitions.clone(),
        });
        let validator = JSONSchema::options()
            .with_draft(Draft::Draft7)
            .compile(&wrapper)
            .map_err(|_| {
                RunnerError::new(
                    RunnerErrorCode::InvalidCorpus,
                    "conformance_schema",
                    "schema cannot be compiled",
                )
            })?;
        compiled.insert(name.to_owned(), validator);
    }
    Ok(compiled)
}

fn ensure_bounded_json_depth(value: &Value, path: &str) -> Result<(), RunnerError> {
    let mut pending = vec![(value, 1_u32)];
    while let Some((value, depth)) = pending.pop() {
        if depth > MAX_WIRE_JSON_DEPTH {
            return Err(RunnerError::new(
                RunnerErrorCode::ResourceExhausted,
                path.to_owned(),
                "JSON nesting exceeds validation limit",
            ));
        }
        match value {
            Value::Array(values) => {
                pending.extend(values.iter().map(|value| (value, depth + 1)));
            }
            Value::Object(values) => {
                pending.extend(values.values().map(|value| (value, depth + 1)));
            }
            _ => {}
        }
    }
    Ok(())
}

fn require_schema_identity(
    schema: &Value,
    expected: &str,
    path: &'static str,
) -> Result<(), RunnerError> {
    if schema.get("$id").and_then(Value::as_str) == Some(expected) {
        Ok(())
    } else {
        Err(RunnerError::new(
            RunnerErrorCode::UnsupportedProfile,
            path,
            "schema identity is unsupported",
        ))
    }
}

fn validate_complete_schema(schema: &Value, path: &'static str) -> Result<(), RunnerError> {
    ensure_bounded_json_depth(schema, path)?;
    let schema = schema.clone();
    std::thread::Builder::new()
        .name("filament-schema-compilation".to_owned())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            JSONSchema::options()
                .with_draft(Draft::Draft7)
                .compile(&schema)
                .map(|_| ())
                .map_err(|_| {
                    RunnerError::new(
                        RunnerErrorCode::InvalidCorpus,
                        path,
                        "schema cannot be compiled",
                    )
                })
        })
        .map_err(|_| {
            RunnerError::new(
                RunnerErrorCode::ResourceExhausted,
                path,
                "schema compilation thread cannot be created",
            )
        })?
        .join()
        .map_err(|_| {
            RunnerError::new(
                RunnerErrorCode::ResourceExhausted,
                path,
                "schema compilation thread terminated unexpectedly",
            )
        })?
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TraceGroup {
    covers: Vec<String>,
    trace_ids: Vec<String>,
    operations: Option<Vec<ConformanceOperation>>,
}

type TraceRegistry = BTreeMap<(String, String), Vec<String>>;

fn trace_registry() -> Result<TraceRegistry, RunnerError> {
    let invalid = || {
        RunnerError::new(
            RunnerErrorCode::InvalidCorpus,
            "trace_registry",
            "the built-in coverage-to-criterion registry is invalid",
        )
    };
    let groups: Vec<TraceGroup> = serde_json::from_str(include_str!(
        "../../../schemas/conformance-trace-map-v1.json"
    ))
    .map_err(|_| invalid())?;
    let mut registry = BTreeMap::new();
    for group in groups {
        if group.covers.is_empty()
            || group.trace_ids.is_empty()
            || group.trace_ids.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(invalid());
        }
        let operations = group
            .operations
            .unwrap_or_else(|| ConformanceOperation::ALL.to_vec());
        if operations.is_empty() {
            return Err(invalid());
        }
        for operation in operations {
            for cover in &group.covers {
                if registry
                    .insert(
                        (operation.as_str().to_owned(), cover.clone()),
                        group.trace_ids.clone(),
                    )
                    .is_some()
                {
                    return Err(invalid());
                }
            }
        }
    }
    let tokens = registry
        .keys()
        .map(|(_, token)| token.clone())
        .collect::<BTreeSet<_>>();
    if tokens.into_iter().collect::<Vec<_>>() != expected_inventory() {
        return Err(invalid());
    }
    Ok(registry)
}

fn observed_coverage(
    operation: ConformanceOperation,
    input: &Value,
    actual: &Value,
) -> BTreeSet<String> {
    let mut observed = BTreeSet::from([format!("operation:{}", operation.as_str())]);
    let succeeded = operation_succeeded(operation, actual);
    let mut diagnostic_codes = BTreeSet::new();
    if let Some(diagnostics) = actual.get("diagnostics").and_then(Value::as_array) {
        for diagnostic in diagnostics {
            if let Some(code) = diagnostic.get("code").and_then(Value::as_str) {
                diagnostic_codes.insert(code);
                observed.insert(format!("diagnostic:{code}"));
                if let Some(code) = DiagnosticCode::from_code(code) {
                    observe_diagnostic_boundaries(operation, code, &mut observed);
                }
            }
            if let Some(kind) = diagnostic.get("obligation_kind").and_then(Value::as_str) {
                observed.insert(format!("obligation:{kind}"));
            }
        }
    }
    observe_structural_boundaries(input, actual, succeeded, &diagnostic_codes, &mut observed);
    if succeeded {
        observe_constructs(input, actual, &mut observed);
    }
    observed
}

fn observe_diagnostic_boundaries(
    operation: ConformanceOperation,
    code: DiagnosticCode,
    observed: &mut BTreeSet<String>,
) {
    let boundaries: &[&str] = match code {
        DiagnosticCode::CanonicalizationResourceExhausted => &["canonical.resource_failure"],
        DiagnosticCode::CrossPackageReference if operation == ConformanceOperation::Coverage => {
            &["artifact.cross_package"]
        }
        DiagnosticCode::DuplicateArtifactTrace if operation == ConformanceOperation::Coverage => {
            &["artifact.duplicate"]
        }
        DiagnosticCode::OrphanedRequirementReference
            if operation == ConformanceOperation::Coverage =>
        {
            &["artifact.missing"]
        }
        DiagnosticCode::StaleRequirementRevision if operation == ConformanceOperation::Coverage => {
            &["artifact.stale", "revision.stale"]
        }
        DiagnosticCode::StaleRequirementRevision => &["revision.stale"],
        _ => &[],
    };
    observed.extend(
        boundaries
            .iter()
            .map(|boundary| format!("boundary:{boundary}")),
    );
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum ObservedTypeKind {
    Collection,
    Integer,
    Rational,
}

impl ObservedTypeKind {
    #[ix_trace_rs::string_edge]
    fn from_wire(kind: &str) -> Option<Self> {
        match kind {
            "collection" => Some(Self::Collection),
            "integer" => Some(Self::Integer),
            "rational" => Some(Self::Rational),
            _ => None,
        }
    }
}

fn observe_structural_boundaries(
    input: &Value,
    actual: &Value,
    succeeded: bool,
    diagnostic_codes: &BTreeSet<&str>,
    output: &mut BTreeSet<String>,
) {
    let mut record = |token: &'static str| {
        if structural_boundary_observed(token, actual, succeeded, diagnostic_codes) {
            output.insert(token.to_owned());
        }
    };
    if let Some(document) = input.get("document_json").and_then(Value::as_str) {
        let depth = crate::limits::json_nesting_depth(document.as_bytes());
        if depth == MAX_WIRE_JSON_DEPTH {
            record("boundary:wire.depth.maximum");
        }
        if depth > MAX_WIRE_JSON_DEPTH {
            record("boundary:wire.depth.over_maximum");
        }
    }
    let mut pending = vec![(input, 1_u32)];
    let mut semantic_nodes = 0_u32;
    while let Some((value, depth)) = pending.pop() {
        match value {
            Value::Array(values) => {
                if values.len() == MAX_SEMANTIC_COLLECTION_ITEMS as usize {
                    record("boundary:semantic_collection.maximum");
                    record("boundary:collection.maximum");
                }
                if values.len() > MAX_SEMANTIC_COLLECTION_ITEMS as usize {
                    record("boundary:semantic_collection.over_maximum");
                    record("boundary:collection.over_maximum");
                }
                pending.extend(values.iter().map(|value| (value, depth + 1)));
            }
            Value::Object(object) => {
                if let (Some(start), Some(end)) = (object.get("start"), object.get("end")) {
                    let start_offset = start.get("byte_offset").and_then(Value::as_u64);
                    let end_offset = end.get("byte_offset").and_then(Value::as_u64);
                    if start_offset
                        .zip(end_offset)
                        .is_some_and(|(start, end)| start > end)
                    {
                        record("boundary:source_span.reversed");
                    }
                }
                if let Some(version) = object.get("schema_version").or_else(|| {
                    (object.contains_key("major") && object.contains_key("minor")).then_some(value)
                }) {
                    match (
                        version.get("major").and_then(Value::as_u64),
                        version.get("minor").and_then(Value::as_u64),
                    ) {
                        (Some(1), Some(1)) => {
                            record("boundary:schema.1_1");
                        }
                        (Some(0), _) => {
                            record("boundary:schema.zero_major");
                        }
                        (Some(1), Some(_)) => {
                            record("boundary:schema.unsupported_minor");
                        }
                        (Some(_), _) => {
                            record("boundary:schema.unknown_major");
                        }
                        _ => {}
                    }
                }
                if object.get("line").and_then(Value::as_u64) == Some(1)
                    && object.get("column").and_then(Value::as_u64) == Some(1)
                    && object.get("byte_offset").and_then(Value::as_u64) == Some(0)
                {
                    record("boundary:source_span.minimum");
                }
                if let Some(kind) = object
                    .get("kind")
                    .and_then(Value::as_str)
                    .and_then(ObservedTypeKind::from_wire)
                {
                    if kind == ObservedTypeKind::Collection {
                        match object.get("maximum_items").and_then(Value::as_u64) {
                            Some(0) => {
                                record("boundary:collection.minimum");
                            }
                            Some(1) => {
                                record("boundary:collection.minimum");
                            }
                            Some(value) if value == u32::MAX as u64 => {
                                record("boundary:collection.declared_maximum");
                            }
                            Some(value) if value > u32::MAX as u64 => {
                                record("boundary:collection.declared_out_of_range");
                            }
                            _ => {}
                        }
                    }
                    if kind == ObservedTypeKind::Integer {
                        if decimal_member(object, "minimum") == Some(i128::from(i64::MIN)) {
                            record("boundary:integer.minimum");
                        }
                        if decimal_member(object, "maximum") == Some(i128::from(i64::MAX)) {
                            record("boundary:integer.maximum");
                        }
                        let minimum = decimal_member(object, "minimum");
                        let maximum = decimal_member(object, "maximum");
                        if minimum.zip(maximum).is_some_and(|(minimum, maximum)| {
                            minimum > maximum
                                || (object.get("domain").and_then(Value::as_str)
                                    == Some("unsigned")
                                    && minimum < 0)
                        }) {
                            record("boundary:integer.out_of_range");
                        }
                    }
                    if kind == ObservedTypeKind::Rational
                        && decimal_member(object, "maximum_denominator")
                            == Some(i128::from(i64::MAX))
                    {
                        record("boundary:rational.maximum_denominator");
                    }
                    if kind == ObservedTypeKind::Rational
                        && decimal_member(object, "maximum_denominator") == Some(0)
                    {
                        record("boundary:rational.zero_denominator");
                    }
                }
                if object.contains_key("node") {
                    semantic_nodes = semantic_nodes.saturating_add(1);
                    if object.get("node").and_then(Value::as_str) == Some("text_literal") {
                        let text = object.get("value").and_then(Value::as_str).unwrap_or("");
                        let length = text.chars().count();
                        if length == crate::MAX_TEXT_LENGTH as usize {
                            record("boundary:text.maximum");
                        }
                        if length > crate::MAX_TEXT_LENGTH as usize {
                            record("boundary:text.over_maximum");
                        }
                        if text.chars().any(char::is_control) {
                            record("boundary:canonical.escape_controls");
                        }
                    }
                    if object.get("node").and_then(Value::as_str) == Some("rational_literal") {
                        if let (Some(numerator), Some(denominator)) = (
                            decimal_member(object, "numerator"),
                            decimal_member(object, "denominator"),
                        ) {
                            if denominator != 0 && numerator % denominator == 0 {
                                record("boundary:rational.normalized");
                            }
                            if denominator == 0 {
                                record("boundary:rational.zero_denominator");
                            }
                        }
                    }
                    if object.get("node").and_then(Value::as_str) == Some("collection_literal") {
                        let items = object.get("items").and_then(Value::as_array);
                        let maximum = object
                            .get("value_type")
                            .and_then(|value| value.get("maximum_items"))
                            .and_then(Value::as_u64);
                        if items
                            .zip(maximum)
                            .is_some_and(|(items, maximum)| items.len() as u64 > maximum)
                        {
                            record("boundary:collection.declared_out_of_range");
                        }
                    }
                }
                pending.extend(object.values().map(|value| (value, depth + 1)));
            }
            _ => {}
        }
    }
    if semantic_nodes == crate::MAX_EXPRESSION_NODES {
        record("boundary:expression.nodes.maximum");
    }
    if semantic_nodes > crate::MAX_EXPRESSION_NODES {
        record("boundary:expression.nodes.over_maximum");
    }
    let expression_depth = expression_depth(input);
    if expression_depth == MAX_SEMANTIC_DEPTH {
        record("boundary:expression.depth.maximum");
    }
    if expression_depth > MAX_SEMANTIC_DEPTH {
        record("boundary:expression.depth.over_maximum");
    }
    let type_depth = type_depth(input);
    if type_depth == MAX_SEMANTIC_DEPTH {
        record("boundary:type.depth.maximum");
    }
    if type_depth > MAX_SEMANTIC_DEPTH {
        record("boundary:type.depth.over_maximum");
    }
    match expression_semantic_nodes(input) {
        Some(nodes) if nodes == MAX_SEMANTIC_NODES => {
            record("boundary:semantic.nodes.maximum");
        }
        Some(nodes) if nodes > MAX_SEMANTIC_NODES => {
            record("boundary:semantic.nodes.over_maximum");
        }
        _ => {}
    }
    if actual
        .get("canonical")
        .and_then(Value::as_array)
        .is_some_and(|values| !values.is_empty())
        && has_authored_set_out_of_order(input)
    {
        record("boundary:canonical.semantic_set_order");
    }
    if actual
        .get("canonical")
        .and_then(Value::as_array)
        .is_some_and(|values| !values.is_empty())
        && has_authored_sequence(input)
    {
        record("boundary:canonical.sequence_order");
    }
    if observes_current_revision(input) {
        record("boundary:revision.current");
    }
}

/// One of the eight integer members of a fixture input, which is a decimal
/// string (FR-013-AC-5); `None` for a member that is absent or is not one.
fn decimal_member(object: &Map<String, Value>, name: &str) -> Option<i128> {
    object.get(name)?.as_str()?.parse().ok()
}

#[derive(Clone, Copy)]
enum BoundaryExpectation {
    WireDepthMaximum,
    WireDepthOverMaximum,
    Diagnostic(DiagnosticCode),
}

impl BoundaryExpectation {
    #[ix_trace_rs::string_edge]
    fn from_token(token: &str) -> Option<Self> {
        use DiagnosticCode as Code;
        match token {
            "boundary:wire.depth.maximum" => Some(Self::WireDepthMaximum),
            "boundary:wire.depth.over_maximum" => Some(Self::WireDepthOverMaximum),
            "boundary:collection.minimum" => Some(Self::Diagnostic(Code::UnboundedCollection)),
            "boundary:collection.declared_out_of_range"
            | "boundary:integer.out_of_range"
            | "boundary:rational.zero_denominator" => {
                Some(Self::Diagnostic(Code::InvalidNumericBounds))
            }
            "boundary:text.over_maximum" => Some(Self::Diagnostic(Code::TextBoundExceeded)),
            "boundary:expression.nodes.over_maximum" => {
                Some(Self::Diagnostic(Code::ExpressionTooLarge))
            }
            "boundary:collection.over_maximum"
            | "boundary:expression.depth.over_maximum"
            | "boundary:semantic.nodes.over_maximum"
            | "boundary:semantic_collection.over_maximum"
            | "boundary:type.depth.over_maximum" => {
                Some(Self::Diagnostic(Code::SemanticInputTooLarge))
            }
            "boundary:revision.stale" => Some(Self::Diagnostic(Code::StaleRequirementRevision)),
            "boundary:schema.zero_major" => Some(Self::Diagnostic(Code::InvalidSchemaVersion)),
            "boundary:schema.unknown_major" | "boundary:schema.unsupported_minor" => {
                Some(Self::Diagnostic(Code::UnsupportedSchemaVersion))
            }
            "boundary:source_span.reversed" => Some(Self::Diagnostic(Code::InvalidSourceSpan)),
            _ => None,
        }
    }
}

fn structural_boundary_observed(
    token: &str,
    actual: &Value,
    succeeded: bool,
    diagnostics: &BTreeSet<&str>,
) -> bool {
    match BoundaryExpectation::from_token(token) {
        Some(BoundaryExpectation::WireDepthMaximum) => has_diagnostic_at(
            actual,
            DiagnosticCode::InvalidWireFormat.as_str(),
            "document",
        ),
        Some(BoundaryExpectation::WireDepthOverMaximum) => has_diagnostic_at(
            actual,
            DiagnosticCode::InvalidWireFormat.as_str(),
            "document.nesting",
        ),
        Some(BoundaryExpectation::Diagnostic(code)) => diagnostics.contains(code.as_str()),
        None => succeeded,
    }
}

fn has_diagnostic_at(actual: &Value, code: &str, path: &str) -> bool {
    actual
        .get("diagnostics")
        .and_then(Value::as_array)
        .is_some_and(|diagnostics| {
            diagnostics.iter().any(|diagnostic| {
                diagnostic.get("code").and_then(Value::as_str) == Some(code)
                    && diagnostic.get("path").and_then(Value::as_str) == Some(path)
            })
        })
}

fn has_authored_set_out_of_order(input: &Value) -> bool {
    let mut pending = vec![input];
    while let Some(value) = pending.pop() {
        match value {
            Value::Array(values) => pending.extend(values),
            Value::Object(object) => {
                for key in ["requirements", "clauses", "types", "values", "functions"] {
                    if let Some(values) = object.get(key).and_then(Value::as_array) {
                        let names = values
                            .iter()
                            .filter_map(|value| {
                                value
                                    .get("id")
                                    .or_else(|| value.get("name"))
                                    .and_then(Value::as_str)
                            })
                            .collect::<Vec<_>>();
                        if names.windows(2).any(|pair| pair[0] > pair[1]) {
                            return true;
                        }
                    }
                }
                pending.extend(object.values());
            }
            _ => {}
        }
    }
    false
}

fn has_authored_sequence(input: &Value) -> bool {
    let mut pending = vec![input];
    while let Some(value) = pending.pop() {
        match value {
            Value::Array(values) => pending.extend(values),
            Value::Object(object) => {
                if object
                    .get("children")
                    .and_then(Value::as_array)
                    .is_some_and(|values| values.len() > 1)
                    || object
                        .get("items")
                        .and_then(Value::as_array)
                        .is_some_and(|values| values.len() > 1)
                {
                    return true;
                }
                pending.extend(object.values());
            }
            _ => {}
        }
    }
    false
}

fn expression_depth(input: &Value) -> u32 {
    let Some(root) = input.get("expression") else {
        return 0;
    };
    let mut maximum = 0;
    let mut pending = vec![(root, 1_u32)];
    while let Some((value, depth)) = pending.pop() {
        if value.get("node").is_none() {
            continue;
        }
        maximum = maximum.max(depth);
        if let Some(object) = value.as_object() {
            for child in object.values() {
                match child {
                    Value::Object(_) if child.get("node").is_some() => {
                        pending.push((child, depth + 1));
                    }
                    Value::Array(values) => pending.extend(
                        values
                            .iter()
                            .filter(|value| value.get("node").is_some())
                            .map(|value| (value, depth + 1)),
                    ),
                    _ => {}
                }
            }
        }
    }
    maximum
}

fn type_depth(input: &Value) -> u32 {
    let mut maximum = 0;
    let mut pending = Vec::new();
    collect_type_roots(input, &mut pending);
    while let Some((value, depth)) = pending.pop() {
        maximum = maximum.max(depth);
        if let Some(child) = value.get("value").or_else(|| value.get("element")) {
            if child.get("kind").is_some() {
                pending.push((child, depth + 1));
            }
        }
    }
    maximum
}

fn collect_type_roots<'a>(input: &'a Value, output: &mut Vec<(&'a Value, u32)>) {
    if let Some(value) = input.get("expected_type") {
        output.push((value, 1));
    }
    for declaration in input
        .get("values")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(value) = declaration.get("value_type") {
            output.push((value, 1));
        }
    }
    for declaration in input
        .get("types")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for field in declaration
            .get("fields")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(value) = field.get("value_type") {
                output.push((value, 1));
            }
        }
    }
    for declaration in input
        .get("functions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(value) = declaration.get("result_type") {
            output.push((value, 1));
        }
        for parameter in declaration
            .get("parameters")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(value) = parameter.get("value_type") {
                output.push((value, 1));
            }
        }
    }
    if let Some(expression) = input.get("expression") {
        let mut pending = vec![expression];
        while let Some(value) = pending.pop() {
            if value.get("node").is_none() {
                continue;
            }
            if let Some(value_type) = value.get("value_type") {
                output.push((value_type, 1));
            }
            if let Some(object) = value.as_object() {
                for child in object.values() {
                    match child {
                        Value::Object(_) if child.get("node").is_some() => pending.push(child),
                        Value::Array(values) => pending
                            .extend(values.iter().filter(|value| value.get("node").is_some())),
                        _ => {}
                    }
                }
            }
        }
    }
}

fn expression_semantic_nodes(input: &Value) -> Option<u32> {
    let mut nodes = count_expression_nodes(input.get("expression")?);
    let types = input.get("types")?.as_array()?;
    let values = input.get("values")?.as_array()?;
    let functions = input.get("functions")?.as_array()?;
    for declaration in types {
        nodes = nodes.saturating_add(1);
        nodes = nodes.saturating_add(
            declaration
                .get("variants")
                .or_else(|| declaration.get("fields"))
                .and_then(Value::as_array)
                .map_or(0, |values| u32::try_from(values.len()).unwrap_or(u32::MAX)),
        );
    }
    nodes = nodes.saturating_add(u32::try_from(values.len()).unwrap_or(u32::MAX));
    nodes = nodes.saturating_add(
        functions
            .iter()
            .map(|function| {
                1 + function
                    .get("parameters")
                    .and_then(Value::as_array)
                    .map_or(0, |values| u32::try_from(values.len()).unwrap_or(u32::MAX))
            })
            .sum::<u32>(),
    );
    let mut roots = Vec::new();
    collect_type_roots(input, &mut roots);
    for (root, _) in roots {
        nodes = nodes.saturating_add(count_type_nodes(root));
    }
    Some(nodes)
}

fn count_expression_nodes(root: &Value) -> u32 {
    let mut nodes = 0_u32;
    let mut pending = vec![root];
    while let Some(value) = pending.pop() {
        if value.get("node").is_none() {
            continue;
        }
        nodes = nodes.saturating_add(1);
        if let Some(object) = value.as_object() {
            for child in object.values() {
                match child {
                    Value::Object(_) if child.get("node").is_some() => pending.push(child),
                    Value::Array(values) => {
                        pending.extend(values.iter().filter(|value| value.get("node").is_some()))
                    }
                    _ => {}
                }
            }
        }
    }
    nodes
}

fn count_type_nodes(root: &Value) -> u32 {
    let mut nodes = 0_u32;
    let mut current = Some(root);
    while let Some(value) = current {
        nodes = nodes.saturating_add(1);
        current = value
            .get("value")
            .or_else(|| value.get("element"))
            .filter(|value| value.get("kind").is_some());
    }
    nodes
}

fn observes_current_revision(input: &Value) -> bool {
    let Some(package) = input
        .get("package")
        .or_else(|| input.get("id").is_some().then_some(input))
    else {
        return false;
    };
    let Some(requirements) = package.get("requirements").and_then(Value::as_array) else {
        return false;
    };
    requirements
        .iter()
        .any(|requirement| requirement.get("revision").and_then(Value::as_u64) == Some(1))
}

fn observe_constructs(input: &Value, actual: &Value, observed: &mut BTreeSet<String>) {
    let expression_nodes = [
        "boolean_literal",
        "integer_literal",
        "rational_literal",
        "text_literal",
        "enum_literal",
        "option_none",
        "option_some",
        "record_literal",
        "collection_literal",
        "value_reference",
        "local_reference",
        "field_access",
        "is_present",
        "unwrap",
        "length",
        "index",
        "call",
        "numeric",
        "numeric_negate",
        "compare",
        "boolean_not",
        "boolean",
        "quantifier",
    ];
    let type_kinds = [
        "boolean",
        "integer",
        "rational",
        "text",
        "enum",
        "record",
        "option",
        "collection",
    ];
    let clause_kinds = [
        "precondition",
        "postcondition",
        "invariant",
        "assertion",
        "case",
        "information",
    ];
    let execution_kinds = ["pre", "post", "initialization", "handler"];
    let mut pending = vec![input, actual];
    while let Some(value) = pending.pop() {
        match value {
            Value::Array(values) => pending.extend(values),
            Value::Object(object) => {
                if let Some(node) = object.get("node").and_then(Value::as_str) {
                    if expression_nodes.contains(&node) {
                        observed.insert(format!("construct:expression.{node}"));
                    } else if matches!(node, "literal" | "reference" | "composite") {
                        observed.insert(format!("construct:reference_body.{node}"));
                    }
                }
                if let Some(kind) = object.get("kind").and_then(Value::as_str) {
                    if type_kinds.contains(&kind) {
                        observed.insert(format!("construct:type.{kind}"));
                    }
                    if clause_kinds.contains(&kind) && object.contains_key("body") {
                        observed.insert(format!("construct:clause_kind.{kind}"));
                    }
                    if execution_kinds.contains(&kind)
                        && (object.contains_key("operation") || object.contains_key("name"))
                    {
                        observed.insert(format!("construct:execution.{kind}"));
                    }
                    if matches!(kind, "shallow" | "deep") && object.len() == 1 {
                        observed.insert(format!("construct:artifact.depth.{kind}"));
                    }
                }
                pending.extend(object.values());
            }
            _ => {}
        }
    }
    if let Some(types) = input.get("types").and_then(Value::as_array) {
        for declaration in types {
            if let Some(kind) = declaration.get("kind").and_then(Value::as_str) {
                observed.insert(format!("construct:declaration.{kind}"));
            }
        }
    }
    if let Some(values) = input.get("values").and_then(Value::as_array) {
        for declaration in values {
            if let Some(kind) = declaration.get("kind").and_then(Value::as_str) {
                observed.insert(format!("construct:declaration.{kind}"));
            }
        }
    }
    if input
        .get("functions")
        .and_then(Value::as_array)
        .is_some_and(|values| !values.is_empty())
    {
        observed.insert("construct:declaration.function".to_owned());
    }
    if let Some(dependencies) = actual.get("dependencies").and_then(Value::as_array) {
        for dependency in dependencies {
            if let Some(kind) = dependency.get("kind").and_then(Value::as_str) {
                observed.insert(format!("construct:dependency.kind.{kind}"));
            }
        }
    }
    if let Some(coverage) = actual.get("coverage") {
        for collection in ["requirements", "artifacts"] {
            if let Some(rows) = coverage.get(collection).and_then(Value::as_array) {
                for row in rows {
                    if let Some(class) = row.get("class").and_then(Value::as_str) {
                        observed.insert(format!("construct:coverage.class.{class}"));
                    }
                }
            }
        }
    }
}

fn expand_canonical_paths(
    root: &Path,
    value: &mut Value,
    budget: &mut ReadBudget,
) -> Result<(), RunnerError> {
    match value {
        Value::Array(values) => {
            for value in values {
                expand_canonical_paths(root, value, budget)?;
            }
        }
        Value::Object(object) => {
            if let Some(path) = object.remove("bytes_path") {
                let path = path.as_str().ok_or_else(|| {
                    RunnerError::new(
                        RunnerErrorCode::InvalidCorpus,
                        "bytes_path",
                        "canonical path is malformed",
                    )
                })?;
                let bytes = read_relative(root, path, "canonical.bytes_path", budget)?;
                let text = String::from_utf8(bytes).map_err(|_| {
                    RunnerError::new(
                        RunnerErrorCode::InvalidCorpus,
                        "canonical.bytes_path",
                        "canonical bytes are not UTF-8",
                    )
                })?;
                object.insert("bytes".to_owned(), Value::String(text));
            }
            for value in object.values_mut() {
                expand_canonical_paths(root, value, budget)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn execute(operation: ConformanceOperation, input: Value) -> Value {
    match operation {
        ConformanceOperation::Package => execute_package(input),
        ConformanceOperation::Expression => crate::wire::execute_expression(input),
        ConformanceOperation::Coverage => execute_coverage(input),
    }
}

fn execute_package(input: Value) -> Value {
    if let Some(document) = input.get("document_json").and_then(Value::as_str) {
        return match ContractPackage::from_json_str(document, ValidationOptions::strict()) {
            Ok(package) => match package_actual(&package, u64::MAX) {
                Ok(value) => value,
                Err(diagnostic) => invalid_actual(vec![diagnostic]),
            },
            Err(diagnostics) => invalid_actual(diagnostics),
        };
    }
    let (package_input, clause_resolutions, maximum_bytes) = if input.get("package").is_some() {
        let request: PackageProbeInput = match serde_json::from_value(input) {
            Ok(request) => request,
            Err(_) => return invalid_wire_actual("package"),
        };
        (
            request.package,
            request.clause_resolutions,
            request.canonical_maximum_bytes.unwrap_or(u64::MAX),
        )
    } else {
        (input, Vec::new(), u64::MAX)
    };
    match parse_package(&package_input) {
        Ok(package) => {
            let diagnostics = clause_resolutions
                .iter()
                .filter_map(|reference| package.resolve_clause(reference, None).err())
                .collect::<Vec<_>>();
            if !diagnostics.is_empty() {
                return invalid_actual(diagnostics);
            }
            match package_actual(&package, maximum_bytes) {
                Ok(value) => value,
                Err(diagnostic) => invalid_actual(vec![diagnostic]),
            }
        }
        Err(diagnostics) => invalid_actual(diagnostics),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PackageProbeInput {
    package: Value,
    #[serde(default)]
    clause_resolutions: Vec<ClauseRef>,
    #[serde(default)]
    canonical_maximum_bytes: Option<u64>,
}

fn parse_package(input: &Value) -> Result<ContractPackage<ReferenceBody>, Vec<Diagnostic>> {
    serde_json::to_string(input)
        .map_err(|_| {
            vec![Diagnostic::error(
                DiagnosticCode::InvalidWireFormat,
                "package cannot be encoded",
                "document",
            )]
        })
        .and_then(|value| ContractPackage::from_json_str(&value, ValidationOptions::strict()))
}

fn package_actual(
    package: &ContractPackage<ReferenceBody>,
    maximum_bytes: u64,
) -> Result<Value, Diagnostic> {
    let mut canonical = vec![canonical_value(
        "package",
        package.canonical_package_with_limit(CanonicalProfile::V1, maximum_bytes)?,
    )?];
    let mut requirements = package.requirements().iter().collect::<Vec<_>>();
    requirements.sort_by(|left, right| left.id().as_str().cmp(right.id().as_str()));
    let mut dependencies = BTreeSet::new();
    for requirement in requirements {
        canonical.push(canonical_value(
            &format!("requirement:{}", requirement.id().as_str()),
            package.canonical_requirement_with_limit(
                requirement,
                CanonicalProfile::V1,
                maximum_bytes,
            )?,
        )?);
        let mut clauses = requirement.clauses().iter().collect::<Vec<_>>();
        clauses.sort_by(|left, right| left.id().as_str().cmp(right.id().as_str()));
        for clause in clauses {
            canonical.push(canonical_value(
                &format!(
                    "clause:{}:{}",
                    requirement.id().as_str(),
                    clause.id().as_str()
                ),
                package.canonical_clause_with_limit(
                    requirement,
                    clause,
                    CanonicalProfile::V1,
                    maximum_bytes,
                )?,
            )?);
            dependencies.extend(clause.dependencies());
        }
    }
    Ok(json!({
        "valid": true,
        "diagnostics": [],
        "canonical": canonical,
        "dependencies": dependencies,
    }))
}

pub(crate) fn canonical_value(
    identity: &str,
    output: CanonicalOutput,
) -> Result<Value, Diagnostic> {
    let bytes = std::str::from_utf8(output.bytes().as_slice()).map_err(|_| {
        Diagnostic::error(
            DiagnosticCode::InvalidWireFormat,
            "canonical output is not UTF-8",
            "canonical",
        )
    })?;
    Ok(json!({
        "identity": identity,
        "kind": output.kind().as_str(),
        "bytes": bytes,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CoverageInput {
    package: Value,
    traces: Vec<WireArtifactTrace>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireArtifactTrace {
    artifact_id: String,
    source: SourceSpan,
    target: RequirementRef,
    target_span: SourceSpan,
    depth: WireTraceDepth,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum WireTraceDepth {
    Shallow,
    Deep,
}

impl WireArtifactTrace {
    fn validate(self) -> Result<ArtifactTrace, Diagnostic> {
        let artifact_id = ArtifactId::new(self.artifact_id)?;
        Ok(match self.depth {
            WireTraceDepth::Shallow => {
                ArtifactTrace::shallow(artifact_id, self.source, self.target, self.target_span)
            }
            WireTraceDepth::Deep => {
                ArtifactTrace::deep(artifact_id, self.source, self.target, self.target_span)
            }
        })
    }
}

fn execute_coverage(input: Value) -> Value {
    let request: CoverageInput = match serde_json::from_value(input) {
        Ok(request) => request,
        Err(_) => return invalid_wire_actual("coverage"),
    };
    let package = match parse_package(&request.package) {
        Ok(package) => package,
        Err(diagnostics) => return coverage_invalid_actual(diagnostics),
    };
    let traces = match request
        .traces
        .into_iter()
        .map(WireArtifactTrace::validate)
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(traces) => traces,
        Err(diagnostic) => return coverage_invalid_actual(vec![diagnostic]),
    };
    match classify_coverage(&package, &traces) {
        Ok(result) => json!({
            "diagnostics": diagnostics_value(result.diagnostics()),
            "coverage": result.report(),
        }),
        Err(diagnostic) => coverage_invalid_actual(vec![diagnostic]),
    }
}

fn invalid_wire_actual(path: &'static str) -> Value {
    invalid_actual(vec![Diagnostic::error(
        DiagnosticCode::InvalidWireFormat,
        "operation input cannot be decoded",
        path,
    )])
}

fn invalid_actual(diagnostics: Vec<Diagnostic>) -> Value {
    json!({
        "valid": false,
        "diagnostics": diagnostics_value(&diagnostics),
        "canonical": [],
        "dependencies": [],
    })
}

fn coverage_invalid_actual(diagnostics: Vec<Diagnostic>) -> Value {
    json!({
        "diagnostics": diagnostics_value(&diagnostics),
        "coverage": null,
    })
}

pub(crate) fn diagnostics_value(diagnostics: &[Diagnostic]) -> Value {
    Value::Array(
        diagnostics
            .iter()
            .map(|diagnostic| {
                let mut value = Map::new();
                value.insert("code".to_owned(), json!(diagnostic.code));
                value.insert("severity".to_owned(), json!(diagnostic.severity));
                value.insert("path".to_owned(), json!(diagnostic.path));
                if let Some(span) = &diagnostic.span {
                    value.insert("span".to_owned(), json!(span));
                }
                if !diagnostic.related.is_empty() {
                    value.insert("related".to_owned(), json!(diagnostic.related));
                }
                if let Some(kind) = diagnostic.obligation_kind {
                    value.insert("obligation_kind".to_owned(), json!(kind));
                }
                Value::Object(value)
            })
            .collect(),
    )
}

fn mismatch_kinds(actual: &Value, expected: &Value) -> Vec<&'static str> {
    let mut kinds = Vec::new();
    if field(actual, "valid") != field(expected, "valid") {
        kinds.push("validity");
    }
    if field(actual, "diagnostics") != field(expected, "diagnostics") {
        kinds.push("diagnostics");
    }
    if canonical_projection(actual, "bytes") != canonical_projection(expected, "bytes") {
        kinds.push("canonical_bytes");
    }
    if field(actual, "dependencies") != field(expected, "dependencies") {
        kinds.push("dependencies");
    }
    if field(actual, "coverage") != field(expected, "coverage") {
        kinds.push("coverage");
    }
    kinds
}

fn field<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    value.as_object().and_then(|value| value.get(name))
}

fn canonical_projection(value: &Value, selected: &str) -> Value {
    let Some(values) = field(value, "canonical").and_then(Value::as_array) else {
        return Value::Null;
    };
    Value::Array(
        values
            .iter()
            .map(|value| {
                json!({
                    "identity": field(value, "identity"),
                    "kind": field(value, "kind"),
                    selected: field(value, selected),
                })
            })
            .collect(),
    )
}
