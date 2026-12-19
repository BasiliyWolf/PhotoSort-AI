use crate::{catalog::Plan,config::{safe_component,Config},media::hash_file,scan::roots,progress::{Progress,Stage}};
use anyhow::{bail,ensure,Context,Result};
use chrono::Datelike;
use rusqlite::{params,Connection};
use std::{fs::{self,File},io::{Read,Write},path::{Path,PathBuf},sync::atomic::{AtomicBool,Ordering}};

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum Mode{Copy,Move}
impl Mode {fn name(self)->&'static str{match self{Self::Copy=>"copy",Self::Move=>"move"}}}
#[derive(Debug,Default)]
pub struct Summary{pub batch:i64,pub done:usize,pub failed:usize,pub cancelled:bool}

pub fn relative_path(p:&crate::catalog::Photo,cfg:&Config)->PathBuf {
    let mut path=PathBuf::from(p.meta.date.map(|d|d.year().to_string()).unwrap_or_else(||if cfg.russian{"Без даты".into()}else{"Undated".into()}));
    if cfg.month {if let Some(d)=p.meta.date{path.push(format!("{:02}",d.month()));}}
    path.push(safe_component(cfg.category(&p.category).label(cfg.russian)));
    if cfg.cities && matches!(p.category.as_str(),"cities"|"travel") {let city=if cfg.russian{&p.city_ru}else{&p.city_en};if !city.is_empty(){path.push(safe_component(city));}}
    if let Some(name)=p.path.file_name(){path.push(name);}path
}
fn no_link(path:&Path)->Result<()> {
    let m=fs::symlink_metadata(path)?;
    ensure!(!m.file_type().is_symlink(),"Symlink not allowed: {}",path.display());
    #[cfg(windows)] {use std::os::windows::fs::MetadataExt;ensure!(m.file_attributes()&0x400==0,"Reparse point not allowed: {}",path.display());}
    Ok(())
}
fn ensure_dir(root:&Path,relative:&Path)->Result<PathBuf> {
    let mut dir=root.to_path_buf();no_link(root)?;
    for c in relative.components(){let std::path::Component::Normal(n)=c else{bail!("Invalid relative path");};dir.push(n);
        match fs::create_dir(&dir){Ok(())=>{},Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>{},Err(e)=>return Err(e.into())}
        no_link(&dir)?;ensure!(dir.is_dir()&&dir.canonicalize()?.starts_with(root),"Unsafe output directory");
    }Ok(dir)
}
fn checked_file(path:&Path,root:&Path)->Result<()> {
    no_link(path)?;ensure!(path.is_file()&&path.canonicalize()?.starts_with(root),"Unsafe file path");Ok(())
}
fn vacant(dir:&Path,name:&std::ffi::OsStr)->Result<PathBuf> {
    let p=Path::new(name);let stem=p.file_stem().unwrap_or(name).to_string_lossy();let ext=p.extension().map(|e|format!(".{}",e.to_string_lossy())).unwrap_or_default();
    for n in 0..100_000 {let candidate=if n==0{dir.join(name)}else{dir.join(format!("{} ({n}){ext}",stem.chars().take(150).collect::<String>()))};
        match fs::symlink_metadata(&candidate){Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(candidate),Ok(_)=>{},Err(e)=>return Err(e.into())}}
    bail!("Too many name collisions")
}
fn verified_copy(src:&Path,dst:&Path,expected:&str)->Result<()> {
    let mut from=File::open(src)?;let mut tmp=tempfile::NamedTempFile::new_in(dst.parent().context("No destination parent")?)?;
    let mut buf=[0u8;128*1024];loop{let n=from.read(&mut buf)?;if n==0{break;}tmp.write_all(&buf[..n])?;}
    // Preserve timestamps where the filesystem allows it; never modify the original.
    let m=from.metadata()?;let mut times=fs::FileTimes::new();if let Ok(t)=m.modified(){times=times.set_modified(t);}if let Ok(t)=m.accessed(){times=times.set_accessed(t);}let _=tmp.as_file().set_times(times);
    tmp.as_file().sync_all()?;ensure!(hash_file(tmp.path())?==expected,"Source changed or copy verification failed");
    tmp.persist_noclobber(dst).map_err(|e|e.error)?;Ok(())
}
fn state(c:&Connection,id:i64,status:&str,msg:&str)->Result<()> {c.execute("UPDATE operations SET state=?1,message=?2 WHERE id=?3",params![status,msg,id])?;Ok(())}
fn text(p:&Path)->Result<&str>{p.to_str().context("Non-Unicode path")}

pub fn apply(c:&Connection,plan:&Plan,cfg:&Config,mode:Mode,cancel:&AtomicBool,mut progress:impl FnMut(usize,usize,String))->Result<Summary> {
    apply_with_progress(c,plan,cfg,mode,cancel,|p|progress(p.done as usize,p.total.unwrap_or(0) as usize,p.detail))
}

pub fn apply_with_progress(c:&Connection,plan:&Plan,cfg:&Config,mode:Mode,cancel:&AtomicBool,mut progress:impl FnMut(Progress))->Result<Summary> {
    cfg.validate()?;let (source,destination)=roots(&plan.source,&plan.destination)?;
    ensure!(source==plan.source&&destination==plan.destination,"Folder target changed since scan");
    c.execute("INSERT INTO batches(created,mode,status) VALUES(?1,?2,'running')",params![chrono::Local::now().to_rfc3339(),mode.name()])?;
    let batch=c.last_insert_rowid();let mut summary=Summary{batch,..Default::default()};let total=plan.photos.iter().filter(|p|p.selected&&p.error.is_empty()).count();
    let stage=if mode==Mode::Copy{Stage::Copying}else{Stage::Moving};
    progress(Progress::files(stage,0,Some(total),""));
    for (i,p) in plan.photos.iter().filter(|p|p.selected&&p.error.is_empty()).enumerate(){
        if cancel.load(Ordering::Relaxed){summary.cancelled=true;break;}
        progress(Progress::files(stage,i,Some(total),p.path.display().to_string()));
        let mut op=None;let mut published=false;
        let result=(||->Result<()> {
            checked_file(&p.path,&source)?;ensure!(!p.hash.is_empty()&&hash_file(&p.path)?==p.hash,"Source changed since scan");
            let relative=relative_path(p,cfg);let dir=ensure_dir(&destination,relative.parent().context("Missing parent")?)?;
            let dst=vacant(&dir,relative.file_name().context("Missing filename")?)?;
            c.execute("INSERT INTO operations(batch_id,src,dst,hash,mode,state) VALUES(?1,?2,?3,?4,?5,'pending')",params![batch,text(&p.path)?,text(&dst)?,p.hash,mode.name()])?;let id=c.last_insert_rowid();op=Some(id);
            verified_copy(&p.path,&dst,&p.hash)?;published=true;
            state(c,id,"copied","")?;
            if mode==Mode::Move {checked_file(&p.path,&source)?;ensure!(hash_file(&p.path)?==p.hash&&hash_file(&dst)?==p.hash,"Source or destination changed before move");fs::remove_file(&p.path)?;}
            state(c,id,"done","")?;Ok(())
        })();
        match result {Ok(())=>summary.done+=1,Err(e)=>{summary.failed+=1;let msg=format!("{e:#}");if let Some(id)=op {if published { // Keep durable state; never discard a verified copy after a move error.
                    c.execute("UPDATE operations SET message=?1 WHERE id=?2",params![msg,id])?;
                }else{state(c,id,"failed",&msg)?;}}
                else {c.execute("INSERT INTO operations(batch_id,src,dst,hash,mode,state,message) VALUES(?1,?2,'',?3,?4,'failed',?5)",params![batch,text(&p.path)?,p.hash,mode.name(),msg])?;}}}
        progress(Progress::files(stage,i+1,Some(total),p.path.display().to_string()));
    }
    c.execute("UPDATE batches SET status=?1 WHERE id=?2",params![if summary.cancelled{"cancelled"}else if summary.failed>0{"partial"}else{"done"},batch])?;Ok(summary)
}

// Reject reparse points in existing ancestors before undo; restore missing directories one at a time.
fn check_ancestors(path:&Path,create:bool)->Result<()> {
    let mut ancestors:Vec<_>=path.ancestors().filter(|p|!p.as_os_str().is_empty()).collect();ancestors.reverse();
    for p in ancestors {if !p.exists()&&create{fs::create_dir(p)?;}no_link(p)?;ensure!(p.is_dir(),"Not a directory: {}",p.display());}Ok(())
}
fn verify(path:&Path,hash:&str)->Result<()> {no_link(path)?;ensure!(path.is_file()&&hash_file(path)?==hash,"File changed: {}",path.display());Ok(())}
fn exists(path:&Path)->Result<bool>{match fs::symlink_metadata(path){Ok(_)=>Ok(true),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(false),Err(e)=>Err(e.into())}}

pub fn undo_last(c:&Connection,cancel:&AtomicBool,mut progress:impl FnMut(usize,usize,String))->Result<Summary> {
    undo_last_with_progress(c,cancel,|p|progress(p.done as usize,p.total.unwrap_or(0) as usize,p.detail))
}

pub fn undo_last_with_progress(c:&Connection,cancel:&AtomicBool,mut progress:impl FnMut(Progress))->Result<Summary> {
    let batch:Option<i64>=c.query_row("SELECT max(batch_id) FROM operations WHERE state IN ('done','copied','pending')",[],|r|r.get(0))?;
    let Some(batch)=batch else{bail!("No reversible batch");};
    let mut stmt=c.prepare("SELECT id,src,dst,hash,mode,state FROM operations WHERE batch_id=?1 AND state IN ('done','copied','pending') ORDER BY id DESC")?;
    let items=stmt.query_map([batch],|r|Ok((r.get::<_,i64>(0)?,PathBuf::from(r.get::<_,String>(1)?),PathBuf::from(r.get::<_,String>(2)?),r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;drop(stmt);
    let mut summary=Summary{batch,..Default::default()};let total=items.len();
    progress(Progress::files(Stage::Undoing,0,Some(total),""));
    for (i,(id,src,dst,hash,mode,old_state)) in items.into_iter().enumerate(){
        if cancel.load(Ordering::Relaxed){summary.cancelled=true;break;}
        progress(Progress::files(Stage::Undoing,i,Some(total),src.display().to_string()));
        let result=(||->Result<()> {
            ensure!(old_state!="pending","Interrupted publication; inspect both paths manually. No file removed.");
            check_ancestors(dst.parent().context("No destination parent")?,false)?;
            let src_exists=exists(&src)?;let dst_exists=exists(&dst)?;
            if !dst_exists { // Idempotent after crash between removal and journal update.
                ensure!(src_exists,"Both files missing");check_ancestors(src.parent().context("No source parent")?,false)?;verify(&src,&hash)?;return Ok(());
            }
            verify(&dst,&hash)?;
            if !src_exists {ensure!(mode=="move","Original missing; copied file retained");check_ancestors(src.parent().context("No source parent")?,true)?;verified_copy(&dst,&src,&hash)?;}
            else {check_ancestors(src.parent().context("No source parent")?,false)?;}
            verify(&src,&hash)?;verify(&dst,&hash)?;fs::remove_file(&dst)?;Ok(())
        })();
        match result{Ok(())=>{state(c,id,"undone","")?;summary.done+=1;},Err(e)=>{c.execute("UPDATE operations SET message=?1 WHERE id=?2",params![format!("Undo: {e:#}"),id])?;summary.failed+=1;}}
        progress(Progress::files(Stage::Undoing,i+1,Some(total),src.display().to_string()));
    }
    c.execute("UPDATE batches SET status=?1 WHERE id=?2",params![if summary.failed>0||summary.cancelled{"undo_partial"}else{"undone"},batch])?;Ok(summary)
}
