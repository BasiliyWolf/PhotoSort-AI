use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{fs, path::{Path, PathBuf}};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Category { pub id: String, pub ru: String, pub en: String, pub prompt: String }
impl Category { pub fn label(&self, ru: bool) -> &str { if ru { &self.ru } else { &self.en } } }

pub fn defaults() -> Vec<Category> {
    [
        ("dacha", "Дача", "Country house", "a summer cottage, vegetable garden, greenhouse or rural country house"),
        ("cats", "Кошки", "Cats", "a domestic cat or kitten"),
        ("dogs", "Собаки", "Dogs", "a domestic dog or puppy"),
        ("animals", "Животные", "Animals", "wild animals, birds or farm animals"),
        ("travel", "Путешествия", "Travel", "tourism, vacation, sightseeing, airport or travel luggage"),
        ("cities", "Города", "Cities", "a city street, urban skyline, buildings or city square"),
        ("nature", "Природа", "Nature", "a natural landscape, forest, river or field"),
        ("family", "Семья", "Family", "confirmed family members"),
        ("friends", "Друзья", "Friends", "confirmed friends"),
        ("people", "Люди", "People", "a person, portrait, selfie, group of people or people spending time together"),
        ("events", "Мероприятия", "Events", "a concert, festival, conference, sports event, public gathering or performance"),
        ("celebrations", "Праздники", "Celebrations", "a birthday party, wedding or festive celebration"),
        ("cars", "Автомобили", "Cars", "a car, truck or other motor vehicle"),
        ("food", "Еда", "Food", "food, a meal or cooking"),
        ("documents", "Документы", "Documents", "a scanned paper document, receipt or printed text"),
        ("screenshots", "Скриншоты", "Screenshots", "a screenshot of a computer or smartphone interface"),
        ("art", "Рисунки и картинки", "Illustrations", "a drawing, illustration, cartoon or digital artwork"),
        ("work", "Работа", "Work", "an office, workplace, industrial equipment or tools"),
        ("sea", "Море и пляжи", "Sea and beaches", "a beach, ocean or seaside"),
        ("mountains", "Горы", "Mountains", "a mountain landscape or snowy mountain peaks"),
        ("unknown", "Не определено", "Unclassified", ""),
    ].into_iter().map(|(id,ru,en,prompt)| Category { id:id.into(),ru:ru.into(),en:en.into(),prompt:prompt.into() }).collect()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}
impl Theme {
    pub fn index(self) -> i32 { match self { Self::System => 0, Self::Light => 1, Self::Dark => 2 } }
    pub fn from_index(index: i32) -> Self { match index { 1 => Self::Light, 2 => Self::Dark, _ => Self::System } }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all="snake_case")]
pub enum Confidence { Strict, #[default] Balanced, More }
impl Confidence{
    pub fn index(self)->i32{match self{Self::Strict=>0,Self::Balanced=>1,Self::More=>2}}
    pub fn from_index(i:i32)->Self{match i{0=>Self::Strict,2=>Self::More,_=>Self::Balanced}}
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub theme: Theme,
    pub library_roots: Vec<String>,
    pub library_active: String,
    pub russian: bool, pub source: String, pub destination: String,
    pub month: bool, pub cities: bool, pub use_mtime: bool, pub ai: bool,
    pub min_score: f32, pub min_margin: f32, pub confidence: Confidence, pub face_ai: bool, pub categories: Vec<Category>,
}
impl Default for Config {
    fn default() -> Self { Self { theme:Theme::System,library_roots:Vec::new(),library_active:String::new(),russian:true, source:String::new(),destination:String::new(),month:false,cities:true,use_mtime:false,ai:cfg!(feature="ai"),min_score:0.20,min_margin:0.025,confidence:Confidence::Balanced,face_ai:false,categories:defaults() } }
}
impl Config {
    pub fn load(root: &Path) -> Result<Self> {
        let path=root.join("settings.json");
        if !path.exists() { return Ok(Self::default()); }
        let raw:serde_json::Value=serde_json::from_slice(&fs::read(path)?)?;
        let legacy=raw.get("library_roots").is_none();
        let mut cfg:Self=serde_json::from_value(raw)?;
        if legacy&&!cfg.destination.is_empty(){cfg.library_roots.push(cfg.destination.clone());}
        // Add only new built-ins when loading an older configuration. Preserve
        // custom categories and labels, and don't introduce label collisions.
        for c in defaults().into_iter().filter(|c|matches!(c.id.as_str(),"friends"|"people"|"events")){
            if !cfg.categories.iter().any(|x|x.id==c.id||safe_component(&x.ru).to_lowercase()==safe_component(&c.ru).to_lowercase()||safe_component(&x.en).to_lowercase()==safe_component(&c.en).to_lowercase()){
                cfg.categories.push(c);
            }
        }
        cfg.validate()?; Ok(cfg)
    }
    pub fn register_library(&mut self,path:&Path)->Result<()>{
        let p=path.canonicalize()?;anyhow::ensure!(p.is_dir(),"Library must be a folder");
        let value=p.to_str().context("Non-Unicode path")?.to_owned();
        for other in &self.library_roots{
            if let Ok(r)=Path::new(other).canonicalize(){
                if r==p{return Ok(());}
                anyhow::ensure!(!p.starts_with(&r)&&!r.starts_with(&p),"Nested library folders are not supported");
            }
        }
        self.library_roots.push(value);Ok(())
    }
    pub fn thresholds(&self)->(f32,f32){
        match self.confidence{
            Confidence::Strict=>(self.min_score,self.min_margin),
            Confidence::Balanced=>(self.min_score.min(0.18),self.min_margin.min(0.010)),
            Confidence::More=>(self.min_score.min(0.15),self.min_margin.min(0.004)),
        }
    }
    pub fn validate(&self) -> Result<()> {
        if !self.min_score.is_finite() || !(0.0..=1.0).contains(&self.min_score) || !self.min_margin.is_finite() || !(0.0..=1.0).contains(&self.min_margin) { bail!("Invalid confidence settings"); }
        let mut ids=std::collections::HashSet::new();
        let mut ru=std::collections::HashSet::new(); let mut en=std::collections::HashSet::new();
        for c in &self.categories {
            if c.id.is_empty() || !c.id.chars().all(|x|x.is_ascii_alphanumeric() || x=='_' || x=='-') || !ids.insert(c.id.as_str()) { bail!("Invalid or duplicate category ID: {}",c.id); }
            if c.ru.trim().is_empty() || c.en.trim().is_empty() || !ru.insert(safe_component(&c.ru).to_lowercase()) || !en.insert(safe_component(&c.en).to_lowercase()) { bail!("Empty or conflicting category label"); }
            if c.id!="unknown" && c.prompt.trim().is_empty() { bail!("Category needs an English description"); }
        }
        if !ids.contains("unknown") { bail!("Missing unknown category"); }
        Ok(())
    }
    pub fn save(&self,root:&Path)->Result<()> {
        self.validate()?;
        let mut f=tempfile::NamedTempFile::new_in(root)?;
        use std::io::Write;
        f.write_all(&serde_json::to_vec_pretty(self)?)?; f.as_file().sync_all()?;
        f.persist(root.join("settings.json")).map_err(|e|e.error)?; Ok(())
    }
    pub fn category(&self,id:&str)->&Category { self.categories.iter().find(|c|c.id==id).unwrap_or_else(||self.categories.iter().find(|c|c.id=="unknown").expect("validated categories")) }
}

pub fn data_root()->Result<PathBuf> {
    let exe=std::env::current_exe()?;
    let dir=exe.parent().context("Executable has no parent")?;
    let path=if dir.join("portable.flag").exists() { dir.join("data") } else if let Some(p)=std::env::var_os("LOCALAPPDATA") { PathBuf::from(p).join("PhotoSortAI") } else { PathBuf::from(std::env::var_os("HOME").context("No user data directory")?).join(".photosort-ai") };
    fs::create_dir_all(&path)?; Ok(path)
}

pub fn safe_component(s:&str)->String {
    let mut out:String=s.trim().chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) {'_'} else {c}).take(80).collect();
    out=out.trim_end_matches([' ','.']).to_owned();
    if out.is_empty() || out=="." || out==".." {out="_".into();}
    let stem=out.split('.').next().unwrap_or("").to_uppercase();
    if matches!(stem.as_str(),"CON"|"PRN"|"AUX"|"NUL"|"CONIN$"|"CONOUT$") || ["COM","LPT"].iter().any(|p|stem.strip_prefix(*p).is_some_and(|n|matches!(n,"1"|"2"|"3"|"4"|"5"|"6"|"7"|"8"|"9"|"¹"|"²"|"³"))) {out.insert(0,'_');}
    out
}
