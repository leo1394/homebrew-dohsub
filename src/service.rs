use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::{BTreeMap, BTreeSet}, fs::{self, File, OpenOptions}, io::{BufRead, BufReader, Read, Write}, net::{TcpListener}, os::{fd::{AsRawFd, FromRawFd, RawFd}, unix::{fs::{MetadataExt, OpenOptionsExt, PermissionsExt}, process::CommandExt, net::{UnixListener, UnixStream}}}, path::{Path, PathBuf}, process::{Command, Stdio}, sync::{Arc, Mutex, Condvar, atomic::{AtomicBool, AtomicU64, Ordering}}, thread, time::{Duration, Instant}};
use tiny_http::{Response, StatusCode, Header};
use crate::{Result, fail, dns, nodes::{Node, public_ip}, store::{self, Config, Lock}};

#[derive(Clone, Serialize, Deserialize)]
pub struct Runtime { pub config: Config, pub nodes: Vec<Node> }
#[derive(Clone, Serialize, Deserialize)]
pub struct Address { pub ip: String, pub expires: u64 }
#[derive(Clone, Serialize, Deserialize)]
pub struct Retry { pub failures: u32, pub next: u64, pub negative: bool }
#[derive(Clone, Default, Serialize, Deserialize)]
struct Saved { doh: Option<String>, cache: BTreeMap<String, Address>, retries: BTreeMap<String, Retry> }
struct State { health:BTreeMap<String,crate::node_health::Health>, probes:BTreeMap<String,(String,u64)>, relays: crate::relay::Health, runtime: Runtime, saved: Saved, revision: u64, force: bool, fetches: u64 }
type Shared = Arc<(Mutex<State>, Condvar)>;
#[derive(Serialize, Deserialize)]
#[serde(rename_all="snake_case")]
pub enum Request { Status, Reload, Refresh, SyncSources, Stop }
pub fn request(dir: &Path, op: Request) -> Result<Value> {
    let mut stream=UnixStream::connect(dir.join("control.sock")).map_err(|error| std::io::Error::new(error.kind(),"dohsub is not running"))?;
    let timeout=if matches!(op,Request::SyncSources){1}else{5};
    stream.set_read_timeout(Some(Duration::from_secs(timeout)))?; stream.set_write_timeout(Some(Duration::from_secs(timeout)))?;
    serde_json::to_writer(&mut stream,&op)?; stream.write_all(b"\n")?;
    let mut line=String::new(); BufReader::new(stream.take(1_048_577)).read_line(&mut line)?;
    let value:Value=serde_json::from_str(&line).map_err(|_| fail("Invalid daemon response"))?;
    if let Some(error)=value.get("error").and_then(Value::as_str) { return Err(fail(error)); }
    Ok(value)
}
pub fn running(dir: &Path) -> bool { request(dir,Request::Status).is_ok() }
pub fn choose_listener(port: u16, explicit: bool) -> Result<TcpListener> {
    for candidate in port..=u16::MAX {
        match TcpListener::bind(("127.0.0.1",candidate)) {
            Ok(listener)=>return Ok(listener),
            Err(e) if e.kind()==std::io::ErrorKind::AddrInUse && !explicit=>continue,
            Err(_)=>return Err(fail("Requested local port is occupied or cannot be bound; start aborted"))
        }
    }
    Err(fail("No free loopback port available"))
}
pub fn start(dir: &Path, mut config: Config, explicit: bool) -> Result<u16> {
    store::init(dir)?;
    if let Some(port)=supervised_start(dir,&config)? {return Ok(port);}
    let lock=Lock::acquire(&dir.join("daemon.lock"),false)?;
    let nodes:Vec<Node>=store::load(&dir.join("nodes.json"))?;
    dns::startup_preflight(dir,&config,&nodes)?;
    let listener=choose_listener(config.port,explicit)?;
    config.port=listener.local_addr()?.port();
    let runtime=Runtime {config:config.clone(),nodes};
    let token=store::token(dir)?;
    let _=token;
    store::save(&dir.join("runtime.json"),&runtime)?;
    let logpath=dir.join("service.log");
    if logpath.is_symlink() { return Err(fail("Log cannot be a symlink")); }
    let log=OpenOptions::new().create(true).append(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(&logpath)?;
    let m=log.metadata()?;if !m.is_file() || m.uid()!=unsafe{libc::geteuid()} || m.mode() & 0o077!=0 {return Err(fail("Log must be a private regular file owned by you"));}
    let fd=listener.as_raw_fd(); let lockfd=lock.fd();
    let flags=unsafe {libc::fcntl(fd,libc::F_GETFD)}; let lockflags=unsafe {libc::fcntl(lockfd,libc::F_GETFD)};
    if flags < 0 || lockflags < 0 { return Err(fail("Cannot prepare daemon descriptors")); }
    unsafe {libc::fcntl(fd,libc::F_SETFD,flags & !libc::FD_CLOEXEC); libc::fcntl(lockfd,libc::F_SETFD,lockflags & !libc::FD_CLOEXEC);}
    let mut command=Command::new(std::env::current_exe()?);
    unsafe {command.pre_exec(||{if libc::setsid()<0 {return Err(std::io::Error::last_os_error());}Ok(())});}
    let spawn=command.args(["__serve","--fd",&fd.to_string(),"--lock-fd",&lockfd.to_string()]).env("DOHSUB_HOME",dir).stdin(Stdio::null()).stdout(Stdio::from(log.try_clone()?)).stderr(Stdio::from(log)).spawn();
    unsafe {libc::fcntl(fd,libc::F_SETFD,flags);libc::fcntl(lockfd,libc::F_SETFD,lockflags);}
    let mut child=spawn.map_err(|_| fail("Cannot spawn dohsub daemon"))?;
    let deadline=Instant::now()+Duration::from_secs(8);
    while Instant::now()<deadline {
        if let Ok(value)=request(dir,Request::Status) {
            if value["pid"].as_u64()==Some(child.id() as u64) {
                if store::save(&dir.join("config.json"),&config).is_err() {
                    let _=child.kill();let _=child.wait();let _=fs::remove_file(dir.join("control.sock"));
                    return Err(fail("Could not cache configuration; newly started daemon was stopped"));
                }
                return Ok(config.port);
            }
        }
        if child.try_wait()?.is_some() { return Err(fail("Daemon exited during startup; inspect private service.log")); }
        thread::sleep(Duration::from_millis(50));
    }
    let _=child.kill();let _=child.wait();
    Err(fail("Daemon startup timed out"))
}
// Foreground ownership lets launchd/systemd supervise the actual service PID.
pub fn foreground(dir: &Path) -> Result<()> {
    let lock=Lock::acquire(&dir.join("daemon.lock"),false)?;
    let config:Config=store::load(&dir.join("config.json"))?;
    if config.doh.is_none() {return Err(fail("DoH is not configured"));}
    let nodes:Vec<Node>=store::load(&dir.join("nodes.json"))?;
    // Bind the saved port exactly: recovery must preserve the subscription URL.
    let listener=choose_listener(config.port,true)?;
    let runtime=Runtime {config,nodes};
    store::token(dir)?;
    store::save(&dir.join("runtime.json"),&runtime)?;
    serve_owned(dir,listener,lock,runtime)
}
fn supervised_start(dir: &Path, config: &Config) -> Result<Option<u16>> {
    let path=dir.join("launchd.json");
    if !path.exists() {return Ok(None);}
    #[cfg(not(target_os="macos"))]
    { let _=config; return Err(fail("launchd supervision is only available on macOS")); }
    #[cfg(target_os="macos")]
    {
        #[derive(Deserialize)] struct Supervisor {label:String}
        let manager:Supervisor=serde_json::from_slice(&store::read(&path)?).map_err(|_|fail("Invalid launchd supervision settings"))?;
        if manager.label.is_empty() || manager.label.len()>128 || !manager.label.bytes().all(|b|b.is_ascii_alphanumeric() || b".-_".contains(&b)) {return Err(fail("Invalid launchd label"));}
        let target=format!("gui/{}/{}",unsafe {libc::geteuid()},manager.label);
        if !Command::new("/bin/launchctl").args(["print",&target]).stdout(Stdio::null()).stderr(Stdio::null()).status()?.success() {return Err(fail("Configured launchd job is not loaded; bootstrap it before starting"));}
        let nodes:Vec<Node>=store::load(&dir.join("nodes.json"))?;
        dns::startup_preflight(dir,config,&nodes)?;
        store::save(&dir.join("config.json"),config)?;
        // stop() releases the lock just before process exit; allow launchd to reap it.
        let deadline=Instant::now()+Duration::from_secs(20);
        while Instant::now()<deadline {
            if !Command::new("/bin/launchctl").args(["kickstart",&target]).stdout(Stdio::null()).stderr(Stdio::null()).status()?.success() {return Err(fail("Cannot start the configured launchd job"));}
            for _ in 0..10 {
                if let Ok(value)=request(dir,Request::Status) {
                    if value["port"].as_u64()!=Some(u64::from(config.port)) {return Err(fail("Supervised service has an unexpected port"));}
                    return Ok(Some(config.port));
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
        Err(fail("Supervised startup timed out; inspect launchd logs"))
    }
}
fn available(state: &State) -> Vec<(&Node,String)> {
    state.runtime.nodes.iter().filter(|n|crate::gateway::supported(n)).map(|n|{
        let ip=if n.relay.is_some() || public_ip(&n.host){n.host.clone()}else{state.saved.cache.get(&n.host).map(|r|r.ip.clone()).unwrap_or_default()};(n,ip)
    }).collect()

}
fn s_health_unready(state:&State,n:&Node)->bool{state.health.get(&n.uuid).is_none_or(|h|h.status(store::now())!="reachable")}
fn health(state: &State) -> Value {
    let nodes=available(state); let count=nodes.len();
    let relays=state.relays.lock().unwrap().clone();
    let relay_failed=state.runtime.nodes.iter().any(|n|s_health_unready(state,n)) || relays.values().any(|r|r.dns_expires<=store::now() || r.recovery_state!="ready" || matches!(r.upstream.as_str(),"dns_failed"|"interface_failed"|"tcp_failed"|"handshake_failed"|"io_failed"|"engine_exited"));
    let status=if state.runtime.nodes.is_empty() {"awaiting_import"} else if count==0 {"unavailable"} else if count<state.runtime.nodes.len() || relay_failed {"partial"} else {"ready"};
    json!({"pid":std::process::id(),"port":state.runtime.config.port,"status":status,"node_count":state.runtime.nodes.len(),"published_node_count":count,"subscription_fetches":state.fetches,"relay_health":relays,"sources":store::home().ok().map(|dir|crate::sources::status(&dir)),"forwarding_configured":state.runtime.config.interface.is_some() && state.runtime.config.doh.as_ref().and_then(|v|url::Url::parse(v).ok()).and_then(|v|v.host_str().map(str::to_string)).is_some_and(|v|v.parse::<std::net::IpAddr>().is_ok()),
        "nodes":state.runtime.nodes.iter().map(|n|json!({"uuid":n.uuid,"source":n.source,"tag":n.tag(),"host":n.host,"port":n.port,"health":state.health.get(&n.uuid).map(|h|h.status(store::now())).unwrap_or("recovering"),"transport_supported":crate::gateway::supported(n),"published":nodes.iter().any(|(p,_)|p.uuid==n.uuid)})).collect::<Vec<_>>(),
        "autoip_health":state.runtime.nodes.iter().filter(|n|n.relay.is_none()).map(|n|json!({"uuid":n.uuid,"tag":n.tag(),"state":state.health.get(&n.uuid).map(|h|h.status(store::now())).unwrap_or("recovering")})).collect::<Vec<_>>(),
        "dns_retries":state.saved.retries.iter().map(|(h,r)|(h,json!({"failures":r.failures,"reason":if r.negative {"nxdomain_or_no_address"} else {"transient"},"retry_in_seconds":r.next.saturating_sub(store::now())}))).collect::<BTreeMap<_,_>>()})
}
fn retry_delay(negative: bool, failures: u32) -> u64 {
    let (base,cap) = if negative {(900u64,21600u64)} else {(30,900)};
    let ceiling=base.saturating_mul(1u64 << failures.saturating_sub(1).min(16)).min(cap);
    let mut byte=[0u8;1]; let _=File::open("/dev/urandom").and_then(|mut f|f.read_exact(&mut byte));
    ceiling*(800+u64::from(byte[0])*200/255)/1000
}
fn scheduler(dir: PathBuf, shared: Shared, stopped: Arc<AtomicBool>) {
    loop {
        let (config,hosts,revision)={
            let (mutex,cv)=&*shared; let mut s=mutex.lock().unwrap();
            loop {
                if stopped.load(Ordering::Relaxed) {return;}
                let hosts=s.runtime.nodes.iter().filter(|n|n.relay.is_none() && !public_ip(&n.host)).map(|n|n.host.clone()).collect::<BTreeSet<_>>();
                let now=store::now();
                let next=hosts.iter().map(|h| s.saved.cache.get(h).map(|v|v.expires).unwrap_or(0).max(s.saved.retries.get(h).map(|v|v.next).unwrap_or(0))).min().unwrap_or(u64::MAX);
                if s.force || next<=now {
                    let force=s.force; s.force=false;
                    let due=hosts.into_iter().filter(|h|force || (s.saved.cache.get(h).map(|v|v.expires).unwrap_or(0)<=now && s.saved.retries.get(h).map(|v|v.next).unwrap_or(0)<=now)).collect::<Vec<_>>();
                    break (s.runtime.config.clone(),due,s.revision);
                }
                let wait=if next==u64::MAX {Duration::from_secs(5)} else {Duration::from_secs(next.saturating_sub(now).min(5))};
                s=cv.wait_timeout(s,wait).unwrap().0;
            }
        };
        for host in hosts {
            if stopped.load(Ordering::Relaxed) {return;}
            let answer=dns::resolve(&config,&host);
            let mut s=shared.0.lock().unwrap();
            if s.revision!=revision {break;}
            let now=store::now();
            match answer {
                Ok((ips,ttl))=>{
                    let old=s.saved.cache.get(&host).map(|r|r.ip.clone());
                    let ip=old.filter(|ip|ips.contains(ip)).unwrap_or_else(||ips[0].clone());
                    s.saved.cache.insert(host.clone(),Address {ip,expires:now.saturating_add(ttl)});
                    s.saved.retries.remove(&host);
                },
                Err(e)=>{
                    let failures=s.saved.retries.get(&host).map(|r|r.failures+1).unwrap_or(1).min(16);
                    let negative=e.reason==dns::Reason::Negative;
                    s.saved.retries.insert(host.clone(),Retry {failures,next:now.saturating_add(retry_delay(negative,failures)),negative});
                }
            }
            if store::save(&dir.join("dns-cache.json"),&s.saved).is_err() { eprintln!("Could not persist DNS cache; continuing with memory state"); }
        }
    }
}
#[cfg(test)]
fn subscription_node(node:&Node,probe:Option<&(String,u64)>,now:u64)->Node {
    let mut result=node.clone();
    if node.relay.is_none() && probe.is_some_and(|(state,time)|state=="unreachable" && now.saturating_sub(*time)<900) {
        for (key,value) in &mut result.options {if key=="tag" {value.push_str(" · AutoIP · unreachable");}}
    }
    result
}
fn probe_key(node:&Node,ip:&str)->String {
    use sha2::{Digest,Sha256};
    format!("{:x}",Sha256::digest(serde_json::to_vec(&(&node.uuid,&node.host,node.port,node.options.iter().filter(|(k,_)|k!="tag").collect::<Vec<_>>(),&node.relay,ip)).unwrap()))
}
// Sample independently of DNS and probe I/O so a slow probe cannot look like sleep.
pub(crate) const WAKE_POLL:Duration=Duration::from_secs(3);
pub(crate) fn execution_gap(previous:u64,now:u64)->bool {now.saturating_sub(previous)>=7}
fn watch_wake(shared:Shared,stopped:Arc<AtomicBool>,generation:Arc<AtomicU64>) {
    let mut previous=store::now();
    while !stopped.load(Ordering::Relaxed) {
        thread::sleep(WAKE_POLL);
        let now=store::now();
        if execution_gap(previous,now){
            let mut s=shared.0.lock().unwrap();generation.fetch_add(1,Ordering::Relaxed);
            s.probes.clear();s.force=true;shared.1.notify_all();
            eprintln!("time={now} recovery: execution gap detected; DNS and health revalidation queued");
        }
        previous=now;
    }
}
fn probe_loop(shared:Shared,stopped:Arc<AtomicBool>,generation:Arc<AtomicU64>) {
    'cycle: while !stopped.load(Ordering::Relaxed) {
        let last=generation.load(Ordering::Relaxed);
        let config={let mut s=shared.0.lock().unwrap();let now=store::now();
            let observations=available(&s).into_iter().map(|(n,ip)|{let fresh=n.relay.is_some() || public_ip(&ip);let result=s.probes.get(&probe_key(n,&ip)).filter(|(_,t)|now.saturating_sub(*t)<300).map(|(v,_)|v.as_str()).unwrap_or("unknown");(n.uuid.clone(),if fresh{result.to_string()}else{"unknown".into()})}).collect::<Vec<_>>();
            for(id,result)in observations{s.health.entry(id).or_default().observe(&result,now);}let ids=s.runtime.nodes.iter().map(|n|n.uuid.clone()).collect::<BTreeSet<_>>();s.health.retain(|id,_|ids.contains(id));
            if let Ok(dir)=store::home(){let _=store::save(&dir.join("node-health.json"),&s.health);}s.runtime.config.clone()};
        let jobs={let mut s=shared.0.lock().unwrap();
            let now=store::now();s.probes.retain(|_,(_,t)|now.saturating_sub(*t)<900);
            available(&s).into_iter().filter(|(n,ip)|!ip.is_empty() && (n.relay.is_some() || public_ip(&n.host) || public_ip(ip))).filter_map(|(n,ip)|{
                let key=probe_key(n,&ip);
                if s.probes.get(&key).is_some_and(|(v,t)|now.saturating_sub(*t)<if v=="unknown"{15}else{300}) {return None;}
                Some((key,n.clone(),ip,s.runtime.config.interface.clone()))
            }).collect::<Vec<_>>()};
        for (key,node,ip,interface) in jobs {
            if stopped.load(Ordering::Relaxed) {return;}
            let option=|name:&str|node.options.iter().find(|(k,_)|k==name).map(|(_,v)|v.clone()).unwrap_or_default();
            if generation.load(Ordering::Relaxed)!=last{continue 'cycle;}
            let mut result=(||->Result<String>{
                if interface.is_none() || node.options.iter().any(|(k,_)|k=="obfs" || k=="obfs-host") {return Ok("unknown".into());}
                let mut child=Command::new(crate::relay::executable()?).arg("--probe").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn()?;
                let input=json!({"IP":ip,"Port":node.port,"Interface":interface,"Method":option("method"),"Password":option("password"),"Node":node.relay,"Resolver":std::env::current_exe()?});
                let sent=child.stdin.take().unwrap().write_all(input.to_string().as_bytes());
                if sent.is_err() {let _=child.kill();let _=child.wait();return Ok("unknown".into());}
                let deadline=Instant::now()+Duration::from_secs(30);
                loop {
                    if generation.load(Ordering::Relaxed)!=last {let _=child.kill();let _=child.wait();return Ok("unknown".into());}
                    if child.try_wait()?.is_some() {break;}
                    if stopped.load(Ordering::Relaxed) || Instant::now()>=deadline {let _=child.kill();let _=child.wait();return Ok("unknown".into());}
                    thread::sleep(Duration::from_millis(100));
                }
                let output=child.wait_with_output()?;
                let value:Value=serde_json::from_slice(&output.stdout)?;
                Ok(match value["result"].as_str(){Some("reachable")=>"reachable",Some("unreachable")=>"unreachable",_=>"unknown"}.into())
            })().unwrap_or_else(|_|"unknown".into());
            if generation.load(Ordering::Relaxed)!=last{continue 'cycle;}
            if result=="unreachable" && dns::preflight(&config,"example.com").is_err(){result="unknown".into();}
            let mut s=shared.0.lock().unwrap();
            if generation.load(Ordering::Relaxed)!=last{continue 'cycle;}
            if s.runtime.nodes.iter().any(|n|n.uuid==node.uuid && probe_key(n,&ip)==key){if node.relay.is_some() && s.relays.lock().unwrap().get(&node.port).is_none_or(|r|r.upstream=="engine_exited" || r.recovery_state=="exhausted"){result="unreachable".into();}s.health.entry(node.uuid.clone()).or_default().observe(&result,store::now());s.probes.insert(key,(result,store::now()));}
            if let Ok(dir)=store::home(){if store::save(&dir.join("autoip-health.json"),&s.probes).is_err(){eprintln!("Could not persist AutoIP health");}}
        }
        for _ in 0..5 {
            if stopped.load(Ordering::Relaxed) {return;}
            if generation.load(Ordering::Relaxed)!=last{break;}
            thread::sleep(Duration::from_secs(1));
        }
    }
}
fn subscription_audit(dir:&Path,value:&Value)->Result<()> {
    let path=dir.join("subscription-diagnostics.jsonl");let mut file=OpenOptions::new().create(true).append(true).mode(0o600).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK).open(&path)?;let m=file.metadata()?;
    if !m.is_file() || m.uid()!=unsafe{libc::geteuid()} || m.mode()&0o077!=0{return Err(fail("Invalid subscription diagnostic file"));}
    if m.len()>4_194_304{drop(file);fs::rename(&path,dir.join("subscription-diagnostics.jsonl.1"))?;file=OpenOptions::new().create_new(true).append(true).mode(0o600).open(&path)?;}
    serde_json::to_writer(&mut file,value)?;file.write_all(b"\n")?;Ok(())
}
fn http_server(server: Arc<tiny_http::Server>, shared: Shared, dir:std::path::PathBuf, gateway_port:u16, refresh:Arc<crate::refresh::Refresh>, stopped: Arc<AtomicBool>) {
    while !stopped.load(Ordering::Relaxed) {
        let Ok(request)=server.recv() else {break;};
        let path=request.url().split('?').next().unwrap_or("");
        let account=path.strip_prefix("/sub/").and_then(|v|v.strip_suffix("/nodes.conf")).and_then(|token|crate::accounts::by_token(&dir,token).ok().flatten());
        let authenticated=account.is_some();
        let mut s=shared.0.lock().unwrap();
        let valid_host=format!("127.0.0.1:{}",s.runtime.config.port);
        let localhost=format!("localhost:{}",s.runtime.config.port);
        let host=request.headers().iter().find(|h|h.field.equiv("Host")).map(|h|h.value.as_str());
        let local=if host==Some(localhost.as_str()){"localhost"}else{"127.0.0.1"};
        let endpoint=crate::endpoint::advertised(request.headers(),&dir,local,gateway_port);
        let origin=request.headers().iter().any(|h|h.field.equiv("Origin"));
        let valid_request=endpoint.is_some() && (host==Some(valid_host.as_str()) || host==Some(localhost.as_str())) && !origin && request.method()==&tiny_http::Method::Get && request.url().split_once('?').is_none_or(|(_,q)|q=="format=yaml");
        if valid_request {if let Some(a)=account.as_ref().filter(|a|a.allowed()){if let Some(generation)=refresh.observe(&a.id,store::now()){drop(s);refresh.wait_result(generation);s=shared.0.lock().unwrap();}}}
        let (code,body,content_type)=if (host!=Some(valid_host.as_str()) && host!=Some(localhost.as_str())) || origin || endpoint.is_none() {(403,"Forbidden\n".into(),"text/plain")}
            else if request.method()!=&tiny_http::Method::Get && request.method()!=&tiny_http::Method::Head {(405,"Method not allowed\n".into(),"text/plain")}
            else if request.url()=="/health" {(200,health(&s).to_string(),"application/json")}
            else if let (Some(account),Some(endpoint))=(account,endpoint) {
                if !account.allowed(){(403,"Subscription quota exhausted\n".into(),"text/plain")}else{
                let names=crate::identity::display(&s.runtime.nodes);
                let owned=available(&s).into_iter().filter(|(n,_)|crate::gateway::supported(n)).map(|(n,_ip)|{
                    let display=names.iter().find(|v|v.uuid==n.uuid).unwrap_or(n);
                    let mut node=display.clone();
                    if s.health.get(&n.uuid).is_some_and(|h|h.status(store::now())=="unreachable") {for(k,v)in &mut node.options{if k=="tag"{v.push_str(if n.relay.is_some(){" · unreachable"}else{" · AutoIP · unreachable"});}}}
                    let mut projected=crate::gateway::project(&node,&account,endpoint.port);
                    if endpoint.tls{projected.options.extend([("over-tls".into(),"true".into()),("tls-verification".into(),"true".into())]);}
                    (projected,endpoint.host.clone())
                }).collect::<Vec<_>>();
                let nodes=owned.iter().map(|(n,ip)|(n,ip.clone())).collect::<Vec<_>>();
                let query=request.url().split_once('?').map(|(_,q)|q);
                if query.is_some_and(|q|q!="format=yaml") {(400,"Supported query: format=yaml; omit the query for default output\n".into(),"text/plain")}
                else if nodes.is_empty() {(503,"No resolved nodes yet; retain previous subscription\n".into(),"text/plain")}
                else if query.is_some() {
                    match crate::nodes::render_yaml(&nodes) {
                        Ok(body)=>{if request.method()==&tiny_http::Method::Get {s.fetches+=1;} (200,body,"application/yaml; charset=utf-8")},
                        Err(_)=>(422,"Nodes cannot be represented in YAML; check duplicate names and unsupported options\n".into(),"text/plain"),
                    }
                }
                else {let body=nodes.iter().map(|(n,ip)|n.render(ip)).collect::<Vec<_>>().join("\n")+"\n"; if request.method()==&tiny_http::Method::Get {s.fetches+=1;} (200,body,"text/plain; charset=utf-8")}
            }} else {(404,"Not found\n".into(),"text/plain")};
        if valid_request && authenticated && path.starts_with("/sub/") {let entries=s.runtime.nodes.iter().map(|n|json!({"uuid":n.uuid,"supported":crate::gateway::supported(n),"health":s.health.get(&n.uuid).map(|h|h.status(store::now())).unwrap_or("recovering")})).collect::<Vec<_>>();let record=json!({"time":store::now(),"event":"subscription_response","status":code,"configured":s.runtime.nodes.len(),"returned":if code==200{available(&s).len()}else{0},"revision":s.revision,"nodes":entries});let _=subscription_audit(&dir,&record);}
        drop(s);
        let response=Response::from_string(body).with_status_code(StatusCode(code))
            .with_header(Header::from_bytes("Content-Type",content_type).unwrap())
            .with_header(Header::from_bytes("Cache-Control","no-store").unwrap())
            .with_header(Header::from_bytes("X-Content-Type-Options","nosniff").unwrap());
        let _=request.respond(response);
    }
}
pub unsafe fn serve(dir: &Path, fd: RawFd, lockfd: RawFd) -> Result<()> {
    if fd<3 || lockfd<3 || fd==lockfd {return Err(fail("Invalid inherited daemon descriptors"));}
    let _lock=unsafe {Lock::inherited(lockfd)};
    unsafe {libc::fcntl(fd,libc::F_SETFD,libc::FD_CLOEXEC);libc::fcntl(lockfd,libc::F_SETFD,libc::FD_CLOEXEC);}
    let listener=unsafe {TcpListener::from_raw_fd(fd)};
    if !listener.local_addr()?.ip().is_loopback() {return Err(fail("Refusing non-loopback listener"));}
    let runtime:Runtime=serde_json::from_slice(&store::read(&dir.join("runtime.json"))?).map_err(|_|fail("Invalid runtime snapshot"))?;
    serve_owned(dir,listener,_lock,runtime)
}
fn serve_owned(dir: &Path, listener: TcpListener, _lock: Lock, runtime: Runtime) -> Result<()> {
    eprintln!("time={} dohsub service starting; pid={}",store::now(),std::process::id());
    // Budget for both directions of a gateway session, cloned sockets and relay pipes.
    let target=(runtime.config.relay_max_connections.min(4096)*8+runtime.nodes.len()*4+128) as libc::rlim_t;
    unsafe {
        let mut limits=std::mem::zeroed::<libc::rlimit>();
        if libc::getrlimit(libc::RLIMIT_NOFILE,&mut limits)==0 && limits.rlim_cur<target{
            limits.rlim_cur=target.min(limits.rlim_max);
            if libc::setrlimit(libc::RLIMIT_NOFILE,&limits)!=0{eprintln!("Could not raise daemon file descriptor soft limit: {}",std::io::Error::last_os_error());}
        }
    }
    let _relays=crate::relay::Engines::start(&runtime.nodes,&runtime.config)?;
    let mut saved:Saved=store::load(&dir.join("dns-cache.json"))?;
    if saved.doh!=runtime.config.doh {saved=Saved {doh:runtime.config.doh.clone(),..Default::default()};}
    let hosts=runtime.nodes.iter().map(|n|n.host.clone()).collect::<BTreeSet<_>>();
    saved.retries.retain(|h,r|hosts.contains(h) && r.next<=store::now().saturating_add(21600));
    saved.cache.retain(|h,r|hosts.contains(h) && public_ip(&r.ip));
    let shared:Shared=Arc::new((Mutex::new(State {health:store::load(&dir.join("node-health.json"))?,probes:store::load(&dir.join("autoip-health.json"))?,relays:_relays.1.clone(),runtime,saved,revision:0,force:false,fetches:0}),Condvar::new()));
    let stopped=Arc::new(AtomicBool::new(false));
    let server=Arc::new(tiny_http::Server::from_listener(listener,None).map_err(|_|fail("Cannot start HTTP server"))?);
    let socket_path=dir.join("control.sock");
    if socket_path.exists() {fs::remove_file(&socket_path)?;}
    let control=UnixListener::bind(&socket_path)?;
    fs::set_permissions(&socket_path,fs::Permissions::from_mode(0o600))?;
    let refresh=Arc::new(crate::refresh::Refresh::default());
    let lookup={let sh=shared.clone();Arc::new(move|id:&str|{let s=sh.0.lock().unwrap();let node=s.runtime.nodes.iter().find(|n|n.uuid==id).cloned().ok_or_else(||fail("Unknown node"))?;Ok((node,s.runtime.config.clone()))})};
    let gateway=crate::gateway::start(dir,lookup,_relays.2.clone(),shared.0.lock().unwrap().runtime.config.relay_max_connections)?;
    let source_worker={let d=dir.to_path_buf();let st=stopped.clone();let r=refresh.clone();thread::spawn(move||{
        let mut next=0;
        while !st.load(Ordering::Relaxed){
            if r.take(){
                if let Ok(ids)=crate::sources::refreshable(&d){for id in ids{if st.load(Ordering::Relaxed){break;}let _=crate::sources::sync_requested(&d,&id);}}
                r.finish();next=store::now()+10;
            }else if store::now()>=next{if crate::sources::sync(&d,None,false).is_err(){eprintln!("Source synchronization failed; private details omitted");}next=store::now()+10;}
            r.wait();
        }
    })};
    let generation=Arc::new(AtomicU64::new(0));
    let wake_worker={let sh=shared.clone();let st=stopped.clone();let g=generation.clone();thread::spawn(move||watch_wake(sh,st,g))};
    let probe_worker={let sh=shared.clone();let st=stopped.clone();thread::spawn(move||probe_loop(sh,st,generation))};
    let worker={let sh=shared.clone();let st=stopped.clone();let d=dir.to_path_buf();thread::spawn(move||scheduler(d,sh,st))};
    let http={let sh=shared.clone();let st=stopped.clone();let se=server.clone();let d=dir.to_path_buf();let port=gateway.port;let r=refresh.clone();thread::spawn(move||http_server(se,sh,d,port,r,st))};
    loop {
        let (mut stream,_)=crate::gateway::accept_retry(||control.accept(),&stopped,"control")?;stream.set_read_timeout(Some(Duration::from_secs(2)))?;stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        let mut line=String::new(); let read=BufReader::new((&stream).take(4096)).read_line(&mut line);
        let result=(||->Result<Value>{
            read?;
            let op:Request=serde_json::from_str(&line).map_err(|_|fail("Invalid control request"))?;
            let mut s=shared.0.lock().unwrap();
            match op {
                Request::Status=>Ok(health(&s)),
                Request::Stop=>{eprintln!("time={} dohsub stop requested via control socket; pid={}",store::now(),std::process::id());stopped.store(true,Ordering::Relaxed);shared.1.notify_all();Ok(json!({"stopped":true}))},
                Request::Reload|Request::Refresh|Request::SyncSources=>{
                    let mut nodes:Vec<Node>=store::load(&dir.join("nodes.json"))?;
                    if matches!(op,Request::SyncSources) {let mut active=s.runtime.nodes.iter().filter(|n|n.source.is_empty()).cloned().collect::<Vec<_>>();active.extend(nodes.into_iter().filter(|n|!n.source.is_empty()));nodes=active;}
                    if nodes.iter().filter(|n|n.relay.is_some()).collect::<Vec<_>>()!=s.runtime.nodes.iter().filter(|n|n.relay.is_some()).collect::<Vec<_>>() {return Err(fail("Relay changes require a restart"));}
                    let force=matches!(op,Request::Refresh);
                    let runtime=Runtime {config:s.runtime.config.clone(),nodes};
                    let mut saved=s.saved.clone();
                    let hosts=runtime.nodes.iter().map(|n|n.host.clone()).collect::<BTreeSet<_>>();
                    saved.cache.retain(|h,_|hosts.contains(h));saved.retries.retain(|h,_|hosts.contains(h));
                    store::save(&dir.join("runtime.json"),&runtime)?;
                    store::save(&dir.join("dns-cache.json"),&saved)?;
                    s.runtime=runtime;s.saved=saved;s.revision+=1;s.force|=force;
                    let value=json!({"loaded_nodes":s.runtime.nodes.len(),"refresh_queued":force});
                    shared.1.notify_all();Ok(value)
                }
            }
        })();
        let body=result.unwrap_or_else(|_|json!({"error":"Control operation failed; no private input was logged"}));
        let _=serde_json::to_writer(&mut stream,&body);let _=stream.write_all(b"\n");
        if stopped.load(Ordering::Relaxed) {break;}
    }
    stopped.store(true,Ordering::Relaxed);shared.1.notify_all();server.unblock();
    drop(gateway);let _=http.join();let _=worker.join();let _=probe_worker.join();let _=wake_worker.join();let _=source_worker.join();let _=fs::remove_file(socket_path);
    eprintln!("time={} dohsub service stopped normally; pid={}",store::now(),std::process::id());
    Ok(())
}
pub fn stop(dir: &Path)->Result<()> {
    request(dir,Request::Stop)?;
    let deadline=Instant::now()+Duration::from_secs(12);
    while Instant::now()<deadline {
        if Lock::acquire(&dir.join("daemon.lock"),false).is_ok() {return Ok(());}
        thread::sleep(Duration::from_millis(50));
    }
    Err(fail("Stop requested; current HTTPS request has not finished yet"))
}
#[cfg(test)] mod tests {
    use super::*;
    #[test] fn port_collision_and_jitter_caps() {let a=choose_listener(0,true).unwrap();let p=a.local_addr().unwrap().port();assert!(choose_listener(p,true).is_err());if p<65535 {assert!(choose_listener(p,false).unwrap().local_addr().unwrap().port()>p);}for n in 1..20 {let v=retry_delay(true,n);assert!((720..=21600).contains(&v));let v=retry_delay(false,n);assert!((24..=900).contains(&v));}}
}

#[cfg(test)] mod probe_tests {
    use super::*;
    #[test] fn subscription_markers_follow_fresh_results_in_both_formats() {
        let report=crate::nodes::parse_input("shadowsocks=8.8.8.8:443, method=chacha20-ietf-poly1305, password=fixture, tag=Test",None).unwrap();
        let node=&report.nodes[0];let bad=("unreachable".into(),100);
        let marked=subscription_node(node,Some(&bad),101);
        assert!(marked.render("8.8.8.8").ends_with("tag=Test · AutoIP · unreachable"));
        let yaml=crate::nodes::render_yaml(&[(&marked,"8.8.8.8".into())]).unwrap();
        let value:Value=serde_json::from_str(yaml.lines().nth(1).unwrap().trim().strip_prefix("- ").unwrap()).unwrap();
        assert_eq!(value["name"],"Test · AutoIP · unreachable");
        assert_eq!(node.tag(),"Test");
        for result in [None,Some(("reachable".into(),100)),Some(("unknown".into(),100)),Some(("unreachable".into(),0))] {
            assert_eq!(subscription_node(node,result.as_ref(),901).tag(),"Test");
        }
        assert_ne!(probe_key(node,"8.8.8.8"),probe_key(node,"1.1.1.1"));
        let mut renamed=node.clone();for(k,v)in &mut renamed.options{if k=="tag"{*v="Renamed".into();}}assert_eq!(probe_key(node,"8.8.8.8"),probe_key(&renamed,"8.8.8.8"));
        renamed.uuid=crate::identity::uuid().unwrap();assert_ne!(probe_key(node,"8.8.8.8"),probe_key(&renamed,"8.8.8.8"));
    }
}

#[cfg(test)]mod sleep_tests {
    use super::*;
    #[test]fn expired_relay_dns_cannot_shrink_the_subscription(){
        let nodes=(0..13).map(|i|Node{uuid:crate::identity::uuid().unwrap(),source:String::new(),upstream_id:String::new(),host:"127.0.0.1".into(),port:20000+i,options:vec![("tag".into(),format!("Relay-{i}"))],relay:Some(json!({"protocol":"papaya"}))}).collect::<Vec<_>>();
        let relays=crate::relay::Health::default();for n in &nodes{let mut h=crate::relay::RelayHealth::default();h.dns_expires=1;relays.lock().unwrap().insert(n.port,h);}
        let state=State{health:Default::default(),probes:Default::default(),relays,runtime:Runtime{config:Config::default(),nodes},saved:Saved::default(),revision:0,force:false,fetches:0};
        assert_eq!(available(&state).len(),13);assert_eq!(health(&state)["published_node_count"],13);assert_eq!(health(&state)["status"],"partial");
    }
}

#[test]
fn wake_gap_boundary(){assert!(!execution_gap(100,106));assert!(execution_gap(100,107));assert!(!execution_gap(100,99));}
