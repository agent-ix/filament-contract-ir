// SPDX-License-Identifier: AGPL-3.0-or-later
//! Exact consuming-use association and bounded lending-reader contracts.

use crate::support::checked_package::{canonical,evidence_for,rebuild_complete_source_map,rebuild_use_locations,refresh_identity,settle,v2_all_families};
use filament_contract_model::{CheckedKeyOrdinal,CheckedPackageReadLimits,CheckedPackageRefusalCause as Cause,CheckedPackageRefusalCode as Code,CheckedPackageV2,CheckedPackageV2ReadResult,CheckedUseLocationReadError,CheckedUseLocationRoot,CheckedUseLocationSlot};
use ix_trace_rs::trace;
use serde_json::{json,Value};

fn read(value:&Value)->CheckedPackageV2ReadResult {crate::read_and_account(&canonical(value),CheckedPackageReadLimits::bounded(),&evidence_for(value))}
fn admitted(value:&Value)->Box<CheckedPackageV2> {match read(value) {CheckedPackageV2ReadResult::Admitted(package)=>package,other=>panic!("use package must admit: {other:?}")}}
fn rows(value:&Value)->&Vec<Value> {value["checked_term_data"]["use_locations"].as_array().unwrap()}
fn mutate(value:&Value,index:usize,change:impl FnOnce(&mut Value))->Value {let mut value=value.clone();change(&mut value["checked_term_data"]["use_locations"][index]);value}
fn refusal(value:&Value,code:Code,cause:Option<Cause>,path:&str) {
    let CheckedPackageV2ReadResult::Refused(refused)=read(value) else {panic!("expected refusal at {path}, got {:?}",read(value))};
    assert_eq!((refused.code,refused.cause),(code,cause));assert_eq!(refused.loci[0].path.as_ref().unwrap().as_str(),path);
}
fn formula_root(value:&Value)->CheckedUseLocationRoot {serde_json::from_value(rows(value).iter().find(|row|row["root"]["slot"]["kind"]=="formula").unwrap()["root"].clone()).unwrap()}

/// A real package with one Holds node reached twice. Selected source facts
/// explicitly descend from occurrence 1 to occurrence 0 in wire visit order.
fn repeated_formula()->Value {
    let mut value=v2_all_families();
    let nodes=value["semantic_graph"]["nodes"].as_array_mut().unwrap();
    let outer=nodes.iter().position(|node|node["body"]["operation"]["identity"]=="filament.op.temporal.eventually").unwrap();
    let child=nodes[outer]["body"]["arguments"][0].clone();
    nodes[outer]["body"]["operation"]["identity"]=json!("filament.op.temporal.and");
    nodes[outer]["body"]["operation"]["member"]=Value::Null;
    nodes[outer]["body"]["arguments"]=json!([child,child]);
    settle(&mut value);
    let holds=value["semantic_graph"]["nodes"].as_array_mut().unwrap().iter_mut().find(|node|node["body"]["operation"]["identity"]=="filament.op.temporal.holds").unwrap();
    holds["occurrences"]=json!([{"role":"expression","ordinal":0},{"role":"expression","ordinal":1}]);
    rebuild_complete_source_map(&mut value);refresh_identity(&mut value);rebuild_use_locations(&mut value);
    let source=value["lock"]["sources"][0].clone();
    let hold_id=value["semantic_graph"]["nodes"].as_array().unwrap().iter().find(|node|node["body"]["operation"]["identity"]=="filament.op.temporal.holds").unwrap()["node_id"].clone();
    for entry in value["source_map"].as_array_mut().unwrap() {if entry["node_id"]==hold_id {entry["regions"]=if entry["ordinal"]==1 {json!([{"source":source,"start":120,"end":125},{"source":source,"start":130,"end":135}])} else {json!([{"source":source,"start":100,"end":105}])};}}
    for name in value["temporal_clause_names"].as_array_mut().unwrap() {name["declaration_region"]=json!({"source":source,"start":0,"end":200});}
    for row in value["checked_term_data"]["use_locations"].as_array_mut().unwrap() {
        if row["root"]["slot"]["kind"]=="formula" {
            let visit=row["visit"].as_u64().unwrap();
            row["location"]=match visit {0=>json!({"up":0,"down":[]}),1=>json!({"up":0,"down":[8,"9007199254740992"]}),_=>json!({"up":1,"down":[3]})};
            if visit>0 {row["occurrence"]["ordinal"]=json!(if visit==1 {1}else{0});row["term_ordinal"]=json!(0);row["region"]=json!({"source":source,"start":if visit==1 {130}else{100},"end":if visit==1 {135}else{105}});}
        }
    }
    value
}

#[test]
#[trace("TC-495","FR-038-AC-657","FR-038-AC-658")]
fn explicit_formula_visits_keep_descending_occurrences_and_selected_regions() {
    let value=repeated_formula();let package=admitted(&value);let root=formula_root(&value);
    let mut cursor=package.use_locations(&root,u64::MAX).unwrap();let mut got=Vec::new();let mut paths=Vec::new();
    while let Some(view)=cursor.next_location().unwrap() {got.push((view.row.visit,view.row.occurrence.ordinal,view.row.region.start,view.row.term_ordinal));paths.push(view.path.to_vec());}
    assert_eq!(got.len(),3);assert_eq!(&got[1..],&[(1,1,130,0),(2,0,100,0)]);
    assert_eq!(paths[1],vec![CheckedKeyOrdinal::Safe(8),CheckedKeyOrdinal::BeyondSafe("9007199254740992".into())]);
    assert_eq!(paths[2],vec![CheckedKeyOrdinal::Safe(8),CheckedKeyOrdinal::Safe(3)]);
    let data=package.checked_term_data().unwrap();let exact=data.use_locations.as_ref().unwrap();
    assert_eq!(exact.iter().filter(|row|row.root==root).map(|row|row.application.clone()).collect::<Vec<_>>()[1],exact.iter().filter(|row|row.root==root).map(|row|row.application.clone()).collect::<Vec<_>>()[2]);
}

#[test]
#[trace("TC-495","FR-038-AC-657")]
fn semantic_row_faults_refuse_their_exact_member_before_missing_coverage() {
    let value=repeated_formula();admitted(&value);
    let i=rows(&value).iter().position(|row|row["root"]["slot"]["kind"]=="formula"&&row["visit"]==1).unwrap();
    let at=|suffix:&str|format!("/checked_term_data/use_locations/{i}{suffix}");
    for (suffix,changed,cause) in [
        ("/root/declaration",mutate(&value,i,|row|row["root"]["declaration"]["package"]=json!("foreign")),Cause::InvalidValue),
        ("/root/occurrence",mutate(&value,i,|row|row["root"]["occurrence"]=json!(99)),Cause::InvalidValue),
        ("/root/slot",mutate(&value,i,|row|row["root"]["slot"]=json!({"kind":"holds","formula_ordinal":0})),Cause::InvalidValue),
        ("/application",mutate(&value,i,|row|row["application"]["package"]=json!("foreign")),Cause::InvalidValue),
        ("/occurrence",mutate(&value,i,|row|row["occurrence"]["ordinal"]=json!(99)),Cause::InvalidValue),
        ("/region",mutate(&value,i,|row|row["region"]["end"]=json!(136)),Cause::InvalidValue),
        ("/term_ordinal",mutate(&value,i,|row|row["term_ordinal"]=json!(1)),Cause::InvalidValue),
        ("/location/up",mutate(&value,i,|row|row["location"]["up"]=json!(1)),Cause::InvalidValue),
    ] {refusal(&changed,Code::InvalidPackage,Some(cause),&at(suffix));}
    let j=i+1;
    let nonleast=mutate(&value,j,|row|row["location"]=json!({"up":2,"down":[8,3]}));
    refusal(&nonleast,Code::InvalidPackage,Some(Cause::InvalidValue),&format!("/checked_term_data/use_locations/{j}/location/up"));
    let mut duplicate=value.clone();let row=rows(&value)[i].clone();duplicate["checked_term_data"]["use_locations"].as_array_mut().unwrap().insert(i+1,row);
    refusal(&duplicate,Code::InvalidPackage,Some(Cause::ConflictingDefinition),&format!("/checked_term_data/use_locations/{}",i+1));
    for whole in [false,true] {let mut absent=value.clone();if whole {absent.as_object_mut().unwrap().remove("checked_term_data");} else {absent["checked_term_data"].as_object_mut().unwrap().remove("use_locations");}refusal(&absent,Code::InvalidPackage,Some(Cause::InvalidValue),"/checked_term_data/use_locations");}
    let mut missing=value.clone();missing["checked_term_data"]["use_locations"].as_array_mut().unwrap().remove(i);
    refusal(&missing,Code::InvalidPackage,Some(Cause::InvalidValue),"/checked_term_data/use_locations");
    let mut excess=value.clone();excess["checked_term_data"]["use_locations"][j]["visit"]=json!(99);
    refusal(&excess,Code::InvalidPackage,Some(Cause::InvalidValue),&format!("/checked_term_data/use_locations/{j}/visit"));
}

#[test]
#[trace("TC-495","FR-038-AC-656")]
fn closed_slot_and_row_grammar_rejects_missing_extra_and_unsafe_members() {
    let value=repeated_formula();let i=0;let base="/checked_term_data/use_locations/0";
    for (suffix,changed) in [
        ("/root/slot/kind",mutate(&value,i,|row|row["root"]["slot"]["kind"]=json!("unknown"))),
        ("/visit",mutate(&value,i,|row|row["visit"]=json!(9_007_199_254_740_992_u64))),
        ("/term_ordinal",mutate(&value,i,|row|row["term_ordinal"]=json!(9_007_199_254_740_992_u64))),
        ("/occurrence/role",mutate(&value,i,|row|row["occurrence"]["role"]=json!("claim"))),
        ("/location/up",mutate(&value,i,|row|row["location"]["up"]=json!(9_007_199_254_740_992_u64))),
        ("/extra",mutate(&value,i,|row|row["extra"]=json!(0))),
    ] {refusal(&changed,Code::MalformedWire,None,&format!("{base}{suffix}"));}
    let mut null=value.clone();null["checked_term_data"]["use_locations"]=Value::Null;
    refusal(&null,Code::MalformedWire,None,"/checked_term_data/use_locations");
    let slots=[CheckedUseLocationSlot::Formula,CheckedUseLocationSlot::Holds {formula_ordinal:0},CheckedUseLocationSlot::ActivationGuard,CheckedUseLocationSlot::Capture {index:0},CheckedUseLocationSlot::AggregatePredicate {formula_ordinal:0},CheckedUseLocationSlot::AggregateValue {formula_ordinal:0},CheckedUseLocationSlot::AggregateFilter {formula_ordinal:0},CheckedUseLocationSlot::AggregateThreshold {formula_ordinal:0},CheckedUseLocationSlot::StateCondition,CheckedUseLocationSlot::HyperMatch {index:0},CheckedUseLocationSlot::HyperBody];
    for slot in slots {let encoded=serde_json::to_value(slot).unwrap();assert_eq!(serde_json::from_value::<CheckedUseLocationSlot>(encoded).unwrap(),slot);}
}

#[test]
#[trace("TC-495","FR-038-AC-659")]
fn lending_cursor_exact_work_one_short_fuses_and_drop_restart_preserves_facts() {
    let value=repeated_formula();let package=admitted(&value);let root=formula_root(&value);
    let mut ample=package.use_locations(&root,u64::MAX).unwrap();let mut count=0;
    while ample.next_location().unwrap().is_some() {count+=1;}
    let exact=ample.consumed_work();assert_eq!(count,3);
    let mut cursor=package.use_locations(&root,exact).unwrap();let mut seen=0;while cursor.next_location().unwrap().is_some() {seen+=1;}assert_eq!(seen,3);assert_eq!(cursor.consumed_work(),exact);
    let mut short=package.use_locations(&root,exact-1).unwrap();loop {match short.next_location() {Ok(Some(_))=>{},Err(CheckedUseLocationReadError::WorkExhausted {limit,consumed,..})=>{assert_eq!(limit,exact-1);assert!(consumed>limit);break;},other=>panic!("must exhaust at first unpaid step: {other:?}")}}
    assert!(short.next_location().unwrap().is_none());
    let before=package.checked_term_data().unwrap().clone();let mut cancelled=package.use_locations(&root,u64::MAX).unwrap();assert!(cancelled.next_location().unwrap().is_some());drop(cancelled);
    let mut restarted=package.use_locations(&root,u64::MAX).unwrap();assert_eq!(restarted.next_location().unwrap().unwrap().row.visit,0);assert_eq!(package.checked_term_data().unwrap(),&before);
}
