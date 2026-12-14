//! Actual selected-document intake, including ownership after document release.

use super::*;

fn source(path: &str) -> Value {
    json!({"source": {"sourceIdentity": WIDGET, "path": path,
        "startLine": 9007199254740992_u64, "startColumn": 7, "endColumn": 3}})
}

fn expected_source(path: &str) -> IntakeDeclarationOrigin {
    IntakeDeclarationOrigin::Source {
        source_identity: WIDGET.into(),
        path: path.into(),
        start_line: 9007199254740992,
        start_column: 7,
        end_line: None,
        end_column: Some(3),
    }
}

fn selected(document: Value, work: u64) -> (Result<DomainModel, SelectionFailure>, u64) {
    let bytes = serde_json::to_vec(&document).expect("authored bytes");
    let mut evidence = CheckedPackageEvidence::new();
    evidence
        .insert_domain_package_document("acme/orders", bytes)
        .expect("first domain evidence insertion succeeds");
    let mut meter = WorkMeter::new(work);
    let result = admit_selection(
        "acme/orders",
        "checked",
        &evidence,
        &mut Budget::new(&mut meter, 3, BYTES),
        &crate::checked_package::v2::model_members::UnitRefs::default(),
    )
    .map(|(model, _)| model);
    // Both this input and intake's own parsed document are gone before assertions.
    filament_canonical::drop_value(document);
    (result, meter.consumed())
}

fn refusal(document: Value) -> SelectionRefusal {
    match selected(document, u64::MAX).0 {
        Err(SelectionFailure::Refused(refusal)) => *refusal,
        other => panic!("expected actual intake refusal, got {other:?}"),
    }
}

#[trace("FR-379-AC-5")]
#[test]
fn selected_invalid_clause_languages_refuse_at_their_original_member() {
    for language in [
        "quire", "fsl", "Filament", "QUIRE", "", "unknown", "Acme:tla", "acme:", "a:b:c",
    ] {
        for mixed in [false, true] {
            let mut owner = object_type(WIDGET, &[], vec![]);
            owner["clauses"] = json!([
                {"clauseId":"Old", "language":language, "text":"original body"}
            ]);
            let identity = format!("{WIDGET}/Old");
            owner["clauses"][0]["identity"] = json!(identity);
            owner["clauses"][0]["origin"] = source("clause.md");
            if mixed {
                owner["clauses"].as_array_mut().unwrap().push(json!({
                    "identity":format!("{WIDGET}/New"), "clauseId":"New", "language":"filament", "text":"new body"
                }));
            }
            let refused = refusal(document(vec![owner]));
            assert_eq!(refused.refusal, ModelRefusal::malformed());
            assert_eq!(
                refused.declaration_identity.as_deref(),
                Some(identity.as_str())
            );
            assert_eq!(
                refused.declaration_origin,
                Some(expected_source("clause.md"))
            );
            assert_eq!(
                refused.document_pointer.as_ref().map(|path| path.as_str()),
                Some("/types/0/clauses/0/language")
            );
            assert_eq!(
                refused.declaration_path,
                Some(SegPath::from_slice(&[
                    Segment::Name("clauses"),
                    Segment::Index(0),
                    Segment::Name("language")
                ]))
            );
        }
    }
}

fn bad_type(origin: Value) -> Value {
    let mut node = object_type("ix://acme/orders/bad.id", &[], vec![]);
    node["origin"] = origin;
    node
}

/// Selected type and population artifact ids use FR-154's artifact grammar.
#[trace("TC-048", "FR-038-AC-174")]
#[test]
fn selected_artifact_ids_admit_hyphens_and_reject_other_punctuation() {
    const OBJECT: &str = "ix://acme/orders/Widget-type";
    const POPULATION: &str = "ix://acme/orders/widgets-second";
    let mut input = document(vec![object_type(OBJECT, &[], vec![])]);
    input["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind": {"module": "acme/orders", "name": "population"},
            "construct": {"meaning": "filament.meaning.model.population/v1"}
        }));
    input["populations"] = json!([{
        "identity": POPULATION,
        "kind": {"module": "acme/orders", "name": "population"},
        "members": [OBJECT], "extent": "closed"
    }]);
    let model = selected(input.clone(), u64::MAX)
        .0
        .expect("hyphenated artifact ids admit");
    assert!(model.object_types.get(OBJECT).is_some());
    assert!(model.populations.contains(POPULATION));
    assert!(model
        .population_members
        .get(POPULATION)
        .expect("population members")
        .contains(OBJECT));

    input["populations"][0]["identity"] = json!("ix://acme/orders/widgets.second");
    assert_eq!(refusal(input).refusal, ModelRefusal::malformed());
}

/// The member name refused at `path`, naming `identity`.
fn assert_member_name_refusal(input: Value, identity: &str, path: &[Segment]) {
    let refused = refusal(input);
    assert_eq!(refused.refusal, ModelRefusal::malformed());
    assert_eq!(refused.declaration_identity.as_deref(), Some(identity));
    assert_eq!(refused.declaration_path, Some(SegPath::from_slice(path)));
}

/// A field, operation or parameter name is FR-154's member name, the last
/// segment of its identity; a hyphen is valid only in the owner's artifact id.
#[trace("TC-235", "FR-154-AC-20")]
#[test]
fn selected_member_names_refuse_hyphens_and_other_non_member_names() {
    const OWNER: &str = "ix://acme/orders/Widget-type";
    const INTEGER: &str = "ix://filament/native/Integer";
    let operation = |name: &str, param: Value| json!({"identity": format!("{OWNER}/{name}"), "name": name, "params": [param]});
    let param = |identity: &str| {
        json!({"identity": identity, "name": "created_at", "presence":"required", "typeRef": INTEGER,
            "multiplicity": multiplicity(1, Some(1))})
    };
    let with = |fields: Vec<Value>, operations: Vec<Value>| {
        let mut owner = object_type(OWNER, &[], fields);
        owner["operations"] = json!(operations);
        document(vec![owner])
    };
    let fields_name = [
        Segment::Name("fields"),
        Segment::Index(0),
        Segment::Name("name"),
    ];
    let operations_name = [
        Segment::Name("operations"),
        Segment::Index(0),
        Segment::Name("name"),
    ];

    let model = selected(
        with(
            vec![field(OWNER, "field_name", INTEGER)],
            vec![operation(
                "reset_all",
                param(&format!("{OWNER}/reset_all/created_at")),
            )],
        ),
        u64::MAX,
    )
    .0
    .expect("member names admit");
    assert!(model.object_types.get(OWNER).is_some());

    assert_member_name_refusal(
        with(vec![field(OWNER, "field-name", INTEGER)], vec![]),
        &format!("{OWNER}/field-name"),
        &fields_name,
    );
    let mut hyphenated_field = field(OWNER, "created_at", INTEGER);
    hyphenated_field["identity"] = json!(format!("{OWNER}/created-at"));
    assert_member_name_refusal(
        with(vec![hyphenated_field], vec![]),
        &format!("{OWNER}/created-at"),
        &fields_name,
    );
    let mut hyphenated_operation =
        operation("reset_all", param(&format!("{OWNER}/reset-all/created_at")));
    hyphenated_operation["identity"] = json!(format!("{OWNER}/reset-all"));
    assert_member_name_refusal(
        with(vec![], vec![hyphenated_operation]),
        &format!("{OWNER}/reset-all"),
        &operations_name,
    );
    for name in [None, Some(json!(42)), Some(json!(""))] {
        let mut declared = field(OWNER, "created_at", INTEGER);
        match name {
            Some(name) => declared["name"] = name,
            None => {
                declared.as_object_mut().expect("field").remove("name");
            }
        }
        assert_member_name_refusal(
            with(vec![declared], vec![]),
            &format!("{OWNER}/created_at"),
            &fields_name,
        );
    }
    assert_member_name_refusal(
        with(vec![field(OWNER, "_tmp", INTEGER)], vec![]),
        &format!("{OWNER}/_tmp"),
        &fields_name,
    );
    assert_member_name_refusal(
        with(
            vec![],
            vec![operation(
                "reset-all",
                param(&format!("{OWNER}/reset-all/created_at")),
            )],
        ),
        &format!("{OWNER}/reset-all"),
        &operations_name,
    );
    assert_member_name_refusal(
        with(
            vec![],
            vec![operation(
                "_tmp",
                param(&format!("{OWNER}/_tmp/created_at")),
            )],
        ),
        &format!("{OWNER}/_tmp"),
        &operations_name,
    );
    assert_member_name_refusal(
        with(
            vec![],
            vec![operation(
                "reset_all",
                param(&format!("{OWNER}/reset_all/created-at")),
            )],
        ),
        &format!("{OWNER}/reset_all"),
        &[
            Segment::Name("operations"),
            Segment::Index(0),
            Segment::Name("params"),
            Segment::Index(0),
            Segment::Name("name"),
        ],
    );
}

/// The repeated-identity refusal at `path`, naming `identity` with no origin.
fn assert_repeated_member_refusal(input: Value, identity: &str, path: &[Segment]) {
    let refused = refusal(input);
    assert_eq!(
        refused.refusal,
        ModelRefusal::new(Code::InvalidModelBinding, Cause::ConflictingBinding)
    );
    assert_eq!(refused.declaration_identity.as_deref(), Some(identity));
    assert_eq!(refused.declaration_path, Some(SegPath::from_slice(path)));
    assert_eq!(refused.declaration_origin, None);
}

/// Two fields, two operations, or a field and an operation of one owner that
/// share an identity refuse once as a conflicting binding at the later member,
/// the operation for a field and an operation, and the member-name check
/// does not run on a repeated member.
#[trace("TC-234", "FR-154-AC-13")]
#[test]
fn selected_repeated_field_and_operation_identities_refuse_at_later_member() {
    const OWNER: &str = "ix://acme/orders/Widget";
    const OTHER: &str = "ix://acme/orders/Gadget";
    const INTEGER: &str = "ix://filament/native/Integer";
    let shared = format!("{OWNER}/a");
    let operation =
        |identity: &str, name: &str| json!({"identity": identity, "name": name, "params": []});
    let with = |fields: Vec<Value>, operations: Vec<Value>| {
        let mut owner = object_type(OWNER, &[], fields);
        owner["operations"] = json!(operations);
        owner
    };
    let renamed = |name: &str| {
        let mut declared = field(OWNER, name, INTEGER);
        declared["identity"] = json!(shared);
        declared
    };
    let fields_1 = [Segment::Name("fields"), Segment::Index(1)];
    let operations_1 = [Segment::Name("operations"), Segment::Index(1)];
    let operations_0 = [Segment::Name("operations"), Segment::Index(0)];

    let distinct = selected(
        document(vec![
            with(
                vec![field(OWNER, "a", INTEGER), field(OWNER, "b", INTEGER)],
                vec![operation(&format!("{OWNER}/c"), "c")],
            ),
            object_type(OTHER, &[], vec![field(OTHER, "a", INTEGER)]),
        ]),
        u64::MAX,
    )
    .0
    .expect("distinct member identities admit");
    assert!(distinct.object_types.get(OWNER).is_some());
    assert!(distinct.object_types.get(OTHER).is_some());

    for second in ["b", "a", "_tmp"] {
        assert_repeated_member_refusal(
            document(vec![with(
                vec![field(OWNER, "a", INTEGER), renamed(second)],
                vec![],
            )]),
            &shared,
            &fields_1,
        );
    }
    for second in ["b", "a"] {
        assert_repeated_member_refusal(
            document(vec![with(
                vec![],
                vec![operation(&shared, "a"), operation(&shared, second)],
            )]),
            &shared,
            &operations_1,
        );
        assert_repeated_member_refusal(
            document(vec![with(
                vec![field(OWNER, "a", INTEGER)],
                vec![operation(&shared, second)],
            )]),
            &shared,
            &operations_0,
        );
    }

    // Three fields with one identity: each later field is refused, and the
    // first in member-path order reports.
    assert_repeated_member_refusal(
        document(vec![with(
            vec![field(OWNER, "a", INTEGER), renamed("a"), renamed("a")],
            vec![],
        )]),
        &shared,
        &fields_1,
    );
    // The first member's name check still runs, but a member-name refusal
    // follows the "Two nodes share one identity" row in FR-154's table, so
    // the repeat at `fields[1]` reports.
    let mut misnamed_first = field(OWNER, "a", INTEGER);
    misnamed_first["name"] = json!("_tmp");
    assert_repeated_member_refusal(
        document(vec![with(vec![misnamed_first, renamed("a")], vec![])]),
        &shared,
        &fields_1,
    );
}

/// A field or operation collision keeps its row in FR-154's table, after
/// the missing-name rows: an unresolved field type earlier on the same owner
/// reports first, and the repeat reports only once nothing earlier fails.
#[trace("TC-234", "FR-154-AC-13")]
#[test]
fn selected_repeated_member_identity_reports_after_missing_names() {
    const OWNER: &str = "ix://acme/orders/Widget";
    const INTEGER: &str = "ix://filament/native/Integer";
    let shared = format!("{OWNER}/b");
    let repeated = |first_type: &str| {
        document(vec![object_type(
            OWNER,
            &[],
            vec![
                field(OWNER, "a", first_type),
                field(OWNER, "b", INTEGER),
                field(OWNER, "b", INTEGER),
            ],
        )])
    };

    let refused = refusal(repeated("ix://acme/orders/Nope"));
    assert_eq!(
        refused.refusal,
        ModelRefusal::new(Code::MissingDeclaration, Cause::MissingName)
    );
    assert_eq!(
        refused.declaration_path,
        Some(SegPath::from_slice(&[
            Segment::Name("fields"),
            Segment::Index(0),
            Segment::Name("typeRef"),
        ]))
    );

    assert_repeated_member_refusal(
        repeated(INTEGER),
        &shared,
        &[Segment::Name("fields"), Segment::Index(2)],
    );
}

/// A clause, state, transition or step whose member name is also the name of
/// a field or operation of its owner shares that member's identity and
/// refuses once as a conflicting binding at its own path, naming the shared
/// identity; the same name in another owner is a distinct identity.
#[trace("TC-235", "FR-154-AC-12", "FR-154-AC-20")]
#[test]
fn selected_clause_state_transition_or_step_reusing_a_field_or_operation_name_refuses() {
    const MACHINE: &str = "ix://acme/orders/Lifecycle";
    const PROCESS: &str = "ix://acme/orders/Fulfilment";
    const OTHER: &str = "ix://acme/orders/Other";
    const INTEGER: &str = "ix://filament/native/Integer";
    let member = |owner: &str, name: &str| format!("{owner}/{name}");
    let machine = |state: &str, transition: &str, clause: &str| {
        let mut declared = specializing("Lifecycle", "machine", &[]);
        declared["fields"] = json!([field(MACHINE, "created_at", INTEGER)]);
        declared["states"] = json!([
            {"identity": member(MACHINE, "open"), "name": "open"},
            {"identity": member(MACHINE, state), "name": state},
        ]);
        declared["transitions"][0]["identity"] = json!(member(MACHINE, transition));
        declared["clauses"] = json!([{"identity": member(MACHINE, clause), "clauseId": clause,
            "language": "filament", "text": "true"}]);
        declared
    };
    let process = |step: &str| {
        let mut declared = specializing("Fulfilment", "process", &[]);
        declared["steps"][0]["identity"] = json!(member(PROCESS, step));
        declared["steps"][0]["name"] = json!(step);
        declared
    };
    let other = object_type(OTHER, &[], vec![field(OTHER, "closed", INTEGER)]);
    let at = |list: &'static str, index: usize| [Segment::Name(list), Segment::Index(index)];

    let admitted = selected(
        specializing_document(vec![
            machine("closed", "close", "Consistent"),
            process("advance"),
            other.clone(),
        ]),
        u64::MAX,
    )
    .0
    .expect("distinct member names admit, and a name reused in another owner admits");
    assert!(admitted.object_types.get(MACHINE).is_some());
    assert!(admitted.object_types.get(PROCESS).is_some());

    for (state, transition, clause, shared, path) in [
        (
            "created_at",
            "close",
            "Consistent",
            "created_at",
            at("states", 1),
        ),
        ("toggle", "close", "Consistent", "toggle", at("states", 1)),
        (
            "closed",
            "created_at",
            "Consistent",
            "created_at",
            at("transitions", 0),
        ),
        (
            "closed",
            "toggle",
            "Consistent",
            "toggle",
            at("transitions", 0),
        ),
        (
            "closed",
            "close",
            "created_at",
            "created_at",
            at("clauses", 0),
        ),
        ("closed", "close", "toggle", "toggle", at("clauses", 0)),
    ] {
        assert_repeated_member_refusal(
            specializing_document(vec![machine(state, transition, clause), other.clone()]),
            &member(MACHINE, shared),
            &path,
        );
    }
    assert_repeated_member_refusal(
        specializing_document(vec![process("run")]),
        &member(PROCESS, "run"),
        &at("steps", 0),
    );
}

/// A repeated state or step keeps FR-154's "Two nodes share one identity"
/// row, after the missing-name row: a transition naming no state reports
/// first, and the repeat reports only once nothing earlier fails.
#[trace("TC-235", "FR-154-AC-12")]
#[test]
fn selected_repeated_state_or_step_reports_after_missing_names() {
    const MACHINE: &str = "ix://acme/orders/Lifecycle";
    const PROCESS: &str = "ix://acme/orders/Fulfilment";
    let open = format!("{MACHINE}/open");
    let machine = |from: &str| {
        let mut declared = specializing("Lifecycle", "machine", &[]);
        declared["states"] = json!([
            {"identity": open, "name": "open"},
            {"identity": open, "name": "open"},
        ]);
        declared["transitions"][0]["from"] = json!(from);
        declared
    };

    let refused = refusal(specializing_document(vec![machine(&format!(
        "{MACHINE}/missing"
    ))]));
    assert_eq!(
        refused.refusal,
        ModelRefusal::new(Code::MissingDeclaration, Cause::MissingName)
    );
    assert_eq!(
        refused.declaration_path,
        Some(SegPath::from_slice(&[
            Segment::Name("transitions"),
            Segment::Index(0),
            Segment::Name("from"),
        ]))
    );

    assert_repeated_member_refusal(
        specializing_document(vec![machine(&open)]),
        &open,
        &[Segment::Name("states"), Segment::Index(1)],
    );

    let mut process = specializing("Fulfilment", "process", &[]);
    let step = process["steps"][0].clone();
    let mut repeated = step.clone();
    repeated["identity"] = json!(format!("{PROCESS}/advance_again"));
    repeated["emits"] = json!(["ix://acme/orders/Missing"]);
    process["steps"] = json!([step, repeated]);
    let refused = refusal(specializing_document(vec![process.clone()]));
    assert_eq!(
        refused.refusal,
        ModelRefusal::new(Code::MissingDeclaration, Cause::MissingName)
    );
    assert_eq!(
        refused.declaration_path,
        Some(SegPath::from_slice(&[
            Segment::Name("steps"),
            Segment::Index(1),
            Segment::Name("emits"),
            Segment::Index(0),
        ]))
    );
    process["steps"][1]["emits"] = json!([]);
    let refused = refusal(specializing_document(vec![process]));
    assert_eq!(
        refused.refusal,
        ModelRefusal::new(Code::InvalidModelBinding, Cause::ConflictingBinding)
    );
    assert_eq!(
        refused.declaration_path,
        Some(SegPath::from_slice(&[
            Segment::Name("steps"),
            Segment::Index(1)
        ]))
    );
}

#[trace("TC-048", "FR-038-AC-174", "FR-038-AC-175", "FR-038-AC-186")]
#[test]
fn tc_048_intake_retains_source_values_after_authentic_document_release() {
    let value = refusal(document(vec![bad_type(source("types/source.md"))]));
    assert_eq!(value.refusal, ModelRefusal::malformed());
    assert_eq!(value.member, None);
    assert_eq!(
        value.declaration_identity.as_deref(),
        Some("ix://acme/orders/bad.id")
    );
    assert_eq!(
        value.declaration_origin,
        Some(expected_source("types/source.md"))
    );
    // All four optional-presence combinations retain the whole typed record;
    // no paired-end or span-order rule may be invented.
    for (end_line, end_column) in [
        (None, None),
        (Some(1), None),
        (None, Some(3)),
        (Some(1), Some(3)),
    ] {
        let mut origin = source("types/end-coordinates.md");
        let members = origin["source"].as_object_mut().expect("source");
        members.remove("endColumn");
        if let Some(line) = end_line {
            members.insert("endLine".into(), json!(line));
        }
        if let Some(column) = end_column {
            members.insert("endColumn".into(), json!(column));
        }
        let retained = refusal(document(vec![bad_type(origin)]));
        assert_eq!(
            retained.declaration_origin,
            Some(IntakeDeclarationOrigin::Source {
                source_identity: WIDGET.into(),
                path: "types/end-coordinates.md".into(),
                start_line: 9007199254740992,
                start_column: 7,
                end_line,
                end_column,
            })
        );
    }
}

#[trace("TC-048", "FR-038-AC-187")]
#[test]
fn tc_048_intake_retains_generated_version_and_ordered_repeated_inputs() {
    for (generator, version, inputs) in [
        (
            GADGET,
            "1.2.3-alpha.7+build.09",
            vec![WIDGET, GADGET, WIDGET],
        ),
        (
            WIDGET,
            "1.2.3-alpha.7+Build.09",
            vec![GADGET, WIDGET, GADGET],
        ),
    ] {
        let origin = json!({"generated": {"generatorIdentity": generator,
            "generatorVersion": version, "inputIdentities": inputs}});
        // A genuine declaration reference failure, not merely a bad identity.
        let mut node = field(WIDGET, "generated", "ix://acme/orders/Missing");
        node["origin"] = origin;
        let retained = refusal(document(vec![object_type(WIDGET, &[], vec![node])]));
        assert_eq!(retained.refusal, ModelRefusal::missing_name());
        assert_eq!(
            retained.declaration_identity.as_deref(),
            Some("ix://acme/orders/Widget/generated")
        );
        assert_eq!(
            retained.declaration_origin,
            Some(IntakeDeclarationOrigin::Generated {
                generator_identity: generator.into(),
                generator_version: version.into(),
                input_identities: inputs.into_iter().map(Box::from).collect(),
            })
        );
    }
    let mut origin = source("Types/Spelling.md");
    origin["source"]["sourceIdentity"] = json!(GADGET);
    let retained = refusal(document(vec![bad_type(origin)]));
    assert_eq!(
        retained.declaration_origin,
        Some(IntakeDeclarationOrigin::Source {
            source_identity: GADGET.into(),
            path: "Types/Spelling.md".into(),
            start_line: 9007199254740992,
            start_column: 7,
            end_line: None,
            end_column: Some(3),
        })
    );
}

#[trace("TC-048", "FR-038-AC-174", "FR-038-AC-188")]
#[test]
fn tc_048_intake_retains_actual_nested_declaration_not_owner_or_missing_target() {
    let missing = "ix://acme/orders/Absent";
    let mut field_node = field(WIDGET, "field", missing);
    field_node["origin"] = source("nested/field.md");
    let mut owner = object_type(WIDGET, &[], vec![field_node]);
    owner["origin"] = source("owner.md");
    let retained = refusal(document(vec![owner]));
    assert_eq!(retained.refusal, ModelRefusal::missing_name());
    assert_eq!(
        retained.declaration_identity.as_deref(),
        Some("ix://acme/orders/Widget/field")
    );
    assert_eq!(
        retained.declaration_origin,
        Some(expected_source("nested/field.md"))
    );

    let operation = json!({"identity": "ix://acme/orders/Widget/perform", "name": "perform",
        "origin": source("nested/operation.md"), "params": [],
        "returns": {"typeRef": missing, "multiplicity": multiplicity(1, Some(1)),
            "origin": source("wrong-return-slot.md")}});
    let mut owner = object_type(WIDGET, &[], vec![]);
    owner["origin"] = source("owner.md");
    owner["operations"] = json!([operation.clone()]);
    let retained = refusal(document(vec![owner]));
    assert_eq!(
        retained.declaration_identity.as_deref(),
        Some("ix://acme/orders/Widget/perform")
    );
    assert_eq!(
        retained.declaration_origin,
        Some(expected_source("nested/operation.md"))
    );

    let mut owner = object_type(WIDGET, &[], vec![]);
    let mut operation = operation;
    operation
        .as_object_mut()
        .expect("operation")
        .remove("returns");
    operation["params"] = json!([{"identity": "ix://acme/orders/Widget/perform/argument", "name": "argument",
        "origin": source("nested/parameter.md"), "typeRef": missing,
        "multiplicity": multiplicity(1, Some(1))}]);
    owner["operations"] = json!([operation.clone()]);
    let retained = refusal(document(vec![owner.clone()]));
    assert_eq!(
        retained.declaration_identity.as_deref(),
        Some("ix://acme/orders/Widget/perform/argument")
    );
    assert_eq!(
        retained.declaration_origin,
        Some(expected_source("nested/parameter.md"))
    );
    let params = owner["operations"][0]["params"][0]
        .as_object_mut()
        .expect("parameter");
    params.remove("identity");
    params.remove("origin");
    let retained = refusal(document(vec![owner]));
    assert_eq!(retained.declaration_identity, None);
    assert_eq!(retained.declaration_origin, None);

    let mut link = relationship();
    link["origin"] = source("nested/relationship.md");
    link["targetEnd"]["type"] = json!(missing);
    let retained = refusal(relationship_document(vec![link]));
    assert_eq!(retained.declaration_identity.as_deref(), Some(LINK));
    assert_eq!(
        retained.declaration_origin,
        Some(expected_source("nested/relationship.md"))
    );

    // Each valid preceding nested list must cease to be the current context
    // before a later owner's list/supertype or operation-return defect.
    let mut valid_field = field(WIDGET, "valid", "ix://filament/native/Integer");
    valid_field["origin"] = source("wrong-field-context.md");
    let valid_param = json!({"identity":"ix://acme/orders/Widget/perform/argument", "name":"argument", "presence":"required",
        "typeRef":"ix://filament/native/Integer", "multiplicity":multiplicity(1,Some(1)),
        "origin":source("wrong-param-context.md")});
    let valid_operation = json!({"identity":"ix://acme/orders/Widget/perform", "name":"perform",
        "params":[valid_param], "origin":source("operation-reset.md")});
    let mut owner = object_type(WIDGET, &[], vec![valid_field]);
    owner["origin"] = source("owner-reset.md");
    owner["operations"] = json!(false);
    let mut after_operations = object_type(WIDGET, &[], vec![]);
    after_operations["origin"] = source("owner-reset.md");
    after_operations["operations"] = json!([valid_operation.clone()]);
    after_operations["relationships"] = json!(false);
    let mut after_relationships = relationship_document(vec![relationship()]);
    after_relationships["types"][0]["origin"] = source("owner-reset.md");
    after_relationships["types"][0]["supertypes"] = json!([missing]);
    for doc in [
        document(vec![owner]),
        document(vec![after_operations]),
        after_relationships,
    ] {
        let retained = refusal(doc);
        assert_eq!(retained.declaration_identity.as_deref(), Some(WIDGET));
        assert_eq!(
            retained.declaration_origin,
            Some(expected_source("owner-reset.md"))
        );
    }
    let mut operation = valid_operation;
    operation["returns"] = json!({"typeRef":missing,"multiplicity":multiplicity(1,Some(1))});
    let mut owner = object_type(WIDGET, &[], vec![]);
    owner["operations"] = json!([operation]);
    let retained = refusal(document(vec![owner]));
    assert_eq!(
        retained.declaration_identity.as_deref(),
        Some("ix://acme/orders/Widget/perform")
    );
    assert_eq!(
        retained.declaration_origin,
        Some(expected_source("operation-reset.md"))
    );

    // Missing actual field/operation metadata cannot acquire enclosing context.
    let mut field_node = field(WIDGET, "absent", missing);
    field_node
        .as_object_mut()
        .expect("field")
        .remove("identity");
    let mut owner = object_type(WIDGET, &[], vec![field_node]);
    owner["origin"] = source("wrong-owner.md");
    let mut operation_owner = object_type(WIDGET, &[], vec![]);
    operation_owner["origin"] = source("wrong-owner.md");
    operation_owner["operations"] = json!([{"params":[],"returns":{"typeRef":missing,
        "multiplicity":multiplicity(1,Some(1))}}]);
    for owner in [owner, operation_owner] {
        let retained = refusal(document(vec![owner]));
        assert_eq!(retained.declaration_identity, None);
        assert_eq!(retained.declaration_origin, None);
    }

    for identity in [Value::Null, json!(42)] {
        let mut node = bad_type(source("no-identity.md"));
        node["identity"] = identity;
        let retained = refusal(document(vec![node]));
        assert_eq!(retained.declaration_identity, None);
        assert_eq!(
            retained.declaration_origin,
            Some(expected_source("no-identity.md"))
        );
    }
}

#[trace("TC-048", "FR-038-AC-189", "FR-038-AC-190", "FR-038-AC-192")]
#[test]
fn tc_048_intake_group_origin_requires_every_valid_equal_candidate() {
    // Keep document parsing in the same byte-work band. An extra actual
    // declaration candidate must consume work even when every origin is absent.
    let missing_origins = |count| {
        let mut doc = document(vec![object_type(WIDGET, &[], vec![]); count]);
        doc["constructs"]
            .as_array_mut()
            .expect("constructs")
            .retain(|construct| construct["kind"]["name"] == json!("entity"));
        doc
    };
    assert!(selected(missing_origins(1), u64::MAX)
        .0
        .expect("genuine control admits")
        .object_types
        .contains_key(WIDGET));
    let two = missing_origins(2);
    let three = missing_origins(3);
    for doc in [&two, &three] {
        assert!(
            serde_json::to_vec(doc).expect("bytes").len() <= DOCUMENT_BYTES_PER_WORK,
            "same document parsing charge is required for this oracle"
        );
    }
    let (two_result, two_work) = selected(two, u64::MAX);
    let (three_result, three_work) = selected(three, u64::MAX);
    for result in [two_result, three_result] {
        let Err(SelectionFailure::Refused(retained)) = result else {
            panic!("duplicate refusal");
        };
        assert_eq!(retained.refusal.cause, Cause::ConflictingBinding);
        assert_eq!(retained.declaration_identity.as_deref(), Some(WIDGET));
        assert_eq!(retained.declaration_origin, None);
    }
    assert!(
        three_work > two_work,
        "the additional missing-origin candidate must be paid"
    );

    let valid = source("same.md");
    let mut different_presence = valid.clone();
    different_presence["source"]
        .as_object_mut()
        .expect("source")
        .remove("endColumn");
    let malformed = json!({"source": {"path": "partial.md"}});
    for bad_kind in [false, true] {
        for (other_origin, expected) in [
            (Some(valid.clone()), Some(expected_source("same.md"))),
            (Some(source("different.md")), None),
            (Some(different_presence.clone()), None),
            (None, None),
            (Some(malformed.clone()), None),
        ] {
            let mut left = object_type(WIDGET, &[], vec![]);
            left["origin"] = valid.clone();
            let mut right = left.clone();
            match other_origin {
                Some(value) => right["origin"] = value,
                None => {
                    right.as_object_mut().expect("type").remove("origin");
                }
            }
            if bad_kind {
                right["kind"] = json!({"module": "acme/orders", "name": "unknown"});
            }
            for nodes in [
                vec![left.clone(), right.clone()],
                vec![right.clone(), left.clone()],
            ] {
                let retained = refusal(document(nodes));
                assert_eq!(retained.declaration_identity.as_deref(), Some(WIDGET));
                assert_eq!(retained.declaration_origin, expected);
                assert_eq!(
                    retained.refusal.cause,
                    if bad_kind {
                        Cause::MalformedDeclaration
                    } else {
                        Cause::ConflictingBinding
                    }
                );
            }
        }
    }
    let malformed_identity = bad_type(valid.clone());
    let retained = refusal(document(vec![
        malformed_identity.clone(),
        malformed_identity,
    ]));
    assert_eq!(retained.refusal.cause, Cause::MalformedDeclaration);
    assert_eq!(
        retained.declaration_origin,
        Some(expected_source("same.md"))
    );
    for origin in [
        Value::Null,
        json!({"source": source("valid-branch.md")["source"], "generated": {}}),
        json!({"source": {}, "generated": {"generatorIdentity":GADGET,"generatorVersion":"1.0.0","inputIdentities":[WIDGET]}}),
        json!({"source": {"path":"partial.md"}}),
        json!({"generated": {"generatorIdentity":GADGET,"inputIdentities":[WIDGET]}}),
        json!({"generated": {"generatorIdentity":GADGET,"generatorVersion":"1.0.0","inputIdentities":[WIDGET],"extra":0}}),
        json!({"source": {"sourceIdentity": WIDGET, "path":"ok.md", "startLine":1, "startColumn":1, "extra":0}}),
        json!({"generated": {"generatorIdentity": WIDGET, "generatorVersion":"1.0.0", "inputIdentities":[]}}),
    ] {
        let retained = refusal(document(vec![bad_type(origin)]));
        assert_eq!(
            retained.declaration_identity.as_deref(),
            Some("ix://acme/orders/bad.id")
        );
        assert_eq!(retained.declaration_origin, None);
    }
    let mut node = bad_type(valid);
    node.as_object_mut().expect("type").remove("origin");
    assert_eq!(
        refusal(document(vec![node.clone(), node])).declaration_origin,
        None
    );
}

#[trace("TC-048", "FR-038-AC-196")]
#[test]
fn tc_048_intake_sequential_relationship_uses_later_actual_context() {
    let mut first = relationship();
    first["origin"] = source("earlier.md");
    let mut later = relationship();
    later["origin"] = source("later.md");
    let retained = refusal(relationship_document(vec![first.clone(), later.clone()]));
    assert_eq!(retained.refusal.cause, Cause::ConflictingBinding);
    assert_eq!(retained.declaration_identity.as_deref(), Some(LINK));
    assert_eq!(
        retained.declaration_origin,
        Some(expected_source("later.md"))
    );
    // Gadget precedes Widget in the existing node order. Both relationships
    // have a source matching their actual declaring owner.
    first["sourceEnd"]["type"] = json!(GADGET);
    let mut gadget = object_type(GADGET, &[], vec![]);
    gadget["relationships"] = json!([first]);
    let mut widget = object_type(WIDGET, &[], vec![]);
    widget["relationships"] = json!([later.clone()]);
    let retained = refusal(document(vec![widget.clone(), gadget.clone()]));
    assert_eq!(retained.refusal.cause, Cause::ConflictingBinding);
    assert_eq!(retained.declaration_identity.as_deref(), Some(LINK));
    assert_eq!(retained.member, None);
    assert_eq!(
        retained.declaration_origin,
        Some(expected_source("later.md"))
    );
    later
        .as_object_mut()
        .expect("relationship")
        .remove("origin");
    widget["relationships"] = json!([later]);
    let retained = refusal(document(vec![gadget, widget]));
    assert_eq!(retained.refusal.cause, Cause::MalformedDeclaration);
    assert_eq!(retained.declaration_identity.as_deref(), Some(LINK));
    assert_eq!(retained.declaration_origin, None);
}

fn assert_work_limit(result: Result<DomainModel, SelectionFailure>, limit: u64, consumed: u64) {
    let Err(SelectionFailure::Limit(failure)) = result else {
        panic!("expected work limit");
    };
    assert_retention_work_limit(failure, limit, consumed);
}

fn assert_retention_work_limit(failure: ValidationFailure, limit: u64, consumed: u64) {
    let ValidationFailure::Incomplete(record) = failure else {
        panic!("expected incomplete");
    };
    assert_eq!(
        record.limit_kind,
        crate::checked_package::shared::CheckedPackageLimit::Work
    );
    assert_eq!(record.limit, limit);
    assert_eq!(record.consumed, consumed);
    assert_eq!(
        record.path.as_ref().map(ToString::to_string).as_deref(),
        Some("/semantic_graph/nodes/3/owner")
    );
}

#[trace("TC-048", "FR-038-AC-191", "FR-038-AC-192")]
#[test]
fn tc_048_intake_metadata_work_and_original_first_refusal_are_exact() {
    // Independent expected logical charges for fixed authored records, separate
    // from document parsing and semantic admission. This is not a measurement
    // reused as an oracle: deleting any identity/origin charge changes equality.
    // Source: origin+branch+five members, and identity/path UTF8 bytes.
    // Generated: origin+branch+three members+three input visits and all text bytes.
    let source_origin = source("charge.md");
    let generated_origin = json!({"generated":{"generatorIdentity":GADGET,
        "generatorVersion":"1.2.3","inputIdentities":[WIDGET,GADGET,WIDGET]}});
    for (origin, expected_origin_work) in [
        (
            source_origin,
            1 + 1 + 5 + u64::try_from(WIDGET.len() + "charge.md".len()).expect("finite"),
        ),
        (
            generated_origin,
            1 + 1
                + 3
                + 3
                + u64::try_from(
                    GADGET.len() + "1.2.3".len() + WIDGET.len() + GADGET.len() + WIDGET.len(),
                )
                .expect("finite"),
        ),
    ] {
        let node = json!({"identity":"ix://acme/orders/bad-id","origin":origin});
        let expected = 1
            + u64::try_from("ix://acme/orders/bad-id".len()).expect("finite")
            + expected_origin_work;
        let mut meter = WorkMeter::new(expected);
        let retained = SelectionRefusal::located(
            ModelRefusal::malformed(),
            Some(view_of(&node)),
            &mut Budget::new(&mut meter, 3, BYTES),
        )
        .expect("exact independent budget");
        assert_eq!(meter.consumed(), expected);
        assert!(retained.declaration_origin.is_some());
        let mut tight = WorkMeter::new(expected - 1);
        let Err(failure) = SelectionRefusal::located(
            ModelRefusal::malformed(),
            Some(view_of(&node)),
            &mut Budget::new(&mut tight, 3, BYTES),
        ) else {
            panic!("unpayable original retention charge");
        };
        assert_retention_work_limit(failure, expected - 1, expected);
    }
    let mut admitted_node = object_type(WIDGET, &[], vec![]);
    admitted_node["origin"] = source("valid.md");
    let admitted_document = document(vec![admitted_node]);
    let (read, used) = selected(admitted_document.clone(), u64::MAX);
    assert!(read
        .expect("actual success")
        .object_types
        .contains_key(WIDGET));
    assert!(selected(admitted_document.clone(), used).0.is_ok());
    assert_work_limit(selected(admitted_document, used - 1).0, used - 1, used);
    let mut good = field(WIDGET, "good", "ix://filament/native/Integer");
    good["origin"] = source("wrong.md");
    let mut first = field(WIDGET, "first", "ix://acme/orders/Missing");
    first["origin"] = source("first.md");
    let mut later = field(WIDGET, "later", "ix://filament/native/Integer");
    later["presence"] = json!("invalid");
    later["origin"] = source("meaning.md");
    let doc = document(vec![object_type(WIDGET, &[], vec![good, first, later])]);
    // Meaning precedes Reference even though the reference field occurs first.
    let (result, used) = selected(doc.clone(), u64::MAX);
    let Err(SelectionFailure::Refused(retained)) = result else {
        panic!("refusal");
    };
    assert_eq!(retained.refusal.cause, Cause::MalformedDeclaration);
    assert_eq!(
        retained.declaration_origin,
        Some(expected_source("meaning.md"))
    );
    let Err(SelectionFailure::Refused(exact)) = selected(doc.clone(), used).0 else {
        panic!("exact work must preserve refusal");
    };
    assert_eq!(exact, retained);
    match selected(doc, used - 1).0 {
        Err(SelectionFailure::Limit(ValidationFailure::Incomplete(failure))) => {
            assert_eq!(
                failure.limit_kind,
                crate::checked_package::shared::CheckedPackageLimit::Work
            );
            assert_eq!(failure.limit, used - 1);
            assert_eq!(failure.consumed, used);
            assert_eq!(
                failure.path.as_ref().map(ToString::to_string).as_deref(),
                Some("/semantic_graph/nodes/3/owner")
            );
        }
        other => panic!("expected first unpayable charge, got {other:?}"),
    }
}

#[trace("TC-048", "FR-038-AC-175", "FR-038-AC-191")]
#[test]
fn tc_048_intake_predeclaration_failures_have_no_invented_metadata() {
    let original_document = document(vec![bad_type(source("unused.md"))]);
    let bytes = serde_json::to_vec(&original_document).expect("bytes");
    for (identity, supplied, cause, member) in [
        ("acme/orders", None, Cause::MissingSelection, "identity"),
        (
            "acme/orders",
            Some(b"{".as_slice()),
            Cause::MalformedJson,
            "identity",
        ),
        (
            "acme/other",
            Some(bytes.as_slice()),
            Cause::WrongModelSelection,
            "identity",
        ),
    ] {
        let mut evidence = CheckedPackageEvidence::new();
        if let Some(bytes) = supplied {
            evidence
                .insert_domain_package_document(
                    if identity == "acme/other" {
                        "acme/other"
                    } else {
                        "acme/orders"
                    },
                    bytes.to_vec(),
                )
                .expect("first domain evidence insertion succeeds");
        }
        let mut meter = WorkMeter::new(u64::MAX);
        let Err(SelectionFailure::Refused(retained)) = admit_selection(
            identity,
            "checked",
            &evidence,
            &mut Budget::new(&mut meter, 0, BYTES),
            &crate::checked_package::v2::model_members::UnitRefs::default(),
        ) else {
            panic!("refusal");
        };
        assert_eq!(retained.refusal.cause, cause);
        assert_eq!(retained.member, Some(member));
        assert_eq!(retained.declaration_identity, None);
        assert_eq!(retained.declaration_origin, None);
    }
    // Independently authored bad-number bytes, supplied through the actual
    // selection evidence path. Number admission precedes both byte identity
    // comparison and the declaration's bad object-id spelling.
    let inexact = document(vec![bad_type(json!({"source": {
        "sourceIdentity": WIDGET, "path": "inexact.md",
        "startLine": 9007199254740993_u64, "startColumn": 1
    }}))]);
    let bytes = serde_json::to_vec(&inexact).expect("authored exact number text");
    {
        let mut evidence = CheckedPackageEvidence::new();
        evidence
            .insert_domain_package_document("acme/orders", bytes.clone())
            .expect("first domain evidence insertion succeeds");
        let mut meter = WorkMeter::new(u64::MAX);
        match admit_selection(
            "acme/orders",
            "checked",
            &evidence,
            &mut Budget::new(&mut meter, 0, BYTES),
            &crate::checked_package::v2::model_members::UnitRefs::default(),
        ) {
            Err(SelectionFailure::InexactNumber {
                document_pointer,
                cause,
            }) => {
                assert_eq!(
                    document_pointer.to_string(),
                    "/types/0/origin/source/startLine"
                );
                assert_eq!(cause, Cause::InexactInteger);
            }
            other => panic!(
                "expected original number refusal before dependency/declaration checks, got {other:?}"
            ),
        }
    }
}
