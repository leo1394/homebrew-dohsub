use std::{collections::BTreeMap,sync::{Mutex,Condvar},time::Duration};
#[derive(Default)]struct Client {last:Option<u64>,intervals:Vec<u64>}
#[derive(Default)]struct State {clients:BTreeMap<String,Client>,pending:bool,running:bool,last_trigger:Option<u64>,generation:u64}
#[derive(Default)]pub struct Refresh {state:Mutex<State>,wake:Condvar}
impl Refresh {
    pub fn observe(&self,id:&str,now:u64)->Option<u64>{
        let mut s=self.state.lock().unwrap();let c=s.clients.entry(id.into()).or_default();let mut unusual=false;
        if let Some(last)=c.last {let gap=now.saturating_sub(last);if c.intervals.len()>=3{let mut sorted=c.intervals.clone();sorted.sort_unstable();let expected=sorted[sorted.len()/2];let regular=expected>=5 && sorted.iter().all(|v|v.abs_diff(expected)<=expected/5+2);unusual=regular && gap.abs_diff(expected)>expected/3+2;}
            if gap>=3 && !unusual{c.intervals.push(gap);if c.intervals.len()>5{c.intervals.remove(0);}}
        }c.last=Some(now);
        if !unusual || s.pending || s.running || s.last_trigger.is_some_and(|t|now.saturating_sub(t)<60){return None;}
        s.pending=true;s.last_trigger=Some(now);let next=s.generation+1;self.wake.notify_all();Some(next)
    }
    pub fn take(&self)->bool{let mut s=self.state.lock().unwrap();if s.pending{s.pending=false;s.running=true;true}else{false}}
    pub fn finish(&self){let mut s=self.state.lock().unwrap();s.running=false;s.generation+=1;self.wake.notify_all();}
    pub fn wait_result(&self,generation:u64){let s=self.state.lock().unwrap();let _=self.wake.wait_timeout_while(s,Duration::from_secs(9),|s|s.generation<generation);}
    pub fn wait(&self){let s=self.state.lock().unwrap();let _=self.wake.wait_timeout_while(s,Duration::from_secs(1),|s|!s.pending);}
}
#[cfg(test)]mod tests{use super::*;#[test]fn periodic_poll_is_quiet_and_early_refresh_is_coalesced(){let r=Refresh::default();for t in [0,60,120,180]{assert_eq!(r.observe("a",t),None);}assert_eq!(r.observe("a",190),Some(1));assert_eq!(r.observe("a",191),None);assert!(r.take());assert_eq!(r.observe("a",192),None);r.finish();assert_eq!(r.observe("b",193),None);assert_eq!(r.observe("a",194),None);}}
