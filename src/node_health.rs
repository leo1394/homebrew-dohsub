use serde::{Serialize,Deserialize};
pub const GRACE:u64=120;
#[derive(Clone,Default,Serialize,Deserialize)]
pub struct Health {pub since:u64,pub state:String}
impl Health {
    pub fn observe(&mut self,result:&str,now:u64){
        match result {
            "reachable"=>{self.state="reachable".into();self.since=0;},
            "unreachable"=>{self.state="unreachable".into();self.since=0;},
            _=>{if self.state=="unreachable"{return;}
                if self.state!="recovering"{self.since=now;self.state="recovering".into();}}
        }
    }
    pub fn status(&self,now:u64)->&str{if self.state=="recovering" && now.saturating_sub(self.since)>=GRACE{"unreachable"}else{&self.state}}
}
#[cfg(test)]mod tests {
    use super::*;
    #[test]fn recovery_has_a_fixed_deadline_and_only_success_clears_failure(){let mut h=Health::default();h.observe("reachable",1);h.observe("unknown",10);h.observe("unknown",100);assert_eq!(h.status(129),"recovering");assert_eq!(h.status(130),"unreachable");h.observe("unknown",140);assert_eq!(h.status(140),"unreachable");h.observe("reachable",141);assert_eq!(h.status(141),"reachable");h.observe("unreachable",142);h.observe("unknown",143);assert_eq!(h.status(143),"unreachable");}
}
