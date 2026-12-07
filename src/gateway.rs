use crate::{accounts::{self,Account},nodes::Node,store::{self,Config},relay::Engines,Result,fail};
use std::{collections::BTreeMap,io::{Read,Write},net::{TcpListener,TcpStream,Shutdown},path::{Path,PathBuf},sync::{Arc,Mutex,atomic::{AtomicBool,AtomicUsize,Ordering}},thread,time::{Duration,Instant}};
type Lookup=Arc<dyn Fn(&str)->Result<(Node,Config)>+Send+Sync>;
type Sessions=Arc<Mutex<BTreeMap<usize,(String,Vec<TcpStream>,Instant)>>>;
struct Backend {fingerprint:String,node:Node,_engine:Engines}
pub struct Gateway {pub port:u16,stop:Arc<AtomicBool>,sessions:Sessions,worker:Option<thread::JoinHandle<()>>}
// A transient accept error must not tear down the shared listener or live sessions.
pub(crate) fn accept_retry<T>(mut accept:impl FnMut()->std::io::Result<T>,stopped:&AtomicBool,label:&str)->std::io::Result<T>{
    let mut next_report=Instant::now();
    loop {
        match accept(){
            Err(e) if !stopped.load(Ordering::Relaxed) && e.kind()!=std::io::ErrorKind::WouldBlock=>{
                if Instant::now()>=next_report{eprintln!("time={} {label} accept failed: {e}; retrying",store::now());next_report=Instant::now()+Duration::from_secs(30);}
                thread::sleep(Duration::from_millis(100));
            }
            result=>return result,
        }
    }
}
impl Drop for Gateway {fn drop(&mut self){self.stop.store(true,Ordering::Relaxed);for (_,streams,_) in self.sessions.lock().unwrap().values(){for c in streams{let _=c.shutdown(Shutdown::Both);}}if let Some(w)=self.worker.take(){let _=w.join();}}}
pub fn supported(n:&Node)->bool{n.relay.is_some() || (n.options.iter().all(|(k,v)|matches!(k.as_str(),"tag"|"method"|"password"|"fast-open"|"udp-relay") && (k!="udp-relay" || v=="false")) && n.options.iter().any(|(k,v)|k=="method" && matches!(v.as_str(),"aes-128-gcm"|"aes-192-gcm"|"aes-256-gcm"|"chacha20-ietf-poly1305"|"xchacha20-ietf-poly1305"|"2022-blake3-aes-128-gcm"|"2022-blake3-aes-256-gcm")))}
pub fn project(n:&Node,a:&Account,port:u16)->Node {
    let tag=if n.relay.is_some() || n.tag().ends_with(" · AutoIP · unreachable"){n.tag().to_string()}else{format!("{} · AutoIP",n.tag())};
    Node{uuid:n.uuid.clone(),source:n.source.clone(),upstream_id:n.upstream_id.clone(),host:"127.0.0.1".into(),port,relay:Some(serde_json::json!({"protocol":"gateway"})),options:vec![("tag".into(),tag),("username".into(),format!("{}.{}",a.id,n.uuid)),("password".into(),a.password.clone()),("udp-relay".into(),"false".into())]}
}
pub fn start(dir:&Path,lookup:Lookup,existing:BTreeMap<String,Node>,limit:usize)->Result<Gateway>{
    accounts::init(dir)?;let path=dir.join("gateway-port.json");let saved:u16=store::load(&path)?;
    let listener=TcpListener::bind(("127.0.0.1",saved)).map_err(|_|fail("Gateway port unavailable; no alternative port selected"))?;let port=listener.local_addr()?.port();store::save(&path,&port)?;listener.set_nonblocking(true)?;
    let stop=Arc::new(AtomicBool::new(false));let sessions:Sessions=Default::default();let st=stop.clone();let ss=sessions.clone();let d=dir.to_path_buf();let backends:Arc<Mutex<BTreeMap<String,Backend>>>=Default::default();let active=Arc::new(AtomicUsize::new(0));
    let worker=thread::spawn(move||{let mut serial=0usize;let mut checked=Instant::now();let mut children=Vec::new();
        while !st.load(Ordering::Relaxed){
            if checked.elapsed()>=Duration::from_millis(200){let allowed=accounts::load(&d).unwrap_or_default().into_iter().filter(Account::allowed).map(|a|a.id).collect::<std::collections::HashSet<_>>();for(id,streams,started)in ss.lock().unwrap().values(){if (id.is_empty() && started.elapsed()>Duration::from_secs(5)) || (!id.is_empty() && !allowed.contains(id)){for c in streams{let _=c.shutdown(Shutdown::Both);}}}if let Ok(mut cache)=backends.try_lock(){cache.retain(|id,_|lookup(id).is_ok());}checked=Instant::now();}
            match accept_retry(||listener.accept(),&st,"gateway"){Ok((c,_))=>{if active.load(Ordering::Relaxed)>=limit{let _=c.shutdown(Shutdown::Both);continue;}active.fetch_add(1,Ordering::Relaxed);serial=serial.wrapping_add(1);let number=serial;if let Ok(stream)=c.try_clone(){ss.lock().unwrap().insert(number,(String::new(),vec![stream],Instant::now()));}let d=d.clone();let lookup=lookup.clone();let endpoints=existing.clone();let cache=backends.clone();let ss=ss.clone();let active=active.clone();let st=st.clone();children.push(thread::spawn(move||{let result=handle(c,number,&d,lookup,endpoints,cache,&ss,st);
                #[cfg(test)] if let Err(error)=&result{eprintln!("Gateway test error: {error}");}
                let _=result;ss.lock().unwrap().remove(&number);active.fetch_sub(1,Ordering::Relaxed);}));},Err(e) if e.kind()==std::io::ErrorKind::WouldBlock=>thread::sleep(Duration::from_millis(20)),Err(_)=>break}
            let mut i=0;while i<children.len(){if children[i].is_finished(){let _=children.swap_remove(i).join();}else{i+=1;}}
        }
        for(_,streams,_)in ss.lock().unwrap().values(){for c in streams{let _=c.shutdown(Shutdown::Both);}}for child in children{let _=child.join();}
    });Ok(Gateway{port,stop,sessions,worker:Some(worker)})
}
fn bytes(c:&mut TcpStream,n:usize)->Result<Vec<u8>>{let mut v=vec![0;n];c.read_exact(&mut v)?;Ok(v)}
fn backend(node:&Node,config:&Config,existing:&BTreeMap<String,Node>,cache:&Arc<Mutex<BTreeMap<String,Backend>>>,stop:&AtomicBool)->Result<Node>{
    if let Some(n)=existing.get(&node.uuid){return Ok(n.clone());}
    if !supported(node) || node.relay.is_some(){return Err(fail("Unsupported gateway transport"));}
    let fingerprint=serde_json::to_string(&(node,config.interface.as_ref(),config.doh.as_ref()))?;let deadline=Instant::now()+Duration::from_secs(3);let mut cache=loop{if stop.load(Ordering::Relaxed) || Instant::now()>=deadline{return Err(fail("Backend initialization busy"));}
        if let Ok(cache)=cache.try_lock(){break cache;}thread::sleep(Duration::from_millis(20));};
    if let Some(b)=cache.get(&node.uuid){if b.fingerprint==fingerprint{return Ok(b.node.clone());}}
    // Backends are private and initialized on demand. Never export their credentials.
    let port=TcpListener::bind(("127.0.0.1",0))?.local_addr()?.port();let option=|k:&str|node.options.iter().find(|(key,_)|key==k).map(|(_,v)|v.as_str()).unwrap_or("");
    let method=option("method");let mut transport=node.clone();transport.host="127.0.0.1".into();transport.port=port;
    transport.relay=Some(serde_json::json!({"host":node.host,"port":node.port,"protocol":if method.starts_with("2022-"){"ss2022"}else{"ss"},"method":method,"password":option("password"),"params":{}}));
    transport.options=vec![("tag".into(),node.tag().into()),("username".into(),"internal".into()),("password".into(),store::random_token()?)];
    let engine=Engines::start(&[transport],config)?;let n=engine.2[&node.uuid].clone();cache.insert(node.uuid.clone(),Backend{fingerprint,node:n.clone(),_engine:engine});Ok(n)
}
#[allow(clippy::too_many_arguments)]
fn handle(mut c:TcpStream,serial:usize,dir:&Path,lookup:Lookup,existing:BTreeMap<String,Node>,cache:Arc<Mutex<BTreeMap<String,Backend>>>,sessions:&Sessions,stop:Arc<AtomicBool>)->Result<()> {
    c.set_nonblocking(false)?;c.set_read_timeout(Some(Duration::from_secs(5)))?;c.set_write_timeout(Some(Duration::from_secs(5)))?;
    let h=bytes(&mut c,2)?;if h[0]!=5{return Err(fail("Invalid SOCKS greeting"));}let methods=bytes(&mut c,h[1] as usize)?;if !methods.contains(&2){c.write_all(&[5,255])?;return Ok(());}c.write_all(&[5,2])?;
    let h=bytes(&mut c,2)?;if h[0]!=1{return Err(fail("Invalid authentication"));}let u=String::from_utf8(bytes(&mut c,h[1] as usize)?)?;let h=bytes(&mut c,1)?;let p=String::from_utf8(bytes(&mut c,h[0] as usize)?)?;
    let Some((id,node_id))=u.split_once('.')else{c.write_all(&[1,1])?;return Ok(());};
    let Some(account)=accounts::load(dir)?.into_iter().find(|a|a.id==id && a.allowed() && accounts::equal(&a.password,&p))else{c.write_all(&[1,1])?;return Ok(());};
    if let Some(session)=sessions.lock().unwrap().get_mut(&serial){session.0=account.id.clone();}c.write_all(&[1,0])?;
    let mut request=bytes(&mut c,4)?;if request[0]!=5 || request[1]!=1 || request[2]!=0{c.write_all(&[5,7,0,1,0,0,0,0,0,0])?;return Ok(());}
    let n=match request[3]{1=>4,4=>16,3=>{let size=bytes(&mut c,1)?[0];if size==0{return Err(fail("Empty target"));}request.push(size);size as usize},_=>return Err(fail("Invalid target"))};request.extend(bytes(&mut c,n+2)?);
    let (node,config)=lookup(node_id)?;let backend=match backend(&node,&config,&existing,&cache,&stop){Ok(b)=>b,Err(e)=>{c.write_all(&[5,1,0,1,0,0,0,0,0,0])?;return Err(e);}};
    let mut remote=TcpStream::connect_timeout(&std::net::SocketAddr::from(([127,0,0,1],backend.port)),Duration::from_secs(3))?;if let Some(session)=sessions.lock().unwrap().get_mut(&serial){session.1.push(remote.try_clone()?);}
    if stop.load(Ordering::Relaxed){return Ok(());}remote.set_read_timeout(Some(Duration::from_secs(15)))?;remote.set_write_timeout(Some(Duration::from_secs(5)))?;
    remote.write_all(&[5,1,2])?;if bytes(&mut remote,2)?!=[5,2]{return Err(fail("Backend authentication unavailable"));}
    let option=|k:&str|backend.options.iter().find(|(key,_)|key==k).map(|(_,v)|v.as_bytes()).unwrap_or_default();let u=option("username");let p=option("password");let mut auth=vec![1,u.len() as u8];auth.extend(u);auth.push(p.len() as u8);auth.extend(p);remote.write_all(&auth)?;if bytes(&mut remote,2)?!=[1,0]{return Err(fail("Backend authentication failed"));}
    remote.write_all(&request)?;let reply=bytes(&mut remote,10)?;c.write_all(&reply)?;if reply[1]!=0{return Ok(());}
    c.set_read_timeout(Some(Duration::from_millis(200)))?;remote.set_read_timeout(Some(Duration::from_millis(200)))?;
    let done=Arc::new(AtomicBool::new(false));let touched=Arc::new(Mutex::new(Instant::now()));let upload_c=c.try_clone()?;let upload_r=remote.try_clone()?;let d=dir.to_path_buf();let id=account.id.clone();let up_done=done.clone();let up_touch=touched.clone();let up_stop=stop.clone();
    let up=thread::spawn(move||pump(upload_c,upload_r,d,id,true,up_done,up_touch,up_stop));
    pump(remote,c,dir.to_path_buf(),account.id,false,done,touched,stop);let _=up.join();Ok(())
}
#[allow(clippy::too_many_arguments)]
fn pump(mut from:TcpStream,mut to:TcpStream,dir:PathBuf,id:String,upload:bool,done:Arc<AtomicBool>,touched:Arc<Mutex<Instant>>,stop:Arc<AtomicBool>){
    let mut buffer=[0;65536];
    while !done.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) && touched.lock().unwrap().elapsed()<Duration::from_secs(300){
        match from.read(&mut buffer){Ok(0)=>break,Ok(n)=>{let count=accounts::charge(&dir,&id,upload,n).unwrap_or(0);if count==0{break;}
            if to.write_all(&buffer[..count]).is_err(){break;}*touched.lock().unwrap()=Instant::now();if count<n{break;}},Err(e) if matches!(e.kind(),std::io::ErrorKind::WouldBlock|std::io::ErrorKind::TimedOut)=>continue,Err(_)=>break}
    }
    done.store(true,Ordering::Relaxed);let _=from.shutdown(Shutdown::Both);let _=to.shutdown(Shutdown::Both);
}

#[cfg(test)]mod tests {
    use super::*;
    #[test]fn accept_recovers_after_descriptor_pressure(){
        let stopped=AtomicBool::new(false);let mut attempts=0;
        assert_eq!(accept_retry(||{attempts+=1;if attempts==1{Err(std::io::Error::from_raw_os_error(libc::EMFILE))}else{Ok(42)}},&stopped,"fixture").unwrap(),42);
        assert_eq!(attempts,2);
    }
    fn connect(port:u16,account:&Account,node:&str)->Result<TcpStream>{let mut c=TcpStream::connect(("127.0.0.1",port))?;c.set_read_timeout(Some(Duration::from_secs(3)))?;c.write_all(&[5,1,2])?;assert_eq!(bytes(&mut c,2)?,[5,2]);let username=format!("{}.{}",account.id,node);let mut auth=vec![1,username.len() as u8];auth.extend(username.as_bytes());auth.push(account.password.len() as u8);auth.extend(account.password.as_bytes());c.write_all(&auth)?;if bytes(&mut c,2)?!=[1,0]{return Err(fail("Rejected"));}c.write_all(&[5,1,0,1,8,8,8,8,0,80])?;assert_eq!(bytes(&mut c,10)?[1],0);Ok(c)}
    #[test]fn shared_quota_blocks_cached_credentials_and_restart_keeps_usage(){
        let dir=std::env::temp_dir().join(crate::identity::uuid().unwrap());store::init(&dir).unwrap();accounts::init(&dir).unwrap();let mut a=accounts::load(&dir).unwrap()[0].clone();a.quota=12;let mut b=a.clone();b.id=crate::identity::uuid().unwrap();b.password=store::random_token().unwrap();b.token=store::random_token().unwrap();b.quota=0;store::save(&dir.join("accounts.json"),&vec![a.clone(),b.clone()]).unwrap();
        let listener=TcpListener::bind(("127.0.0.1",0)).unwrap();listener.set_nonblocking(true).unwrap();let port=listener.local_addr().unwrap().port();let stopping=Arc::new(AtomicBool::new(false));let st=stopping.clone();
        let backend=thread::spawn(move||{while !st.load(Ordering::Relaxed){match accept_retry(||listener.accept(),&st,"gateway"){Ok((mut c,_))=>{thread::spawn(move||{let _=(||->Result<()>{c.set_nonblocking(false)?;assert_eq!(bytes(&mut c,3)?,[5,1,2]);c.write_all(&[5,2])?;let h=bytes(&mut c,2)?;bytes(&mut c,h[1] as usize)?;let h=bytes(&mut c,1)?;bytes(&mut c,h[0] as usize)?;c.write_all(&[1,0])?;bytes(&mut c,10)?;c.write_all(&[5,0,0,1,0,0,0,0,0,0])?;let mut data=[0;1024];loop{let n=c.read(&mut data)?;if n==0{break;}c.write_all(&data[..n])?;}Ok(())})();});},Err(_)=>thread::sleep(Duration::from_millis(10))}}});
        let node=Node{uuid:crate::identity::uuid().unwrap(),source:String::new(),upstream_id:String::new(),host:"127.0.0.1".into(),port,options:vec![("tag".into(),"fixture".into()),("username".into(),"private".into()),("password".into(),"private-password".into())],relay:Some(serde_json::json!({"protocol":"ss2022"}))};let node2=Node{uuid:crate::identity::uuid().unwrap(),..node.clone()};let nodes=vec![node.clone(),node2.clone()];let existing=nodes.iter().map(|n|(n.uuid.clone(),n.clone())).collect::<BTreeMap<_,_>>();let lookup:Lookup=Arc::new(move|id|Ok((nodes.iter().find(|n|n.uuid==id).ok_or_else(||fail("Unknown node"))?.clone(),Config::default())));
        let gateway=start(&dir,lookup.clone(),existing.clone(),16).unwrap();let mut waiting=connect(gateway.port,&a,&node2.uuid).unwrap();let mut first=connect(gateway.port,&a,&node.uuid).unwrap();first.write_all(b"12345678").unwrap();let mut result=Vec::new();first.read_to_end(&mut result).unwrap();assert_eq!(result,b"1234");let mut closed=[0];assert_eq!(waiting.read(&mut closed).unwrap(),0);let usage=accounts::load(&dir).unwrap();assert_eq!(usage[0].upload,8);assert_eq!(usage[0].download,4);assert!(connect(gateway.port,&a,&node2.uuid).is_err());
        let mut second=connect(gateway.port,&b,&node2.uuid).unwrap();second.write_all(b"ok").unwrap();assert_eq!(bytes(&mut second,2).unwrap(),b"ok");drop(second);assert_eq!(accounts::load(&dir).unwrap()[1].upload,2);
        let port=gateway.port;drop(gateway);let gateway=start(&dir,lookup,existing,16).unwrap();assert_eq!(gateway.port,port);assert!(connect(gateway.port,&a,&node.uuid).is_err());accounts::run(&dir,accounts::Action::AddQuota{id:a.id.clone(),quota:12}).unwrap();let mut idle=connect(gateway.port,&a,&node.uuid).unwrap();accounts::run(&dir,accounts::Action::Revoke{id:a.id.clone()}).unwrap();let mut byte=[0];assert_eq!(idle.read(&mut byte).unwrap(),0);drop(gateway);stopping.store(true,Ordering::Relaxed);backend.join().unwrap();std::fs::remove_dir_all(dir).unwrap();
    }
}
