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
}
#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct Plan {pub source:PathBuf,pub destination:PathBuf,pub photos:Vec<Photo>}

pub fn open(path:&Path)->Result<Connection> {
    let c=Connection::open(path)?;
    c.busy_timeout(std::time::Duration::from_secs(5))?;
    c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;
        CREATE TABLE IF NOT EXISTS plan(id INTEGER PRIMARY KEY CHECK(id=1),source TEXT NOT NULL,destination TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS photos(id INTEGER PRIMARY KEY,payload TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS batches(id INTEGER PRIMARY KEY AUTOINCREMENT,created TEXT NOT NULL,mode TEXT NOT NULL,status TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS operations(id INTEGER PRIMARY KEY AUTOINCREMENT,batch_id INTEGER NOT NULL REFERENCES batches(id),src TEXT NOT NULL,dst TEXT NOT NULL,hash TEXT NOT NULL,mode TEXT NOT NULL,state TEXT NOT NULL,message TEXT NOT NULL DEFAULT '');
        CREATE INDEX IF NOT EXISTS op_batch ON operations(batch_id,id);")?;Ok(c)
}
pub fn save_plan(c:&mut Connection,p:&Plan)->Result<()> {
    let tx=c.transaction()?;tx.execute("DELETE FROM photos",[])?;tx.execute("DELETE FROM plan",[])?;
    tx.execute("INSERT INTO plan VALUES(1,?1,?2)",params![p.source.to_str().ok_or_else(||anyhow::anyhow!("Invalid source path"))?,p.destination.to_str().ok_or_else(||anyhow::anyhow!("Invalid destination path"))?])?;
    {let mut s=tx.prepare("INSERT INTO photos(id,payload) VALUES(?1,?2)")?;for (i,p) in p.photos.iter().enumerate(){s.execute(params![i as i64,serde_json::to_string(p)?])?;}}
    tx.commit()?;Ok(())
}
pub fn load_plan(c:&Connection)->Result<Option<Plan>> {
    let mut s=c.prepare("SELECT source,destination FROM plan WHERE id=1")?;let mut rows=s.query([])?;
    let Some(r)=rows.next()? else{return Ok(None);};let source:String=r.get(0)?;let destination:String=r.get(1)?;
    let mut s=c.prepare("SELECT payload FROM photos ORDER BY id")?;let mut rows=s.query([])?;let mut photos=Vec::new();while let Some(r)=rows.next()?{let payload:String=r.get(0)?;photos.push(serde_json::from_str(&payload)?);}
    Ok(Some(Plan{source:source.into(),destination:destination.into(),photos}))
}
pub fn update_photo(c:&Connection,i:usize,p:&Photo)->Result<()> {c.execute("UPDATE photos SET payload=?1 WHERE id=?2",params![serde_json::to_string(p)?,i as i64])?;Ok(())}
pub fn history(c:&Connection)->Result<String> {
    let mut s=c.prepare("SELECT b.id,b.created,b.mode,b.status,count(o.id),sum(CASE WHEN o.state='done' THEN 1 ELSE 0 END),sum(CASE WHEN o.state='undone' THEN 1 ELSE 0 END) FROM batches b LEFT JOIN operations o ON o.batch_id=b.id GROUP BY b.id ORDER BY b.id DESC LIMIT 30")?;
    let mut rows=s.query([])?;let mut text=String::new();while let Some(r)=rows.next()?{use std::fmt::Write;writeln!(text,"#{}  {}  {}  {} | files: {} / done: {} / undone: {}",r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,i64>(4)?,r.get::<_,i64>(5)?,r.get::<_,i64>(6)?)?;}
    let mut s=c.prepare("SELECT id,state,src,dst,message FROM operations ORDER BY id DESC LIMIT 100")?;let mut rows=s.query([])?;while let Some(r)=rows.next()?{use std::fmt::Write;writeln!(text,"\n#{} [{}] {}\n → {}\n{}",r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?)?;}
    Ok(text)
}
pub fn clear_plan(c:&mut Connection)->Result<()> {let tx=c.transaction()?;tx.execute("DELETE FROM photos",[])?;tx.execute("DELETE FROM plan",[])?;tx.commit()?;Ok(())}
