use crate::{store,identity,Result,fail};
use serde::{Serialize,Deserialize};
use std::path::Path;
#[derive(Clone,Serialize,Deserialize)]
pub struct Account {pub id:String,pub name:String,pub token:String,pub password:String,pub quota:u64,pub upload:u64,pub download:u64,pub enabled:bool,#[serde(default)]pub period_start:u64,#[serde(default)]pub period_end:u64,#[serde(default)]pub created_at:u64}
impl Account {pub fn allowed(&self)->bool{self.enabled && (self.quota==0 || self.upload.saturating_add(self.download)<self.quota)}}
#[derive(clap::Subcommand)]
pub enum Action {
    #[command(about="Create a subscription; --quota is in G (1 G = 1024^3 bytes), 0 means unlimited")]Create {#[arg(long)]name:String,#[arg(long,default_value="0",value_parser=parse_quota)]quota:u64},
    #[command(about="List subscription IDs and usage, without credentials")]List,
    #[command(about="Print a private subscription URL")]Url {id:String},
    #[command(about="Set recurring cycle quota in G without clearing current usage; 0 means unlimited")]Quota {id:String,#[arg(long,value_parser=parse_quota)]quota:u64},
    #[command(about="Increase recurring cycle quota in G, preserving current usage and credentials; requires a finite quota")]AddQuota {id:String,#[arg(long,value_parser=parse_add_quota)]quota:u64},
    #[command(about="Revoke a subscription and disconnect its traffic")]Revoke {id:String},
}
fn parse_quota(value:&str)->std::result::Result<u64,String>{
    let value=value.strip_suffix(['G','g']).unwrap_or(value);let (whole,fraction)=value.split_once('.').unwrap_or((value,""));
    if whole.is_empty() || !whole.bytes().all(|c|c.is_ascii_digit()) || fraction.len()>9 || !fraction.bytes().all(|c|c.is_ascii_digit()) || value.ends_with('.') {return Err("Quota must be a nonnegative G value, for example 10, 10G or 1.5G".into());}
    let scale=10u128.pow(fraction.len() as u32);let whole=whole.parse::<u128>().map_err(|_|"Quota is too large")?;let part=if fraction.is_empty(){0}else{fraction.parse::<u128>().map_err(|_|"Invalid quota")?};
    let units=whole.checked_mul(scale).and_then(|v|v.checked_add(part)).ok_or("Quota is too large")?;let bytes=units.checked_mul(1u128<<30).ok_or("Quota is too large")?/scale;
    if units>0 && bytes==0{return Err("Quota must be at least one byte".into());}u64::try_from(bytes).map_err(|_|"Quota is too large".into())
}
fn parse_add_quota(value:&str)->std::result::Result<u64,String>{let bytes=parse_quota(value)?;if bytes==0{return Err("Additional quota must be greater than 0 G".into());}Ok(bytes)}
pub fn init(dir:&Path)->Result<()> {
    let _lock=store::Lock::acquire(&dir.join("accounts.lock"),true)?;
    if !dir.join("accounts.json").exists(){let account=Account{id:identity::uuid()?,name:"default".into(),token:store::token(dir)?,password:store::random_token()?,quota:0,upload:0,download:0,enabled:true,period_start:0,period_end:0,created_at:store::now()};save(dir,&[account])?;}load_current(dir)?;Ok(())
}
fn save(dir:&Path,accounts:&[Account])->Result<()>{store::save(&dir.join("accounts.json"),&accounts)?;std::fs::File::open(dir)?.sync_all()?;Ok(())}
fn month_bounds(now:u64)->Result<(u64,u64)>{
    let stamp=now as libc::time_t;let mut tm:libc::tm=unsafe{std::mem::zeroed()};if unsafe{libc::localtime_r(&stamp,&mut tm)}.is_null(){return Err(fail("Invalid statistics time"));}
    tm.tm_mday=1;tm.tm_hour=0;tm.tm_min=0;tm.tm_sec=0;tm.tm_isdst= -1;let start=unsafe{libc::mktime(&mut tm)};tm.tm_mon+=1;tm.tm_isdst= -1;let end=unsafe{libc::mktime(&mut tm)};if start<0 || end<=start{return Err(fail("Invalid monthly boundary"));}Ok((start as u64,end as u64))
}
fn anniversary_bounds(anchor:u64,now:u64)->Result<(u64,u64)>{
    let local=|stamp:u64|->Result<libc::tm>{let value=stamp as libc::time_t;let mut tm=unsafe{std::mem::zeroed()};if unsafe{libc::localtime_r(&value,&mut tm)}.is_null(){return Err(fail("Invalid cycle time"));}Ok(tm)};
    let base=local(anchor)?;let current=local(now)?;
    let boundary=|months:i32|->Result<u64>{let mut last=base;last.tm_mon+=months+1;last.tm_mday=0;last.tm_hour=12;last.tm_isdst= -1;if unsafe{libc::mktime(&mut last)}<0{return Err(fail("Invalid cycle month"));}let mut tm=base;tm.tm_mon+=months;tm.tm_mday=base.tm_mday.min(last.tm_mday);tm.tm_isdst= -1;let stamp=unsafe{libc::mktime(&mut tm)};if stamp<0{return Err(fail("Invalid cycle boundary"));}Ok(stamp as u64)};
    let mut months=((current.tm_year-base.tm_year)*12+current.tm_mon-base.tm_mon).max(0);if months>0 && boundary(months)?>now{months-=1;}Ok((boundary(months)?,boundary(months+1)?))
}
fn roll(accounts:&mut [Account],now:u64)->Result<bool>{let mut changed=false;
    for a in accounts{
        if a.created_at==0{a.created_at=if a.quota!=0 && a.period_start!=0{a.period_start}else{now};changed=true;}
        let (start,end)=if a.quota==0{month_bounds(now)?}else{anniversary_bounds(a.created_at,now)?};
        if a.period_start==0 || a.period_end==0{a.period_start=start;a.period_end=end;changed=true;}
        else if now>=a.period_end{a.upload=0;a.download=0;a.period_start=start;a.period_end=end;changed=true;}
    }Ok(changed)
}
fn load_current(dir:&Path)->Result<Vec<Account>>{let mut accounts:Vec<Account>=store::load(&dir.join("accounts.json"))?;if roll(&mut accounts,store::now())?{save(dir,&accounts)?;}Ok(accounts)}
pub fn load(dir:&Path)->Result<Vec<Account>>{let _lock=store::Lock::acquire(&dir.join("accounts.lock"),true)?;load_current(dir)}
fn display_time(value:u64)->Option<String>{if value==0{return None;}let stamp=value as libc::time_t;let mut tm:libc::tm=unsafe{std::mem::zeroed()};let mut buffer=[0 as libc::c_char;64];unsafe{if libc::localtime_r(&stamp,&mut tm).is_null(){return None;}libc::strftime(buffer.as_mut_ptr(),buffer.len(),c"%Y-%m-%d %H:%M:%S %z".as_ptr(),&tm);Some(std::ffi::CStr::from_ptr(buffer.as_ptr()).to_string_lossy().into_owned())}}
fn gb(bytes:u64)->f64{((bytes as f64/1073741824.0)*1_000_000.0).round()/1_000_000.0}
pub fn by_token(dir:&Path,token:&str)->Result<Option<Account>>{Ok(load(dir)?.into_iter().find(|a|a.enabled && equal(&a.token,token)))}
pub fn equal(a:&str,b:&str)->bool{a.len()==b.len() && a.bytes().zip(b.bytes()).fold(0,|v,(a,b)|v|(a^b))==0}
pub fn status(dir:&Path)->Result<serde_json::Value>{Ok(serde_json::Value::Array(load(dir)?.iter().map(|a|serde_json::json!({"id":a.id,"name":a.name,"quota":a.quota,"upload":a.upload,"download":a.download,"upload_gb":gb(a.upload),"download_gb":gb(a.download),"total_gb":((a.upload as f64+a.download as f64)/1073741824.0*1_000_000.0).round()/1_000_000.0,"period_type":if a.quota==0{"calendar_month"}else{"anniversary_month"},"created_at":display_time(a.created_at),"period_start":display_time(a.period_start),"period_end":display_time(a.period_end),"enabled":a.enabled,"exhausted":!a.allowed()})).collect()))}
pub fn charge(dir:&Path,id:&str,upload:bool,wanted:usize)->Result<usize>{
    // Commit accepted payload bytes before forwarding. A crash never restores quota.
    let _lock=store::Lock::acquire(&dir.join("accounts.lock"),true)?;let mut accounts=load_current(dir)?;
    let a=accounts.iter_mut().find(|a|a.id==id).ok_or_else(||fail("Unknown subscription"))?;
    if !a.allowed(){return Ok(0);}
    let remaining=if a.quota==0{u64::MAX}else{a.quota.saturating_sub(a.upload.saturating_add(a.download))};let count=(wanted as u64).min(remaining);
    if upload{a.upload=a.upload.checked_add(count).ok_or_else(||fail("Usage overflow"))?;}else{a.download=a.download.checked_add(count).ok_or_else(||fail("Usage overflow"))?;}
    save(dir,&accounts)?;Ok(count as usize)
}
pub fn run(dir:&Path,action:Action)->Result<()> {
    init(dir)?;
    if let Action::List=action{println!("{}",serde_json::to_string_pretty(&status(dir)?)?);return Ok(());}
    if let Action::Url{id}=action{let a=load(dir)?.into_iter().find(|a|a.id==id && a.enabled).ok_or_else(||fail("Unknown or revoked subscription"))?;let c:store::Config=store::load(&dir.join("config.json"))?;println!("http://127.0.0.1:{}/sub/{}/nodes.conf",c.port,a.token);return Ok(());}
    let _lock=store::Lock::acquire(&dir.join("accounts.lock"),true)?;let mut accounts=load_current(dir)?;
    match action {
        Action::Create{name,quota}=>{if name.trim().is_empty() || name.chars().any(|c|c.is_control()){return Err(fail("Invalid subscription name"));}let id=identity::uuid()?;accounts.push(Account{id:id.clone(),name,token:store::random_token()?,password:store::random_token()?,quota,upload:0,download:0,enabled:true,period_start:0,period_end:0,created_at:store::now()});println!("Subscription {id}; use subscription url {id} to retrieve its private URL.");},
        Action::Quota{id,quota}=>{let a=accounts.iter_mut().find(|a|a.id==id).ok_or_else(||fail("Unknown subscription"))?;if a.quota!=0 && quota==0{let(start,end)=month_bounds(store::now())?;a.period_start=start;a.period_end=end;}else if a.quota==0 && quota!=0{let(start,end)=anniversary_bounds(a.created_at,store::now())?;a.period_start=start;a.period_end=end;}a.quota=quota;},
        Action::AddQuota{id,quota}=>{let a=accounts.iter_mut().find(|a|a.id==id).ok_or_else(||fail("Unknown subscription"))?;if a.quota==0{return Err(fail("Subscription is already unlimited; use quota UUID --quota G to set a finite total"));}
            if quota==0{return Err(fail("Additional quota must be greater than 0 G"));}a.quota=a.quota.checked_add(quota).ok_or_else(||fail("Total quota is too large"))?;},
        Action::Revoke{id}=>{accounts.iter_mut().find(|a|a.id==id).ok_or_else(||fail("Unknown subscription"))?.enabled=false;},
        _=>unreachable!()
    }
    roll(&mut accounts,store::now())?;save(dir,&accounts)?;Ok(())
}
#[cfg(test)] mod tests {
    use super::*;
    #[test] fn calendar_month_rollover_preserves_finite_quota_and_is_idempotent(){
        let d=std::env::temp_dir().join(identity::uuid().unwrap());store::init(&d).unwrap();init(&d).unwrap();let mut unlimited=load(&d).unwrap().remove(0);unlimited.upload=123;unlimited.download=456;let boundary=unlimited.period_end;let mut finite=unlimited.clone();finite.quota=1000;finite.created_at=boundary-3600;let(start,end)=anniversary_bounds(finite.created_at,boundary-1).unwrap();finite.period_start=start;finite.period_end=end;let mut accounts=vec![unlimited.clone(),finite];
        assert!(!roll(&mut accounts,boundary-1).unwrap());assert!(roll(&mut accounts,boundary).unwrap());assert_eq!((accounts[0].upload,accounts[0].download),(0,0));assert_eq!((accounts[1].upload,accounts[1].download),(123,456));assert_eq!(accounts[0].token,unlimited.token);assert_eq!(accounts[0].period_start,boundary);assert!(!roll(&mut accounts,boundary+1).unwrap());
        assert!(roll(&mut accounts,boundary+100*86400).unwrap());assert_eq!(accounts[1].upload,0);assert_eq!(gb(1<<30),1.0);std::fs::remove_dir_all(d).unwrap();
    }
    #[test] fn legacy_usage_is_preserved_on_first_period_migration(){let mut a=Account{id:"fixture".into(),name:"fixture".into(),token:"fixture".into(),password:"fixture".into(),quota:0,upload:42,download:51,enabled:true,period_start:0,period_end:0,created_at:store::now()};assert!(roll(std::slice::from_mut(&mut a),store::now()).unwrap());assert_eq!((a.upload,a.download),(42,51));assert!(a.period_end>a.period_start);}
    fn date(y:i32,m:i32,d:i32)->u64{let mut tm:libc::tm=unsafe{std::mem::zeroed()};tm.tm_year=y-1900;tm.tm_mon=m-1;tm.tm_mday=d;tm.tm_hour=10;tm.tm_isdst= -1;unsafe{libc::mktime(&mut tm) as u64}}
    #[test] fn anniversary_clamps_month_end_without_drift(){let anchor=date(2027,1,31);assert_eq!(anniversary_bounds(anchor,date(2027,2,28)).unwrap(),(date(2027,2,28),date(2027,3,31)));assert_eq!(anniversary_bounds(date(2028,1,31),date(2028,2,29)).unwrap(),(date(2028,2,29),date(2028,3,31)));assert_eq!(anniversary_bounds(date(2026,12,4),date(2027,1,4)).unwrap(),(date(2027,1,4),date(2027,2,4)));}
    #[test] fn finite_cycles_restore_allowance_and_preserve_identity(){let d=std::env::temp_dir().join(identity::uuid().unwrap());store::init(&d).unwrap();init(&d).unwrap();let mut a=load(&d).unwrap().remove(0);a.quota=10;a.upload=8;a.download=2;a.created_at=date(2027,1,31);a.period_start=a.created_at;a.period_end=date(2027,2,28);assert!(!a.allowed());let before=a.period_end-1;assert!(!roll(std::slice::from_mut(&mut a),before).unwrap());let next=date(2027,2,28);assert!(roll(std::slice::from_mut(&mut a),next).unwrap());assert!(a.allowed());assert_eq!((a.upload,a.download,a.quota),(0,0,10));assert_eq!(a.period_end,date(2027,3,31));assert!(!roll(std::slice::from_mut(&mut a),next).unwrap());a.enabled=false;a.upload=5;assert!(roll(std::slice::from_mut(&mut a),date(2027,6,15)).unwrap());assert_eq!(a.period_start,date(2027,5,31));assert!(!a.allowed());std::fs::remove_dir_all(d).unwrap();}
    #[test] fn quota_units_and_overflow(){assert_eq!(parse_quota("10").unwrap(),10<<30);assert_eq!(parse_quota("1.5G").unwrap(),3<<29);assert_eq!(parse_quota("0G").unwrap(),0);for v in ["-1","1GB","NaN","1.","18446744073709551615G"]{assert!(parse_quota(v).is_err());}assert!(parse_add_quota("0").is_err());}
    #[test] fn addition_preserves_identity_and_rejects_unlimited_or_overflow(){let d=std::env::temp_dir().join(identity::uuid().unwrap());store::init(&d).unwrap();init(&d).unwrap();let original=load(&d).unwrap().remove(0);let id=original.id.clone();assert!(run(&d,Action::AddQuota{id:id.clone(),quota:1}).is_err());run(&d,Action::Quota{id:id.clone(),quota:u64::MAX}).unwrap();let before=store::read(&d.join("accounts.json")).unwrap();assert!(run(&d,Action::AddQuota{id:id.clone(),quota:1}).is_err());assert_eq!(before,store::read(&d.join("accounts.json")).unwrap());run(&d,Action::Quota{id:id.clone(),quota:10}).unwrap();run(&d,Action::AddQuota{id:id.clone(),quota:5}).unwrap();let a=load(&d).unwrap().remove(0);assert_eq!(a.quota,15);assert_eq!(a.token,original.token);assert_eq!(a.password,original.password);std::fs::remove_dir_all(d).unwrap();}
    #[test] fn concurrent_charges_cannot_overspend(){let d=std::env::temp_dir().join(identity::uuid().unwrap());store::init(&d).unwrap();init(&d).unwrap();let id=load(&d).unwrap()[0].id.clone();run(&d,Action::Quota{id:id.clone(),quota:100}).unwrap();let threads=(0..20).map(|i|{let d=d.clone();let id=id.clone();std::thread::spawn(move||charge(&d,&id,i%2==0,7).unwrap())}).collect::<Vec<_>>();assert_eq!(threads.into_iter().map(|t|t.join().unwrap()).sum::<usize>(),100);let a=load(&d).unwrap().remove(0);assert_eq!(a.upload+a.download,100);std::fs::remove_dir_all(d).unwrap();}
    #[test] fn durable_quota_is_shared_by_directions(){let d=std::env::temp_dir().join(identity::uuid().unwrap());store::init(&d).unwrap();init(&d).unwrap();let id=load(&d).unwrap()[0].id.clone();run(&d,Action::Quota{id:id.clone(),quota:9}).unwrap();assert_eq!(charge(&d,&id,true,7).unwrap(),7);assert_eq!(charge(&d,&id,false,7).unwrap(),2);assert_eq!(charge(&d,&id,true,1).unwrap(),0);init(&d).unwrap();assert!(!load(&d).unwrap()[0].allowed());run(&d,Action::AddQuota{id:id.clone(),quota:1}).unwrap();assert_eq!(charge(&d,&id,false,1).unwrap(),1);let a=load(&d).unwrap().remove(0);assert_eq!((a.quota,a.upload,a.download),(10,7,3));std::fs::remove_dir_all(d).unwrap();}
}
