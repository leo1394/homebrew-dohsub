use std::{net::IpAddr,path::Path};
use tiny_http::Header;

pub struct Endpoint {pub host:String,pub port:u16,pub tls:bool}

impl Endpoint {
    fn parse(host:&str,port:&str,tls:&str)->Option<Self>{
        let literal=host.strip_prefix('[').and_then(|v|v.strip_suffix(']')).unwrap_or(host);
        let host=if let Ok(ip)=literal.parse::<IpAddr>(){
            if literal!=host && ip.is_ipv4(){return None;}
            ip.to_string()
        }else{
            if host.len()>253 || !host.split('.').all(|label|!label.is_empty() && label.len()<=63 && !label.starts_with('-') && !label.ends_with('-') && label.bytes().all(|b|b.is_ascii_alphanumeric() || b==b'-')){return None;}
            host.to_owned()
        };
        Some(Self{host,port:port.parse::<u16>().ok().filter(|p|*p!=0)?,tls:tls.parse().ok()?})
    }
}

pub fn advertised(headers:&[Header],dir:&Path,local:&str,port:u16)->Option<Endpoint>{
    let names=["X-Dohsub-Host","X-Dohsub-Port","X-Dohsub-Tls","X-Dohsub-Key"];
    let mut values=[None;4];
    for header in headers {
        if let Some(i)=names.iter().position(|name|header.field.equiv(name)){
            if values[i].replace(header.value.as_str()).is_some(){return None;}
        }
    }
    if values.iter().all(Option::is_none){return Some(Endpoint{host:local.into(),port,tls:false});}
    let [Some(host),Some(port),Some(tls),Some(key)]=values else{return None;};
    let secret=String::from_utf8(crate::store::read(&dir.join("ingress.key")).ok()?).ok()?;
    let secret=secret.trim_end();
    if secret.len()<32 || !crate::accounts::equal(secret,key){return None;}
    Endpoint::parse(host,port,tls)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trusted_ingress_and_local_defaults(){
        let root=std::env::temp_dir().join(format!("dohsub-ingress-{}",crate::store::random_token().unwrap()));
        crate::store::init(&root).unwrap();
        let secret=crate::store::random_token().unwrap();
        let mut headers=vec![Header::from_bytes("X-Dohsub-Host","builder.example").unwrap(),Header::from_bytes("X-Dohsub-Port","8443").unwrap(),Header::from_bytes("X-Dohsub-Tls","true").unwrap(),Header::from_bytes("X-Dohsub-Key",secret.as_bytes()).unwrap()];
        let local=advertised(&[],&root,"127.0.0.1",40500).unwrap();
        assert_eq!((local.host.as_str(),local.port,local.tls),("127.0.0.1",40500,false));
        assert!(advertised(&headers,&root,"localhost",40500).is_none());
        crate::store::write(&root.join("ingress.key"),secret.as_bytes()).unwrap();
        let public=advertised(&headers,&root,"localhost",40500).unwrap();
        assert_eq!((public.host.as_str(),public.port,public.tls),("builder.example",8443,true));
        headers.push(headers[0].clone());assert!(advertised(&headers,&root,"localhost",40500).is_none());
        assert!(Endpoint::parse("bad, tag=x","8443","true").is_none());
        assert!(Endpoint::parse("100.79.119.56","40929","false").is_some());
        std::fs::remove_dir_all(root).unwrap();
    }
}
