// Node picker interaction and palette follow homebrew-janus's multi-select screen.
use crate::{nodes::Node,Result};
use crossterm::{event::{self,Event,KeyCode,KeyModifiers},terminal};
use std::io::{self,Write};

pub fn label(node:&Node)->String {
    format!("{}  {}",node.tag(),node.uuid).chars().filter(|c|!c.is_control()).collect()
}

struct Screen;
impl Drop for Screen {
    fn drop(&mut self) {
        let mut out=io::stderr().lock();
        let _=out.write_all(b"\x1b[0m\x1b[?1049l\x1b[?25h");
        let _=out.flush();
        let _=terminal::disable_raw_mode();
    }
}

pub fn pick(nodes:&[Node])->Result<Vec<usize>> {
    let labels:Vec<_>=nodes.iter().map(label).collect();
    let mut selected=vec![false;labels.len()];
    let mut cursor=0;
    let mut notice=false;
    let color=std::env::var_os("NO_COLOR").is_none() && !std::env::var("TERM").unwrap_or_default().trim().eq_ignore_ascii_case("dumb");
    let paint=|s:String,code:&str|if color{format!("\x1b[{code}m{s}\x1b[0m")}else{s};
    terminal::enable_raw_mode()?;
    let _screen=Screen;
    let mut out=io::stderr().lock();
    write!(out,"\x1b[?1049h\x1b[?25l\x1b[2J\x1b[H")?;
    loop {
        let (width,height)=terminal::size().ok().filter(|&(w,h)|w>=20 && h>=8).unwrap_or((100,24));
        let rows=usize::from(height)-7;
        let start=(cursor+1usize).saturating_sub(rows);
        let end=(start+rows).min(labels.len());
        write!(out,"\x1b[2J\x1b[HSelect nodes to remove\r\n\r\n")?;
        for i in start..end {
            let marker=if selected[i]{"✔︎"}else{" "};
            let pointer=if i==cursor{'>'}else{' '};
            let mut line=format!("{pointer} [{marker}] {}",labels[i]);
            if line.chars().count()>usize::from(width){line=line.chars().take(usize::from(width)-1).chain(['…']).collect();}
            let line=match (selected[i],i==cursor){
                (true,true)=>paint(line,"1;37;41"),(true,false)=>paint(line,"1;32"),
                (false,true)=>paint(line,"1;97;42"),(false,false)=>line,
            };
            write!(out,"{line}\r\n")?;
        }
        let count=selected.iter().filter(|&&v|v).count();
        write!(out,"\r\nShowing {}-{} of {} · selected {}\r\n",start+1,end,labels.len(),paint(count.to_string(),"1;32"))?;
        write!(out,"[f/Space|A] selection · [Enter] confirm · [q/Esc] quit\r\n")?;
        if notice{write!(out,"{}\r\n",paint("Select at least one node before confirming.".into(),"1;31"))?;}
        out.flush()?;
        let Event::Key(key)=event::read()? else{continue};
        match key.code {
            KeyCode::Esc|KeyCode::Char('q')=>return Ok(Vec::new()),
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL)=>return Ok(Vec::new()),
            KeyCode::Up|KeyCode::Char('k')=>cursor=(cursor+labels.len()-1)%labels.len(),
            KeyCode::Down|KeyCode::Char('j')=>cursor=(cursor+1)%labels.len(),
            KeyCode::Char('f'|' ')=>selected[cursor] = !selected[cursor],
            KeyCode::Char('F')=>{selected[cursor] = !selected[cursor];cursor=(cursor+1)%labels.len();}
            KeyCode::Char('A')=>selected.fill(count!=labels.len()),
            KeyCode::Enter if count>0=>return Ok((0..labels.len()).filter(|&i|selected[i]).collect()),
            KeyCode::Enter=>{notice=true;continue;}
            _=>continue,
        }
        notice=false;
    }
}
