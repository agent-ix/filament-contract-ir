// SPDX-License-Identifier: AGPL-3.0-or-later
//! FSpec FR-322-AC-399 and TC-1361: a `Clock` tuple position and a `Clock`
//! variant payload are clock members, reached by clock places whose paths
//! carry `tuple(index)` and `union(case)` steps.
//!
//! The published timed-slot package is the base. Each case extends its
//! selected document with the tuple `Slot` (`p0` a `Clock`, `p1` an `Integer`)
//! and the variant `Phase` (`Armed` carrying a `Clock`, `Idle` bare), adds the
//! fields `s: Slot`, `p: Phase` and `ss: Set<Slot>[0, 2]` to `Order`, and adds
//! the clock places over them to the timed root.

use super::*;

const ORDER: &str = "ix://acme/orders/Order";
const SLOT: &str = "ix://acme/orders/Slot";
const PHASE: &str = "ix://acme/orders/Phase";
const ARMED: &str = "ix://acme/orders/variant/Phase-Armed";
const PAIR: &str = "ix://acme/orders/Pair";
const WRAP: &str = "ix://acme/orders/Wrap";
const HELD: &str = "ix://acme/orders/Held";
const TIMER: &str = "ix://acme/orders/Timer";
const PLAIN_REC: &str = "ix://acme/orders/PlainRec";
const OPT_SLOT: &str = "ix://acme/orders/OptSlot";
const OPT_TIMER: &str = "ix://acme/orders/OptTimer";
const OPT_INT: &str = "ix://acme/orders/OptInt";
const OPT_POS: &str = "ix://acme/orders/OptPos";
const REC_POS: &str = "ix://acme/orders/RecPos";
const OPT_REC_POS: &str = "ix://acme/orders/OptRecPos";
const PLAIN_OPT_POS: &str = "ix://acme/orders/PlainOptPos";
const PLAIN_REC_POS: &str = "ix://acme/orders/PlainRecPos";
const REC_HELD: &str = "ix://acme/orders/RecHeld";
const PLAIN_HELD: &str = "ix://acme/orders/PlainHeld";
const CLOCK: &str = "ix://filament/native/Clock";
const SET_OF_SLOT: &str = "Set<ix://acme/orders/Slot>";

fn text_type() -> Value {
    json!({"ordinal": 0, "package": "example", "path": ["scalar_type", "text"]})
}

fn integer_type() -> Value {
    json!({"ordinal": 0, "package": "example", "path": ["scalar_type", "integer"]})
}

fn order_node() -> Value {
    json!({"ordinal": 0, "package": "acme/orders", "path": ["model", "object_type", ORDER]})
}

fn text(value: &str) -> Value {
    json!({"term": "literal", "type": text_type(), "value": value, "value_kind": "text"})
}

fn integer(value: u64) -> Value {
    json!({"term": "literal", "type": integer_type(), "value": value, "value_kind": "integer"})
}

fn bind(name: &str, value: Value) -> Value {
    json!({"name": name, "term": "binding", "value": value})
}

fn aggregate(members: Vec<Value>) -> Value {
    json!({"members": members, "term": "aggregate"})
}

fn field(name: &str) -> Value {
    aggregate(vec![bind("kind", text("field")), bind("name", text(name))])
}

fn tuple(index: u64) -> Value {
    aggregate(vec![
        bind("kind", text("tuple")),
        bind("index", integer(index)),
    ])
}

fn union_case(case: &str) -> Value {
    aggregate(vec![bind("kind", text("union")), bind("case", text(case))])
}

fn slot(collection: &str, minimum: u64, maximum: u64) -> Value {
    aggregate(vec![
        bind("kind", text("slot")),
        bind("collection", text(collection)),
        bind(
            "selector",
            json!({"term": "reference", "target": integer_type()}),
        ),
        bind("minimum", integer(minimum)),
        bind("maximum", integer(maximum)),
    ])
}

fn row(
    step: u64,
    declaring: &str,
    identity: &str,
    member_type: &str,
    collection: &str,
    minimum: &str,
    maximum: &str,
) -> Value {
    aggregate(vec![
        bind("path_step", integer(step)),
        bind("declaring_type", text(declaring)),
        bind("member_identity", text(identity)),
        bind("member_type", text(member_type)),
        bind("collection_kind", text(collection)),
        bind("minimum", text(minimum)),
        bind("maximum", text(maximum)),
    ])
}

/// One clock place: its path steps and its `resolved_path` rows.
struct Place {
    name: &'static str,
    steps: Vec<Value>,
    rows: Vec<Value>,
}

fn slot_place() -> Place {
    Place {
        name: "s-tuple-0",
        steps: vec![field("sl"), tuple(0)],
        rows: vec![
            row(0, ORDER, "ix://acme/orders/Order/sl", SLOT, "none", "", ""),
            row(1, SLOT, "ix://acme/orders/Slot/p0", CLOCK, "none", "", ""),
        ],
    }
}

fn phase_place() -> Place {
    Place {
        name: "p-union-armed",
        steps: vec![field("ph"), union_case("Armed")],
        rows: vec![
            row(0, ORDER, "ix://acme/orders/Order/ph", PHASE, "none", "", ""),
            row(1, PHASE, ARMED, CLOCK, "none", "", ""),
        ],
    }
}

fn set_place() -> Place {
    Place {
        name: "ss-set-tuple-0",
        steps: vec![field("sls"), slot("set", 0, 2), tuple(0)],
        rows: vec![
            row(
                0,
                ORDER,
                "ix://acme/orders/Order/sls",
                SET_OF_SLOT,
                "set",
                "0",
                "2",
            ),
            row(
                1,
                SLOT,
                "Set<ix://acme/orders/Slot>[slot]",
                SLOT,
                "none",
                "",
                "",
            ),
            row(2, SLOT, "ix://acme/orders/Slot/p0", CLOCK, "none", "", ""),
        ],
    }
}

fn clock_reference_slot_domain_place() -> Place {
    Place {
        name: "fr829-slot-domain",
        steps: vec![field("clocks"), slot("set", 0, 2)],
        rows: vec![
            row(
                0,
                ORDER,
                "ix://acme/orders/Order/clocks",
                "Set<ix://filament/native/Clock>",
                "set",
                "0",
                "2",
            ),
            row(
                1,
                CLOCK,
                "Set<ix://filament/native/Clock>[slot]",
                CLOCK,
                "none",
                "",
                "",
            ),
        ],
    }
}

fn id_of(name: &str) -> Value {
    super::fixture_support::structural_id(
        "example",
        vec![json!("timed_model"), json!("clock_place"), json!(name)],
        0,
    )
}

/// The selected document with `Slot`, `Phase` and the three `Order` fields.
fn selected_document(proposal: &Path) -> Value {
    let mut document = read_json(&proposal.join("domain-package-acme-timed-slots.json"))
        .expect("selected timed-slot document");
    let origin = json!({"source": {"path": "orders/Order.md",
        "sourceIdentity": "ix://acme/orders/spec", "startColumn": 1, "startLine": 1}});
    let module = |name: &str| json!({"module": "acme/orders", "name": name});
    for (name, meaning, shape, member) in [
        (
            "tuple",
            "filament.meaning.model.tuple-value-type/v1",
            "tuple",
            "positions",
        ),
        (
            "variant",
            "filament.meaning.model.variant-type/v1",
            "enumeration",
            "variants",
        ),
    ] {
        document["constructs"]
            .as_array_mut()
            .expect("constructs")
            .push(json!({"kind": module(name), "moduleVersion": "1.0.0",
                "construct": {"identity": "value", "meaning": meaning,
                    "members": {member: "required"}, "shape": shape}}));
    }
    let types = document["types"].as_array_mut().expect("types");
    types.push(
        json!({"constraints": [], "displayName": "Slot", "extensions": [],
        "identity": SLOT, "kind": module("tuple"), "origin": origin, "roles": [],
        "unknownPolicy": "reject",
        "positions": [
            {"identity": "ix://acme/orders/Slot/p0", "typeRef": CLOCK, "origin": origin},
            {"identity": "ix://acme/orders/Slot/p1",
                "typeRef": "ix://filament/native/Integer", "origin": origin}]}),
    );
    types.push(
        json!({"constraints": [], "displayName": "Phase", "extensions": [],
        "identity": PHASE, "kind": module("variant"), "origin": origin, "roles": [],
        "unknownPolicy": "reject",
        "variants": [
            {"identity": ARMED, "name": "Armed", "origin": origin, "payloadType": CLOCK},
            {"identity": "ix://acme/orders/variant/Phase-Idle", "name": "Idle",
                "origin": origin}]}),
    );
    let tuple_type = |name: &str, identity: &str, positions: [&str; 2]| {
        let rows: Vec<Value> = positions
            .iter()
            .enumerate()
            .map(|(index, type_ref)| {
                json!({"identity": format!("{identity}/p{index}"),
                    "typeRef": type_ref, "origin": origin})
            })
            .collect();
        json!({"constraints": [], "displayName": name, "extensions": [],
            "identity": identity, "kind": module("tuple"), "origin": origin, "roles": [],
            "unknownPolicy": "reject", "positions": rows})
    };
    types.push(tuple_type(
        "Pair",
        PAIR,
        [
            "ix://filament/native/Integer",
            "ix://filament/native/Integer",
        ],
    ));
    // A tuple whose clock is one level down, inside the `Slot` position.
    types.push(tuple_type(
        "Wrap",
        WRAP,
        [SLOT, "ix://filament/native/Integer"],
    ));
    // A union whose clock is one level down, inside the `Slot` payload.
    types.push(
        json!({"constraints": [], "displayName": "Held", "extensions": [],
        "identity": HELD, "kind": module("variant"), "origin": origin, "roles": [],
        "unknownPolicy": "reject",
        "variants": [
            {"identity": "ix://acme/orders/variant/Held-Has", "name": "Has",
                "origin": origin, "payloadType": SLOT},
            {"identity": "ix://acme/orders/variant/Held-None", "name": "Nothing",
                "origin": origin}]}),
    );
    // Options and records that do or do not carry a clock, each used as a
    // tuple position or a union payload.
    let option = |name: &str, identity: &str, inner: &str| {
        json!({"constraints": [], "displayName": name, "extensions": [],
            "identity": identity, "kind": "option", "origin": origin, "roles": [],
            "unknownPolicy": "reject", "inner": inner})
    };
    types.push(option("OptSlot", OPT_SLOT, SLOT));
    types.push(option("OptTimer", OPT_TIMER, TIMER));
    types.push(option("OptInt", OPT_INT, "ix://filament/native/Integer"));
    types.push(
        json!({"constraints": [], "displayName": "PlainRec", "extensions": [],
        "identity": PLAIN_REC, "kind": module("record"), "origin": origin, "roles": [],
        "unknownPolicy": "reject",
        "fields": [{"defaultKind": "none", "identity": format!("{PLAIN_REC}/n"),
            "multiplicity": {"lower": 1, "ordered": false, "unique": true, "upper": 1},
            "name": "n", "nullable": false, "origin": origin, "presence": "required",
            "typeRef": "ix://filament/native/Integer"}]}),
    );
    for (name, identity, first) in [
        ("OptPos", OPT_POS, OPT_SLOT),
        ("RecPos", REC_POS, TIMER),
        ("OptRecPos", OPT_REC_POS, OPT_TIMER),
        ("PlainOptPos", PLAIN_OPT_POS, OPT_INT),
        ("PlainRecPos", PLAIN_REC_POS, PLAIN_REC),
    ] {
        types.push(tuple_type(
            name,
            identity,
            [first, "ix://filament/native/Integer"],
        ));
    }
    for (name, identity, payload) in [
        ("RecHeld", REC_HELD, TIMER),
        ("PlainHeld", PLAIN_HELD, PLAIN_REC),
    ] {
        types.push(
            json!({"constraints": [], "displayName": name, "extensions": [],
            "identity": identity, "kind": module("variant"), "origin": origin, "roles": [],
            "unknownPolicy": "reject",
            "variants": [
                {"identity": format!("{identity}/Has"), "name": "Has",
                    "origin": origin, "payloadType": payload},
                {"identity": format!("{identity}/None"), "name": "Nothing",
                    "origin": origin}]}),
        );
    }
    let order = types
        .iter_mut()
        .find(|ty| ty["identity"] == ORDER)
        .expect("Order");
    for (name, type_ref, lower, upper, ordered) in [
        ("sl", SLOT, 1, 1, false),
        ("ph", PHASE, 1, 1, false),
        ("sls", SLOT, 0, 2, false),
        ("clocks", CLOCK, 0, 2, false),
        ("w", WRAP, 1, 1, false),
        ("h", HELD, 1, 1, false),
    ] {
        order["fields"].as_array_mut().expect("fields").push(json!({
            "defaultKind": "none",
            "identity": format!("{ORDER}/{name}"),
            "multiplicity": {"lower": lower, "ordered": ordered, "unique": true, "upper": upper},
            "name": name,
            "nullable": false,
            "origin": origin,
            "presence": "required",
            "typeRef": type_ref,
        }));
    }
    document
}

fn published() -> (Value, Value, PathBuf) {
    let fixtures = fixtures_dir();
    let proposal = proposal_dir_of(&fixtures);
    let wire = read_json(&fixtures.join("positive-timed-slot-nodes.json"))
        .expect("published timed-slot package");
    (wire, selected_document(&proposal), proposal)
}

/// Adds `place` to the timed root as a new `clock_place` node and returns its id.
fn add_place(wire: &mut Value, place: &Place, region: u64) -> Value {
    let id = id_of(place.name);
    let mut dependencies = vec![order_node()];
    if place
        .steps
        .iter()
        .any(|step| step.to_string().contains("slot"))
    {
        dependencies.push(integer_type());
    }
    let node = json!({
        "body": aggregate(vec![
            bind("model", json!({"term": "reference", "target": order_node()})),
            bind("path", aggregate(place.steps.clone())),
            bind("resolved_path", aggregate(place.rows.clone())),
        ]),
        "dependencies": dependencies,
        "node_id": id,
        "node_tag": "timed_model",
        "occurrences": [{"ordinal": 0, "role": "expression"}],
        "schema_version": "filament.checked-semantic-graph/v2",
        "semantic_form": "clock_place",
        "semantic_type": id,
    });
    let graph = wire["semantic_graph"].as_object_mut().expect("graph");
    graph["nodes"].as_array_mut().expect("nodes").push(node);
    wire["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(json!({
        "node_id": id, "ordinal": 0, "role": "expression",
        "regions": [{"end": region + 1, "start": region,
            "source": {"authority": "agent-ix", "identity": "example"}}]}));
    let root = wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .iter_mut()
        .find(|node| node["semantic_form"] == "timed_model")
        .expect("timed root");
    root["body"]["members"][3]["value"]["members"]
        .as_array_mut()
        .expect("clock places")
        .push(json!({"term": "reference", "target": id}));
    root["dependencies"]
        .as_array_mut()
        .expect("root dependencies")
        .push(id.clone());
    let dependencies = root["dependencies"].as_array_mut().expect("dependencies");
    dependencies.sort_by_cached_key(|dependency| {
        serde_json::from_value::<filament_contract_model::CheckedNodeId>(dependency.clone())
            .expect("typed node id")
    });
    id
}

fn read(wire: &Value, document: &Value, proposal: &Path, name: &str) -> CheckedPackageV2ReadResult {
    let bytes = serde_json::to_vec(document).expect("selected document bytes");
    let mut wire = wire.clone();
    crate::support::checked_package::align_model_declarations(&mut wire);
    read_package_with_document_override(
        &wire,
        name,
        &proposal.join("domain-package-acme-timed-slots.json"),
        true,
        CheckedPackageReadLimits::bounded(),
        Some(&bytes),
    )
    .expect("selected timed evidence")
}

fn admitted_with(places: &[Place]) -> (Value, Value, PathBuf) {
    let (mut wire, document, proposal) = published();
    for (index, place) in places.iter().enumerate() {
        add_place(&mut wire, place, 9000 + index as u64);
    }
    (wire, document, proposal)
}

fn node_at<'a>(wire: &'a mut Value, form: &str) -> &'a mut Value {
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .iter_mut()
        .find(|node| node["semantic_form"] == form)
        .unwrap_or_else(|| panic!("published {form} node"))
}

/// Appends `node` and its source-map entry, returning its position.
fn push_node(wire: &mut Value, node: Value, region: u64) -> usize {
    let id = node["node_id"].clone();
    let role = node["occurrences"][0]["role"].clone();
    let nodes = wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    // The model root stays the last node of the graph.
    let position = nodes.len() - 1;
    nodes.insert(position, node);
    wire["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(json!({
        "node_id": id, "ordinal": 0, "role": role,
        "regions": [{"end": region + 1, "start": region,
            "source": {"authority": "agent-ix", "identity": "example"}}]}));
    position
}

fn declaration_node(form: &str, identity: &str) -> Value {
    let id = json!({"ordinal": 0, "package": "acme/orders", "path": ["model", form, identity]});
    json!({
        "body": {"members": [], "term": "aggregate"},
        "dependencies": [],
        "node_id": id,
        "node_tag": "model",
        "occurrences": [{"ordinal": 0, "role": "expression"}],
        "owner": {"identity": "acme/orders", "kind": "model", "node": identity},
        "schema_version": "filament.checked-semantic-graph/v2",
        "semantic_form": form,
        "semantic_type": id,
    })
}

fn declaration_id(form: &str, identity: &str) -> Value {
    declaration_node(form, identity)["node_id"].clone()
}

fn add_declarations(wire: &mut Value) {
    push_node(wire, declaration_node("tuple_value_type", SLOT), 9100);
    push_node(wire, declaration_node("variant_type", PHASE), 9101);
    push_node(wire, declaration_node("tuple_value_type", PAIR), 9102);
    push_node(wire, declaration_node("tuple_value_type", WRAP), 9103);
    push_node(wire, declaration_node("variant_type", HELD), 9104);
    for (offset, (form, identity)) in [
        ("tuple_value_type", OPT_POS),
        ("tuple_value_type", REC_POS),
        ("tuple_value_type", OPT_REC_POS),
        ("tuple_value_type", PLAIN_OPT_POS),
        ("tuple_value_type", PLAIN_REC_POS),
        ("variant_type", REC_HELD),
        ("variant_type", PLAIN_HELD),
        ("record_value_type", TIMER),
        ("record_value_type", PLAIN_REC),
    ]
    .into_iter()
    .enumerate()
    {
        push_node(wire, declaration_node(form, identity), 9110 + offset as u64);
    }
}

/// Add a native clock-reference type, a `Reference<Order>` owner parameter and
/// a place-reference application to an already admitted timed-slot package.
fn add_clock_reference(wire: &mut Value, place: &Value) -> (Value, Value, Value, Value, Value) {
    let clock_id = fixture_support::structural_id(
        "example",
        vec![json!("scalar_type"), json!("clock_reference")],
        0,
    );
    let reference_type_id = fixture_support::structural_id(
        "example",
        vec![json!("composite_type"), json!("reference"), json!("order")],
        0,
    );
    let owner_id =
        json!({"ordinal":0,"package":"example","path":["value","parameter","fr829-clock-owner"]});
    let integer_parameter_id =
        json!({"ordinal":0,"package":"example","path":["value","parameter","fr829-clock-slot"]});
    let model_id = order_node();
    push_node(
        wire,
        json!({
            "body":aggregate(vec![]),
            "dependencies":[],
            "node_id":clock_id,
            "node_tag":"scalar_type",
            "occurrences":[{"ordinal":0,"role":"type"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"clock_reference",
            "semantic_type":clock_id,
        }),
        9200,
    );
    let mut reference_dependencies = vec![model_id.clone()];
    sort_ids(&mut reference_dependencies);
    push_node(
        wire,
        json!({
            "body":aggregate(vec![json!({"term":"reference","target":model_id})]),
            "dependencies":reference_dependencies,
            "node_id":reference_type_id,
            "node_tag":"composite_type",
            "occurrences":[{"ordinal":0,"role":"type"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"reference",
            "semantic_type":reference_type_id,
        }),
        9201,
    );
    let integer_id = integer_type();
    push_node(
        wire,
        json!({
            "body":aggregate(vec![
                bind("name", text("self")),
                bind("level", json!({"term":"literal","type":integer_id,"value_kind":"integer","value":"0"})),
            ]),
            "dependencies":[],
            "node_id":owner_id,
            "node_tag":"value",
            "occurrences":[{"ordinal":0,"role":"expression"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"parameter",
            "semantic_type":reference_type_id,
        }),
        9202,
    );
    push_node(
        wire,
        json!({
            "body":aggregate(vec![
                bind("name", text("slot_index")),
                bind("level", json!({"term":"literal","type":integer_id,"value_kind":"integer","value":"0"})),
            ]),
            "dependencies":[],
            "node_id":integer_parameter_id,
            "node_tag":"value",
            "occurrences":[{"ordinal":0,"role":"expression"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"parameter",
            "semantic_type":integer_id,
        }),
        9203,
    );

    let place_reference_id = fixture_support::structural_id(
        "example",
        vec![
            json!("expression"),
            json!("place_reference"),
            json!("fr829-clock-place-ref"),
        ],
        0,
    );
    let mut dependencies = vec![
        place.clone(),
        owner_id.clone(),
        integer_parameter_id.clone(),
    ];
    sort_ids(&mut dependencies);
    push_node(
        wire,
        json!({
            "body":{
                "term":"application",
                "operator":"place_ref",
                "operation":{"identity":"filament.op.clock_reference.ref","laws":[],"leaves":[],"member":null,"mode":null},
                "result_type":clock_id,
                "arguments":[
                    {"term":"reference","target":place},
                    {"term":"reference","target":owner_id},
                    {"term":"reference","target":integer_parameter_id}
                ]
            },
            "dependencies":dependencies,
            "node_id":place_reference_id,
            "node_tag":"expression",
            "occurrences":[{"ordinal":0,"role":"expression"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"place_reference",
            "semantic_type":clock_id,
        }),
        9204,
    );
    (
        place_reference_id,
        clock_id,
        owner_id,
        integer_parameter_id,
        reference_type_id,
    )
}

fn add_clock_reference_equality(wire: &mut Value, term: &Value, operation: &str) {
    let boolean = wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == "boolean")
        .expect("Boolean type")["node_id"]
        .clone();
    let mut dependencies = vec![term.clone()];
    sort_ids(&mut dependencies);
    push_node(
        wire,
        json!({
            "body":{
                "term":"application",
                "operator":"binary",
                "operation":{"identity":operation,"laws":[],"leaves":[],"member":null,"mode":null},
                "result_type":boolean,
                "arguments":[
                    {"term":"reference","target":term},
                    {"term":"reference","target":term}
                ]
            },
            "dependencies":dependencies,
            "node_id":{"ordinal":0,"package":"example","path":["expression","binary",operation]},
            "node_tag":"expression",
            "occurrences":[{"ordinal":0,"role":"expression"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"binary",
            "semantic_type":boolean,
        }),
        9205,
    );
}

fn add_clock_reference_tag_and_tuple(
    wire: &mut Value,
    place_reference: &Value,
    clock_type: &Value,
) -> (Value, Value, Value, Value) {
    let integer = integer_type();
    let tag_type = fixture_support::structural_id(
        "example",
        vec![json!("composite_type"), json!("record"), json!("fr829-tag")],
        0,
    );
    let tag_value = fixture_support::structural_id(
        "example",
        vec![json!("value"), json!("record_value"), json!("fr829-tag")],
        0,
    );
    let tuple_type = fixture_support::structural_id(
        "example",
        vec![
            json!("composite_type"),
            json!("tuple"),
            json!("fr829-clock-reference"),
        ],
        0,
    );
    let tuple_value = fixture_support::structural_id(
        "example",
        vec![
            json!("value"),
            json!("tuple_value"),
            json!("fr829-clock-reference"),
        ],
        0,
    );
    let mut tag_type_dependencies = vec![clock_type.clone(), integer.clone()];
    sort_ids(&mut tag_type_dependencies);
    push_node(
        wire,
        json!({
            "body":aggregate(vec![
                bind("r", json!({"term":"reference","target":clock_type})),
                bind("n", json!({"term":"reference","target":integer})),
            ]),
            "dependencies":tag_type_dependencies,
            "node_id":tag_type,
            "node_tag":"composite_type",
            "occurrences":[{"ordinal":0,"role":"type"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"record",
            "semantic_type":tag_type,
        }),
        9212,
    );
    push_node(
        wire,
        json!({
            "body":aggregate(vec![
                bind("r", json!({"term":"reference","target":place_reference})),
                bind("n", json!({"term":"literal","type":integer,"value_kind":"integer","value":"0"})),
            ]),
            "dependencies":[place_reference],
            "node_id":tag_value,
            "node_tag":"value",
            "occurrences":[{"ordinal":0,"role":"expression"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"record_value",
            "semantic_type":tag_type,
        }),
        9213,
    );
    push_node(
        wire,
        json!({
            "body":aggregate(vec![json!({"term":"reference","target":clock_type})]),
            "dependencies":[clock_type],
            "node_id":tuple_type,
            "node_tag":"composite_type",
            "occurrences":[{"ordinal":0,"role":"type"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"tuple",
            "semantic_type":tuple_type,
        }),
        9214,
    );
    push_node(
        wire,
        json!({
            "body":aggregate(vec![json!({"term":"reference","target":place_reference})]),
            "dependencies":[place_reference],
            "node_id":tuple_value,
            "node_tag":"value",
            "occurrences":[{"ordinal":0,"role":"expression"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"tuple_value",
            "semantic_type":tuple_type,
        }),
        9215,
    );
    (tag_type, tag_value, tuple_type, tuple_value)
}

fn add_object_owner_term(wire: &mut Value, owner: &Value, suffix: &str) -> Value {
    let node_id = json!({
        "ordinal":0,"package":"example","path":["expression","deref",suffix]
    });
    let model_id = order_node();
    let mut dependencies = vec![owner.clone()];
    sort_ids(&mut dependencies);
    push_node(
        wire,
        json!({
            "body":{
                "term":"application",
                "operator":"deref",
                "operation":{"identity":"filament.op.model.deref","laws":[],"leaves":[],"member":null,"mode":null},
                "result_type":model_id,
                "arguments":[{"term":"reference","target":owner}]
            },
            "dependencies":dependencies,
            "node_id":node_id,
            "node_tag":"expression",
            "occurrences":[{"ordinal":0,"role":"expression"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"deref",
            "semantic_type":model_id,
        }),
        9207,
    );
    node_id
}

fn clock_reference_wire() -> (Value, Value, PathBuf, Value, Value, Value, Value, Value) {
    let (mut wire, document, proposal) = admitted_with(&[set_place()]);
    add_declarations(&mut wire);
    let place = id_of("ss-set-tuple-0");
    let (place_reference, clock, owner, slot, reference_type) =
        add_clock_reference(&mut wire, &place);
    add_clock_reference_tag_and_tuple(&mut wire, &place_reference, &clock);
    for operation in [
        "filament.op.clock_reference.eq",
        "filament.op.clock_reference.ne",
    ] {
        add_clock_reference_equality(&mut wire, &place_reference, operation);
    }
    fixture_support::refresh_identity(&mut wire);
    let place_reference = wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.clock_reference.ref")
        .expect("place-reference application")["node_id"]
        .clone();
    (
        wire,
        document,
        proposal,
        place_reference,
        clock,
        owner,
        slot,
        reference_type,
    )
}

#[trace("FR-829-AC-1", "FR-829-AC-5")]
#[test]
fn clock_reference_place_and_equalities_admit_through_public_package_reader() {
    let (wire, document, proposal, _, _, _, _, _) = clock_reference_wire();
    let result = read(&wire, &document, &proposal, "clock-reference place read");
    let CheckedPackageV2ReadResult::Admitted(package) = result else {
        panic!("clock-reference place and equality package must admit: {result:?}");
    };
    let nodes = &package.resolved_graph().nodes;
    assert!(nodes
        .iter()
        .any(|node| node.semantic_form.as_ref() == "place_reference"));
    let operations = nodes
        .iter()
        .filter_map(|node| match &node.body {
            CheckedTerm::Application { operation, .. } => Some(operation.identity()?),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(operations.contains(&"filament.op.clock_reference.eq"));
    assert!(operations.contains(&"filament.op.clock_reference.ne"));
    assert!(operations.contains(&"filament.op.clock_reference.ref"));
    assert!(nodes
        .iter()
        .any(|node| node.semantic_form.as_ref() == "record_value"));
    let tuple_value = nodes
        .iter()
        .find(|node| node.semantic_form.as_ref() == "tuple_value")
        .expect("one-element clock-reference tuple value");
    let CheckedTerm::Aggregate { members, .. } = &tuple_value.body else {
        panic!("tuple value is an aggregate");
    };
    assert_eq!(members.len(), 1);
}

fn clock_reference_application(wire: &mut Value) -> &mut Value {
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .iter_mut()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.clock_reference.ref")
        .expect("place-reference application")
}

fn clock_reference_dependencies(application: &mut Value) {
    let mut dependencies = application["body"]["arguments"]
        .as_array()
        .expect("arguments")
        .iter()
        .filter_map(|argument| {
            argument["target"]
                .as_object()
                .map(|_| argument["target"].clone())
        })
        .collect::<Vec<_>>();
    sort_ids(&mut dependencies);
    dependencies.dedup();
    application["dependencies"] = json!(dependencies);
}

fn assert_clock_reference_refusal(
    wire: &Value,
    document: &Value,
    proposal: &Path,
    name: &str,
    cause: Cause,
    pointer: &str,
) {
    let result = read(wire, document, proposal, name);
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("{name} must refuse through the strict package reader: {result:?}");
    };
    assert_eq!(refusal.code, Code::IllTyped, "{name}: {refusal:?}");
    assert_eq!(refusal.cause, Some(cause), "{name}: {refusal:?}");
    assert!(
        refusal.loci[0]
            .path
            .as_ref()
            .is_some_and(|actual| actual.to_string().ends_with(pointer)),
        "{name}: {:?} must end with {pointer}",
        refusal.loci[0].path
    );
}

fn replace_json_text(value: &mut Value, old: &str, new: &str) {
    match value {
        Value::String(text) => *text = text.replace(old, new),
        Value::Array(values) => values
            .iter_mut()
            .for_each(|value| replace_json_text(value, old, new)),
        Value::Object(values) => values
            .values_mut()
            .for_each(|value| replace_json_text(value, old, new)),
        _ => {}
    }
}

#[trace("FR-829-AC-6")]
#[test]
fn clock_reference_adverse_applications_refuse_through_public_package_reader() {
    let (base, document, proposal, place_reference, clock_type, owner, slot, reference_type) =
        clock_reference_wire();

    let mut wrong_count = base.clone();
    clock_reference_application(&mut wrong_count)["body"]["arguments"]
        .as_array_mut()
        .expect("arguments")
        .remove(2);
    let app = clock_reference_application(&mut wrong_count);
    clock_reference_dependencies(app);
    fixture_support::refresh_identity(&mut wrong_count);
    assert_clock_reference_refusal(
        &wrong_count,
        &document,
        &proposal,
        "place reference missing its slot argument",
        Cause::OperatorIneligible,
        "/body/arguments",
    );

    let mut wrong_place = base.clone();
    clock_reference_application(&mut wrong_place)["body"]["arguments"][0] =
        json!({"term":"reference","target":clock_type});
    let app = clock_reference_application(&mut wrong_place);
    clock_reference_dependencies(app);
    fixture_support::refresh_identity(&mut wrong_place);
    assert_clock_reference_refusal(
        &wrong_place,
        &document,
        &proposal,
        "place reference with a scalar type as its first argument",
        Cause::OperatorIneligible,
        "/body/arguments/0",
    );

    let map_place = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| {
            node["semantic_form"] == "clock_place" && node["body"].to_string().contains("map")
        })
        .expect("published Map clock place")["node_id"]
        .clone();
    let mut map_place_reference = base.clone();
    clock_reference_application(&mut map_place_reference)["body"]["arguments"][0] =
        json!({"term":"reference","target":map_place});
    let app = clock_reference_application(&mut map_place_reference);
    clock_reference_dependencies(app);
    fixture_support::refresh_identity(&mut map_place_reference);
    assert_clock_reference_refusal(
        &map_place_reference,
        &document,
        &proposal,
        "place reference under a Map slot",
        Cause::TypeMismatch,
        "/body/arguments/0",
    );

    let mut integer_owner = base.clone();
    clock_reference_application(&mut integer_owner)["body"]["arguments"][1] =
        json!({"term":"reference","target":slot});
    let app = clock_reference_application(&mut integer_owner);
    clock_reference_dependencies(app);
    fixture_support::refresh_identity(&mut integer_owner);
    assert_clock_reference_refusal(
        &integer_owner,
        &document,
        &proposal,
        "place reference with an Integer owner",
        Cause::TypeMismatch,
        "/body/arguments/1",
    );

    let mut object_owner = base.clone();
    let object_owner_id = add_object_owner_term(&mut object_owner, &owner, "fr829-owner-object");
    clock_reference_application(&mut object_owner)["body"]["arguments"][1] =
        json!({"term":"reference","target":object_owner_id});
    let app = clock_reference_application(&mut object_owner);
    clock_reference_dependencies(app);
    fixture_support::refresh_identity(&mut object_owner);
    assert_clock_reference_refusal(
        &object_owner,
        &document,
        &proposal,
        "place reference with an object-valued dereference owner",
        Cause::OperatorIneligible,
        "/body/arguments/1",
    );

    let place = id_of("ss-set-tuple-0");
    let boolean = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == "boolean")
        .expect("Boolean type")["node_id"]
        .clone();
    let mut presence_owner = base.clone();
    let object_owner_id =
        add_object_owner_term(&mut presence_owner, &owner, "fr829-presence-owner-object");
    let mut dependencies = vec![place.clone(), object_owner_id.clone(), slot.clone()];
    sort_ids(&mut dependencies);
    push_node(
        &mut presence_owner,
        json!({
            "body":{
                "term":"application",
                "operator":"present",
                "operation":{"identity":"filament.op.option.present","laws":[],"leaves":[],"member":null,"mode":null},
                "result_type":boolean,
                "arguments":[
                    {"term":"reference","target":place},
                    {"term":"reference","target":object_owner_id},
                    {"term":"reference","target":slot}
                ]
            },
            "dependencies":dependencies,
            "node_id":{"ordinal":0,"package":"example","path":["expression","presence_read","fr829-object-owner"]},
            "node_tag":"expression",
            "occurrences":[{"ordinal":0,"role":"expression"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"presence_read",
            "semantic_type":boolean,
        }),
        9209,
    );
    fixture_support::refresh_identity(&mut presence_owner);
    assert_clock_reference_refusal(
        &presence_owner,
        &document,
        &proposal,
        "presence_read with an object-valued dereference owner",
        Cause::OperatorIneligible,
        "/body/arguments/1",
    );

    let mut slot_domain_owner = base.clone();
    let slot_domain_place = add_place(
        &mut slot_domain_owner,
        &clock_reference_slot_domain_place(),
        9212,
    );
    let object_owner_id = add_object_owner_term(
        &mut slot_domain_owner,
        &owner,
        "fr829-slot-domain-owner-object",
    );
    let integer_type_id = integer_type();
    let set_type_id = fixture_support::structural_id(
        "example",
        vec![json!("composite_type"), json!("set"), json!("integer")],
        0,
    );
    let mut set_dependencies = vec![integer_type_id.clone()];
    sort_ids(&mut set_dependencies);
    push_node(
        &mut slot_domain_owner,
        json!({
            "body":aggregate(vec![json!({"term":"reference","target":integer_type_id})]),
            "dependencies":set_dependencies,
            "node_id":set_type_id,
            "node_tag":"composite_type",
            "occurrences":[{"ordinal":0,"role":"type"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"set",
            "semantic_type":set_type_id,
        }),
        9210,
    );
    let mut dependencies = vec![slot_domain_place.clone(), object_owner_id.clone()];
    sort_ids(&mut dependencies);
    push_node(
        &mut slot_domain_owner,
        json!({
            "body":{
                "term":"application",
                "operator":"slots",
                "operation":{"identity":"filament.op.option.slots","laws":[],"leaves":[],"member":null,"mode":null},
                "result_type":set_type_id,
                "arguments":[
                    {"term":"reference","target":slot_domain_place},
                    {"term":"reference","target":object_owner_id}
                ]
            },
            "dependencies":dependencies,
            "node_id":{"ordinal":0,"package":"example","path":["expression","presence_read","fr829-slot-domain-owner"]},
            "node_tag":"expression",
            "occurrences":[{"ordinal":0,"role":"expression"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"presence_read",
            "semantic_type":set_type_id,
        }),
        9211,
    );
    fixture_support::refresh_identity(&mut slot_domain_owner);
    assert_clock_reference_refusal(
        &slot_domain_owner,
        &document,
        &proposal,
        "FR-772 slot domain with an object-valued dereference owner",
        Cause::OperatorIneligible,
        "/body/arguments/1",
    );

    let mut wrong_reference = base.clone();
    let mut call_document = document.clone();
    let order_type = call_document["types"]
        .as_array()
        .expect("types")
        .iter()
        .find(|ty| ty["identity"] == "ix://acme/orders/Order")
        .expect("Order object type")
        .clone();
    let call_identity = "ix://acme/orders/Call";
    let mut call_type = order_type;
    replace_json_text(&mut call_type, "ix://acme/orders/Order", call_identity);
    replace_json_text(&mut call_type, "Order", "Call");
    call_type["identity"] = json!(call_identity);
    call_type["displayName"] = json!("Call");
    call_document["types"]
        .as_array_mut()
        .expect("selected document types")
        .push(call_type);
    let call_model = declaration_id("object_type", call_identity);
    push_node(
        &mut wrong_reference,
        declaration_node("object_type", call_identity),
        9208,
    );
    // Keep the published Order timed root and its places valid. Give Call its
    // own well-formed clock place/root so the strict reader reaches the
    // Reference<Order> owner check instead of rejecting a mismatched root.
    let mut call_place = clock_reference_slot_domain_place();
    for row in &mut call_place.rows {
        replace_json_text(row, "ix://acme/orders/Order", call_identity);
    }
    let call_place_id = id_of("fr829-call-clock-place");
    let mut call_place_dependencies = vec![call_model.clone(), integer_type()];
    sort_ids(&mut call_place_dependencies);
    push_node(
        &mut wrong_reference,
        json!({
            "body": aggregate(vec![
                bind("model", json!({"term":"reference", "target":call_model})),
                bind("path", aggregate(call_place.steps)),
                bind("resolved_path", aggregate(call_place.rows)),
            ]),
            "dependencies": call_place_dependencies,
            "node_id": call_place_id,
            "node_tag": "timed_model",
            "occurrences": [{"ordinal":0,"role":"expression"}],
            "schema_version": "filament.checked-semantic-graph/v2",
            "semantic_form": "clock_place",
            "semantic_type": call_place_id,
        }),
        9209,
    );
    let mut call_root = wrong_reference["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "timed_model")
        .expect("published timed root")
        .clone();
    let call_root_id =
        fixture_support::structural_id("example", vec![json!("Example"), json!("TimedCall")], 0);
    call_root["node_id"] = call_root_id.clone();
    call_root["semantic_type"] = call_root_id;
    call_root["declaration"]["qualified_name"] = json!(["Example", "TimedCall"]);
    call_root["body"]["members"][0]["value"]["target"] = call_model.clone();
    call_root["body"]["members"][3]["value"]["members"] =
        json!([{"term":"reference", "target":call_place_id}]);
    for member in call_root["body"]["members"]
        .as_array_mut()
        .expect("timed root bindings")
        .iter_mut()
        .skip(4)
    {
        member["value"]["members"] = json!([]);
    }
    let time_dimension = call_root["body"]["members"][1]["value"]["target"].clone();
    let source = call_root["body"]["members"][2]["value"]["target"].clone();
    let mut call_root_dependencies =
        vec![call_model, time_dimension, source, call_place_id.clone()];
    sort_ids(&mut call_root_dependencies);
    call_root_dependencies.dedup();
    call_root["dependencies"] = json!(call_root_dependencies);
    push_node(&mut wrong_reference, call_root, 9210);
    let app = clock_reference_application(&mut wrong_reference);
    app["body"]["arguments"][0] = json!({"term":"reference", "target":call_place_id});
    clock_reference_dependencies(app);
    fixture_support::refresh_identity(&mut wrong_reference);
    assert_clock_reference_refusal(
        &wrong_reference,
        &call_document,
        &proposal,
        "Reference<Order> owner for a Call clock place",
        Cause::TypeMismatch,
        "/body/arguments/1",
    );

    let mut wrong_result = base.clone();
    clock_reference_application(&mut wrong_result)["body"]["result_type"] = reference_type;
    fixture_support::refresh_identity(&mut wrong_result);
    assert_clock_reference_refusal(
        &wrong_result,
        &document,
        &proposal,
        "place reference with a Reference result type",
        Cause::TypeMismatch,
        "/body/result_type",
    );

    for operation in ["filament.op.reference.eq", "filament.op.integer.lt"] {
        let mut ineligible = base.clone();
        add_clock_reference_equality(&mut ineligible, &place_reference, operation);
        fixture_support::refresh_identity(&mut ineligible);
        assert_clock_reference_refusal(
            &ineligible,
            &document,
            &proposal,
            operation,
            Cause::OperatorIneligible,
            "/body/arguments/0",
        );
    }

    let mut sum = base;
    let integer_id = integer_type();
    let sequence_integer = fixture_support::structural_id(
        "example",
        vec![json!("composite_type"), json!("sequence"), json!("integer")],
        0,
    );
    push_node(
        &mut sum,
        json!({
            "body": aggregate(vec![json!({"term":"reference", "target":integer_id})]),
            "dependencies": [integer_id],
            "node_id": sequence_integer,
            "node_tag": "composite_type",
            "occurrences": [{"ordinal":0,"role":"type"}],
            "schema_version": "filament.checked-semantic-graph/v2",
            "semantic_form": "sequence",
            "semantic_type": sequence_integer,
        }),
        9206,
    );
    let collection = json!({"ordinal":0,"package":"example",
        "path":["expression","collection","fr829-integer-collection"]});
    push_node(
        &mut sum,
        json!({
            "body": {
                "term":"application",
                "operator":"collection",
                "operation":{"identity":"filament.op.collection.sequence","laws":[],"leaves":[],"member":null,"mode":null},
                "result_type":sequence_integer,
                "arguments":[{"term":"literal","type":integer_id,"value_kind":"integer","value":"1"}]
            },
            "dependencies": [],
            "node_id": collection,
            "node_tag": "expression",
            "occurrences": [{"ordinal":0,"role":"expression"}],
            "schema_version": "filament.checked-semantic-graph/v2",
            "semantic_form": "collection",
            "semantic_type": sequence_integer,
        }),
        9207,
    );
    let mut sum_dependencies = vec![
        place_reference.clone(),
        collection.clone(),
        integer_id.clone(),
    ];
    sort_ids(&mut sum_dependencies);
    push_node(
        &mut sum,
        json!({
            "body":{
                "term":"application",
                "operator":"collection",
                "operation":{"identity":"filament.op.collection.sum.integer","laws":[],"leaves":[],"member":{"kind":"type_argument","declaration":integer_id},"mode":null},
                "result_type":integer_id,
                "arguments":[
                    {"term":"reference","target":collection},
                    {"term":"binding","name":"item","value":{"term":"reference","target":place_reference}}
                ]
            },
            "dependencies":sum_dependencies,
            "node_id":{"ordinal":0,"package":"example","path":["expression","collection","fr829-clock-reference-sum"]},
            "node_tag":"expression",
            "occurrences":[{"ordinal":0,"role":"expression"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"collection",
            "semantic_type":integer_id,
        }),
        9208,
    );
    fixture_support::refresh_identity(&mut sum);
    assert_clock_reference_refusal(
        &sum,
        &document,
        &proposal,
        "sum with a clock-reference binder body",
        Cause::OperatorIneligible,
        "/body/arguments/1",
    );
}

/// A `value`/`union_value` of `Phase` selecting `case` over `payload` terms.
fn phase_value(case: &str, payload: Vec<Value>, dependencies: Vec<Value>) -> Value {
    let id = json!({"ordinal": 0, "package": "example",
        "path": ["value", "union_value", case, "phase"]});
    json!({
        "body": aggregate(vec![bind(case, aggregate(payload))]),
        "dependencies": dependencies,
        "node_id": id,
        "node_tag": "value",
        "occurrences": [{"ordinal": 0, "role": "expression"}],
        "schema_version": "filament.checked-semantic-graph/v2",
        "semantic_form": "union_value",
        "semantic_type": declaration_id("variant_type", PHASE),
    })
}

fn describe(result: &CheckedPackageV2ReadResult) -> String {
    match result {
        CheckedPackageV2ReadResult::Admitted(_) => "admitted".into(),
        CheckedPackageV2ReadResult::Refused(refusal) => format!(
            "{:?} {} {:?} {:?}",
            refusal.document_pointer,
            code_word(refusal.code),
            refusal.cause.map(cause_word),
            refusal
                .loci
                .first()
                .and_then(|locus| locus.path.as_ref())
                .map(ToString::to_string),
        ),
        _ => "other".into(),
    }
}

fn map_type(identity: &str, keys: &str) -> Value {
    json!({"constraints": [], "displayName": "M", "extensions": [], "identity": identity,
        "kind": "map", "keys": keys, "values": "ix://filament/native/Integer",
        "bound": {"lower": 0}, "unknownPolicy": "reject", "roles": [],
        "origin": {"source": {"path": "orders/M.md",
            "sourceIdentity": "ix://acme/orders/spec", "startColumn": 1, "startLine": 1}}})
}

fn sort_ids(ids: &mut [Value]) {
    ids.sort_by_cached_key(|id| {
        serde_json::from_value::<filament_contract_model::CheckedNodeId>(id.clone())
            .expect("typed node id")
    });
}

/// The reset of `place` beside the frame that writes `Order.ph`: a copy of the
/// published reset with no slot binders, written by the published anchor whose
/// frame also modifies `written`.
fn add_reset(wire: &mut Value, place: &Value, written: &str) {
    let mut reset = node_at(wire, "clock_reset").clone();
    let id = json!({"ordinal": 0, "package": "example", "path": ["timed_model", "clock_reset", "phase"]});
    let old_place = reset["body"]["members"][2]["value"]["target"].clone();
    let slot = reset["body"]["members"][4]["value"]["members"][0]["target"].clone();
    reset["body"]["members"][2]["value"]["target"] = place.clone();
    reset["body"]["members"][4]["value"]["members"] = json!([]);
    let mut dependencies: Vec<Value> = reset["dependencies"]
        .as_array()
        .expect("reset dependencies")
        .iter()
        .filter(|dependency| **dependency != old_place && **dependency != slot)
        .cloned()
        .collect();
    dependencies.push(place.clone());
    sort_ids(&mut dependencies);
    reset["dependencies"] = json!(dependencies);
    reset["node_id"] = id.clone();
    reset["semantic_type"] = id.clone();
    push_node(wire, reset, 9300);
    let root = node_at(wire, "timed_model");
    root["body"]["members"][4]["value"]["members"]
        .as_array_mut()
        .expect("resets")
        .push(json!({"term": "reference", "target": id}));
    let mut root_dependencies = root["dependencies"].as_array().expect("deps").clone();
    root_dependencies.push(id);
    sort_ids(&mut root_dependencies);
    root["dependencies"] = json!(root_dependencies);
    let frame = wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .iter_mut()
        .find(|node| {
            node["semantic_form"] == "frame" && node["body"]["modifies"][0]["name"] == "clock"
        })
        .expect("anchor frame");
    frame["body"]["modifies"]
        .as_array_mut()
        .expect("modifies")
        .push(
            json!({"declaration": order_node(), "kind": "field", "name": written,
            "scope": "every-object"}),
        );
}

fn project(position: u64, result: Value) -> Vec<Value> {
    let parameter = json!({
        "body": aggregate(vec![bind("name", text("sl")), bind("level", json!({"term": "literal", "type": integer_type(), "value": "0", "value_kind": "integer"}))]),
        "dependencies": [],
        "node_id": {"ordinal": 0, "package": "example", "path": ["value", "parameter", "sl"]},
        "node_tag": "value",
        "occurrences": [{"ordinal": 0, "role": "expression"}],
        "schema_version": "filament.checked-semantic-graph/v2",
        "semantic_form": "parameter",
        "semantic_type": declaration_id("tuple_value_type", SLOT),
    });
    let reference = json!({"term": "reference", "target": parameter["node_id"]});
    let mut dependencies = vec![
        declaration_id("tuple_value_type", SLOT),
        parameter["node_id"].clone(),
    ];
    sort_ids(&mut dependencies);
    let application = json!({
        "body": {
            "arguments": [reference],
            "operation": {"identity": "filament.op.tuple.project", "laws": [], "leaves": [],
                "member": {"declaration": declaration_id("tuple_value_type", SLOT),
                    "kind": "position", "position": position},
                "mode": null},
            "operator": "query",
            "result_type": result,
            "term": "application"},
        "dependencies": dependencies,
        "node_id": {"ordinal": 0, "package": "example",
            "path": ["expression", "query", "project", position.to_string()]},
        "node_tag": "expression",
        "occurrences": [{"ordinal": 0, "role": "expression"}],
        "schema_version": "filament.checked-semantic-graph/v2",
        "semantic_form": "query",
        "semantic_type": result,
    });
    vec![parameter, application]
}

/// `left <operation> right` over two parameters, each typed by its `sides`
/// declaration (form, identity); returns the two parameters and the comparison, in that order.
fn equality(operation: &str, sides: [(&str, &str); 2], names: [&str; 2]) -> Vec<Value> {
    let parameter = |name: &str, (form, identity): (&str, &str)| {
        json!({
            "body": aggregate(vec![bind("name", text(name)), bind("level", json!({"term": "literal", "type": integer_type(), "value": "0", "value_kind": "integer"}))]),
            "dependencies": [],
            "node_id": {"ordinal": 0, "package": "example", "path": ["value", "parameter", name]},
            "node_tag": "value",
            "occurrences": [{"ordinal": 0, "role": "expression"}],
            "schema_version": "filament.checked-semantic-graph/v2",
            "semantic_form": "parameter",
            "semantic_type": declaration_id(form, identity),
        })
    };
    let left = parameter(names[0], sides[0]);
    let right = parameter(names[1], sides[1]);
    let mut dependencies = vec![left["node_id"].clone(), right["node_id"].clone()];
    sort_ids(&mut dependencies);
    let application = json!({
        "body": {
            "arguments": [
                {"term": "reference", "target": left["node_id"]},
                {"term": "reference", "target": right["node_id"]}],
            "operation": {"identity": operation, "laws": [], "leaves": [],
                "member": null, "mode": null},
            "operator": "binary",
            "result_type": integer_type(),
            "term": "application"},
        "dependencies": dependencies,
        "node_id": {"ordinal": 0, "package": "example",
            "path": ["expression", "binary", names[0], names[1]]},
        "node_tag": "expression",
        "occurrences": [{"ordinal": 0, "role": "expression"}],
        "schema_version": "filament.checked-semantic-graph/v2",
        "semantic_form": "binary",
        "semantic_type": integer_type(),
    });
    vec![left, right, application]
}

fn refused(
    result: CheckedPackageV2ReadResult,
    label: &str,
) -> filament_contract_model::CheckedPackageRefusal {
    match result {
        CheckedPackageV2ReadResult::Refused(refusal) => refusal,
        other => panic!("{label}: expected a refusal, got {}", describe(&other)),
    }
}

fn pointer_of(refusal: &filament_contract_model::CheckedPackageRefusal) -> String {
    refusal.loci[0]
        .path
        .as_ref()
        .expect("refusal pointer")
        .to_string()
}

fn assert_no_presence_member(term: &Value) {
    match term {
        Value::Object(members) => {
            assert_ne!(
                members.get("name").and_then(Value::as_str),
                Some("presence"),
                "a clock place carries no presence bit"
            );
            members.values().for_each(assert_no_presence_member);
        }
        Value::Array(values) => values.iter().for_each(assert_no_presence_member),
        _ => {}
    }
}

/// FR-322-AC-399: a `Clock` tuple position and a `Clock` variant payload are
/// admitted as clock members of the selected document (TK-08, TK-09), and the
/// clock places over them admit with a row per step ending at the `Clock`
/// terminal. No node stands for a clock, the place carries no presence bit,
/// and the `Slot` and `Phase` declaration nodes keep their empty bodies.
#[trace("TC-048", "FR-038-AC-548", "FR-069-AC-9")]
#[test]
fn clock_tuple_position_and_union_payload_places_admit_without_a_clock_node() {
    let (mut wire, document, proposal) = admitted_with(&[slot_place(), phase_place(), set_place()]);
    add_declarations(&mut wire);
    let CheckedPackageV2ReadResult::Admitted(package) = read(&wire, &document, &proposal, "places")
    else {
        panic!("the clock tuple position and union payload places must admit");
    };
    let nodes = &package.resolved_graph().nodes;
    assert!(
        !nodes
            .iter()
            .any(|node| node.semantic_form.as_ref() == "clock"),
        "no node stands for a clock"
    );
    let places: Vec<_> = nodes
        .iter()
        .filter(|node| node.semantic_form.as_ref() == "clock_place")
        .filter(|node| {
            serde_json::to_value(&node.body)
                .expect("place body")
                .to_string()
                .contains("Slot")
                || serde_json::to_value(&node.body)
                    .expect("place body")
                    .to_string()
                    .contains("Phase")
        })
        .collect();
    assert_eq!(
        places.len(),
        3,
        "the three published aggregate clock places"
    );
    for place in places {
        let body = serde_json::to_value(&place.body).expect("place body");
        assert_eq!(body["members"].as_array().map(Vec::len), Some(3));
        assert_no_presence_member(&body);
        let steps = body["members"][1]["value"]["members"]
            .as_array()
            .expect("path")
            .len();
        let rows = body["members"][2]["value"]["members"]
            .as_array()
            .expect("rows")
            .len();
        assert_eq!(steps, rows, "one resolved_path row for each path step");
    }
    let phase = nodes
        .iter()
        .find(|node| {
            node.semantic_form.as_ref() == "variant_type"
                && node.node_id.package.as_ref() == "acme/orders"
        })
        .expect("Phase declaration");
    let body = package
        .model_variant_body(&phase.node_id)
        .expect("selected Phase");
    assert_eq!(body.family(), "union");
    let arities: Vec<_> = body
        .cases()
        .map(|case| (case.name().to_owned(), case.arity()))
        .collect();
    assert_eq!(
        arities,
        vec![("Armed".to_owned(), 0), ("Idle".to_owned(), 0)],
        "a clock payload is payload arity 0 in every data read"
    );
    assert!(matches!(
        package.model_tuple_position_type(
            &nodes
                .iter()
                .find(|node| node.semantic_form.as_ref() == "tuple_value_type"
                    && node.node_id.package.as_ref() == "acme/orders")
                .expect("Slot declaration")
                .node_id,
            0
        ),
        Some(filament_contract_model::CheckedMemberType::Clock)
    ));
    for form in ["tuple_value_type", "variant_type"] {
        let declaration = nodes
            .iter()
            .find(|node| {
                node.semantic_form.as_ref() == form
                    && node.node_id.package.as_ref() == "acme/orders"
            })
            .expect("declaration node");
        assert_eq!(
            serde_json::to_value(&declaration.body).expect("body"),
            json!({"members": [], "term": "aggregate"}),
            "{form} is unchanged by its clock member"
        );
    }
}

/// Each defect of a tuple or union step refuses `malformed-clock-place` at the
/// first row that does not join the selected declaration.
#[trace("TC-048", "FR-038-AC-548")]
#[test]
fn forged_tuple_and_union_clock_place_rows_refuse_at_the_differing_row() {
    let forged =
        |name: &'static str, steps: Vec<Value>, rows: Vec<Value>| Place { name, steps, rows };
    let cases = [
        (
            "position past the tuple",
            forged(
                "tuple-2",
                vec![field("sl"), tuple(2)],
                vec![
                    row(0, ORDER, "ix://acme/orders/Order/sl", SLOT, "none", "", ""),
                    row(1, SLOT, "ix://acme/orders/Slot/p2", CLOCK, "none", "", ""),
                ],
            ),
            None,
        ),
        (
            "another position's identity",
            forged(
                "tuple-0-p1",
                vec![field("sl"), tuple(0)],
                vec![
                    row(0, ORDER, "ix://acme/orders/Order/sl", SLOT, "none", "", ""),
                    row(1, SLOT, "ix://acme/orders/Slot/p1", CLOCK, "none", "", ""),
                ],
            ),
            None,
        ),
        (
            "data position as the terminal",
            forged(
                "tuple-1",
                vec![field("sl"), tuple(1)],
                vec![
                    row(0, ORDER, "ix://acme/orders/Order/sl", SLOT, "none", "", ""),
                    row(
                        1,
                        SLOT,
                        "ix://acme/orders/Slot/p1",
                        "ix://filament/native/Integer",
                        "none",
                        "",
                        "",
                    ),
                ],
            ),
            None,
        ),
        (
            "nullary case",
            forged(
                "union-idle",
                vec![field("ph"), union_case("Idle")],
                vec![
                    row(0, ORDER, "ix://acme/orders/Order/ph", PHASE, "none", "", ""),
                    row(
                        1,
                        PHASE,
                        "ix://acme/orders/variant/Phase-Idle",
                        CLOCK,
                        "none",
                        "",
                        "",
                    ),
                ],
            ),
            None,
        ),
        (
            "undeclared case",
            forged(
                "union-gone",
                vec![field("ph"), union_case("Gone")],
                vec![
                    row(0, ORDER, "ix://acme/orders/Order/ph", PHASE, "none", "", ""),
                    row(
                        1,
                        PHASE,
                        "ix://acme/orders/variant/Phase-Gone",
                        CLOCK,
                        "none",
                        "",
                        "",
                    ),
                ],
            ),
            None,
        ),
        (
            "another case's identity",
            forged(
                "union-armed-idle-identity",
                vec![field("ph"), union_case("Armed")],
                vec![
                    row(0, ORDER, "ix://acme/orders/Order/ph", PHASE, "none", "", ""),
                    row(
                        1,
                        PHASE,
                        "ix://acme/orders/variant/Phase-Idle",
                        CLOCK,
                        "none",
                        "",
                        "",
                    ),
                ],
            ),
            None,
        ),
        (
            "position no longer a clock in the document",
            slot_place(),
            Some((
                "/types/4/positions/0/typeRef",
                "ix://filament/native/Integer",
            )),
        ),
        (
            "payload no longer a clock in the document",
            phase_place(),
            Some((
                "/types/5/variants/0/payloadType",
                "ix://filament/native/Integer",
            )),
        ),
        (
            "set bound different from the field's",
            forged(
                "set-bound-3",
                vec![field("sls"), slot("set", 0, 3), tuple(0)],
                set_place().rows,
            ),
            None,
        ),
    ];
    for (label, place, edit) in cases {
        let (mut wire, mut document, proposal) = published();
        let id = add_place(&mut wire, &place, 9000);
        let position = wire["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["node_id"] == id)
            .expect("added place");
        if let Some((pointer, value)) = edit {
            *document.pointer_mut(pointer).expect("selected member") = json!(value);
        }
        let refusal = refused(read(&wire, &document, &proposal, label), label);
        assert_eq!(
            (refusal.code, refusal.cause),
            (Code::InvalidPackage, Some(Cause::MalformedClockPlace)),
            "{label}"
        );
        let row = if label == "set bound different from the field's" {
            0
        } else {
            1
        };
        assert_eq!(
            pointer_of(&refusal),
            format!("/semantic_graph/nodes/{position}/body/members/2/value/members/{row}"),
            "{label}"
        );
    }
}

/// `Phase::Armed` is a `union_value` with the empty payload `aggregate`; a
/// payload term on the clock case is no construction of the member.
#[trace("TC-048", "FR-038-AC-549")]
#[test]
fn union_value_of_a_clock_case_carries_the_empty_payload() {
    for (case, payload) in [("Armed", false), ("Idle", false), ("Armed", true)] {
        let (mut wire, document, proposal) = admitted_with(&[]);
        add_declarations(&mut wire);
        let literal = node_at(&mut wire, "literal")["node_id"].clone();
        let terms = if payload {
            vec![json!({"term": "reference", "target": literal})]
        } else {
            vec![]
        };
        let dependencies = if payload { vec![literal] } else { vec![] };
        let position = push_node(&mut wire, phase_value(case, terms, dependencies), 9200);
        let result = read(&wire, &document, &proposal, case);
        if !payload {
            assert_eq!(
                describe(&result),
                "admitted",
                "{case} with the empty payload"
            );
            continue;
        }
        let refusal = refused(result, "clock case with a payload");
        assert_eq!(
            (refusal.code, refusal.cause),
            (Code::IllTyped, Some(Cause::TypeMismatch))
        );
        assert_eq!(
            pointer_of(&refusal),
            format!("/semantic_graph/nodes/{position}")
        );
    }
}

/// The postcondition `self.p = Phase::Armed(0 ms)` is a `clock_reset` of the
/// `Armed` place beside the `union_value` with the empty payload; the reset
/// needs the operation's frame to write `p`.
#[trace("TC-048", "FR-038-AC-550")]
#[test]
fn writing_a_clock_union_case_is_a_reset_of_its_place() {
    let build = |written: &str| {
        let (mut wire, document, proposal) = admitted_with(&[phase_place()]);
        add_declarations(&mut wire);
        push_node(&mut wire, phase_value("Armed", vec![], vec![]), 9200);
        add_reset(&mut wire, &id_of("p-union-armed"), written);
        (wire, document, proposal)
    };
    let (wire, document, proposal) = build("ph");
    let CheckedPackageV2ReadResult::Admitted(package) = read(&wire, &document, &proposal, "reset")
    else {
        panic!("the reset of the Armed place must admit");
    };
    let nodes = &package.resolved_graph().nodes;
    assert!(nodes
        .iter()
        .any(|node| node.semantic_form.as_ref() == "clock_reset"
            && serde_json::to_value(&node.body)
                .expect("reset body")
                .to_string()
                .contains("p-union-armed")));
    assert!(!nodes
        .iter()
        .any(|node| node.semantic_form.as_ref() == "clock"));

    let (wire, document, proposal) = build("sl");
    let refusal = refused(read(&wire, &document, &proposal, "unwritten"), "unwritten");
    assert_eq!(
        (refusal.code, refusal.cause),
        (Code::InvalidPackage, Some(Cause::TimedNodeReference))
    );
}

/// `filament.op.tuple.project` of a clock position in a value position refuses
/// `invalid_timed_model`/`clock-read-outside-constraint` at the application; a
/// data position of the same tuple projects.
#[trace("TC-048", "FR-038-AC-551")]
#[test]
fn projecting_a_clock_tuple_position_refuses_clock_read_outside_constraint() {
    for (position, clock) in [(1, false), (0, true)] {
        let (mut wire, document, proposal) = admitted_with(&[]);
        add_declarations(&mut wire);
        let nodes = project(position, integer_type());
        let mut at = 0;
        for (offset, node) in nodes.into_iter().enumerate() {
            at = push_node(&mut wire, node, 9400 + offset as u64);
        }
        let result = read(&wire, &document, &proposal, "project");
        if !clock {
            assert_eq!(describe(&result), "admitted", "position {position}");
            continue;
        }
        let refusal = refused(result, "clock position");
        assert_eq!(
            (refusal.code, refusal.cause),
            (
                Code::InvalidTimedModel,
                Some(Cause::ClockReadOutsideConstraint)
            )
        );
        assert_eq!(pointer_of(&refusal), format!("/semantic_graph/nodes/{at}"));
    }
}

/// A map keyed by the clock-bearing `Slot` or `Phase` refuses
/// `ill_typed`/`operator-ineligible` at its key type; a scalar key admits.
#[trace("TC-048", "FR-038-AC-553")]
#[test]
fn map_keyed_by_a_clock_bearing_type_refuses_at_the_key() {
    for (keys, admitted) in [
        (SLOT, false),
        (PHASE, false),
        ("ix://filament/native/Text", true),
    ] {
        let (wire, mut document, proposal) = admitted_with(&[]);
        let types = document["types"].as_array_mut().expect("types");
        let at = types.len();
        types.push(map_type("ix://acme/orders/KeyedMap", keys));
        let result = read(&wire, &document, &proposal, keys);
        if admitted {
            assert_eq!(describe(&result), "admitted", "{keys}");
            continue;
        }
        let refusal = refused(result, keys);
        assert_eq!(
            (refusal.code, refusal.cause),
            (Code::IllTyped, Some(Cause::OperatorIneligible)),
            "{keys}"
        );
        assert_eq!(
            refusal.document_pointer.as_ref().map(ToString::to_string),
            Some(format!("/types/{at}/keys")),
            "{keys}"
        );
    }
}

#[trace("TC-048", "FR-038-AC-554", "FR-069-AC-10")]
#[test]
fn equality_over_a_clock_bearing_tuple_or_union_refuses_clock_read_outside_constraint() {
    let tuple = "tuple_value_type";
    let variant = "variant_type";
    let record = "record_value_type";
    let structural_eq = "filament.op.structural.eq";
    let structural_ne = "filament.op.structural.ne";
    // (left side, right side, operation, clock-bearing)
    let cases = [
        ((tuple, PAIR), (tuple, PAIR), structural_eq, false),
        ((tuple, PAIR), (tuple, PAIR), structural_ne, false),
        ((tuple, SLOT), (tuple, SLOT), structural_eq, true),
        ((tuple, SLOT), (tuple, SLOT), structural_ne, true),
        ((variant, PHASE), (variant, PHASE), structural_eq, true),
        ((variant, PHASE), (variant, PHASE), structural_ne, true),
        // The clock sits one level down, in a nested position or payload.
        ((tuple, WRAP), (tuple, WRAP), structural_eq, true),
        ((variant, HELD), (variant, HELD), structural_ne, true),
        // A bare record read whole (FSpec FR-415-AC-6), with a clock-free control.
        ((record, TIMER), (record, TIMER), structural_eq, true),
        ((record, TIMER), (record, TIMER), structural_ne, true),
        (
            (record, PLAIN_REC),
            (record, PLAIN_REC),
            structural_eq,
            false,
        ),
        // The clock sits behind an option or a record; clock-free counterparts admit.
        ((tuple, OPT_POS), (tuple, OPT_POS), structural_eq, true),
        ((tuple, REC_POS), (tuple, REC_POS), structural_ne, true),
        (
            (tuple, OPT_REC_POS),
            (tuple, OPT_REC_POS),
            structural_eq,
            true,
        ),
        (
            (variant, REC_HELD),
            (variant, REC_HELD),
            structural_eq,
            true,
        ),
        (
            (tuple, PLAIN_OPT_POS),
            (tuple, PLAIN_OPT_POS),
            structural_eq,
            false,
        ),
        (
            (tuple, PLAIN_REC_POS),
            (tuple, PLAIN_REC_POS),
            structural_ne,
            false,
        ),
        (
            (variant, PLAIN_HELD),
            (variant, PLAIN_HELD),
            structural_ne,
            false,
        ),
        // Either operand alone carries the clock, in both operand orders.
        ((tuple, SLOT), (tuple, PAIR), structural_eq, true),
        ((tuple, PAIR), (tuple, SLOT), structural_eq, true),
        ((variant, PHASE), (variant, HELD), structural_ne, true),
        ((variant, HELD), (variant, PHASE), structural_ne, true),
    ];
    for (left, right, operation, clock_bearing) in cases {
        let (mut wire, document, proposal) = admitted_with(&[]);
        add_declarations(&mut wire);
        let mut at = 0;
        for (offset, node) in equality(operation, [left, right], ["a", "b"])
            .into_iter()
            .enumerate()
        {
            at = push_node(&mut wire, node, 9500 + offset as u64);
        }
        let label = format!("{operation} over {} and {}", left.1, right.1);
        let result = read(&wire, &document, &proposal, "equality");
        if !clock_bearing {
            assert_eq!(describe(&result), "admitted", "{label}");
            continue;
        }
        let refusal = refused(result, &label);
        assert_eq!(
            (refusal.code, refusal.cause),
            (
                Code::InvalidTimedModel,
                Some(Cause::ClockReadOutsideConstraint)
            ),
            "{label}"
        );
        assert_eq!(
            pointer_of(&refusal),
            format!("/semantic_graph/nodes/{at}"),
            "{label}"
        );
    }
}

fn wrap_place() -> Place {
    Place {
        name: "w-tuple-0-tuple-0",
        steps: vec![field("w"), tuple(0), tuple(0)],
        rows: vec![
            row(0, ORDER, "ix://acme/orders/Order/w", WRAP, "none", "", ""),
            row(1, WRAP, "ix://acme/orders/Wrap/p0", SLOT, "none", "", ""),
            row(2, SLOT, "ix://acme/orders/Slot/p0", CLOCK, "none", "", ""),
        ],
    }
}

fn held_place() -> Place {
    Place {
        name: "h-union-has-tuple-0",
        steps: vec![field("h"), union_case("Has"), tuple(0)],
        rows: vec![
            row(0, ORDER, "ix://acme/orders/Order/h", HELD, "none", "", ""),
            row(
                1,
                HELD,
                "ix://acme/orders/variant/Held-Has",
                SLOT,
                "none",
                "",
                "",
            ),
            row(2, SLOT, "ix://acme/orders/Slot/p0", CLOCK, "none", "", ""),
        ],
    }
}

#[trace("TC-048", "FR-038-AC-548")]
#[test]
fn non_terminal_tuple_and_union_rows_join_the_declared_member_type() {
    // The nested places admit when every row is the selected one.
    let (wire, document, proposal) = admitted_with(&[wrap_place(), held_place()]);
    assert_eq!(
        describe(&read(&wire, &document, &proposal, "nested")),
        "admitted"
    );
    // A non-terminal row typed other than the declared position or payload
    // refuses at that row, though its identity is the selected one and the
    // Clock terminal is intact.
    for (label, place, forged_type) in [
        ("tuple position typed as another tuple", wrap_place(), PAIR),
        (
            "tuple position typed as a data type",
            wrap_place(),
            "ix://filament/native/Integer",
        ),
        ("union payload typed as another tuple", held_place(), PAIR),
        (
            "union payload typed as a data type",
            held_place(),
            "ix://filament/native/Integer",
        ),
    ] {
        let mut place = place;
        let kept = place.rows[1].to_string();
        place.rows[1] =
            serde_json::from_str::<Value>(&kept.replace(SLOT, forged_type)).expect("forged row");
        // The next row's declaring type is left at the declared one.
        let name: &'static str = Box::leak(format!("forged-{label}").into_boxed_str());
        place.name = name;
        let (mut wire, document, proposal) = published();
        let id = add_place(&mut wire, &place, 9000);
        let position = wire["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["node_id"] == id)
            .expect("added place");
        let refusal = refused(read(&wire, &document, &proposal, label), label);
        assert_eq!(
            (refusal.code, refusal.cause),
            (Code::InvalidPackage, Some(Cause::MalformedClockPlace)),
            "{label}"
        );
        assert_eq!(
            pointer_of(&refusal),
            format!("/semantic_graph/nodes/{position}/body/members/2/value/members/1"),
            "{label}"
        );
    }
}

#[trace("TC-048", "FR-038-AC-552")]
#[test]
fn set_of_clock_bearing_tuples_is_a_clock_collection_bound_to_the_field() {
    let (wire, document, proposal) = admitted_with(&[set_place()]);
    let CheckedPackageV2ReadResult::Admitted(package) = read(&wire, &document, &proposal, "set")
    else {
        panic!("the Set<Slot>[0, 2] clock place must admit");
    };
    let place = package
        .resolved_graph()
        .nodes
        .iter()
        .find(|node| {
            node.semantic_form.as_ref() == "clock_place"
                && serde_json::to_value(&node.body)
                    .expect("body")
                    .to_string()
                    .contains("sls")
        })
        .expect("the Set<Slot> place");
    let body = serde_json::to_value(&place.body).expect("body");
    let rows = body["members"][2]["value"]["members"]
        .as_array()
        .expect("rows");
    assert_eq!(
        rows.len(),
        3,
        "a row for the field, the slot and the position"
    );
    let row_text = |at: usize, name: &str| {
        rows[at]["members"]
            .as_array()
            .and_then(|members| members.iter().find(|member| member["name"] == name))
            .map(|member| member["value"]["value"].clone())
    };
    assert_eq!(row_text(0, "collection_kind"), Some(json!("set")));
    assert_eq!(row_text(0, "minimum"), Some(json!("0")));
    assert_eq!(row_text(0, "maximum"), Some(json!("2")));
    // A slot step whose maximum differs from the field's refuses at row 0.
    let differing = Place {
        name: "set-bound-3-dedicated",
        steps: vec![field("sls"), slot("set", 0, 3), tuple(0)],
        rows: set_place().rows,
    };
    let (mut wire, document, proposal) = published();
    let id = add_place(&mut wire, &differing, 9000);
    let position = wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"] == id)
        .expect("added place");
    let refusal = refused(read(&wire, &document, &proposal, "bound"), "bound");
    assert_eq!(
        (refusal.code, refusal.cause),
        (Code::InvalidPackage, Some(Cause::MalformedClockPlace))
    );
    assert_eq!(
        pointer_of(&refusal),
        format!("/semantic_graph/nodes/{position}/body/members/2/value/members/0")
    );
}

/// A package holding the real `field clocks` + `slot` place of FSpec FR-772 and
/// a `filament.op.option.slots` application over it whose result is the
/// collection bounds `[0, maximum]` over `Set<Integer>`.
fn slot_domain_wire(maximum: u64) -> (Value, Value, PathBuf) {
    let (mut wire, document, proposal, _, _, owner, _, _) = clock_reference_wire();
    let place = add_place(&mut wire, &clock_reference_slot_domain_place(), 9212);
    let integer_type_id = integer_type();
    let set_type_id = fixture_support::structural_id(
        "example",
        vec![json!("composite_type"), json!("set"), json!("integer")],
        0,
    );
    let bounded_id = fixture_support::structural_id(
        "example",
        vec![
            json!("bounded_domain"),
            json!("collection_bounds"),
            json!(format!("fr772-set-0-{maximum}")),
        ],
        0,
    );
    let mut set_dependencies = vec![integer_type_id.clone()];
    sort_ids(&mut set_dependencies);
    push_node(
        &mut wire,
        json!({
            "body":aggregate(vec![json!({"term":"reference","target":integer_type_id})]),
            "dependencies":set_dependencies,
            "node_id":set_type_id,
            "node_tag":"composite_type",
            "occurrences":[{"ordinal":0,"role":"type"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"set",
            "semantic_type":set_type_id,
        }),
        9210,
    );
    let bound = |name: &str, value: u64| {
        bind(
            name,
            json!({"term":"literal","type":integer_type_id,"value_kind":"integer","value":value.to_string()}),
        )
    };
    push_node(
        &mut wire,
        json!({
            "body":aggregate(vec![bound("min", 0), bound("max", maximum)]),
            "dependencies":[set_type_id],
            "node_id":bounded_id,
            "node_tag":"bounded_domain",
            "occurrences":[{"ordinal":0,"role":"type"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"collection_bounds",
            "semantic_type":set_type_id,
        }),
        9213,
    );
    let mut dependencies = vec![place.clone(), owner.clone()];
    sort_ids(&mut dependencies);
    push_node(
        &mut wire,
        json!({
            "body":{
                "term":"application",
                "operator":"slots",
                "operation":{"identity":"filament.op.option.slots","laws":[],"leaves":[],"member":null,"mode":null},
                "result_type":bounded_id,
                "arguments":[
                    {"term":"reference","target":place},
                    {"term":"reference","target":owner}
                ]
            },
            "dependencies":dependencies,
            "node_id":{"ordinal":0,"package":"example","path":["expression","presence_read","fr772-slot-domain"]},
            "node_tag":"expression",
            "occurrences":[{"ordinal":0,"role":"expression"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"presence_read",
            "semantic_type":bounded_id,
        }),
        9211,
    );
    fixture_support::refresh_identity(&mut wire);
    let clause = wire["temporal_clause_names"][0]["declaration"].clone();
    let occurrence =
        json!({"role":"claim","ordinal":wire["temporal_clause_names"][0]["occurrence"]});
    wire["checked_term_data"]["clause_population_bounds"] =
        json!([{"clause":clause,"occurrence":occurrence,"bounds":[]}]);
    wire["checked_term_data"]["clause_population_domains"] =
        json!([{"clause":clause,"occurrence":occurrence,"domains":[]}]);
    (wire, document, proposal)
}

fn add_slot_consumer(wire: &mut Value, operation: &str, predicate: Option<Value>) {
    let slots = wire["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.option.slots")
        .expect("slot-domain node")["node_id"]
        .clone();
    let integer = integer_type();
    let mut arguments = vec![json!({"term":"reference","target":slots})];
    arguments.extend(predicate);
    let mut dependencies = vec![slots, integer.clone()];
    sort_ids(&mut dependencies);
    push_node(
        wire,
        json!({
            "body":{
                "term":"application",
                "operator":"collection",
                "operation":{"identity":operation,"laws":[],"leaves":[],"member":{
                    "kind":"type_argument","declaration":integer
                },"mode":null},
                "result_type":integer,
                "arguments":arguments
            },
            "dependencies":dependencies,
            "node_id":{"ordinal":0,"package":"example","path":["expression","collection",operation]},
            "node_tag":"expression",
            "occurrences":[{"ordinal":0,"role":"expression"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"collection",
            "semantic_type":integer,
        }),
        9214,
    );
    fixture_support::refresh_identity(wire);
}

/// FR-772-AC-1 end to end: a real `field clocks` + `slot` place passes the row
/// join, and the slot-domain application over it admits with the declared
/// maximum as its result bound and refuses any other maximum.
#[trace("FR-038-AC-616", "FR-772-AC-1", "FR-772-AC-2", "TC-048")]
#[test]
fn slot_domain_over_a_field_and_slot_place_admits_its_declared_maximum_only() {
    let (mut wire, document, proposal) = slot_domain_wire(2);
    add_slot_consumer(&mut wire, "filament.op.collection.size", None);
    let result = read(&wire, &document, &proposal, "slot domain [0, 2]");
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "the declared maximum 2 admits: {result:?}"
    );
    let (mut wire, document, proposal) = slot_domain_wire(3);
    add_slot_consumer(&mut wire, "filament.op.collection.size", None);
    assert_clock_reference_refusal(
        &wire,
        &document,
        &proposal,
        "slot domain [0, 3]",
        Cause::OperatorIneligible,
        "/body/result_type",
    );
}

#[trace("FSpec-FR-772-AC-4", "FSpec-FR-772-AC-5")]
#[test]
fn package_wire_additions_slot_domain_requires_each_use_to_be_eligible() {
    let (mut wire, document, proposal) = slot_domain_wire(2);
    assert_clock_reference_refusal(
        &wire,
        &document,
        &proposal,
        "unconsumed slots",
        Cause::OperatorIneligible,
        "/body",
    );
    add_slot_consumer(&mut wire, "filament.op.collection.size", None);
    let result = read(&wire, &document, &proposal, "size of slots");
    let CheckedPackageV2ReadResult::Admitted(admitted) = result else {
        panic!("a direct size use must admit: {result:?}");
    };
    let size = admitted
        .resolved_graph()
        .nodes
        .iter()
        .find(|node| {
            matches!(&node.body,
                filament_contract_model::CheckedTerm::Application {operation, ..}
                if operation.identity() == Some("filament.op.collection.size")
            )
        })
        .expect("admitted size");
    let filament_contract_model::CheckedTerm::Application {
        operation,
        result_type,
        ..
    } = &size.body
    else {
        panic!("size is an application");
    };
    assert_eq!(operation.member_declaration().unwrap(), Some(result_type));
    assert_eq!(result_type, &size.semantic_type);

    let mut with_alias = wire.clone();
    let nodes = with_alias["semantic_graph"]["nodes"].as_array().unwrap();
    let slots = nodes
        .iter()
        .position(|node| node["body"]["operation"]["identity"] == "filament.op.option.slots")
        .expect("the size operand");
    let target = nodes[slots]["node_id"].clone();
    let slot_type = nodes[slots]["semantic_type"].clone();
    let alias = push_node(
        &mut with_alias,
        json!({
            "body":{"term":"reference","target":target},
            "dependencies":[target],
            "node_id":fixture_support::structural_id("example", vec![
                json!("expression"), json!("reference"), target.clone(), slot_type.clone()
            ], 0),
            "node_tag":"expression", "occurrences":[{"ordinal":0,"role":"expression"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"reference", "semantic_type":slot_type,
        }),
        9216,
    );
    fixture_support::index_fixture_node_ids(&mut with_alias);
    let alias_result = read(
        &with_alias,
        &document,
        &proposal,
        "size and alias share slots",
    );
    let CheckedPackageV2ReadResult::Refused(alias_refusal) = alias_result else {
        panic!("the alias must refuse while the valid size edge remains: {alias_result:?}");
    };
    assert_eq!(alias_refusal.code, Code::IllTyped);
    assert_eq!(alias_refusal.cause, Some(Cause::OperatorIneligible));
    assert_eq!(
        alias_refusal.loci[0].path.as_ref().unwrap().as_str(),
        format!("/semantic_graph/nodes/{alias}/body/target")
    );
    assert_eq!(
        serde_json::to_value(alias_refusal.locus.clone()).unwrap(),
        with_alias["semantic_graph"]["nodes"][alias]["node_id"]
    );

    add_slot_consumer(
        &mut wire,
        "filament.op.collection.count",
        Some(json!({"term":"literal","type":integer_type(),"value_kind":"integer","value":"0"})),
    );
    assert_clock_reference_refusal(
        &wire,
        &document,
        &proposal,
        "size and count share slots",
        Cause::OperatorIneligible,
        "/body/arguments/0",
    );
}

#[trace("FSpec-FR-322-AC-677", "FSpec-FR-370-AC-23")]
#[test]
fn package_wire_additions_temporal_census_requires_the_exact_finite_link() {
    let (mut wire, mut document, proposal) = published();
    fixture_support::resolve_operands(&mut wire);
    let model = "acme/orders";
    let population = "ix://acme/orders/orders";
    document["constructs"].as_array_mut().unwrap().push(json!({
        "kind":{"module":model,"name":"population"},
        "construct":{"meaning":"filament.meaning.model.population/v1"}
    }));
    document["populations"] = json!([{
        "kind":{"module":model,"name":"population"},"identity":population,
        "displayName":"Orders","extent":"closed","members":[ORDER],
        "origin":{"generated":{"generatorIdentity":population,"generatorVersion":"1.0.0","inputIdentities":[population]}}
    }]);
    let reference = wire["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| {
            node["node_tag"] == "composite_type"
                && node["semantic_form"] == "reference"
                && node["body"]["members"][0]["target"] == order_node()
        })
        .expect("reference to Order")["node_id"]
        .clone();
    let set = fixture_support::structural_id(
        "example",
        vec![json!("composite_type"), json!("set"), reference.clone()],
        0,
    );
    push_node(
        &mut wire,
        json!({
            "body":aggregate(vec![json!({"term":"reference","target":reference})]),
            "dependencies":[reference], "node_id":set, "node_tag":"composite_type",
            "occurrences":[{"ordinal":0,"role":"type"}],
            "schema_version":"filament.checked-semantic-graph/v2",
            "semantic_form":"set", "semantic_type":set,
        }),
        9215,
    );
    let mut add_bound = |maximum: u64| {
        let node_id = fixture_support::structural_id(
            "example",
            vec![
                json!("bounded_domain"),
                json!("model_population"),
                json!("max"),
                integer_type(),
                json!(maximum.to_string()),
                set.clone(),
            ],
            0,
        );
        push_node(
            &mut wire,
            json!({
                "body":aggregate(vec![bind("max",integer(maximum))]),
                "dependencies":[set], "node_id":node_id, "node_tag":"bounded_domain",
                "occurrences":[{"ordinal":0,"role":"type"}],
                "schema_version":"filament.checked-semantic-graph/v2",
                "semantic_form":"model_population", "semantic_type":set,
            }),
            9215 + maximum,
        );
        node_id
    };
    let bound = add_bound(2);
    add_bound(3);
    let clause = wire["temporal_clause_names"][0]["declaration"].clone();
    let occurrence = json!({"role":"claim","ordinal":0});
    let link = json!({"model":model,"population":population,"bound":bound});
    wire["checked_term_data"]["clause_population_bounds"] =
        json!([{"clause":clause,"occurrence":occurrence,"bounds":[link]}]);
    wire["checked_term_data"]["clause_population_domains"] = json!([{"clause":clause,"occurrence":occurrence,"domains":[{"model":model,"population":population,"maximum":"2"}]}]);
    fixture_support::index_fixture_node_ids(&mut wire);
    for node in wire["semantic_graph"]["nodes"].as_array_mut().unwrap() {
        if node["semantic_form"] == "model_population" {
            let maximum = &mut node["body"]["members"][0]["value"]["value"];
            if let Some(number) = maximum.as_u64() {
                *maximum = json!(number.to_string());
            }
        }
    }
    let result = read(&wire, &document, &proposal, "finite temporal context bound");
    let CheckedPackageV2ReadResult::Admitted(admitted) = result else {
        panic!("a complete finite census and link must admit: {result:?}");
    };
    let group = &admitted
        .checked_term_data()
        .unwrap()
        .clause_population_bounds[0];
    let bounds: Vec<_> = admitted
        .clause_population_bounds(&group.clause, &group.occurrence)
        .expect("exact temporal occurrence")
        .collect();
    assert_eq!(bounds.len(), 1);
    assert_eq!(
        (bounds[0].model, bounds[0].population, bounds[0].maximum),
        (model, population, 2)
    );
    let wrong_maximum = wire["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| {
            node["semantic_form"] == "model_population"
                && node["body"]["members"][0]["value"]["value"] == "3"
        })
        .expect("valid population bound of three")["node_id"]
        .clone();
    let valid = wire["checked_term_data"]["clause_population_bounds"][0]["bounds"][0].clone();
    let mut wrong_node = valid.clone();
    wrong_node["bound"] = integer_type();
    let mut wrong_limit = valid.clone();
    wrong_limit["bound"] = wrong_maximum;
    for (links, locus) in [
        (json!([]), "/bounds"),
        (json!([valid, valid]), "/bounds/1/population"),
        (json!([wrong_node]), "/bounds/0/bound"),
        (json!([wrong_limit]), "/bounds/0/bound"),
    ] {
        wire["checked_term_data"]["clause_population_bounds"][0]["bounds"] = links;
        let result = read(&wire, &document, &proposal, locus);
        let CheckedPackageV2ReadResult::Refused(refusal) = result else {
            panic!("{locus}: the bad join must refuse: {result:?}");
        };
        assert_eq!(refusal.code, Code::InvalidPackage);
        assert_eq!(refusal.cause, Some(Cause::InvalidValue));
        assert!(
            refusal.loci[0]
                .path
                .as_ref()
                .unwrap()
                .as_str()
                .ends_with(locus),
            "{refusal:?}"
        );
    }
}
