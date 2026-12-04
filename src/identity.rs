use crate::{nodes::Node,store,Result,fail};
use std::{collections::{HashMap,HashSet},path::Path,io::Read};
pub fn uuid()->Result<String>{
    let mut b=[0u8;16];std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;b[6]=(b[6]&15)|64;b[8]=(b[8]&63)|128;
    let h=b.iter().map(|v|format!("{v:02x}")).collect::<String>();Ok(format!("{}-{}-{}-{}-{}",&h[..8],&h[8..12],&h[12..16],&h[16..20],&h[20..]))
}
pub fn valid(id:&str)->bool{id.len()==36 && id.bytes().enumerate().all(|(i,b)|if [8,13,18,23].contains(&i){b==b'-'}else{b.is_ascii_hexdigit() && !b.is_ascii_uppercase()})}
pub fn ensure(nodes:&mut [Node])->Result<bool>{
    let mut changed=false;let mut seen=HashSet::new();
    for n in nodes {if n.uuid.is_empty(){n.uuid=uuid()?;changed=true;}
        if !valid(&n.uuid) || !seen.insert(n.uuid.clone()){return Err(fail("Invalid or duplicate node UUID"));}}
    Ok(changed)
}
pub fn migrate(dir:&Path)->Result<()> {
    let _lock=store::Lock::acquire(&dir.join("nodes.lock"),true)?;
    let path=dir.join("nodes.json");let mut nodes:Vec<Node>=store::load(&path)?;
    if ensure(&mut nodes)? {if !dir.join("nodes.before-uuid.json").exists(){store::write(&dir.join("nodes.before-uuid.json"),&store::read(&path)?)?;}store::save(&path,&nodes)?;}
    Ok(())
}
fn endpoint(n:&Node)->String {
    if let Some(r)=&n.relay {format!("{}:{}:{}",r["protocol"],r["host"],r["port"])}else{format!("{}:{}:{}",n.host,n.port,n.options.iter().find(|(k,_)|k=="method").map(|(_,v)|v.as_str()).unwrap_or(""))}
}
pub fn matches(old:&Node,new:&Node)->bool {
    if old.source!=new.source || old.relay.as_ref().map(|r|&r["protocol"])!=new.relay.as_ref().map(|r|&r["protocol"]){return false;}
    if !new.upstream_id.is_empty() && !old.upstream_id.is_empty(){return old.upstream_id==new.upstream_id;}
    if let (Some(a),Some(b))=(&old.relay,&new.relay){if a["id"].is_u64() && b["id"].is_u64(){return a["id"]==b["id"] && a["protocol"]==b["protocol"];}}
    endpoint(old)==endpoint(new)
}
pub fn reconcile(existing:&[Node],incoming:&[Node])->Vec<Node>{
    let mut result=existing.to_vec();let mut used=HashSet::new();
    for n in incoming {
        let candidates=existing.iter().enumerate().filter(|(i,v)|!used.contains(i) && matches(v,n)).collect::<Vec<_>>();
        // A shared endpoint can represent multiple accounts. Prefer exact credentials,
        // then accept an endpoint match only when unique on both sides.
        let auth=|v:&Node|v.options.iter().filter(|(k,_)|k=="password").cloned().collect::<Vec<_>>();
        let exact=candidates.iter().filter(|(_,v)|auth(v)==auth(n)).collect::<Vec<_>>();
        let named=exact.iter().filter(|(_,v)|v.tag()==n.tag()).collect::<Vec<_>>();
        let index=if named.len()==1{Some(named[0].0)}else if exact.len()==1{Some(exact[0].0)}else if candidates.len()==1 && incoming.iter().filter(|v|matches(v,n)).count()==1{Some(candidates[0].0)}else{None};
        if let Some(i)=index {
            used.insert(i);let mut updated=n.clone();updated.uuid=existing[i].uuid.clone();
            if updated.relay.is_some() && existing[i].relay.is_some(){updated.port=existing[i].port;for key in ["username","password"]{if let Some((_,v))=existing[i].options.iter().find(|(k,_)|k==key){if let Some((_,next))=updated.options.iter_mut().find(|(k,_)|k==key){*next=v.clone();}}}}
            result[i]=updated;
        }else{result.push(n.clone());}
    }
    result
}
pub fn display(nodes:&[Node])->Vec<Node>{
    let mut lengths=vec![0usize;nodes.len()];let mut counts=HashMap::new();for n in nodes{*counts.entry(n.tag()).or_insert(0)+=1;}
    for (i,n) in nodes.iter().enumerate(){if counts[n.tag()]>1{lengths[i]=4;}}
    loop {
        let names=nodes.iter().enumerate().map(|(i,n)|if lengths[i]==0{n.tag().to_string()}else{let h=n.uuid.replace('-',"");format!("{} · {}",n.tag(),&h[h.len().saturating_sub(lengths[i])..])}).collect::<Vec<_>>();
        let mut groups:HashMap<&str,Vec<usize>>=HashMap::new();for (i,n) in names.iter().enumerate(){groups.entry(n).or_default().push(i);}
        let conflicts=groups.values().filter(|v|v.len()>1).flatten().copied().collect::<Vec<_>>();
        if conflicts.is_empty(){return nodes.iter().zip(names).map(|(n,name)|{let mut n=n.clone();for (k,v) in &mut n.options{if k=="tag"{*v=name.clone();}}n}).collect();}
        for i in conflicts {lengths[i]=if lengths[i]==0{4}else{(lengths[i]+4).min(32)};}
    }
}

#[cfg(test)] mod tests {
    use super::*;
    fn node(host:&str,name:&str)->Node{crate::nodes::parse_line(&format!("shadowsocks={host}:443, method=chacha20-ietf-poly1305, password=fixture, tag={name}"),None).unwrap()}
    #[test] fn stable_uuid_survives_rename_password_and_source_reorder(){
        let mut old=vec![node("one.example","Same"),node("two.example","Same")];for n in &mut old{n.source="source-a".into();}ensure(&mut old).unwrap();
        let mut next=vec![old[1].clone(),old[0].clone()];for n in &mut next{n.uuid.clear();for(k,v)in &mut n.options{if k=="tag"{*v="Renamed".into();}if k=="password"{*v="rotated".into();}}}
        let merged=reconcile(&old,&next);assert_eq!(merged.len(),2);assert_eq!(merged[0].uuid,old[0].uuid);assert_eq!(merged[1].uuid,old[1].uuid);
        let mut foreign=next[0].clone();foreign.source="source-b".into();assert_eq!(reconcile(&old,&[foreign]).len(),3);
    }
    #[test] fn upstream_id_keeps_identity_when_endpoint_changes(){
        let mut old=vec![node("old.example","Same")];old[0].upstream_id="42".into();ensure(&mut old).unwrap();
        let mut next=node("new.example","New");next.upstream_id="42".into();assert_eq!(reconcile(&old,&[next.clone()])[0].uuid,old[0].uuid);
        next.relay=Some(serde_json::json!({"protocol":"papaya","id":42}));assert_eq!(reconcile(&old,&[next]).len(),2);
    }
    #[test] fn duplicate_names_extend_colliding_suffix_without_mutating_tags(){
        let mut nodes=vec![node("a.example","Same"),node("b.example","Same"),node("c.example","Same · abcd")];
        nodes[0].uuid="00000000-0000-4000-8000-00000000abcd".into();nodes[1].uuid="00000000-0000-4000-8000-00001111abcd".into();nodes[2].uuid=uuid().unwrap();
        let rendered=display(&nodes);let tags=rendered.iter().map(|n|n.tag()).collect::<HashSet<_>>();assert_eq!(tags.len(),3);assert_eq!(nodes[0].tag(),"Same");assert!(rendered[0].tag().contains("0000abcd"));assert!(!rendered[0].tag().contains("source"));
    }
    #[test] fn legacy_migration_is_idempotent_and_keeps_listener(){
        let dir=std::env::temp_dir().join(format!("ds-identity-{}",uuid().unwrap()));store::init(&dir).unwrap();
        let old=vec![node("a.example","A")];store::save(&dir.join("nodes.json"),&old).unwrap();migrate(&dir).unwrap();let once=store::read(&dir.join("nodes.json")).unwrap();migrate(&dir).unwrap();assert_eq!(once,store::read(&dir.join("nodes.json")).unwrap());assert!(dir.join("nodes.before-uuid.json").exists());std::fs::remove_dir_all(dir).unwrap();
    }
}
