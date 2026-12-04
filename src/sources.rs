use crate::{nodes::{self,Node},identity,store,Result,fail};
use serde::{Serialize,Deserialize};
use std::{path::{Path,PathBuf},io::{Read,Write},process::{Command,Stdio}};
use base64::{Engine,engine::general_purpose::{STANDARD,STANDARD_NO_PAD,URL_SAFE,URL_SAFE_NO_PAD}};
#[derive(Clone,Serialize,Deserialize)]
pub struct Source {pub id:String,pub name:String,url:String,pub interval:u64,#[serde(default)]pub next:u64,#[serde(default)]pub failures:u32,#[serde(default)]pub last_success:u64,#[serde(default)]pub status:String}
#[derive(clap::Subcommand)]
pub enum Action {
    #[command(about="Register an HTTPS SS subscription; URL files avoid shell-history exposure")]
    Add {#[arg(long)]name:String,#[arg(long,conflicts_with="url_file",required_unless_present="url_file")]url:Option<String>,#[arg(long,value_hint=clap::ValueHint::FilePath)]url_file:Option<PathBuf>,#[arg(long,default_value="3600",value_parser=clap::value_parser!(u64).range(60..=86400))]interval:u64},
    #[command(about="Update a source without changing its UUID")]
    Set {id:String,#[arg(long)]name:Option<String>,#[arg(long,conflicts_with="url_file")]url:Option<String>,#[arg(long,value_hint=clap::ValueHint::FilePath)]url_file:Option<PathBuf>,#[arg(long,value_parser=clap::value_parser!(u64).range(60..=86400))]interval:Option<u64>},
    #[command(about="List source UUIDs and synchronization status without subscription URLs")]List,
    #[command(about="Synchronize one source UUID or all sources; retain previous nodes on failure")]Sync {id:Option<String>},
    #[command(about="Remove a source UUID and only its nodes")]Remove {id:String},
}
fn valid_url(value:&str)->Result<()> {
    let u=url::Url::parse(value).map_err(|_|fail("Invalid source URL"))?;
    if u.scheme()!="https" || u.host_str().is_none() || !u.username().is_empty() || u.password().is_some() || u.fragment().is_some() || value.chars().any(|c|c.is_control()){return Err(fail("Source requires an HTTPS URL without userinfo or fragment"));}Ok(())
}
fn load(dir:&Path)->Result<Vec<Source>>{store::load(&dir.join("sources.json"))}
pub fn status(dir:&Path)->serde_json::Value {
    serde_json::Value::Array(load(dir).unwrap_or_default().iter().map(|s|serde_json::json!({"id":s.id,"name":s.name,"status":s.status,"next":s.next,"failures":s.failures,"last_success":s.last_success})).collect())
}
fn fetch(url:&str)->Result<String>{
    valid_url(url)?;
    // Pass private URLs via stdin, not process arguments; never echo curl errors.
    let mut child=Command::new("curl").args(["--disable","--config","-","--fail","--silent","--location","--max-redirs","3","--proto-redir","=https","--proto","=https","--connect-timeout","3","--max-time","8","--max-filesize","1048576","--write-out","\n%{http_code}"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let sent=child.stdin.take().unwrap().write_all(format!("url = \"{}\"\n",url.replace('\\',"\\\\").replace('"',"\\\"")).as_bytes());
    if sent.is_err(){let _=child.kill();let _=child.wait();return Err(fail("Subscription request failed"));}
    let mut data=Vec::new();let read=child.stdout.take().unwrap().take(1_048_582).read_to_end(&mut data);
    if read.is_err() || data.len()>1_048_580 {let _=child.kill();let _=child.wait();return Err(fail("Subscription response exceeds limit"));}
    if !child.wait()?.success(){return Err(fail("Subscription download failed"));}
    let text=String::from_utf8(data).map_err(|_|fail("Subscription is not UTF-8"))?;
    let (body,code)=text.rsplit_once('\n').ok_or_else(||fail("Missing subscription response status"))?;
    if code!="200" {return Err(fail("Subscription did not return HTTP 200"));}Ok(body.into())
}
pub fn parse(text:&str)->Result<Vec<Node>> {
    let text=text.trim();let mut decoded=None;
    if !text.starts_with(['[','{']) && !text.starts_with("proxies:") && !text.contains("ss://") && !text.contains("shadowsocks=") {
        let compact=text.split_whitespace().collect::<String>();for engine in [&STANDARD,&STANDARD_NO_PAD,&URL_SAFE,&URL_SAFE_NO_PAD]{if let Ok(bytes)=engine.decode(&compact){if let Ok(v)=String::from_utf8(bytes){decoded=Some(v);break;}}}
    }
    let text=decoded.as_deref().unwrap_or(text);
    let yaml=if !text.trim_start().starts_with(['[','{']) && !text.contains("ss://") && !text.contains("shadowsocks="){serde_yaml::from_str::<serde_json::Value>(text).ok()}else{None};
    let report=if let Some(v)=yaml.filter(|v|v.get("proxies").is_some()) {
        let entries=v["proxies"].as_array().ok_or_else(||fail("YAML subscription requires proxies"))?;
        let mut normalized=Vec::new();
        for n in entries {
            if n["type"]!="ss" || n.get("plugin").is_some() || n.get("plugin-opts").is_some(){return Err(fail("Only native SS YAML nodes without plugins are supported"));}
            let mut node=serde_json::json!({"hostname":n["server"],"port":n["port"],"encryption":n["cipher"],"password":n["password"],"alias":n["name"]});if let Some(id)=n.get("id"){node["id"]=id.clone();}normalized.push(node);
        }
        nodes::parse_input(&serde_json::to_string(&normalized)?,None)?
    }else{nodes::parse_input(text,None)?};
    if report.failures>0 || report.nodes.is_empty() || report.nodes.iter().any(|n|n.relay.is_some()){return Err(fail("Subscription must contain valid native SS/SS2022 nodes; previous snapshot retained"));}
    let mut ids=std::collections::HashSet::new();for n in &report.nodes{if !n.upstream_id.is_empty() && !ids.insert(&n.upstream_id){return Err(fail("Duplicate upstream node IDs"));}}
    Ok(report.nodes)
}
fn apply(dir:&Path,source:&Source,mut incoming:Vec<Node>)->Result<()> {
    let _lock=store::Lock::acquire(&dir.join("nodes.lock"),false)?;let old:Vec<Node>=store::load(&dir.join("nodes.json"))?;
    for n in &mut incoming{n.source=source.id.clone();}
    let previous=old.iter().filter(|n|n.source==source.id).cloned().collect::<Vec<_>>();
    let merged=identity::reconcile(&previous,&incoming);
    let mut selected=Vec::new();
    // Reconcile each incoming record against the merged snapshot, preserving order
    // without retaining removed upstream records.
    for n in &incoming {
        let i=merged.iter().enumerate().find(|(i,v)|!selected.contains(i) && v.host==n.host && v.port==n.port && v.options==n.options && v.upstream_id==n.upstream_id).map(|(i,_)|i).ok_or_else(||fail("Ambiguous source reconciliation"))?;selected.push(i);
    }
    let mut updated=old.iter().filter(|n|n.source!=source.id).cloned().collect::<Vec<_>>();updated.extend(selected.into_iter().map(|i|merged[i].clone()));identity::ensure(&mut updated)?;
    store::save(&dir.join("nodes.previous.json"),&old)?;store::save(&dir.join("nodes.json"),&updated)
}
pub fn refreshable(dir:&Path)->Result<Vec<String>>{Ok(load(dir)?.into_iter().filter(|s|s.failures==0 || s.next<=store::now()).map(|s|s.id).collect())}
pub fn sync(dir:&Path,id:Option<&str>,force:bool)->Result<bool>{sync_inner(dir,id,force,force)}
pub fn sync_requested(dir:&Path,id:&str)->Result<bool>{sync_inner(dir,Some(id),true,false)}
fn sync_inner(dir:&Path,id:Option<&str>,force:bool,blocking:bool)->Result<bool>{
    let _lock=match store::Lock::acquire(&dir.join("sources.lock"),blocking){Ok(lock)=>lock,Err(_) if !blocking=>return Ok(false),Err(error)=>return Err(error)};let mut sources=load(dir)?;
    if id.is_some_and(|id|!sources.iter().any(|s|s.id==id)){return Err(fail("Unknown source UUID"));}
    let mut changed=false;let mut failed=false;let mut attempted=false;
    for source in &mut sources {
        if id.is_some_and(|id|source.id!=id) || (!force && source.next>store::now()){continue;}
        attempted=true;
        match fetch(&source.url).and_then(|v|parse(&v)).and_then(|nodes|apply(dir,source,nodes)) {
            Ok(())=>{source.failures=0;source.last_success=store::now();source.status="ready".into();source.next=store::now()+source.interval;changed=true;},
            Err(_)=>{source.failures=(source.failures+1).min(10);source.status="failed".into();source.next=store::now()+(30u64<<source.failures.saturating_sub(1)).min(3600);failed=true;}
        }
        if !force{break;}
    }
    if !attempted{return Ok(false);}
    store::save(&dir.join("sources.json"),&sources)?;
    if changed && dir.join("control.sock").exists(){if let Err(error)=crate::service::request(dir,crate::service::Request::SyncSources){for source in &mut sources{if source.status=="ready"{source.next=store::now()+30;source.status="reload_pending".into();}}store::save(&dir.join("sources.json"),&sources)?;return Err(error);}}
    if failed && force{return Err(fail("One or more sources failed; previous nodes retained; inspect source list"));}Ok(changed)
}
pub fn run(dir:&Path,action:Action)->Result<()> {
    match action {
        Action::List=>{load(dir)?;println!("{}",serde_json::to_string_pretty(&status(dir))?);},
        Action::Set{id,name,url,url_file,interval}=>{
            let _lock=store::Lock::acquire(&dir.join("sources.lock"),true)?;let mut sources=load(dir)?;
            let url=match url_file{Some(path)=>Some(String::from_utf8(store::read(&path)?).map_err(|_|fail("URL file must be UTF-8"))?.trim().to_string()),None=>url};
            if let Some(url)=&url{valid_url(url)?;if sources.iter().any(|s|s.id!=id && s.url==*url){return Err(fail("This source URL is already registered"));}}
            let source=sources.iter_mut().find(|s|s.id==id).ok_or_else(||fail("Unknown source UUID"))?;
            if let Some(name)=name{if name.trim().is_empty() || name.chars().any(|c|c.is_control()){return Err(fail("Invalid source name"));}source.name=name;}
            if let Some(url)=url{source.url=url;}
            if let Some(interval)=interval{source.interval=interval;}source.next=0;source.failures=0;source.status="pending".into();store::save(&dir.join("sources.json"),&sources)?;println!("Source updated; UUID preserved.");
        },
        Action::Sync{id}=>{sync(dir,id.as_deref(),true)?;println!("Sources synchronized; refresh the client subscription.");},
        Action::Add{name,url,url_file,interval}=>{
            if name.trim().is_empty() || name.chars().any(|c|c.is_control()){return Err(fail("Invalid source name"));}
            let url=match url_file{Some(path)=>String::from_utf8(store::read(&path)?).map_err(|_|fail("URL file must be UTF-8"))?.trim().to_string(),None=>url.unwrap()};valid_url(&url)?;
            let _lock=store::Lock::acquire(&dir.join("sources.lock"),true)?;let mut sources=load(dir)?;
            if sources.iter().any(|s|s.url==url){return Err(fail("This source URL is already registered"));}
            let id=identity::uuid()?;sources.push(Source{id:id.clone(),name,url,interval,next:0,failures:0,last_success:0,status:"pending".into()});store::save(&dir.join("sources.json"),&sources)?;println!("Source {id} registered; automatic sync runs while the service is active, or use source sync.");
        },
        Action::Remove{id}=>{
            let _lock=store::Lock::acquire(&dir.join("sources.lock"),true)?;let mut sources=load(dir)?;if !sources.iter().any(|s|s.id==id){return Err(fail("Unknown source UUID"));}
            let _nodes=store::Lock::acquire(&dir.join("nodes.lock"),true)?;let old:Vec<Node>=store::load(&dir.join("nodes.json"))?;let updated=old.iter().filter(|n|n.source!=id).cloned().collect::<Vec<_>>();
            sources.retain(|s|s.id!=id);store::save(&dir.join("nodes.previous.json"),&old)?;store::save(&dir.join("nodes.json"),&updated)?;
            if let Err(error)=store::save(&dir.join("sources.json"),&sources){store::save(&dir.join("nodes.json"),&old)?;return Err(error);}
            if crate::service::running(dir){crate::service::request(dir,crate::service::Request::SyncSources)?;}println!("Source and its nodes removed.");
        }
    }Ok(())
}

#[cfg(test)] mod tests {
    use super::*;
    #[test] fn formats_and_partial_rejection(){
        let uri="ss://Y2hhY2hhMjAtaWV0Zi1wb2x5MTMwNTpmaXh0dXJl@one.example:443#Same";
        assert_eq!(parse(uri).unwrap().len(),1);assert_eq!(parse(&STANDARD.encode(uri)).unwrap().len(),1);
        let yaml="proxies:\n  - name: Same\n    type: ss\n    server: one.example\n    port: 443\n    cipher: chacha20-ietf-poly1305\n    password: fixture\n";
        assert_eq!(parse(yaml).unwrap()[0].tag(),"Same");assert_eq!(parse(&format!("# subscription\n---\n{yaml}")).unwrap().len(),1);assert!(parse(&format!("{uri}\nbad")).is_err());assert!(parse("[]").is_err());
        assert!(valid_url("https://example.com/sub?secret=abc").is_ok());assert!(valid_url("http://example.com").is_err());assert!(valid_url("https://user:pass@example.com").is_err());
    }
    #[test] fn source_snapshot_keeps_other_sources_and_preserves_ids(){
        let dir=std::env::temp_dir().join(format!("ds-source-{}",identity::uuid().unwrap()));store::init(&dir).unwrap();
        let source=Source{id:identity::uuid().unwrap(),name:"test".into(),url:"https://example.com".into(),interval:60,next:0,failures:0,last_success:0,status:"pending".into()};
        let input="shadowsocks=one.example:443, method=chacha20-ietf-poly1305, password=fixture, tag=Same\nshadowsocks=two.example:443, method=chacha20-ietf-poly1305, password=fixture, tag=Same";
        let mut local=parse("shadowsocks=local.example:443, method=chacha20-ietf-poly1305, password=fixture, tag=Same").unwrap();identity::ensure(&mut local).unwrap();store::save(&dir.join("nodes.json"),&local).unwrap();
        apply(&dir,&source,parse(input).unwrap()).unwrap();let first:Vec<Node>=store::load(&dir.join("nodes.json")).unwrap();assert_eq!(first.len(),3);
        let mut next=parse(input).unwrap();next.reverse();apply(&dir,&source,next).unwrap();let second:Vec<Node>=store::load(&dir.join("nodes.json")).unwrap();assert!(first[0]==second[0]);assert_eq!(first[1].uuid,second[2].uuid);
        apply(&dir,&source,parse(input.lines().next().unwrap()).unwrap()).unwrap();let third:Vec<Node>=store::load(&dir.join("nodes.json")).unwrap();assert_eq!(third.len(),2);assert_eq!(third[1].uuid,first[1].uuid);
        let ports=input.replace("two.example:443","one.example:8443");apply(&dir,&source,parse(&ports).unwrap()).unwrap();let before:Vec<Node>=store::load(&dir.join("nodes.json")).unwrap();
        let mut reversed=parse(&ports).unwrap();reversed.reverse();apply(&dir,&source,reversed).unwrap();let after:Vec<Node>=store::load(&dir.join("nodes.json")).unwrap();assert_eq!(before[1].uuid,after[2].uuid);assert_eq!(before[2].uuid,after[1].uuid);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
