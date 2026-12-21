// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Strict reader regression over the actual multi-source FSL D10 emission.
use filament_contract_model::CheckedOccurrence;

use super::*;

const PACKAGE: &str = "example/config-version";
const HISTORY: &str = "ix://example/config-version/config_history";
const SECOND_HISTORY: &str = "ix://example/config-version/config_history_copy";
const OTHER_HISTORY: &str = "ix://example/config-version/other_history";
const SIBLING_HISTORY: &str = "ix://example/config-version/sibling_history";
const OVERRIDE_GUARD: &str = "ix://example/config-version/Sub/size/effective-precondition";

fn d10_package() -> Value {
    let mut package: Value = serde_json::from_str(include_str!(
        "../../fixtures/inherited-dispatch/d10-package.json"
    ))
    .expect("actual emitted package");
    let bounds: Vec<_> = package["requirement_items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["claim"]["occurrence"]["role"] == "claim")
        .map(|row| {
            json!({
                "clause": row["claim"]["node"],
                "occurrence": row["claim"]["occurrence"],
                "bounds": []
            })
        })
        .collect();
    let candidates = &package["checked_term_data"]["dispatch_tables"][0]["candidates"];
    let override_guard = candidates[1]["effective_precondition"].clone();
    let names = json!([
        {"function":candidates[0]["effective_precondition"], "name":"ix://example/config-version/ConfigVersion/size/effective-precondition"},
        {"function":candidates[0]["operation_body"], "name":"ix://example/config-version/ConfigVersion/size/body"},
        {"function":override_guard, "name":OVERRIDE_GUARD},
        {"function":candidates[1]["operation_body"], "name":"ix://example/config-version/Sub/size/body"}
    ]);
    let mut locations: Vec<_> = [
        "filament.op.boolean.or",
        "filament.op.boolean.and",
        "filament.op.reference.eq",
        "filament.op.model.lookup",
    ].into_iter().enumerate().map(|(visit, operation)| {
        let entry = package["source_map"].as_array().unwrap().iter().find(|entry| {
            entry["ordinal"] == 0 && entry["node_id"]["path"].as_array().unwrap()
                .iter().any(|part| part == operation)
        }).expect("guard expression occurrence");
        json!({
            "application":entry["node_id"],
            "occurrence":{"role":entry["role"],"ordinal":entry["ordinal"]},
            "term_ordinal":0,
            "location":{
                "origin":{"kind":"function_body","function":override_guard,"name":OVERRIDE_GUARD,"index":3},
                "up":0,
                "down": if visit == 0 { vec![] } else { vec![0] }
            }
        })
    }).collect();
    locations.sort_by_cached_key(|row| {
        serde_json::from_value::<CheckedNodeId>(row["application"].clone())
            .expect("indexed application handle")
    });
    let sidecar = &mut package["checked_term_data"];
    sidecar["clause_population_bounds"] = json!(bounds);
    sidecar["clause_population_domains"] = json!([]);
    sidecar["selected_function_names"] = names;
    sidecar["body_locations"] = json!(locations);
    package
}

fn d10_model_document() -> Value {
    let document: Value = serde_json::from_str(include_str!(
        "../../fixtures/inherited-dispatch/d10-model.json"
    ))
    .unwrap();
    let types = document["types"].as_array().unwrap();
    let config = types
        .iter()
        .find(|ty| ty["identity"] == format!("ix://{PACKAGE}/ConfigVersion"))
        .unwrap();
    let operations = config["operations"].as_array().unwrap();
    for name in ["size", "other"] {
        let query = operations.iter().find(|op| op["name"] == name).unwrap();
        assert_eq!(query["returns"]["typeRef"], "ix://filament/native/Integer");
        assert!(query["params"].as_array().unwrap().is_empty());
    }
    let sub = types
        .iter()
        .find(|ty| ty["identity"] == format!("ix://{PACKAGE}/Sub"))
        .unwrap();
    assert_eq!(
        sub["supertypes"],
        json!([format!("ix://{PACKAGE}/ConfigVersion")])
    );
    let operations = sub["operations"].as_array().unwrap();
    let size = operations.iter().find(|op| op["name"] == "size").unwrap();
    assert_eq!(
        size["redefines"],
        format!("ix://{PACKAGE}/ConfigVersion/size")
    );
    assert!(operations.iter().any(|op| op["name"] == "probe"));
    let unrelated = types
        .iter()
        .find(|ty| ty["identity"] == format!("ix://{PACKAGE}/Unrelated"));
    assert!(unrelated.is_none());
    let history = document["populations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|population| population["identity"] == HISTORY)
        .unwrap();
    assert!(
        history["members"]
            .as_array()
            .unwrap()
            .contains(&json!(format!("ix://{PACKAGE}/Sub")))
    );
    document
}

fn expanded_d10() -> Value {
    let mut package = d10_package();
    crate::support::checked_package::resolve_operands(&mut package);
    package
}

fn append_d10_node(package: &mut Value, node: Value) -> Value {
    let id = node["node_id"].clone();
    let occurrence = &node["occurrences"][0];
    let regions = package["source_map"][0]["regions"].clone();
    package["source_map"].as_array_mut().unwrap().push(json!({
        "node_id":id, "role":occurrence["role"], "ordinal":occurrence["ordinal"], "regions":regions
    }));
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(node);
    id
}

fn d10_bound(package: &mut Value, member_reference: usize, maximum: u64) -> Value {
    let nodes = package["semantic_graph"]["nodes"].as_array().unwrap();
    let reference = &nodes[member_reference]["node_id"];
    let integer = nodes[1]["node_id"].clone();
    let set = json!({"package":"d10-package",
        "path":["composite_type","set",{"node":member_reference}],"ordinal":0});
    let position = nodes.len();
    append_d10_node(
        package,
        json!({
            "node_id":set, "node_tag":"composite_type", "semantic_form":"set",
            "semantic_type":set, "dependencies":[reference],
            "occurrences":[{"role":"type","ordinal":0}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "body":{"term":"aggregate","members":[{"term":"reference","target":reference}]}
        }),
    );
    let maximum = maximum.to_string();
    let bound = json!({"package":"d10-package","ordinal":0,
        "path":["bounded_domain","model_population","max",{"node":1},maximum,{"node":position}]});
    append_d10_node(
        package,
        json!({
            "node_id":bound, "node_tag":"bounded_domain", "semantic_form":"model_population",
            "semantic_type":set, "dependencies":[set], "occurrences":[{"role":"type","ordinal":0}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "body":{"term":"aggregate","members":[{"term":"binding","name":"max","value":{
                "term":"literal","type":integer,"value_kind":"integer","value":maximum
            }}]}
        }),
    )
}

fn read_d10(package: &Value, document: &Value) -> CheckedPackageV2ReadResult {
    let evidence = evidence_with_document(package, PACKAGE, document);
    CheckedPackageV2::read(
        &canonical(package),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    )
}

#[trace("FSpec-FR-322-AC-676")]
#[test]
fn package_wire_additions_state_bound_order_is_independent_of_the_fr825_record() {
    let mut package = expanded_d10();
    let mut document = d10_model_document();
    for identity in [SECOND_HISTORY, OTHER_HISTORY] {
        let mut population = document["populations"][0].clone();
        population["identity"] = json!(identity);
        population["displayName"] = json!(identity);
        document["populations"]
            .as_array_mut()
            .unwrap()
            .push(population);
    }
    let bound = d10_bound(&mut package, 7, 2);
    let (claim, row) = d10_finite_state_record(&mut package, 0, &[0, 1], 2);

    let links = "/checked_term_data/clause_population_bounds/0/bounds";
    *package.pointer_mut(links).unwrap() = json!([
        {"model":PACKAGE,"population":HISTORY,"bound":bound},
        {"model":PACKAGE,"population":SECOND_HISTORY,"bound":bound},
    ]);
    let claim = serde_json::from_value(claim).unwrap();
    let occurrence =
        serde_json::from_value(package["requirement_items"][row]["claim"]["occurrence"].clone())
            .unwrap();
    for expected in [[HISTORY, SECOND_HISTORY], [SECOND_HISTORY, HISTORY]] {
        let result = read_d10(&package, &document);
        let CheckedPackageV2ReadResult::Admitted(admitted) = result else {
            panic!("two finite populations from one FR-825 record must admit: {result:?}");
        };
        let bounds: Vec<_> = admitted
            .clause_population_bounds(&claim, &occurrence)
            .unwrap()
            .collect();
        assert_eq!(
            bounds
                .iter()
                .map(|entry| entry.population)
                .collect::<Vec<_>>(),
            expected
        );
        assert!(bounds.iter().all(|entry| entry.model == PACKAGE
            && entry.maximum == 2
            && entry.bound == bounds[0].bound));
        let record = admitted
            .requirement_items()
            .iter()
            .find(|row| row.claim == claim)
            .unwrap();
        let Some(filament_contract_model::RequirementRecord::OperationContract(record)) =
            &record.record
        else {
            panic!("the state authority must come from its operation-contract record");
        };
        assert_eq!(
            record
                .populations
                .iter()
                .map(|row| (row.ordinal, row.maximum))
                .collect::<Vec<_>>(),
            [(0, Some(2)), (1, Some(2))]
        );
        package
            .pointer_mut(links)
            .unwrap()
            .as_array_mut()
            .unwrap()
            .reverse();
    }
    package.pointer_mut(links).unwrap()[1]["population"] = json!(OTHER_HISTORY);
    let CheckedPackageV2ReadResult::Refused(refusal) = read_d10(&package, &document) else {
        panic!(
            "another selected population of the same member type is outside the FR-825 authority"
        );
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidValue)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        "/checked_term_data/clause_population_bounds/0/bounds/1/population"
    );
}

/// Give one existing operation-contract record finite population authority over its original
/// member type, retaining the selected claim and occurrence.
fn d10_finite_state_record(
    package: &mut Value,
    bounds_group: usize,
    ordinals: &[usize],
    maximum: u64,
) -> (Value, usize) {
    let claim =
        package["checked_term_data"]["clause_population_bounds"][bounds_group]["clause"].clone();
    let row = package["requirement_items"]
        .as_array()
        .unwrap()
        .iter()
        .position(|row| row["claim"]["node"] == claim)
        .expect("exact FR-825 row");
    let old_record = package["requirement_items"][row]["record"].clone();
    let record = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|node| node["node_id"] == old_record)
        .expect("exact FR-825 node");
    let populations = &mut record["body"]["members"][6]["value"]["members"];
    let mut template = populations[0].clone();
    let integer = template["members"][1]["value"]["type"].clone();
    template["members"][2]["value"] =
        json!({"term":"literal","value_kind":"integer","type":integer,"value":maximum});
    *populations = Value::Array(
        ordinals
            .iter()
            .map(|ordinal| {
                let mut population = template.clone();
                population["members"][1]["value"]["value"] = json!(ordinal);
                population
            })
            .collect(),
    );
    let mut new_record = old_record.clone();
    let path = new_record["path"].as_array_mut().unwrap();
    let start = path
        .iter()
        .position(|segment| segment == "populations")
        .unwrap();
    let member_type = path[start + 3].clone();
    path.truncate(start);
    path.extend([json!("populations"), json!(ordinals.len().to_string())]);
    for ordinal in ordinals {
        path.extend([
            json!("population"),
            member_type.clone(),
            json!(ordinal.to_string()),
            json!(maximum.to_string()),
        ]);
    }
    path.extend([json!("extent"), json!("bounded")]);
    crate::support::checked_package::reassign_node_id(package, &old_record, &new_record);
    package["requirement_items"][row]["extent"] = json!({"classification":"bounded"});
    (claim, row)
}

#[trace("FSpec-FR-322-AC-677", "FSpec-FR-322-AC-682", "FSpec-FR-341-AC-30")]
#[test]
fn package_wire_additions_state_constraint_uses_its_own_complete_census() {
    let mut package = expanded_d10();
    let mut document = d10_model_document();
    let population_template = document["populations"][0].clone();
    let populations = document["populations"].as_array_mut().unwrap();
    for (identity, members) in [
        (SECOND_HISTORY, &["Sub"][..]),
        (OTHER_HISTORY, &["EarlierUnrelated"][..]),
        // The canonical member does not overlap the anchor. Only Sibling can hold Both.
        (SIBLING_HISTORY, &["EarlierUnrelated", "Sibling"][..]),
    ] {
        let mut population = population_template.clone();
        population["identity"] = json!(identity);
        population["displayName"] = json!(identity);
        population["members"] = json!(
            members
                .iter()
                .map(|member| format!("ix://{PACKAGE}/{member}"))
                .collect::<Vec<_>>()
        );
        populations.push(population);
    }
    let object_template = document["types"][2].clone();
    let objects = document["types"].as_array_mut().unwrap();
    for (name, parents) in [
        ("EarlierUnrelated", &[][..]),
        ("Sibling", &[][..]),
        ("Both", &["ConfigVersion", "Sibling"][..]),
    ] {
        let identity = format!("ix://{PACKAGE}/{name}");
        let mut declaration = object_template.clone();
        declaration["identity"] = json!(identity);
        declaration["displayName"] = json!(identity);
        declaration["supertypes"] = json!(
            parents
                .iter()
                .map(|parent| format!("ix://{PACKAGE}/{parent}"))
                .collect::<Vec<_>>()
        );
        declaration["operations"] = json!([]);
        declaration["origin"]["generated"]["generatorIdentity"] = json!(identity);
        declaration["origin"]["generated"]["inputIdentities"] = json!([identity]);
        objects.push(declaration);
    }
    let base_set = package["semantic_graph"]["nodes"].as_array().unwrap().len();
    let base_bound = d10_bound(&mut package, 7, 1);
    let subtype_bound = d10_bound(&mut package, 15, 1);
    let mut with_population_reads = package.clone();
    let (clause, occurrence) = d10_constraint(&mut package, 3, json!([]), false);
    let result = read_d10(&package, &document);
    let CheckedPackageV2ReadResult::Admitted(admitted) = result else {
        panic!("a state constraint uses its census without an FR-825 record: {result:?}");
    };
    assert!(
        admitted
            .requirement_items()
            .iter()
            .all(|item| item.claim != clause)
    );
    assert_eq!(
        admitted
            .clause_population_bounds(&clause, &occurrence)
            .unwrap()
            .count(),
        0,
        "finite anchor-only populations stay in the census without evaluator links"
    );
    for missing in 0..3 {
        let mut incomplete = package.clone();
        d10_constraint_domains(&mut incomplete).remove(missing);
        assert_constraint_census_missing(&incomplete, &document, &clause, &occurrence);
    }
    let mut link_without_read = package.clone();
    link_without_read["checked_term_data"]["clause_population_bounds"][0]["bounds"] =
        json!([{"model":PACKAGE,"population":SECOND_HISTORY,"bound":subtype_bound}]);
    assert_population_refusal(
        &link_without_read,
        &document,
        "/checked_term_data/clause_population_bounds/0/bounds/0/population",
    );
    d10_repeated_census_agrees(&package, &document);
    let mut independent_bound = package.clone();
    d10_finite_state_record(&mut independent_bound, 1, &[0], 1);
    independent_bound["checked_term_data"]["clause_population_bounds"][1]["bounds"] =
        json!([{"model":PACKAGE,"population":HISTORY,"bound":base_bound}]);
    let result = read_d10(&independent_bound, &document);
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "the FR-825 authority and link are valid and agree with the census: {result:?}"
    );
    d10_constraint_domains(&mut independent_bound)[0]["maximum"] = json!("2");
    assert_population_refusal(
        &independent_bound,
        &document,
        "/checked_term_data/clause_population_bounds/1/bounds/0/bound",
    );

    let visited = d10_population_comparison(&mut with_population_reads, base_set);
    let (walking_clause, walking_occurrence) = d10_constraint(
        &mut with_population_reads,
        visited[0],
        json!([{"model":PACKAGE,"population":HISTORY,"bound":base_bound}]),
        true,
    );
    d10_constraint_population_use_locations(&mut with_population_reads, visited);
    let result = read_d10(&with_population_reads, &document);
    let CheckedPackageV2ReadResult::Admitted(admitted) = result else {
        panic!("the census unions the anchor populations with both explicit reads: {result:?}");
    };
    let bounds: Vec<_> = admitted
        .clause_population_bounds(&walking_clause, &walking_occurrence)
        .unwrap()
        .map(|row| (row.population, row.maximum))
        .collect();
    assert_eq!(bounds, [(HISTORY, 1)]);
    let mut missing_read_link = with_population_reads.clone();
    missing_read_link["checked_term_data"]["clause_population_bounds"][0]["bounds"] = json!([]);
    assert_population_refusal(
        &missing_read_link,
        &document,
        "/checked_term_data/clause_population_bounds/0/bounds",
    );
    d10_constraint_domains(&mut with_population_reads).remove(2);
    assert_constraint_census_missing(
        &with_population_reads,
        &document,
        &walking_clause,
        &walking_occurrence,
    );

    d10_constraint_domains(&mut package).pop();
    let both = document["types"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|declaration| declaration["identity"] == format!("ix://{PACKAGE}/Both"))
        .unwrap();
    both["abstract"] = json!(true);
    let result = read_d10(&package, &document);
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "the sibling population is outside the census when the common subtype cannot occur: {result:?}"
    );
}

fn d10_constraint(
    package: &mut Value,
    condition: usize,
    bounds: Value,
    names_other: bool,
) -> (CheckedNodeId, CheckedOccurrence) {
    let nodes = package["semantic_graph"]["nodes"].as_array().unwrap();
    let mut constraint = nodes[11].clone();
    let context = &nodes[6]["node_id"];
    constraint["node_id"]["path"] =
        json!(["state","state_clause","constraint",{"node":6},{"node":condition}]);
    constraint["body"]["operation"]["member"]["clause"] = json!("constraint");
    constraint["body"]["arguments"][1]["target"] = context.clone();
    constraint["body"]["arguments"][2]["target"] = nodes[condition]["node_id"].clone();
    let dependencies = constraint["dependencies"].as_array_mut().unwrap();
    dependencies.remove(0);
    dependencies[0] = nodes[condition]["node_id"].clone();
    dependencies.push(context.clone());
    let clause = append_d10_node(package, constraint);
    let occurrence = json!({"role":"claim","ordinal":0});
    let region = &mut package["source_map"]
        .as_array_mut()
        .unwrap()
        .last_mut()
        .unwrap()["regions"][0];
    region["start"] = json!(region["start"].as_u64().unwrap() + 1);
    let region = region.clone();
    package["claim_names"].as_array_mut().unwrap().insert(
        0,
        json!({
            "declaration":clause, "declaration_region":region, "name":"Constraint",
            "occurrence":occurrence, "qualified_name":["Constraint"]
        }),
    );
    let sidecar = &mut package["checked_term_data"];
    sidecar["clause_population_bounds"]
        .as_array_mut()
        .unwrap()
        .insert(
            0,
            json!({
                "clause":clause,"occurrence":occurrence,
                "bounds":bounds
            }),
        );
    sidecar["clause_population_domains"] = json!([{
        "clause":clause,"occurrence":occurrence,
        "domains":[
            {"model":PACKAGE,"population":HISTORY,"maximum":"1"},
            {"model":PACKAGE,"population":SECOND_HISTORY,"maximum":"1"},
            {"model":PACKAGE,"population":SIBLING_HISTORY,"maximum":null}
        ]
    }]);
    if names_other {
        d10_constraint_domains(package).insert(
            2,
            json!({"model":PACKAGE,"population":OTHER_HISTORY,"maximum":null}),
        );
    }
    (
        serde_json::from_value(clause).unwrap(),
        serde_json::from_value(occurrence).unwrap(),
    )
}

fn assert_population_refusal(package: &Value, document: &Value, path: &str) {
    let result = read_d10(package, document);
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("{path} must refuse: {result:?}");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidValue)
    );
    assert_eq!(refusal.loci[0].path.as_ref().unwrap().as_str(), path);
}

fn d10_repeated_census_agrees(package: &Value, document: &Value) {
    let mut repeated = package.clone();
    let mut name = repeated["claim_names"][0].clone();
    let clause = name["declaration"].clone();
    name["occurrence"]["ordinal"] = json!(1);
    name["name"] = json!("ConstraintAgain");
    name["qualified_name"] = json!(["ConstraintAgain"]);
    let region = &mut name["declaration_region"];
    region["start"] = json!(region["start"].as_u64().unwrap() + 1);
    let region = region.clone();
    repeated["claim_names"]
        .as_array_mut()
        .unwrap()
        .insert(1, name);
    repeated["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|node| node["node_id"] == clause)
        .unwrap()["occurrences"]
        .as_array_mut()
        .unwrap()
        .push(json!({"role":"claim","ordinal":1}));
    repeated["source_map"].as_array_mut().unwrap().push(json!({
        "node_id":clause,"role":"claim","ordinal":1,"regions":[region]
    }));
    for table in ["clause_population_domains", "clause_population_bounds"] {
        let rows = repeated["checked_term_data"][table].as_array_mut().unwrap();
        let mut second = rows[0].clone();
        second["occurrence"]["ordinal"] = json!(1);
        rows.insert(1, second);
    }
    let result = read_d10(&repeated, document);
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "two census occurrences can agree: {result:?}"
    );
    for different in [json!("2"), Value::Null] {
        repeated["checked_term_data"]["clause_population_domains"][1]["domains"][0]["maximum"] =
            different;
        assert_population_refusal(
            &repeated,
            document,
            "/checked_term_data/clause_population_domains/1/domains/0/maximum",
        );
    }
}

fn d10_constraint_domains(package: &mut Value) -> &mut Vec<Value> {
    package["checked_term_data"]["clause_population_domains"][0]["domains"]
        .as_array_mut()
        .unwrap()
}

fn d10_population_comparison(package: &mut Value, base_set: usize) -> [usize; 5] {
    let declared = |package: &mut Value, tag: &str, form: &str, identity: &str| {
        let position = package["semantic_graph"]["nodes"].as_array().unwrap().len();
        let id = json!({"package":PACKAGE,"ordinal":0,"path":[tag,form,identity]});
        append_d10_node(
            package,
            json!({
                "node_id":id,"node_tag":tag,"semantic_form":form,
                "semantic_type":id,"dependencies":[],"occurrences":[{"role":"generated","ordinal":0}],
                "owner":{"kind":"model","identity":PACKAGE,"node":identity},
                "schema_version":"filament.checked-semantic-graph/v2",
                "body":{"term":"aggregate","members":[]}
            }),
        );
        position
    };
    let constructed_type = |package: &mut Value, form, member: usize| {
        let nodes = package["semantic_graph"]["nodes"].as_array().unwrap();
        let position = nodes.len();
        let member_id = &nodes[member]["node_id"];
        let id = json!({"package":package["name"],"ordinal":0,
            "path":["composite_type",form,{"node":member}]});
        append_d10_node(
            package,
            json!({
                "node_id":id,"node_tag":"composite_type","semantic_form":form,
                "semantic_type":id,"dependencies":[member_id],
                "occurrences":[{"role":"type","ordinal":0}],
                "schema_version":"filament.checked-semantic-graph/v2",
                "body":{"term":"aggregate","members":[{"term":"reference","target":member_id}]}
            }),
        );
        position
    };
    let other_type = declared(
        package,
        "model",
        "object_type",
        &format!("ix://{PACKAGE}/EarlierUnrelated"),
    );
    let other_population = declared(package, "relation", "population", OTHER_HISTORY);
    crate::support::checked_package::align_model_declarations(package);
    let other_reference = constructed_type(package, "reference", other_type);
    let other_set = constructed_type(package, "set", other_reference);
    let size = |package: &mut Value, population, member, set| {
        let (query, _) = d10_typed_expression(
            package,
            "query",
            "filament.op.model.all_instances",
            &[population],
            set,
            Some(member),
        );
        let (size, _) = d10_typed_expression(
            package,
            "collection",
            "filament.op.collection.size",
            &[query],
            1,
            Some(1),
        );
        (size, query)
    };
    let (base_size, base_query) = size(package, 25, 6, base_set);
    let (other_size, other_query) = size(package, other_population, other_type, other_set);
    let (comparison, _) = d10_expression(
        package,
        "binary",
        "filament.op.integer.eq",
        &[base_size, other_size],
    );
    [comparison, base_size, base_query, other_size, other_query]
}

fn d10_constraint_population_use_locations(package: &mut Value, visited: [usize; 5]) {
    let claim = &package["claim_names"][0];
    let declaration = claim["declaration"].clone();
    let region = claim["declaration_region"].clone();
    let mut rows = Vec::new();
    let deltas = [
        (0, &[][..]),
        (0, &[0][..]),
        (0, &[0][..]),
        (2, &[1][..]),
        (0, &[0][..]),
    ];
    for (visit, (position, (up, down))) in visited.into_iter().zip(deltas).enumerate() {
        let application = package["semantic_graph"]["nodes"][position]["node_id"].clone();
        let source = package["source_map"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|source| source["node_id"] == application)
            .unwrap();
        source["regions"] = json!([region]);
        rows.push(json!({
            "root":{"declaration":declaration,"occurrence":0,"slot":{"kind":"state_condition"}},
            "application":application,"occurrence":{"role":"expression","ordinal":0},
            "visit":visit,"term_ordinal":0,"region":region,"location":{"up":up,"down":down}
        }));
    }
    package["checked_term_data"]["use_locations"]
        .as_array_mut()
        .unwrap()
        .splice(..0, rows);
}

fn assert_constraint_census_missing(
    package: &Value,
    document: &Value,
    clause: &CheckedNodeId,
    occurrence: &CheckedOccurrence,
) {
    let result = read_d10(package, document);
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("omitting a required population must refuse: {result:?}");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidValue)
    );
    assert_eq!(refusal.locus.as_ref(), Some(clause));
    assert_eq!(refusal.clause_occurrence.as_ref(), Some(occurrence));
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        "/checked_term_data/clause_population_domains/0/domains"
    );
}

#[trace("TC-472", "FR-354-AC-13")]
#[test]
fn genuine_fsl_d10_retains_static_context_and_complete_selected_family() {
    let package = d10_package();
    let document = d10_model_document();
    assert_eq!(
        package["checked_term_data"]["use_locations"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    let evidence = evidence_with_document(&package, PACKAGE, &document);
    let bytes = canonical(&package);
    let result = CheckedPackageV2::read(&bytes, CheckedPackageReadLimits::bounded(), &evidence);
    let CheckedPackageV2ReadResult::Admitted(admitted) = result else {
        panic!("authentic D10 must admit: {result:?}");
    };
    // The converted fixture is in slot form; the reader's ids are index form.
    let mut resolved = package.clone();
    crate::support::checked_package::resolve_operands(&mut resolved);
    let expected = &resolved["checked_term_data"]["dispatch_tables"][0];
    let application: CheckedNodeId =
        serde_json::from_value(expected["application"].clone()).unwrap();
    let occurrence = serde_json::from_value(expected["occurrence"].clone()).unwrap();
    let view = super::bounded_dispatch(&admitted, &application, &occurrence).expect("full family");
    assert_eq!(serde_json::to_value(view.table).unwrap(), *expected);
    assert_eq!(
        serde_json::to_value(&view.table.context.path)
            .unwrap()
            .as_array()
            .unwrap()
            .last(),
        Some(&json!(format!("ix://{PACKAGE}/Sub")))
    );
    assert_ne!(view.table.context, view.table.operation.declaring);
    assert_eq!(view.candidates().len(), 2);
    assert_eq!(
        view.candidates()[0].selection_key.original.node.as_ref(),
        format!("ix://{PACKAGE}/ConfigVersion")
    );
    let call = admitted
        .resolved_graph()
        .nodes
        .iter()
        .find(|node| node.node_id == application)
        .unwrap();
    assert_eq!(
        serde_json::to_value(&call.body).unwrap()["operation"]["member"]["declaration"],
        serde_json::to_value(&view.table.context).unwrap()
    );
}

#[trace("FSpec-FR-322-AC-678")]
#[test]
fn package_wire_additions_selected_guard_retains_its_walk_and_independent_name() {
    let package = d10_package();
    let document = d10_model_document();
    let evidence = evidence_with_document(&package, PACKAGE, &document);
    let read = |wire: &Value| {
        CheckedPackageV2::read(
            &canonical(wire),
            CheckedPackageReadLimits::bounded(),
            &evidence,
        )
    };
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package) else {
        panic!(
            "selected body and guard package must admit: {:?}",
            read(&package)
        );
    };
    let function: CheckedNodeId = serde_json::from_value(
        package["checked_term_data"]["selected_function_names"][2]["function"].clone(),
    )
    .unwrap();
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = filament_contract_model::exact_fixture::storage();
    let mut cursor = admitted
        .body_locations_with_native_budget(&function, &bounds, &storage)
        .expect("selected guard");
    let mut depths = Vec::new();
    while let Some(location) = cursor.next_location().expect("complete guard walk") {
        depths.push(location.path.len());
    }
    assert_eq!(depths, [0, 1, 2, 3]);
    let mut missing = package.clone();
    missing["checked_term_data"]["body_locations"] = json!([]);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&missing) else {
        panic!("a selected guard with its entire walk missing must refuse");
    };
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        "/checked_term_data/body_locations"
    );
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidValue)
    );
    assert_eq!(refusal.locus.as_ref(), Some(&function));
    assert_eq!(
        refusal.selected_function_name.as_deref(),
        Some(OVERRIDE_GUARD)
    );
    let mut wrong_name = package;
    wrong_name["checked_term_data"]["body_locations"][0]["location"]["origin"]["name"] =
        json!("wrong");
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_name) else {
        panic!("a selected guard location with the wrong checker name must refuse");
    };
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        "/checked_term_data/body_locations/0/location/origin/name"
    );
}

fn d10_expression(
    package: &mut Value,
    form: &str,
    identity: &str,
    operands: &[usize],
) -> (usize, Value) {
    d10_typed_expression(package, form, identity, operands, 0, None)
}

fn d10_typed_expression(
    package: &mut Value,
    form: &str,
    identity: &str,
    operands: &[usize],
    result: usize,
    type_argument: Option<usize>,
) -> (usize, Value) {
    let nodes = package["semantic_graph"]["nodes"].as_array().unwrap();
    let mut path = vec![json!("expression"), json!(form)];
    path.extend(operands.iter().map(|position| json!({"node":position})));
    path.push(json!(identity));
    path.extend(type_argument.map(|position| json!({"node":position})));
    path.extend([json!(form), json!({"node":result}), json!({"node":result})]);
    let id = json!({"package":package["name"],"ordinal":0,"path":path});
    let arguments: Vec<_> = operands
        .iter()
        .map(|&position| json!({"term":"reference","target":nodes[position]["node_id"]}))
        .collect();
    let mut dependencies: Vec<CheckedNodeId> = arguments
        .iter()
        .map(|value| serde_json::from_value(value["target"].clone()).unwrap())
        .collect();
    let member = type_argument.map(|position| {
        let declaration = &nodes[position]["node_id"];
        dependencies.push(serde_json::from_value(declaration.clone()).unwrap());
        json!({"kind":"type_argument","declaration":declaration})
    });
    dependencies.sort();
    dependencies.dedup();
    let result_type = &nodes[result]["node_id"];
    let position = nodes.len();
    let id = append_d10_node(
        package,
        json!({
            "node_id":id, "node_tag":"expression", "semantic_form":form,
            "semantic_type":result_type, "dependencies":dependencies,
            "occurrences":[{"role":"expression","ordinal":0}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "body":{"term":"application","operator":form,"operation":{
                "identity":identity,"laws":[],"leaves":[],"member":member,"mode":null
            },"result_type":result_type,"arguments":arguments}
        }),
    );
    (position, id)
}

fn redirect_d10_body(
    package: &mut Value,
    function: &Value,
    root: &Value,
    dependency: Option<&Value>,
) {
    let node = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|node| node["node_id"] == *function)
        .expect("foreign dispatch function");
    let body = node["body"]["members"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|member| member["name"] == "body")
        .unwrap();
    let old = std::mem::replace(&mut body["value"]["target"], root.clone());
    let mut dependencies: Vec<CheckedNodeId> = node["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| {
            serde_json::from_value(if *id == old { root.clone() } else { id.clone() }).unwrap()
        })
        .collect();
    dependencies
        .extend(dependency.map(|id| serde_json::from_value::<CheckedNodeId>(id.clone()).unwrap()));
    dependencies.sort();
    dependencies.dedup();
    node["dependencies"] = json!(dependencies);
}

#[trace("FSpec-FR-322-AC-678")]
#[test]
fn package_wire_additions_shared_foreign_body_visits_keep_each_cursor_rank_and_path() {
    use filament_contract_model::{CheckedBodyLocationOrigin, CheckedKeyOrdinal};

    let mut package = expanded_d10();
    let document = d10_model_document();
    let (shared_position, shared) =
        d10_expression(&mut package, "unary", "filament.op.boolean.not", &[3]);
    let (_, base_root) = d10_expression(
        &mut package,
        "binary",
        "filament.op.boolean.and",
        &[shared_position, 3],
    );
    let (_, override_root) = d10_expression(
        &mut package,
        "binary",
        "filament.op.boolean.and",
        &[shared_position, shared_position],
    );
    let (_, excluded) = d10_expression(&mut package, "binary", "filament.op.boolean.or", &[3, 3]);
    let names = &package["checked_term_data"]["selected_function_names"];
    let base = names[0]["function"].clone();
    let base_name = names[0]["name"].as_str().unwrap().to_owned();
    let override_guard = names[2]["function"].clone();
    let term_free = names[1]["function"].clone();
    redirect_d10_body(&mut package, &base, &base_root, None);
    redirect_d10_body(
        &mut package,
        &override_guard,
        &override_root,
        Some(&excluded),
    );
    let location =
        |application: &Value, rank, function: &Value, name: &str, index, up, down: &[u64]| {
            json!({
                "application":application,"occurrence":{"role":"expression","ordinal":0},
                "term_ordinal":rank,"location":{
                    "origin":{"kind":"function_body","function":function,"name":name,"index":index},
                    "up":up,"down":down
                }
            })
        };
    let mut locations = [
        location(&base_root, 0, &base, &base_name, 0, 0, &[]),
        location(
            &override_root,
            0,
            &override_guard,
            OVERRIDE_GUARD,
            3,
            0,
            &[],
        ),
        location(&shared, 0, &base, &base_name, 0, 0, &[0]),
        location(&shared, 1, &override_guard, OVERRIDE_GUARD, 3, 0, &[0]),
        location(&shared, 2, &override_guard, OVERRIDE_GUARD, 3, 1, &[1]),
    ];
    locations.sort_by_cached_key(|row| {
        (
            serde_json::from_value::<CheckedNodeId>(row["application"].clone()).unwrap(),
            row["term_ordinal"].as_u64().unwrap(),
        )
    });
    package["checked_term_data"]["body_locations"] = json!(locations);
    let result = read_d10(&package, &document);
    let CheckedPackageV2ReadResult::Admitted(admitted) = result else {
        panic!("shared emitting application and its separate dependency entry: {result:?}");
    };
    let checked = |id: &Value| serde_json::from_value::<CheckedNodeId>(id.clone()).unwrap();
    assert!(
        admitted
            .resolved_graph()
            .nodes
            .iter()
            .find(|node| node.node_id == checked(&override_guard))
            .unwrap()
            .dependencies
            .contains(&checked(&excluded))
    );
    let first = CheckedKeyOrdinal::Safe(0);
    let second = CheckedKeyOrdinal::Safe(1);
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = filament_contract_model::exact_fixture::storage();
    for (function, name, index, paths) in [
        (
            &base,
            base_name.as_str(),
            0,
            vec![(&base_root, 0, vec![]), (&shared, 0, vec![first.clone()])],
        ),
        (
            &override_guard,
            OVERRIDE_GUARD,
            3,
            vec![
                (&override_root, 0, vec![]),
                (&shared, 1, vec![first]),
                (&shared, 2, vec![second]),
            ],
        ),
    ] {
        let function = checked(function);
        let mut cursor = admitted
            .body_locations_with_native_budget(&function, &bounds, &storage)
            .unwrap();
        for (application, rank, path) in paths {
            let visit = cursor
                .next_location()
                .unwrap()
                .expect("eligible body visit");
            let CheckedBodyLocationOrigin::FunctionBody {
                function: owner,
                name: checker_name,
                index: checker_index,
            } = &visit.row.location.origin;
            assert_eq!(
                (owner, checker_name.as_ref(), *checker_index),
                (&function, name, index)
            );
            assert_eq!(
                (&visit.row.application, visit.row.term_ordinal, visit.path),
                (&checked(application), rank, path.as_slice())
            );
        }
        assert!(cursor.next_location().unwrap().is_none());
    }
    assert!(
        admitted
            .body_locations_with_native_budget(&checked(&term_free), &bounds, &storage)
            .unwrap()
            .next_location()
            .unwrap()
            .is_none()
    );

    let mut missing_row = package.clone();
    missing_row["checked_term_data"]["body_locations"]
        .as_array_mut()
        .unwrap()
        .retain(|row| row["application"] != shared || row["term_ordinal"] != 2);
    let CheckedPackageV2ReadResult::Refused(refusal) = read_d10(&missing_row, &document) else {
        panic!("the dependency entry cannot supply a missing eligible visit");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidValue)
    );
    assert_eq!(refusal.locus, Some(checked(&override_guard)));
    assert_eq!(
        refusal.selected_function_name.as_deref(),
        Some(OVERRIDE_GUARD)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        "/checked_term_data/body_locations"
    );

    package["checked_term_data"]["selected_function_names"]
        .as_array_mut()
        .unwrap()
        .retain(|row| row["function"] != term_free);
    let CheckedPackageV2ReadResult::Refused(refusal) = read_d10(&package, &document) else {
        panic!("an eligible foreign body requires its name even with no terms");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidValue)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        "/checked_term_data/selected_function_names"
    );
}

#[trace("FSpec-FR-322-AC-676")]
#[test]
fn package_wire_additions_state_bounds_require_exact_occurrence_coverage() {
    let mut package = d10_package();
    let document = d10_model_document();
    let evidence = evidence_with_document(&package, PACKAGE, &document);
    let read = |wire: &Value| {
        CheckedPackageV2::read(
            &canonical(wire),
            CheckedPackageReadLimits::bounded(),
            &evidence,
        )
    };
    let result = read(&package);
    let CheckedPackageV2ReadResult::Admitted(admitted) = result else {
        panic!("verified empty bound groups must admit: {result:?}");
    };
    let row = &package["checked_term_data"]["clause_population_bounds"][0];
    let clause = serde_json::from_value(row["clause"].clone()).unwrap();
    let occurrence = serde_json::from_value(row["occurrence"].clone()).unwrap();
    assert_eq!(
        admitted
            .clause_population_bounds(&clause, &occurrence)
            .unwrap()
            .count(),
        0
    );
    package["checked_term_data"]["clause_population_bounds"]
        .as_array_mut()
        .unwrap()
        .remove(0);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("absence of a required empty bound group must refuse");
    };
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        "/checked_term_data/clause_population_bounds"
    );
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidValue)
    );
    assert_eq!(refusal.clause_occurrence, Some(occurrence));
}

#[trace("FR-038-AC-685", "TC-048")]
#[test]
fn package_wire_additions_contributing_state_occurrence_has_no_population_group() {
    let mut package = d10_package();
    let document = d10_model_document();
    let names = package["claim_names"].as_array_mut().unwrap();
    let mixed_rank = names.iter().position(|row| row["name"] == "PB1").unwrap();
    let contributor = names
        .iter()
        .find(|row| row["name"] == "PB2")
        .unwrap()
        .clone();
    let mixed_node = names[mixed_rank]["declaration"].clone();
    let contributor_node = contributor["declaration"].clone();
    let own = json!({"role":"claim", "ordinal":0});
    let contributing = json!({"role":"claim", "ordinal":1});
    let mut repeated = contributor;
    repeated["declaration"] = mixed_node.clone();
    repeated["occurrence"] = contributing.clone();
    names.insert(mixed_rank + 1, repeated);

    // The name rows cite document-held structural keys. This fixture's PB1 is
    // the precondition whose condition is the original reference equality.
    let mixed = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|node| {
            node["semantic_form"] == "state_clause"
                && node["body"]["arguments"][2]["target"]["path"]
                    .as_array()
                    .is_some_and(|path| path.contains(&json!("filament.op.reference.eq")))
        })
        .unwrap();
    mixed["occurrences"]
        .as_array_mut()
        .unwrap()
        .push(contributing.clone());

    let sources = package["source_map"].as_array_mut().unwrap();
    let mut repeated = sources
        .iter()
        .find(|row| row["node_id"] == contributor_node && row["role"] == "claim")
        .unwrap()
        .clone();
    repeated["node_id"] = mixed_node.clone();
    repeated["ordinal"] = json!(1);
    let location = sources
        .iter()
        .position(|row| row["node_id"] == mixed_node && row["role"] == "claim")
        .unwrap();
    sources.insert(location + 1, repeated);

    let result = read_d10(&package, &document);
    let CheckedPackageV2ReadResult::Admitted(admitted) = result else {
        panic!("only the two authored occurrences require bounds: {result:?}");
    };
    let query = |id: &Value, occurrence: &Value| {
        let id = serde_json::from_value(id.clone()).unwrap();
        let occurrence = serde_json::from_value(occurrence.clone()).unwrap();
        admitted
            .clause_population_bounds(&id, &occurrence)
            .map(Iterator::count)
    };
    assert_eq!(query(&mixed_node, &own), Some(0));
    assert_eq!(query(&contributor_node, &own), Some(0));
    assert_eq!(query(&mixed_node, &contributing), None);

    for missing in [&mixed_node, &contributor_node] {
        let mut mutation = package.clone();
        let groups = mutation["checked_term_data"]["clause_population_bounds"]
            .as_array_mut()
            .unwrap();
        let at = groups
            .iter()
            .position(|row| row["clause"] == *missing)
            .unwrap();
        groups.remove(at);
        let result = read_d10(&mutation, &document);
        let CheckedPackageV2ReadResult::Refused(refusal) = result else {
            panic!("missing own group must refuse: {result:?}");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::InvalidValue)
        );
        assert_eq!(
            refusal.locus,
            Some(serde_json::from_value(missing.clone()).unwrap())
        );
        assert_eq!(
            refusal.clause_occurrence,
            Some(serde_json::from_value(own.clone()).unwrap())
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().as_str(),
            "/checked_term_data/clause_population_bounds"
        );
    }

    let groups = package["checked_term_data"]["clause_population_bounds"]
        .as_array_mut()
        .unwrap();
    let at = groups
        .iter()
        .position(|row| row["clause"] == mixed_node)
        .unwrap()
        + 1;
    groups.insert(
        at,
        json!({"clause":mixed_node, "occurrence":contributing, "bounds":[]}),
    );
    let result = read_d10(&package, &document);
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("extra contributing group must refuse: {result:?}");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidValue)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        format!("/checked_term_data/clause_population_bounds/{at}/occurrence")
    );
}

fn family_document() -> Value {
    let mut document = domain_document(json!({}));
    let mut subtype = document["types"][0].clone();
    subtype["identity"] = json!(PRIORITY_ORDER);
    subtype["displayName"] = json!("PriorityOrder");
    subtype["supertypes"] = json!([ORDER]);
    subtype["operations"][0]["identity"] = json!(format!("{PRIORITY_ORDER}/total"));
    subtype["operations"][0]["redefines"] = json!(format!("{ORDER}/total"));
    let mut unrelated = document["types"][0].clone();
    unrelated["identity"] = json!(CUSTOMER);
    unrelated["displayName"] = json!("Customer");
    unrelated["operations"][0]["identity"] = json!(format!("{CUSTOMER}/total"));
    document["types"]
        .as_array_mut()
        .unwrap()
        .extend([subtype, unrelated]);
    document
}

fn family_package(document: &Value, context: &str) -> Value {
    let mut package = package_selecting_form("total", "object_type", context);
    for declaration in document["types"].as_array().unwrap() {
        let identity = declaration["identity"].as_str().unwrap();
        if identity == context {
            continue;
        }
        let key = model_key("object_type", IDENTITY, identity);
        let mut node = wire_node(&key, "model", "object_type", &key, &[], empty());
        node["owner"] = json!({"kind":"model", "identity":IDENTITY, "node":identity});
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(node);
    }
    rebuild_source_map(&mut package);
    refresh_identity(&mut package);
    let body_a = add_dispatch_body_named(&mut package, "qualified:body_a", "body_a", "1");
    let body_b = add_dispatch_body_named(&mut package, "qualified:body_b", "body_b", "2");
    let call = package["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["semantic_form"] == "call")
        .unwrap()["node_id"]
        .clone();
    let declaring = node_id(&model_key("object_type", IDENTITY, ORDER));
    let context = node_id(&model_key("object_type", IDENTITY, context));
    let witness = json!({"declaring":declaring, "operation":"total"});
    package["checked_term_data"] = json!({
        "equality_decisions":[], "protocol_locations":[], "clause_population_bounds": [], "clause_population_domains": [], "body_locations": [], "probabilistic_claims":[],
        "dispatch_tables":[{
            "application":call, "occurrence":{"role":"type", "ordinal":0},
            "operation":witness, "context":context,
            "candidates":[
                {"selected_operation":witness, "selection_key":{"owner_effective_type":null,"original":{"package":IDENTITY,"node":ORDER}}, "operation_body":body_a,"effective_precondition":null},
                {"selected_operation":witness, "selection_key":{"owner_effective_type":null,"original":{"package":IDENTITY,"node":PRIORITY_ORDER}}, "operation_body":body_b,"effective_precondition":null}
            ]
        }]
    });
    package
}

fn assert_family_refusal(package: &Value, document: &Value, expected: &str) {
    let evidence = evidence_with_document(package, IDENTITY, document);
    let result = read(package, &evidence);
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("expected family refusal, got {result:?}");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidValue)
    );
    assert_eq!(refusal.loci[0].path.as_ref().unwrap().as_str(), expected);
}

#[trace("TC-472", "FR-354-AC-13")]
#[test]
fn direct_and_inherited_operations_retain_complete_producer_rows() {
    for (context, redefine) in [
        (ORDER, true),
        (PRIORITY_ORDER, true),
        (PRIORITY_ORDER, false),
    ] {
        let mut document = family_document();
        if !redefine {
            document["types"][1]["operations"] = json!([]);
        }
        let package = family_package(&document, context);
        // The fixture's indexed writer adds current consuming-use facts
        // while settling identities. Compare the complete sidecar actually
        // supplied to the reader, including those rows.
        let wire: Value = serde_json::from_slice(&indexed_bytes(&package)).unwrap();
        let evidence = evidence_with_document(&package, IDENTITY, &document);
        let result = read(&package, &evidence);
        let CheckedPackageV2ReadResult::Admitted(admitted) = result else {
            panic!("{context}, redefine={redefine}: {result:?}");
        };
        let actual = admitted.checked_term_data().unwrap();
        assert_eq!(
            serde_json::to_value(actual).unwrap(),
            wire["checked_term_data"]
        );
        assert_eq!(actual.dispatch_tables[0].candidates.len(), 2);
    }
}

#[trace("TC-472", "FR-354-AC-14")]
#[test]
fn unrelated_same_named_selected_witness_refuses() {
    let document = family_document();
    let mut package = family_package(&document, PRIORITY_ORDER);
    package["checked_term_data"]["dispatch_tables"][0]["operation"]["declaring"] =
        node_id(&model_key("object_type", IDENTITY, CUSTOMER));
    assert_family_refusal(
        &package,
        &document,
        "/checked_term_data/dispatch_tables/0/operation",
    );
}

#[trace("TC-472", "FR-354-AC-15")]
#[test]
fn ancestry_and_same_spelling_do_not_replace_the_operation_family() {
    let mut document = family_document();
    // Hide the ancestor's `total` under a differently named redefinition;
    // the subtype's independent `total` is uniquely exposed but another family.
    let mut renamed = document["types"][1]["operations"][0].clone();
    renamed["identity"] = json!(format!("{PRIORITY_ORDER}/other"));
    renamed["name"] = json!("other");
    document["types"][1]["operations"][0]
        .as_object_mut()
        .unwrap()
        .remove("redefines");
    document["types"][1]["operations"]
        .as_array_mut()
        .unwrap()
        .push(renamed);
    let mut package = family_package(&document, PRIORITY_ORDER);
    // Independently prove the same call graph admits without the sidecar.
    let evidence = evidence_with_document(&package, IDENTITY, &document);
    let sidecar = package
        .as_object_mut()
        .unwrap()
        .remove("checked_term_data")
        .unwrap();
    assert!(matches!(
        read(&package, &evidence),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    package["checked_term_data"] = sidecar;
    assert_family_refusal(
        &package,
        &document,
        "/checked_term_data/dispatch_tables/0/operation",
    );
}

#[trace("TC-472", "FR-354-AC-16")]
#[test]
fn wrong_kind_unrelated_and_cyclic_redefinition_links_refuse() {
    for malformed in ["field", "unrelated", "same-owner", "cycle"] {
        let mut document = family_document();
        let mut hidden = document["types"][0]["operations"][0].clone();
        hidden["identity"] = json!(format!("{ORDER}/hidden"));
        hidden["name"] = json!("hidden");
        // The public call still resolves `total` uniquely. Its outgoing edge
        // has no bearing on that name's exposure, but cannot prove a family.
        let target = match malformed {
            "field" => {
                document["types"][0]["fields"] = json!([{"identity":format!("{ORDER}/marker"),"name":"marker","typeRef":"ix://filament/native/Integer","multiplicity":{"lower":1,"upper":1,"ordered":false,"unique":true},"presence":"required"}]);
                format!("{ORDER}/marker")
            }
            "unrelated" => format!("{CUSTOMER}/total"),
            "same-owner" | "cycle" => {
                if malformed == "cycle" {
                    hidden["redefines"] = json!(format!("{ORDER}/hidden"));
                }
                document["types"][0]["operations"]
                    .as_array_mut()
                    .unwrap()
                    .push(hidden);
                format!("{ORDER}/hidden")
            }
            _ => unreachable!(),
        };
        document["types"][0]["operations"][0]["redefines"] = json!(target);
        let package = family_package(&document, PRIORITY_ORDER);
        assert_family_refusal(
            &package,
            &document,
            "/checked_term_data/dispatch_tables/0/operation",
        );
    }
}

#[trace("TC-472", "FR-354-AC-16")]
#[test]
fn multi_hop_family_charges_exact_reader_work_and_preserves_owner_locus() {
    let mut document = family_document();
    let mut middle = document["types"][1].clone();
    middle["identity"] = json!(PREFERRED_ORDER);
    middle["displayName"] = json!("PreferredOrder");
    middle["operations"][0]["identity"] = json!(format!("{PREFERRED_ORDER}/total"));
    document["types"][1]["supertypes"] = json!([PREFERRED_ORDER]);
    document["types"][1]["operations"][0]["redefines"] = json!(format!("{PREFERRED_ORDER}/total"));
    document["types"].as_array_mut().unwrap().push(middle);
    let package = family_package(&document, PRIORITY_ORDER);
    let evidence = evidence_with_document(&package, IDENTITY, &document);
    let bytes = indexed_bytes(&package);
    let read_at = |work| {
        let mut limits = CheckedPackageReadLimits::bounded();
        limits.work = work;
        CheckedPackageV2::read(&bytes, limits, &evidence)
    };
    let (mut low, mut high) = (0, CheckedPackageReadLimits::bounded().work);
    assert!(
        matches!(read_at(high), CheckedPackageV2ReadResult::Admitted(_)),
        "sufficient read: {:?}",
        read_at(high)
    );
    while low + 1 < high {
        let middle = low + (high - low) / 2;
        match read_at(middle) {
            CheckedPackageV2ReadResult::Admitted(_) => high = middle,
            CheckedPackageV2ReadResult::Incomplete(_) => low = middle,
            other => panic!("expected work boundary: {other:?}"),
        }
    }
    assert!(
        matches!(read_at(high), CheckedPackageV2ReadResult::Admitted(_)),
        "sufficient read: {:?}",
        read_at(high)
    );
    let CheckedPackageV2ReadResult::Incomplete(incomplete) = read_at(high - 1) else {
        panic!("one below must exhaust");
    };
    assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
    assert_eq!(incomplete.limit, high - 1);
    assert_eq!(incomplete.consumed, high);
    assert_eq!(
        incomplete.path.as_ref().unwrap().as_str(),
        root_owner(&package)
    );
}

#[trace("TC-472", "FR-354-AC-13")]
#[test]
fn static_context_and_each_candidate_stay_bound_to_the_selected_family() {
    let document = family_document();
    let package = family_package(&document, PRIORITY_ORDER);
    let mut wrong_context = package.clone();
    wrong_context["checked_term_data"]["dispatch_tables"][0]["context"] =
        node_id(&model_key("object_type", IDENTITY, ORDER));
    assert_family_refusal(
        &wrong_context,
        &document,
        "/checked_term_data/dispatch_tables/0/context",
    );
    let mut wrong_key = package.clone();
    wrong_key["checked_term_data"]["dispatch_tables"][0]["candidates"][0]["selection_key"]["original"]
        ["node"] = json!(CUSTOMER);
    assert_family_refusal(
        &wrong_key,
        &document,
        "/checked_term_data/dispatch_tables/0/candidates/0/selection_key",
    );
    let mut wrong_witness = package;
    wrong_witness["checked_term_data"]["dispatch_tables"][0]["candidates"][0]["selected_operation"]
        ["declaring"] = node_id(&model_key("object_type", IDENTITY, PRIORITY_ORDER));
    assert_family_refusal(
        &wrong_witness,
        &document,
        "/checked_term_data/dispatch_tables/0/candidates/0/selected_operation",
    );
}

/// Any owner chain the strict parse admits refuses `unsupported_construct` at
/// the candidate's selection key; an owner that is no selection key refuses
/// `malformed_wire` at the value.
#[trace("TC-472", "FR-354-AC-13", "FR-038-AC-117")]
#[test]
fn an_owner_chain_refuses_at_its_selection_key_and_a_scalar_owner_at_the_value() {
    let document = family_document();
    let package = family_package(&document, PRIORITY_ORDER);
    let key = "/checked_term_data/dispatch_tables/0/candidates/0/selection_key";
    let refused = |owner: Value| {
        let mut owned = package.clone();
        owned["checked_term_data"]["dispatch_tables"][0]["candidates"][0]["selection_key"]["owner_effective_type"] =
            owner;
        let evidence = evidence_with_document(&owned, IDENTITY, &document);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&owned, &evidence) else {
            panic!("an invalid owner admitted");
        };
        (
            refusal.code,
            refusal.loci[0].path.as_ref().unwrap().as_str().to_owned(),
        )
    };
    for depth in [1_usize, 3, 100] {
        let mut owner = json!({"owner_effective_type": null,
            "original": {"package": IDENTITY, "node": ORDER}});
        for _ in 1..depth {
            owner = json!({"owner_effective_type": owner,
                "original": {"package": IDENTITY, "node": ORDER}});
        }
        assert_eq!(
            refused(owner),
            (
                CheckedPackageRefusalCode::UnsupportedConstruct,
                key.to_owned()
            ),
            "depth {depth}"
        );
    }
    assert_eq!(
        refused(json!(5)),
        (
            CheckedPackageRefusalCode::MalformedWire,
            format!("{key}/owner_effective_type")
        )
    );
}

/// The current genuine FSL D10 emission already carries operand rows and
/// exact source associations. Resolving and rewiring its slots preserves every
/// supplied row, and admission retains the same resolved graph node for node.
#[trace("TC-472", "FR-354-AC-13")]
#[test]
fn converted_d10_fixture_resolves_to_the_admitted_index_form_graph() {
    use crate::support::checked_package::{resolve_operands, wire_operands};
    let wire: Value = serde_json::from_str(include_str!(
        "../../fixtures/inherited-dispatch/d10-package.json"
    ))
    .expect("native slot package");
    let mut resolved = wire.clone();
    resolve_operands(&mut resolved);
    let mut rewired = resolved.clone();
    wire_operands(&mut rewired);
    assert_eq!(
        rewired, wire,
        "the slot form is the deterministic conversion"
    );
    let document = d10_model_document();
    let evidence = evidence_with_document(&wire, PACKAGE, &document);
    let bytes = canonical(&wire);
    let result = CheckedPackageV2::read(&bytes, CheckedPackageReadLimits::bounded(), &evidence);
    let CheckedPackageV2ReadResult::Admitted(admitted) = result else {
        panic!("converted D10 must admit: {result:?}");
    };
    let expected: Vec<CheckedNodeId> = resolved["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .map(|node| serde_json::from_value(node["node_id"].clone()).expect("index-form node id"))
        .collect();
    let actual: Vec<_> = admitted
        .resolved_graph()
        .nodes
        .iter()
        .map(|node| node.node_id.clone())
        .collect();
    assert_eq!(actual, expected);
}
