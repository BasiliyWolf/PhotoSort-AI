use crate::{ai::Classifier,catalog::{self,Photo,Plan,ScanStats},config::Config,media,faces::FaceEngine,people::Gallery,progress::{Progress,Stage}};
use anyhow::{ensure,Context,Result};
use std::{collections::{HashMap,HashSet},fs,path::{Path,PathBuf},sync::atomic::{AtomicBool,Ordering}};
use walkdir::WalkDir;

pub fn roots(src:&Path,dst:&Path)->Result<(PathBuf,PathBuf)> {
    ensure!(src.is_dir(),"Source folder does not exist");ensure!(dst.is_dir(),"Destination folder must exist");
    let a=src.canonicalize()?;let b=dst.canonicalize()?;
    ensure!(!a.starts_with(&b)&&!b.starts_with(&a),"Source and destination must be separate, non-nested folders");
    ensure!(a.to_str().is_some()&&b.to_str().is_some(),"Non-Unicode path");Ok((a,b))
}
fn supported(p:&Path)->bool {p.extension().and_then(|s|s.to_str()).is_some_and(|s|matches!(s.to_ascii_lowercase().as_str(),"jpg"|"jpeg"|"png"|"webp"|"bmp"|"gif"|"tif"|"tiff"|"ico"))}

#[derive(Default)]
pub struct SimilarIndex { buckets:HashMap<(u8,u16),Vec<(usize,u64)>> }
impl SimilarIndex {
    fn keys(h:u64)->impl Iterator<Item=(u8,u16)> { (0u8..6).map(move |i|{let bits=if i==5{9}else{11};(i,((h>>(i*11))&((1u64<<bits)-1)) as u16)}) }
    pub fn find(&self,h:u64)->Option<usize> {
        let mut seen=HashSet::new();let mut best:Option<(u32,usize)>=None;
        for k in Self::keys(h){if let Some(bucket)=self.buckets.get(&k){for &(i,other) in bucket{if seen.insert(i){let d=(h^other).count_ones();if d<=5 && best.is_none_or(|b|(d,i)<b){best=Some((d,i));}}}}}best.map(|(_,i)|i)
    }
    pub fn add(&mut self,i:usize,h:u64){for k in Self::keys(h){self.buckets.entry(k).or_default().push((i,h));}}
}

pub fn run(cfg:&Config,data:&Path,cancel:&AtomicBool,mut progress:impl FnMut(usize,usize,String))->Result<Plan> {
    run_with_progress(cfg,data,cancel,|p|progress(p.done as usize,p.total.unwrap_or(0) as usize,p.detail))
}

pub fn run_with_progress(cfg:&Config,data:&Path,cancel:&AtomicBool,progress:impl FnMut(Progress))->Result<Plan> {
    Ok(run_detailed(cfg,data,cancel,progress)?.0)
}

fn link_or_reparse(e:&walkdir::DirEntry)->bool{
    if e.path_is_symlink(){return true;}
    #[cfg(windows)] {
        use std::os::windows::fs::MetadataExt;
        if fs::symlink_metadata(e.path()).is_ok_and(|m|m.file_attributes()&0x400!=0){return true;}
    }
    false
}

pub fn run_detailed(cfg:&Config,data:&Path,cancel:&AtomicBool,mut progress:impl FnMut(Progress))->Result<(Plan,ScanStats)> {
    cfg.validate()?;let (source,destination)=roots(Path::new(&cfg.source),Path::new(&cfg.destination))?;
    let city_path=data.join("cities.csv");let cities=media::parse_cities(&if city_path.exists(){fs::read_to_string(city_path)?}else{include_str!("../assets/cities.csv").to_owned()})?;
    let gallery=Gallery::load(&catalog::open(&data.join("catalog.sqlite3"))?)?;
    let mut files=Vec::new();let mut stats=ScanStats::default();let mut last_discovery=std::time::Instant::now();
    progress(Progress::files(Stage::Discovering,0,None,source.display().to_string()));
    let mut walker=WalkDir::new(&source).follow_links(false).sort_by_file_name().into_iter();
    while let Some(entry)=walker.next(){
        ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");
        match entry {
            Ok(e) if e.depth()>0&&link_or_reparse(&e)=>{
                if e.file_type().is_dir(){walker.skip_current_dir();}
                stats.skipped+=1;
            },
            Ok(e) if e.file_type().is_dir()=>stats.directories+=1,
            Ok(e) if e.file_type().is_file()=>{
                if supported(e.path()){
                    if e.path().to_str().is_some()&&e.path().canonicalize().is_ok_and(|p|p.starts_with(&source)){files.push(e.into_path());}
                    else{stats.skipped+=1;}
                }else{stats.unsupported+=1;}
            },
            Err(_)=>stats.skipped+=1,
            _=>{},
        }
        if last_discovery.elapsed()>=std::time::Duration::from_millis(200){
            progress(Progress::files(Stage::Discovering,files.len(),None,source.display().to_string()));
            last_discovery=std::time::Instant::now();
        }
    }
    let total=files.len();
    progress(Progress::files(Stage::Discovering,total,None,format!("Folders: {} | Unsupported: {} | Skipped: {}",stats.directories,stats.unsupported,stats.skipped)));
    let (min_score,min_margin)=cfg.thresholds();
    let mut classifier=if cfg.ai {progress(Progress::unknown(Stage::LoadingAi,"CLIP / ONNX"));Some(Classifier::new(&data.join("models"),&cfg.categories,min_score,min_margin)?)}else{None};
    let mut face_engine=if cfg.face_ai {progress(Progress::unknown(Stage::LoadingAi,"YuNet / SFace"));Some(FaceEngine::new(&data.join("models"))?)}else{None};
    progress(Progress::files(Stage::Analyzing,0,Some(total),""));
    let mut photos:Vec<Photo>=Vec::with_capacity(total);let mut exact:HashMap<String,usize>=HashMap::new();let mut similar=SimilarIndex::default();
    for (i,path) in files.into_iter().enumerate() {
        ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");
        let name=path.strip_prefix(&source).unwrap_or(&path).display().to_string();
        progress(Progress::files(Stage::Analyzing,i,Some(total),name.clone()));
        let mut p=Photo{path:path.clone(),hash:String::new(),bytes:0,meta:media::metadata(&path,cfg.use_mtime),category:"unknown".into(),score:0.0,margin:0.0,city_ru:String::new(),city_en:String::new(),duplicate:String::new(),duplicate_of:None,error:String::new(),selected:true,auto_category:"unknown".into(),best_category:"unknown".into(),needs_review:false,category_origin:"unknown".into(),faces:Vec::new(),face_error:String::new(),ai_error:String::new()};
        if let Some(c)=p.meta.gps.and_then(|g|media::nearest_city(g,&cities)){p.city_ru=c.ru.clone();p.city_en=c.en.clone();}
        let result=(||->Result<()> {
            p.bytes=fs::metadata(&path)?.len();p.hash=media::hash_file(&path).context("Hash")?;
            if let Some(&j)=exact.get(&p.hash){let other=&photos[j];p.duplicate="exact".into();p.duplicate_of=Some(other.path.clone());p.auto_category=other.auto_category.clone();p.best_category=other.best_category.clone();p.score=other.score;p.margin=other.margin;p.needs_review=other.needs_review;p.faces=other.faces.clone();p.face_error=other.face_error.clone();p.ai_error=other.ai_error.clone();p.error=other.error.clone();p.selected=other.selected;return Ok(());}
            let im=media::decode(&path,p.meta.orientation)?;let h=media::dhash(&im);
            if let Some(j)=similar.find(h){p.duplicate="similar".into();p.duplicate_of=Some(photos[j].path.clone());}
            similar.add(i,h);
            if let Some(ai)=classifier.as_mut(){
                match ai.classify(&im){
                    Ok(pred)=>{p.auto_category=pred.category;p.best_category=pred.best_category;p.score=pred.score;p.margin=pred.margin;
                        p.needs_review=p.auto_category!="unknown"&&(p.score<cfg.min_score||p.margin<cfg.min_margin);},
                    Err(e)=>p.ai_error=format!("{e:#}"),
                }
            }
            if let Some(engine)=face_engine.as_mut(){
                match engine.detect(&im){Ok(faces)=>p.faces=faces,Err(e)=>p.face_error=format!("{e:#}")}
            }
            Ok(())
        })();
        if let Err(e)=result{p.error=format!("{e:#}");p.selected=false;}
        if !p.hash.is_empty(){exact.entry(p.hash.clone()).or_insert(i);gallery.categorize(&mut p,cfg);}
        // Unknown photos are intentionally kept in the plan, in a separate folder.
        progress(Progress::files(Stage::Analyzing,i+1,Some(total),name));photos.push(p);
    }
    Ok((Plan{source,destination,photos},stats))
}
