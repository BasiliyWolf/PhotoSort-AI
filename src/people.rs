//! User-confirmed people and category corrections. All tables are local;
//! this module cannot assign a name from a similarity suggestion.
use anyhow::{ensure,Result};
use rusqlite::{params,Connection};
use std::collections::{HashMap,BTreeSet};
use crate::{catalog::Photo,config::Config,faces::{Face,valid_embedding}};

#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Person{pub id:i64,pub name:String,pub group:String}
impl Person{
    pub fn group_label(&self,ru:bool)->&'static str{group_label(&self.group,ru)}
}
pub fn group_label(group:&str,ru:bool)->&'static str{
    match (group,ru){("family",true)=>"Семья",("family",false)=>"Family",
        ("friends",true)=>"Друзья",("friends",false)=>"Friends",
        ("colleagues",true)=>"Коллеги",("colleagues",false)=>"Colleagues",
        (_,true)=>"Другие",(_,false)=>"Other"}
}
pub fn group_id(i:i32)->&'static str{match i{0=>"family",1=>"friends",2=>"colleagues",_=>"other"}}
pub fn group_index(g:&str)->i32{match g{"family"=>0,"friends"=>1,"colleagues"=>2,_=>3}}
fn valid_hash(hash:&str)->bool{hash.len()==64&&hash.bytes().all(|x|x.is_ascii_hexdigit())}

#[derive(Debug,Clone)]
struct Reference{index:usize,person:i64,embedding:Vec<f32>}
#[derive(Debug,Clone,Copy)]
pub struct Suggestion{pub person:i64,pub similarity:f32}
#[derive(Default)]
pub struct Gallery{
    pub people:Vec<Person>,
    refs:HashMap<String,Vec<Reference>>,
    tags:HashMap<String,BTreeSet<i64>>,
    labels:HashMap<String,String>,
}
impl Gallery{
    pub fn load(c:&Connection)->Result<Self>{
        let mut g=Self::default();
        let mut s=c.prepare("SELECT id,name,group_id FROM people ORDER BY name_key")?;
        g.people=s.query_map([],|r|Ok(Person{id:r.get(0)?,name:r.get(1)?,group:r.get(2)?}))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut s=c.prepare("SELECT photo_hash,face_index,person_id,embedding FROM face_refs")?;
        let mut rows=s.query([])?;
        while let Some(r)=rows.next()?{
            let hash:String=r.get(0)?;let index:usize=r.get::<_,i64>(1)?.try_into()?;
            let person=r.get(2)?;let data:String=r.get(3)?;
            let embedding:Vec<f32>=serde_json::from_str(&data)?;
            if valid_embedding(&embedding){g.refs.entry(hash).or_default().push(Reference{index,person,embedding});}
        }
        let mut s=c.prepare("SELECT photo_hash,person_id FROM photo_people")?;let mut rows=s.query([])?;
        while let Some(r)=rows.next()?{g.tags.entry(r.get(0)?).or_default().insert(r.get(1)?);}
        let mut s=c.prepare("SELECT photo_hash,category FROM photo_labels")?;let mut rows=s.query([])?;
        while let Some(r)=rows.next()?{g.labels.insert(r.get(0)?,r.get(1)?);}
        Ok(g)
    }
    pub fn person(&self,id:i64)->Option<&Person>{self.people.iter().find(|p|p.id==id)}
    pub fn confirmed(&self,hash:&str,index:usize)->Option<&Person>{
        self.refs.get(hash)?.iter().find(|r|r.index==index).and_then(|r|self.person(r.person))
    }
    pub fn confirmed_people(&self,hash:&str)->Vec<&Person>{
        let mut ids=self.tags.get(hash).cloned().unwrap_or_default();
        if let Some(rs)=self.refs.get(hash){ids.extend(rs.iter().map(|r|r.person));}
        ids.into_iter().filter_map(|id|self.person(id)).collect()
    }
    pub fn manual_people(&self,hash:&str)->Vec<&Person>{
        self.tags.get(hash).into_iter().flat_map(|ids|ids.iter()).filter_map(|&id|self.person(id)).collect()
    }
    pub fn names(&self,hash:&str,ru:bool)->String{
        self.confirmed_people(hash).iter().map(|p|format!("{} ({})",p.name,p.group_label(ru))).collect::<Vec<_>>().join(", ")
    }
    /// Conservative proposal based on confirmed references only. Compare
    /// people, not reference count, and skip ambiguous near-ties.
    pub fn suggest(&self,hash:&str,embedding:&[f32])->Option<Suggestion>{
        if !valid_embedding(embedding){return None;}
        let mut scores:HashMap<i64,f32>=HashMap::new();
        for (other,refs) in &self.refs{
            if other==hash{continue;}
            for r in refs{
                let score=embedding.iter().zip(&r.embedding).map(|(a,b)|a*b).sum::<f32>();
                if score.is_finite(){scores.entry(r.person).and_modify(|old|*old=old.max(score)).or_insert(score);}
            }
        }
        let mut scores:Vec<_>=scores.into_iter().collect();scores.sort_by(|a,b|b.1.total_cmp(&a.1));
        let &(person,similarity)=scores.first()?;
        if similarity<0.50||scores.get(1).is_some_and(|r|similarity-r.1<0.08){return None;}
        Some(Suggestion{person,similarity})
    }
    pub fn unresolved(&self,p:&Photo)->bool{
        p.faces.iter().enumerate().any(|(i,_)|self.confirmed(&p.hash,i).is_none())
    }
    pub fn manual_category(&self,hash:&str)->Option<&str>{self.labels.get(hash).map(String::as_str)}
    /// Only confirmed groups can supply a family/friends category. Preserve
    /// scene categories (events, travel, food, etc.) and explicit overrides.
    pub fn categorize(&self,p:&mut Photo,cfg:&Config){
        let exists=|id:&str|cfg.categories.iter().any(|c|c.id==id);
        p.category=if p.auto_category.is_empty(){"unknown".into()}else{p.auto_category.clone()};
        p.category_origin=if p.category=="unknown"{"unknown"}else{"ai"}.into();
        if let Some(id)=self.manual_category(&p.hash).filter(|id|exists(id)){
            p.category=id.into();p.category_origin="manual".into();return;
        }
        if !matches!(p.category.as_str(),"unknown"|"people"|"family"|"friends"){return;}
        let known=self.confirmed_people(&p.hash);
        if known.is_empty(){return;}
        let id=if known.iter().all(|p|p.group=="family"){"family"}
            else if known.iter().all(|p|p.group=="friends"){"friends"}else{"people"};
        if exists(id){p.category=id.into();p.category_origin="people".into();}
    }
}
fn ensure_person(tx:&Connection,name:&str,group:&str)->Result<i64>{
    let name=name.trim();ensure!(!name.is_empty()&&name.chars().count()<=100&&!name.chars().any(char::is_control),"Invalid person name");
    ensure!(matches!(group,"family"|"friends"|"colleagues"|"other"),"Invalid person group");
    let key=name.to_lowercase();
    tx.execute("INSERT OR IGNORE INTO people(name,name_key,group_id) VALUES(?1,?2,?3)",params![name,key,group])?;
    let (id,old):(i64,String)=tx.query_row("SELECT id,group_id FROM people WHERE name_key=?1",[key],|r|Ok((r.get(0)?,r.get(1)?)))?;
    ensure!(old==group,"Person already exists in group {old}; select that group (or update the profile)");
    Ok(id)
}
pub fn confirm(c:&mut Connection,hash:&str,face:Option<(usize,&Face)>,name:&str,group:&str)->Result<i64>{
    ensure!(valid_hash(hash),"Photo needs a valid SHA-256");
    let tx=c.transaction()?;
    let id=ensure_person(&tx,name,group)?;
    if let Some((index,face))=face{
        ensure!(valid_embedding(&face.embedding),"Invalid face embedding");
        tx.execute("INSERT INTO face_refs(photo_hash,face_index,person_id,embedding) VALUES(?1,?2,?3,?4) ON CONFLICT(photo_hash,face_index) DO UPDATE SET person_id=excluded.person_id,embedding=excluded.embedding",
            params![hash,index as i64,id,serde_json::to_string(&face.embedding)?])?;
    }else{
        tx.execute("INSERT OR IGNORE INTO photo_people(photo_hash,person_id) VALUES(?1,?2)",params![hash,id])?;
    }
    tx.commit()?;Ok(id)
}
pub fn remove_face(c:&Connection,hash:&str,index:usize)->Result<()>{
    c.execute("DELETE FROM face_refs WHERE photo_hash=?1 AND face_index=?2",params![hash,index as i64])?;Ok(())
}
pub fn remove_tag(c:&Connection,hash:&str,name:&str)->Result<()>{
    c.execute("DELETE FROM photo_people WHERE photo_hash=?1 AND person_id IN (SELECT id FROM people WHERE name_key=?2)",params![hash,name.trim().to_lowercase()])?;Ok(())
}
pub fn update_group(c:&Connection,name:&str,group:&str)->Result<()>{
    ensure!(matches!(group,"family"|"friends"|"colleagues"|"other"),"Invalid group");
    ensure!(c.execute("UPDATE people SET group_id=?1 WHERE name_key=?2",params![group,name.trim().to_lowercase()])?>0,"Unknown person");
    Ok(())
}
pub fn set_category(c:&Connection,hash:&str,category:Option<&str>)->Result<()>{
    ensure!(valid_hash(hash),"Photo needs a valid SHA-256");
    if let Some(id)=category{
        c.execute("INSERT INTO photo_labels(photo_hash,category) VALUES(?1,?2) ON CONFLICT(photo_hash) DO UPDATE SET category=excluded.category",params![hash,id])?;
    }else{c.execute("DELETE FROM photo_labels WHERE photo_hash=?1",[hash])?;}
    Ok(())
}
