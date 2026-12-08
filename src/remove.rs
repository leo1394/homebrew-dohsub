use crate::{change_nodes,fail,load_nodes,nodes::Node,service,Lock,Result};
use std::{collections::HashSet,io::{self,IsTerminal},path::Path};

fn select(dir:&Path)->Result<Vec<String>> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal(){return Err(fail("Specify node UUIDs or exact tags when running without a terminal"));}
    let nodes=load_nodes(dir)?;
    if nodes.is_empty(){return Err(fail("No nodes to remove"));}
    let labels=nodes.iter().map(|n|format!("{}  {}",n.tag().chars().filter(|c|!c.is_control()).collect::<String>(),n.uuid)).collect();
    let chosen=inquire::MultiSelect::new("Select nodes to remove",labels).raw_prompt();
    match chosen {
        Ok(rows)=>Ok(rows.into_iter().map(|r|nodes[r.index].uuid.clone()).collect()),
        Err(inquire::InquireError::OperationCanceled | inquire::InquireError::OperationInterrupted)=>Ok(Vec::new()),
        Err(e)=>Err(e.into()),
    }
}

fn resolve(nodes:&[Node],targets:&[String],ids_only:bool)->Result<HashSet<String>> {
    let mut ids=HashSet::new();
    for target in targets {
        let node=if let Some(node)=nodes.iter().find(|n|n.uuid==*target){node}else{
            let mut matches=nodes.iter().filter(|n|!ids_only && n.tag()==target);
            let first=matches.next().ok_or_else(||fail(format!("No node matching {target:?}; use dohsub list")))?;
            if matches.next().is_some(){return Err(fail(format!("Ambiguous name {target:?}; use the node UUID from list")));}
            first
        };
        ids.insert(node.uuid.clone());
    }
    Ok(ids)
}

pub fn run(dir:&Path,mut targets:Vec<String>)->Result<()> {
    let interactive=targets.is_empty();
    if interactive {
        targets=select(dir)?;
        if targets.is_empty(){println!("No nodes removed.");return Ok(());}
    }
    let _guard=Lock::acquire(&dir.join("nodes.lock"),true)?;
    let mut nodes=load_nodes(dir)?;
    let ids=resolve(&nodes,&targets,interactive)?;
    nodes.retain(|n|!ids.contains(&n.uuid));
    change_nodes(dir,&nodes)?;
    if service::running(dir){service::request(dir,service::Request::Reload)?;}
    println!("Removed {} node(s). Use restore to undo.",ids.len());
    Ok(())
}
