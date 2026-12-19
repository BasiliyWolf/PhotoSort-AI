//! Portable, archive-owned photo databases. All image paths in SQLite are relative.
//! Indexing reads images; it never copies, deletes, renames or modifies them.
use crate::{catalog::{self,Photo}, config::{Config,safe_component}, media, people::Gallery, progress::{Progress,Stage}, scan};
use anyhow::{Context,Result,ensure};
use rusqlite::{Connection,OpenFlags,params};
use serde::{Serialize,Deserialize};
use std::{collections::{HashMap,HashSet},fs,path::{Path,PathBuf,Component},sync::atomic::{AtomicBool,Ordering},time::UNIX_EPOCH};
use walkdir::WalkDir;

pub const FILE:&str="PhotoSort-Library.sqlite3";
const APP_ID:i32=0x50534c42; // PSLB
#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Record {
    pub photo:Photo,
    pub category_ru:String,pub category_en:String,
    pub people_ru:String,pub people_en:String,
}
#[derive(Clone,Debug)]
pub struct Entry {pub root:PathBuf,pub rel:PathBuf,pub record:Record}
impl Entry {
    pub fn path(&self)->PathBuf{self.root.join(&self.rel)}
    pub fn label(&self,ru:bool)->&str{if ru{&self.record.category_ru}else{&self.record.category_en}}
    pub fn names(&self,ru:bool)->&str{if ru{&self.record.people_ru}else{&self.record.people_en}}
}
#[derive(Default,Debug)]
pub struct IndexStats{pub indexed:usize,pub reused:usize,pub skipped:usize,pub removed:usize}
fn safe_rel(p:&Path)->bool{!p.as_os_str().is_empty()&&p.components().all(|c|matches!(c,Component::Normal(_)))}
fn no_link(path:&Path)->Result<()>{
    let m=fs::symlink_metadata(path)?;
    ensure!(!m.file_type().is_symlink(),"Link not allowed: {}",path.display());
    #[cfg(windows)]{use std::os::windows::fs::MetadataExt;ensure!(m.file_attributes()&0x400==0,"Reparse point not allowed: {}",path.display());}
    Ok(())
}
fn db_path(root:&Path)->Result<PathBuf>{
    ensure!(root.is_dir(),"Library folder unavailable: {}",root.display());
    let path=root.join(FILE);
    match fs::symlink_metadata(&path){
        Ok(_)=>{no_link(&path)?;ensure!(path.is_file(),"Not a library database file");},
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>{},Err(e)=>return Err(e.into()),
    }
    Ok(path)
}
fn verify_db(c:&Connection)->Result<()>{
    let id:i32=c.pragma_query_value(None,"application_id",|r|r.get(0))?;
    let version:i32=c.pragma_query_value(None,"user_version",|r|r.get(0))?;
    ensure!(id==APP_ID&&version==1,"Not a supported PhotoSort library database");
    Ok(())
}
pub fn open_read(root:&Path)->Result<Option<Connection>>{
    let path=db_path(root)?;
    if !path.try_exists()?{return Ok(None);}
    let c=Connection::open_with_flags(path,OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    c.busy_timeout(std::time::Duration::from_secs(5))?;verify_db(&c)?;Ok(Some(c))
}
fn open_write(root:&Path)->Result<Connection>{
    let path=db_path(root)?;
    if !path.try_exists()?{
        // Publish a fully initialized database atomically, without clobbering
        // an existing file or leaving half-initialized SQLite after a crash.
        let tmp=tempfile::NamedTempFile::new_in(root)?;
        {
            let mut c=Connection::open(tmp.path())?;
            let tx=c.transaction()?;
            tx.execute_batch("CREATE TABLE archive_entries(rel TEXT PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL, thumbnail BLOB NOT NULL);")?;
            tx.pragma_update(None,"application_id",APP_ID)?;tx.pragma_update(None,"user_version",1)?;tx.commit()?;
        }
        tmp.as_file().sync_all()?;tmp.persist_noclobber(&path).map_err(|e|e.error)?;
    }
    let c=Connection::open_with_flags(&path,OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    c.busy_timeout(std::time::Duration::from_secs(5))?;verify_db(&c)?;
    // DELETE journaling keeps a closed portable archive self-contained.
    c.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL;")?;
    Ok(c)
}
fn stamp(path:&Path)->Result<String>{
    no_link(path)?;let m=fs::metadata(path)?;ensure!(m.is_file(),"Not a file");
    let t=m.modified()?.duration_since(UNIX_EPOCH).map_err(|_|anyhow::anyhow!("Unsupported file timestamp"))?;
    Ok(format!("{}:{}:{}",m.len(),t.as_secs(),t.subsec_nanos()))
}
fn stop(cancel:&AtomicBool)->Result<()>{ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");Ok(())}
fn load_rows(c:&Connection,root:&Path,cancel:&AtomicBool,mut progress:impl FnMut(Progress))->Result<Vec<Entry>>{
    let total:usize=c.query_row("SELECT count(*) FROM archive_entries",[],|r|r.get(0))?;
    let mut stmt=c.prepare("SELECT rel,payload FROM archive_entries ORDER BY rel")?;let mut rows=stmt.query([])?;
    let mut entries=Vec::new();
    progress(Progress::files(Stage::LoadingLibrary,0,Some(total),root.display().to_string()));
    while let Some(row)=rows.next()?{
        stop(cancel)?;let rel=PathBuf::from(row.get::<_,String>(0)?);
        ensure!(safe_rel(&rel),"Unsafe relative library path");
        let mut record:Record=serde_json::from_str(&row.get::<_,String>(1)?)?;
        // The database path is authoritative, not paths in a serialized object.
        record.photo.path=rel.clone();record.photo.faces.clear();record.photo.duplicate_of=None;
        entries.push(Entry{root:root.to_path_buf(),rel,record});
        if entries.len()%128==0{progress(Progress::files(Stage::LoadingLibrary,entries.len(),Some(total),root.display().to_string()));}
    }
    stop(cancel)?;progress(Progress::files(Stage::LoadingLibrary,entries.len(),Some(total),root.display().to_string()));Ok(entries)
}
pub fn load(root:&Path,cancel:&AtomicBool,progress:impl FnMut(Progress))->Result<Option<Vec<Entry>>>{
    let root=root.canonicalize()?;let Some(c)=open_read(&root)? else{return Ok(None)};
    Ok(Some(load_rows(&c,&root,cancel,progress)?))
}
pub fn thumbnail(c:&Connection,rel:&Path)->Result<Vec<u8>>{
    ensure!(safe_rel(rel),"Unsafe relative library path");
    Ok(c.query_row("SELECT thumbnail FROM archive_entries WHERE rel=?1",[rel.to_str().context("Non-Unicode path")?],|r|r.get(0))?)
}
/// Check every path component (no symlinks/reparse points), and verify identity
/// before showing a full-resolution preview. Browsing thumbnails is DB-only.
pub fn verified_path(e:&Entry)->Result<PathBuf>{
    ensure!(safe_rel(&e.rel),"Unsafe relative library path");
    let root=e.root.canonicalize()?;let mut p=root.clone();
    for part in e.rel.components(){p.push(part.as_os_str());no_link(&p)?;}
    ensure!(p.is_file()&&p.canonicalize()?.starts_with(&root),"Unsafe photo path");
    ensure!(!e.record.photo.hash.is_empty()&&media::hash_file(&p)?==e.record.photo.hash,"File changed or unavailable");
    Ok(p)
}
fn make_photo(path:&Path,hash:String,cfg:&Config)->Photo{
    Photo{path:path.to_owned(),hash,bytes:fs::metadata(path).map(|m|m.len()).unwrap_or(0),meta:media::metadata(path,cfg.use_mtime),category:"unknown".into(),score:0.0,margin:0.0,city_ru:String::new(),city_en:String::new(),duplicate:String::new(),duplicate_of:None,error:String::new(),selected:false,auto_category:"unknown".into(),best_category:"unknown".into(),needs_review:false,category_origin:"unknown".into(),faces:Vec::new(),face_error:String::new(),ai_error:String::new()}
}
fn make_record(mut p:Photo,rel:&Path,known:Option<&Photo>,gallery:&Gallery,cfg:&Config,cities:&[media::City],old:Option<&Record>)->Record{
    if let Some(old)=old.filter(|o|known.is_none()&&o.photo.hash==p.hash){
        p.category=old.photo.category.clone();p.auto_category=old.photo.auto_category.clone();p.best_category=old.photo.best_category.clone();
        p.category_origin=old.photo.category_origin.clone();p.city_ru=old.photo.city_ru.clone();p.city_en=old.photo.city_en.clone();p.score=old.photo.score;p.margin=old.photo.margin;
    }
    if let Some(k)=known{
        p.auto_category=k.auto_category.clone();p.best_category=k.best_category.clone();p.category=k.category.clone();p.score=k.score;p.margin=k.margin;p.needs_review=k.needs_review;
    }
    if let Some(k)=known.filter(|k|!k.city_ru.is_empty()){p.city_ru=k.city_ru.clone();p.city_en=k.city_en.clone();}
    if let Some(city)=p.meta.gps.and_then(|g|media::nearest_city(g,cities)){p.city_ru=city.ru.clone();p.city_en=city.en.clone();}
    if known.is_some()||old.is_none(){gallery.categorize(&mut p,cfg);}
    if let Some(id)=gallery.manual_category(&p.hash).filter(|id|cfg.categories.iter().any(|c|c.id==*id)){p.category=id.into();p.category_origin="manual".into();}
    if p.category=="unknown"{
        if let Some(c)=cfg.categories.iter().filter(|c|c.id!="unknown").find(|c|rel.parent().into_iter().flat_map(|p|p.components()).any(|x|x.as_os_str().to_string_lossy().to_lowercase()==safe_component(&c.ru).to_lowercase()||x.as_os_str().to_string_lossy().to_lowercase()==safe_component(&c.en).to_lowercase())){
            p.category=c.id.clone();p.category_origin="folder".into();
        }
    }
    let (category_ru,category_en)=if let Some(c)=cfg.categories.iter().find(|c|c.id==p.category){(c.ru.clone(),c.en.clone())}else if let Some(o)=old{(o.category_ru.clone(),o.category_en.clone())}else{(p.category.clone(),p.category.clone())};
    let mut people_ru=gallery.names(&p.hash,true);let mut people_en=gallery.names(&p.hash,false);
    // A portable database can be opened without the original app's identity DB.
    if people_ru.is_empty()&&known.is_none(){if let Some(o)=old{people_ru=o.people_ru.clone();people_en=o.people_en.clone();}}
    p.path=rel.to_path_buf();p.faces.clear();p.duplicate_of=None;p.selected=false;
    Record{photo:p,category_ru,category_en,people_ru,people_en}
}
/// Explicit incremental refresh. Unchanged length/mtime entries keep their
/// cached thumbnails and metadata; new/changed files are hashed/decode-read.
/// A failed/cancelled refresh rolls back the index update, not any photo.
pub fn refresh(root:&Path,local:&Connection,cfg:&Config,cities:&[media::City],cancel:&AtomicBool,mut progress:impl FnMut(Progress))->Result<IndexStats>{
    let root=root.canonicalize()?;let mut db=open_write(&root)?;
    let known=catalog::load_library(local)?;
    let known:HashMap<_,_>=known.iter().filter(|p|!p.hash.is_empty()).map(|p|(p.hash.as_str(),p)).collect();
    let gallery=Gallery::load(local)?;
    let mut stats=IndexStats::default();let mut files=Vec::new();let mut seen=HashSet::new();
    progress(Progress::files(Stage::Discovering,0,None,root.display().to_string()));
    let mut walker=WalkDir::new(&root).follow_links(false).sort_by_file_name().into_iter();
    let mut last=std::time::Instant::now();
    while let Some(item)=walker.next(){
        stop(cancel)?;
        match item{
            Ok(e) if e.depth()>0&&scan::link_or_reparse(&e)=>{if e.file_type().is_dir(){walker.skip_current_dir();}stats.skipped+=1;},
            Ok(e) if e.file_type().is_file()&&scan::supported(e.path())=>{
                if e.path().to_str().is_some()&&e.path().canonicalize().is_ok_and(|p|p.starts_with(&root)){files.push(e.into_path());}
                else{stats.skipped+=1;}
            },
            Err(_)=>stats.skipped+=1,_=>{},
        }
        if last.elapsed()>=std::time::Duration::from_millis(200){
            progress(Progress::files(Stage::Discovering,files.len(),None,root.display().to_string()));last=std::time::Instant::now();
        }
    }
    let total=files.len();let tx=db.transaction()?;
    let old:HashMap<String,(String,Record)>={
        let mut stmt=tx.prepare("SELECT rel,stamp,payload FROM archive_entries")?;
        let mut rows=stmt.query([])?;let mut map=HashMap::new();
        while let Some(row)=rows.next()?{stop(cancel)?;map.insert(row.get(0)?,(row.get(1)?,serde_json::from_str(&row.get::<_,String>(2)?)?));}map
    };
    // Reuse existing thumbnail when metadata fingerprint is unchanged; never
    // read image contents just to open a library or switch its map view.
    for (i,path) in files.into_iter().enumerate(){
        stop(cancel)?;
        let rel=path.strip_prefix(&root)?;let key=rel.to_str().context("Non-Unicode path")?;
        seen.insert(key.to_owned());
        progress(Progress::files(Stage::IndexingLibrary,i,Some(total),key));
        let prepared=(||->Result<(String,Record,Option<Vec<u8>>)>{
            let fingerprint=stamp(&path)?;
            if let Some((_,record))=old.get(key).filter(|(s,_)|*s==fingerprint){
                let next=make_record(record.photo.clone(),rel,known.get(record.photo.hash.as_str()).copied(),&gallery,cfg,cities,Some(record));
                return Ok((fingerprint,next,None));
            }
            let hash=media::hash_file(&path)?;let p=make_photo(&path,hash,cfg);
            let previous=old.get(key).map(|(_,r)|r).filter(|r|r.photo.hash==p.hash);
            let known_photo=known.get(p.hash.as_str()).copied();
            let rec=make_record(p,rel,known_photo,&gallery,cfg,cities,previous);
            let mut thumb=Vec::new();
            if let Ok(im)=media::decode(&path,rec.photo.meta.orientation){
                let rgb=im.thumbnail(256,256).to_rgb8();
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut thumb,78).encode_image(&rgb)?;
            }
            ensure!(stamp(&path)?==fingerprint,"File changed during indexing");
            Ok((fingerprint,rec,Some(thumb)))
        })();
        match prepared{
            Ok((fingerprint,rec,Some(thumb)))=>{
                tx.execute("INSERT INTO archive_entries(rel,stamp,payload,thumbnail) VALUES(?1,?2,?3,?4) ON CONFLICT(rel) DO UPDATE SET stamp=excluded.stamp,payload=excluded.payload,thumbnail=excluded.thumbnail",params![key,fingerprint,serde_json::to_string(&rec)?,thumb])?;
                stats.indexed+=1;
            },
            Ok((_,rec,None))=>{
                tx.execute("UPDATE archive_entries SET payload=?1 WHERE rel=?2",params![serde_json::to_string(&rec)?,key])?;
                stats.reused+=1;
            },
            Err(_)=>stats.skipped+=1,
        }
        progress(Progress::files(Stage::IndexingLibrary,i+1,Some(total),key));
    }
    stop(cancel)?;
    // Do not prune on incomplete traversal (e.g. unavailable network folders).
    if stats.skipped==0 {
        for key in old.keys().filter(|key|!seen.contains(*key)){
            tx.execute("DELETE FROM archive_entries WHERE rel=?1",[key])?;stats.removed+=1;
        }
    }
    tx.commit()?;Ok(stats)
}
/// Return only roots touched by a batch, for post-undo refresh.
pub fn affected_roots(c:&Connection,batch:i64,roots:&[String])->Result<Vec<PathBuf>>{
    let mut stmt=c.prepare("SELECT src,dst FROM operations WHERE batch_id=?1")?;
    let paths=stmt.query_map([batch],|r|Ok((PathBuf::from(r.get::<_,String>(0)?),PathBuf::from(r.get::<_,String>(1)?))))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(roots.iter().filter_map(|r|Path::new(r).canonicalize().ok()).filter(|r|paths.iter().any(|(a,b)|a.starts_with(r)||b.starts_with(r))).collect())
}
