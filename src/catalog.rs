use anyhow::Result;
use rusqlite::{params,Connection};
use serde::{Serialize,Deserialize};
use std::path::{Path,PathBuf};
use crate::media::Metadata;

#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct Photo {
    pub path:PathBuf,pub hash:String,pub bytes:u64,pub meta:Metadata,pub category:String,
    pub score:f32,pub margin:f32,pub city_ru:String,pub city_en:String,
    pub duplicate:String,pub duplicate_of:Option<PathBuf>,pub error:String,pub selected:bool,
    #[serde(default)] pub auto_category:String,
    #[serde(default)] pub best_category:String,
    #[serde(default)] pub needs_review:bool,
    #[serde(default)] pub category_origin:String,
    #[serde(default)] pub faces:Vec<crate::faces::Face>,
    #[serde(default)] pub face_error:String,
    #[serde(default)] pub ai_error:String,
}
#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct Plan {pub source:PathBuf,pub destination:PathBuf,pub photos:Vec<Photo>}
#[derive(Debug,Default,Clone,Copy)]
pub struct ScanStats{pub directories:usize,pub unsupported:usize,pub skipped:usize}

pub fn open(path:&Path)->Result<Connection> {
    let c=Connection::open(path)?;
    c.busy_timeout(std::time::Duration::from_secs(5))?;
    c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;
        CREATE TABLE IF NOT EXISTS plan(id INTEGER PRIMARY KEY CHECK(id=1),source TEXT NOT NULL,destination TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS photos(id INTEGER PRIMARY KEY,payload TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS batches(id INTEGER PRIMARY KEY AUTOINCREMENT,created TEXT NOT NULL,mode TEXT NOT NULL,status TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS operations(id INTEGER PRIMARY KEY AUTOINCREMENT,batch_id INTEGER NOT NULL REFERENCES batches(id),src TEXT NOT NULL,dst TEXT NOT NULL,hash TEXT NOT NULL,mode TEXT NOT NULL,state TEXT NOT NULL,message TEXT NOT NULL DEFAULT '');
        CREATE INDEX IF NOT EXISTS op_batch ON operations(batch_id,id);
        CREATE INDEX IF NOT EXISTS op_source_hash ON operations(src,hash);
        CREATE INDEX IF NOT EXISTS op_destination_hash ON operations(dst,hash);
        CREATE TABLE IF NOT EXISTS photo_library(path TEXT PRIMARY KEY,payload TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS people(id INTEGER PRIMARY KEY AUTOINCREMENT,name TEXT NOT NULL,name_key TEXT UNIQUE NOT NULL,group_id TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS face_refs(photo_hash TEXT NOT NULL,face_index INTEGER NOT NULL,person_id INTEGER NOT NULL REFERENCES people(id),embedding TEXT NOT NULL,PRIMARY KEY(photo_hash,face_index));
        CREATE TABLE IF NOT EXISTS photo_people(photo_hash TEXT NOT NULL,person_id INTEGER NOT NULL REFERENCES people(id),PRIMARY KEY(photo_hash,person_id));
        CREATE TABLE IF NOT EXISTS photo_labels(photo_hash TEXT PRIMARY KEY,category TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS scan_stats(id INTEGER PRIMARY KEY CHECK(id=1),directories INTEGER NOT NULL,unsupported INTEGER NOT NULL,skipped INTEGER NOT NULL);")?;Ok(c)
}
pub fn save_plan(c:&mut Connection,p:&Plan)->Result<()> {
    let tx=c.transaction()?;write_plan(&tx,p)?;tx.commit()?;Ok(())
}
fn write_plan(tx:&Connection,p:&Plan)->Result<()> {
    tx.execute("DELETE FROM photos",[])?;tx.execute("DELETE FROM plan",[])?;
    tx.execute("INSERT INTO plan VALUES(1,?1,?2)",params![p.source.to_str().ok_or_else(||anyhow::anyhow!("Invalid source path"))?,p.destination.to_str().ok_or_else(||anyhow::anyhow!("Invalid destination path"))?])?;
    {let mut s=tx.prepare("INSERT INTO photos(id,payload) VALUES(?1,?2)")?;for (i,p) in p.photos.iter().enumerate(){s.execute(params![i as i64,serde_json::to_string(p)?])?;}}
    Ok(())
}
pub fn load_plan(c:&Connection)->Result<Option<Plan>> {
    let mut s=c.prepare("SELECT source,destination FROM plan WHERE id=1")?;let mut rows=s.query([])?;
    let Some(r)=rows.next()? else{return Ok(None);};let source:String=r.get(0)?;let destination:String=r.get(1)?;
    let mut s=c.prepare("SELECT payload FROM photos ORDER BY id")?;let mut rows=s.query([])?;let mut photos=Vec::new();while let Some(r)=rows.next()?{let payload:String=r.get(0)?;let mut p:Photo=serde_json::from_str(&payload)?;
        if p.auto_category.is_empty(){p.auto_category=p.category.clone();}
        if p.best_category.is_empty(){p.best_category=p.auto_category.clone();}
        photos.push(p);}
    Ok(Some(Plan{source:source.into(),destination:destination.into(),photos}))
}
pub fn update_photo(c:&Connection,i:usize,p:&Photo)->Result<()> {c.execute("UPDATE photos SET payload=?1 WHERE id=?2",params![serde_json::to_string(p)?,i as i64])?;Ok(())}
pub fn history(c:&Connection)->Result<String> {
    let mut s=c.prepare("SELECT b.id,b.created,b.mode,b.status,count(o.id),sum(CASE WHEN o.state='done' THEN 1 ELSE 0 END),sum(CASE WHEN o.state='undone' THEN 1 ELSE 0 END) FROM batches b LEFT JOIN operations o ON o.batch_id=b.id GROUP BY b.id ORDER BY b.id DESC LIMIT 30")?;
    let mut rows=s.query([])?;let mut text=String::new();while let Some(r)=rows.next()?{use std::fmt::Write;writeln!(text,"#{}  {}  {}  {} | files: {} / done: {} / undone: {}",r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,i64>(4)?,r.get::<_,i64>(5)?,r.get::<_,i64>(6)?)?;}
    let mut s=c.prepare("SELECT id,state,src,dst,message FROM operations ORDER BY id DESC LIMIT 100")?;let mut rows=s.query([])?;while let Some(r)=rows.next()?{use std::fmt::Write;writeln!(text,"\n#{} [{}] {}\n → {}\n{}",r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?)?;}
    Ok(text)
}
pub fn clear_plan(c:&mut Connection)->Result<()> {let tx=c.transaction()?;tx.execute("DELETE FROM photos",[])?;tx.execute("DELETE FROM plan",[])?;tx.execute("DELETE FROM scan_stats",[])?;tx.commit()?;Ok(())}

pub fn save_scan_stats(c:&Connection,stats:ScanStats)->Result<()>{
    c.execute("INSERT INTO scan_stats(id,directories,unsupported,skipped) VALUES(1,?1,?2,?3) ON CONFLICT(id) DO UPDATE SET directories=excluded.directories,unsupported=excluded.unsupported,skipped=excluded.skipped",
        params![stats.directories as i64,stats.unsupported as i64,stats.skipped as i64])?;Ok(())
}
pub fn load_scan_stats(c:&Connection)->Result<Option<ScanStats>>{
    use rusqlite::OptionalExtension;
    Ok(c.query_row("SELECT directories,unsupported,skipped FROM scan_stats WHERE id=1",[],|r|Ok(ScanStats{directories:r.get::<_,i64>(0)? as usize,unsupported:r.get::<_,i64>(1)? as usize,skipped:r.get::<_,i64>(2)? as usize})).optional()?)
}

/// The library is independent of the disposable sort plan. A rescan updates the
/// same indexed path; photos from other directories and earlier moves remain.
fn write_library(c:&Connection,p:&Plan,replace:bool)->Result<()>{
    let sql=if replace{
        "INSERT INTO photo_library(path,payload) VALUES(?1,?2) ON CONFLICT(path) DO UPDATE SET payload=excluded.payload"
    }else{"INSERT OR IGNORE INTO photo_library(path,payload) VALUES(?1,?2)"};
    let mut stmt=c.prepare(sql)?;
    for photo in &p.photos{
        let mut snapshot=photo.clone();
        // The map does not need face crops/embeddings. Confirmed people and
        // manual labels continue to live in their existing hash-keyed tables.
        snapshot.faces=Vec::new();snapshot.selected=false;
        stmt.execute(params![photo.path.to_str().ok_or_else(||anyhow::anyhow!("Invalid photo path"))?,serde_json::to_string(&snapshot)?])?;
    }
    Ok(())
}

/// A complete scan and its permanent index commit together or not at all.
pub fn save_scan(c:&mut Connection,p:&Plan,stats:ScanStats)->Result<()>{
    let tx=c.transaction()?;
    write_plan(&tx,p)?;write_library(&tx,p,true)?;save_scan_stats(&tx,stats)?;
    tx.commit()?;Ok(())
}

/// Migrate the current pre-Patch-006 plan without overwriting indexed entries.
pub fn seed_library(c:&mut Connection,p:&Plan)->Result<()>{
    let exists:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM photo_library)",[],|r|r.get(0))?;
    if !exists{
        let tx=c.transaction()?;write_library(&tx,p,false)?;tx.commit()?;
    }
    Ok(())
}
pub fn load_library(c:&Connection)->Result<Vec<Photo>>{
    load_library_with_progress(c,&std::sync::atomic::AtomicBool::new(false),|_|{})
}
pub fn load_library_with_progress(c:&Connection,cancel:&std::sync::atomic::AtomicBool,mut progress:impl FnMut(crate::progress::Progress))->Result<Vec<Photo>>{
    use std::sync::atomic::Ordering;
    use crate::progress::{Progress,Stage};
    let total:usize=c.query_row("SELECT count(*) FROM photo_library",[],|r|r.get(0))?;
    progress(Progress::files(Stage::LoadingLibrary,0,Some(total),"catalog.sqlite3"));
    let mut stmt=c.prepare("SELECT payload FROM photo_library ORDER BY path")?;
    let mut rows=stmt.query([])?;let mut photos=Vec::new();
    while let Some(row)=rows.next()?{
        anyhow::ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");
        let mut p:Photo=serde_json::from_str(&row.get::<_,String>(0)?)?;
        if p.auto_category.is_empty(){p.auto_category=p.category.clone();}
        if p.best_category.is_empty(){p.best_category=p.auto_category.clone();}
        photos.push(p);
        if photos.len()%128==0{progress(Progress::files(Stage::LoadingLibrary,photos.len(),Some(total),"catalog.sqlite3"));}
    }
    anyhow::ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");
    progress(Progress::files(Stage::LoadingLibrary,photos.len(),Some(total),"catalog.sqlite3"));
    Ok(photos)
}

/// Read-only resolution: try the indexed path, then verified published copies
/// and moves, following the journal in either direction (including undone
/// moves). Never display an unrelated file that now occupies an old path.
pub fn resolve_library_file(c:&Connection,p:&Photo)->Result<PathBuf>{
    use std::collections::{HashSet,VecDeque};
    let mut pending=VecDeque::from([p.path.clone()]);let mut seen=HashSet::new();
    anyhow::ensure!(!p.hash.is_empty(),"No verified image hash");
    let mut next=c.prepare("SELECT dst FROM operations WHERE src=?1 AND hash=?2 AND state IN ('done','copied','undone') ORDER BY id DESC")?;
    let mut prev=c.prepare("SELECT src FROM operations WHERE dst=?1 AND hash=?2 AND state IN ('done','copied','undone') ORDER BY id DESC")?;
    while let Some(path)=pending.pop_front(){
        if !seen.insert(path.clone()){continue;}
        if path.is_file()&&crate::media::hash_file(&path).is_ok_and(|h|h==p.hash){return Ok(path);}
        let Some(path)=path.to_str()else{continue;};
        for stmt in [&mut next,&mut prev]{
            let rows=stmt.query_map(params![path,p.hash],|r|r.get::<_,String>(0))?;
            for row in rows{pending.push_back(PathBuf::from(row?));}
        }
    }
    anyhow::bail!("Indexed file unavailable or changed")
}
