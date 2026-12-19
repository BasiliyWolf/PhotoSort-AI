use photosort_ai::{ai,catalog::{self,Plan},config::{self,Config},media,operations::{self,Mode},scan};
use std::{fs,path::Path,sync::atomic::AtomicBool};
use tempfile::TempDir;
fn fixture()->(TempDir,Config){
    let t=tempfile::tempdir().unwrap();let src=t.path().join("source");let dst=t.path().join("output");fs::create_dir_all(src.join("sub")).unwrap();fs::create_dir(&dst).unwrap();
    let mut im=image::RgbImage::new(80,60);for (x,y,p) in im.enumerate_pixels_mut(){*p=image::Rgb([(x*3) as u8,(y*4) as u8,((x+y)*2) as u8]);}
    im.save(src.join("IMG_20240229.png")).unwrap();fs::copy(src.join("IMG_20240229.png"),src.join("sub/duplicate.png")).unwrap();
    let cfg=Config{source:src.to_string_lossy().into_owned(),destination:dst.to_string_lossy().into_owned(),ai:false,..Config::default()};(t,cfg)
}
fn analyze(t:&TempDir,c:&Config)->Plan{scan::run(c,t.path(),&AtomicBool::new(false),|_,_,_|{}).unwrap()}
#[test]fn date_validation(){assert_eq!(media::filename_date("IMG_20240229_1111").unwrap().to_string(),"2024-02-29");assert!(media::filename_date("IMG_20230229").is_none());assert!(media::filename_date("x1202402299").is_none());}
#[test]fn names_and_categories(){assert_eq!(config::safe_component("CON.txt"),"_CON.txt");assert_eq!(config::safe_component("../foo"),".._foo");assert_eq!(config::safe_component("a:b?"),"a_b_");assert!(Config::default().validate().is_ok());let mut c=Config::default();c.categories.push(c.categories[0].clone());assert!(c.validate().is_err());}
#[test]fn gps_nearest(){let cities=media::parse_cities("Москва;Moscow;55.7558;37.6176;35\nParis;Paris;48.8566;2.3522;15").unwrap();assert_eq!(media::nearest_city((55.76,37.62),&cities).unwrap().en,"Moscow");assert!(media::nearest_city((0.,0.),&cities).is_none());assert!(media::parse_cities("Bad;Bad;999;0;15").is_err());}
#[test]fn near_index(){let mut i=scan::SimilarIndex::default();i.add(7,0x123456789abcdef0);assert_eq!(i.find(0x123456789abcdef0^0b11111),Some(7));assert_eq!(i.find(!0x123456789abcdef0),None);}
#[test]fn score_threshold(){let scores=vec![("cats".into(),0.32),("dogs".into(),0.30)];assert_eq!(ai::rank(&scores,0.20,0.025).category,"unknown");assert_eq!(ai::rank(&scores,0.20,0.01).category,"cats");}
#[test]fn nested_rejected(){let (_t,c)=fixture();assert!(scan::roots(Path::new(&c.source),Path::new(&c.source).join("sub").as_path()).is_err());}
#[test]fn catalog_copy_collision_undo(){let(t,c)=fixture();let p=analyze(&t,&c);assert_eq!(p.photos.len(),2);assert_eq!(p.photos.iter().filter(|p|p.duplicate=="exact").count(),1);let mut db=catalog::open(&t.path().join("test.sqlite")).unwrap();catalog::save_plan(&mut db,&p).unwrap();let p=catalog::load_plan(&db).unwrap().unwrap();let first=&p.photos[0];let collision=p.destination.join(operations::relative_path(first,&c));fs::create_dir_all(collision.parent().unwrap()).unwrap();fs::write(&collision,b"existing").unwrap();let r=operations::apply(&db,&p,&c,Mode::Copy,&AtomicBool::new(false),|_,_,_|{}).unwrap();assert_eq!(r.done,2);assert_eq!(fs::read(&collision).unwrap(),b"existing");assert!(p.photos.iter().all(|x|x.path.exists()));let u=operations::undo_last(&db,&AtomicBool::new(false),|_,_,_|{}).unwrap();assert_eq!(u.done,2);assert_eq!(fs::read(collision).unwrap(),b"existing");assert!(p.photos.iter().all(|x|x.path.exists()));}
#[test]fn move_restore(){let(t,c)=fixture();let p=analyze(&t,&c);let db=catalog::open(&t.path().join("test.sqlite")).unwrap();let r=operations::apply(&db,&p,&c,Mode::Move,&AtomicBool::new(false),|_,_,_|{}).unwrap();assert_eq!(r.done,2);assert!(p.photos.iter().all(|x|!x.path.exists()));let u=operations::undo_last(&db,&AtomicBool::new(false),|_,_,_|{}).unwrap();assert_eq!(u.done,2);for x in p.photos{assert_eq!(media::hash_file(&x.path).unwrap(),x.hash);}}
#[test]fn changed_source_refused(){let(t,c)=fixture();let mut p=analyze(&t,&c);p.photos[1].selected=false;fs::write(&p.photos[0].path,b"changed").unwrap();let db=catalog::open(&t.path().join("test.sqlite")).unwrap();let r=operations::apply(&db,&p,&c,Mode::Move,&AtomicBool::new(false),|_,_,_|{}).unwrap();assert_eq!((r.done,r.failed),(0,1));assert_eq!(fs::read(&p.photos[0].path).unwrap(),b"changed");}
#[test]fn undo_does_not_delete_changed_copy(){let(t,c)=fixture();let mut p=analyze(&t,&c);p.photos[1].selected=false;let db=catalog::open(&t.path().join("test.sqlite")).unwrap();let r=operations::apply(&db,&p,&c,Mode::Copy,&AtomicBool::new(false),|_,_,_|{}).unwrap();assert_eq!(r.done,1);let dst=p.destination.join(operations::relative_path(&p.photos[0],&c));fs::write(&dst,b"changed").unwrap();let u=operations::undo_last(&db,&AtomicBool::new(false),|_,_,_|{}).unwrap();assert_eq!(u.failed,1);assert_eq!(fs::read(dst).unwrap(),b"changed");}
#[test]fn copy_undo_retains_last_copy(){let(t,c)=fixture();let mut p=analyze(&t,&c);p.photos[1].selected=false;let db=catalog::open(&t.path().join("test.sqlite")).unwrap();assert_eq!(operations::apply(&db,&p,&c,Mode::Copy,&AtomicBool::new(false),|_,_,_|{}).unwrap().done,1);fs::remove_file(&p.photos[0].path).unwrap();let u=operations::undo_last(&db,&AtomicBool::new(false),|_,_,_|{}).unwrap();assert_eq!(u.failed,1);assert!(p.destination.join(operations::relative_path(&p.photos[0],&c)).exists());}
#[test]fn cancellation_before_apply(){let(t,c)=fixture();let p=analyze(&t,&c);let db=catalog::open(&t.path().join("test.sqlite")).unwrap();let r=operations::apply(&db,&p,&c,Mode::Copy,&AtomicBool::new(true),|_,_,_|{}).unwrap();assert!(r.cancelled);assert_eq!(r.done,0);}
#[test]fn pending_is_not_removed(){let(t,c)=fixture();let p=analyze(&t,&c);let db=catalog::open(&t.path().join("test.sqlite")).unwrap();let photo=&p.photos[0];let dst=p.destination.join("uncertain.png");fs::copy(&photo.path,&dst).unwrap();db.execute("INSERT INTO batches(created,mode,status) VALUES('now','copy','running')",[]).unwrap();db.execute("INSERT INTO operations(batch_id,src,dst,hash,mode,state) VALUES(1,?1,?2,?3,'copy','pending')",rusqlite::params![photo.path.to_str().unwrap(),dst.to_str().unwrap(),photo.hash]).unwrap();let u=operations::undo_last(&db,&AtomicBool::new(false),|_,_,_|{}).unwrap();assert_eq!(u.failed,1);assert!(dst.exists());}
#[test]fn exif_gps_orientation_fixture(){let p=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/exif-gps.jpg");let m=media::metadata(&p,false);assert_eq!(m.date.unwrap().to_string(),"2024-02-29");assert_eq!(m.orientation,6);let (lat,lon)=m.gps.unwrap();assert!((lat-55.75).abs()<0.00001);assert!((lon-37.6166667).abs()<0.00001);let im=media::decode(&p,m.orientation).unwrap();assert_eq!((im.width(),im.height()),(16,24));}

#[test]
fn theme_settings_are_backward_compatible_and_persist() {
    use config::Theme;
    let root = tempfile::tempdir().unwrap();
    // Existing settings.json (before Patch 003) must keep the user's values.
    fs::write(root.path().join("settings.json"), r#"{"russian":false,"source":"D:/Photos"}"#).unwrap();
    let mut cfg = Config::load(root.path()).unwrap();
    assert_eq!(cfg.theme, Theme::System);
    assert!(!cfg.russian);
    assert_eq!(cfg.source, "D:/Photos");
    for theme in [Theme::Dark, Theme::Light, Theme::System] {
        assert_eq!(Theme::from_index(theme.index()), theme);
        cfg.theme = theme;
        cfg.save(root.path()).unwrap();
        assert_eq!(Config::load(root.path()).unwrap().theme, theme);
    }
    assert_eq!(Theme::from_index(-1), Theme::System);
}

#[test]
fn typed_progress_reports_discovery_analysis_copy_and_undo(){
    use photosort_ai::progress::{Stage,Unit};
    let (t,c)=fixture();
    let cancel=AtomicBool::new(false);
    let mut events=Vec::new();
    let plan=scan::run_with_progress(&c,t.path(),&cancel,|p|events.push(p)).unwrap();
    assert_eq!(plan.photos.len(),2);
    assert!(events.iter().any(|p|p.stage==Stage::Discovering&&p.total.is_none()));
    assert_eq!(events.last().unwrap().stage,Stage::Analyzing);
    assert_eq!(events.last().unwrap().done,2);
    assert_eq!(events.last().unwrap().total,Some(2));
    assert_eq!(events.last().unwrap().fraction(),Some(1.0));
    let db=catalog::open(&t.path().join("test.sqlite")).unwrap();
    events.clear();
    let r=operations::apply_with_progress(&db,&plan,&c,Mode::Copy,&cancel,|p|events.push(p)).unwrap();
    assert_eq!(r.done,2);
    assert_eq!(events[0].stage,Stage::Copying);
    assert_eq!(events[0].unit,Unit::Files);
    assert_eq!(events[0].done,0);
    assert_eq!(events.last().unwrap().fraction(),Some(1.0));
    events.clear();
    let r=operations::undo_last_with_progress(&db,&cancel,|p|events.push(p)).unwrap();
    assert_eq!(r.done,2);
    assert_eq!(events[0].stage,Stage::Undoing);
    assert_eq!(events.last().unwrap().fraction(),Some(1.0));
}

#[test]
fn typed_progress_on_cancel_does_not_claim_complete(){
    use std::sync::atomic::Ordering;
    let(t,c)=fixture();
    let plan=analyze(&t,&c);
    let db=catalog::open(&t.path().join("test.sqlite")).unwrap();
    let cancel=AtomicBool::new(false);
    let mut events=Vec::new();
    let result=operations::apply_with_progress(&db,&plan,&c,Mode::Copy,&cancel,|p|{
        if p.done==1{cancel.store(true,Ordering::Relaxed);}
        events.push(p);
    }).unwrap();
    assert!(result.cancelled);
    assert_eq!(result.done,1);
    assert_eq!(events.last().unwrap().fraction(),Some(0.5));
    assert!(plan.photos.iter().all(|p|p.path.exists()));
}

#[test]
fn scan_all_nested_levels_and_reports_counts(){
    let(t,c)=fixture();
    let root=Path::new(&c.source);
    let deep=root.join("Альбом 2025/Поездка/День 1/телефон/ещё");
    fs::create_dir_all(&deep).unwrap();
    fs::copy(root.join("IMG_20240229.png"),deep.join("ФОТО.PNG")).unwrap();
    fs::write(deep.join("notes.txt"),b"not a photo").unwrap();
    let (plan,stats)=scan::run_detailed(&c,t.path(),&AtomicBool::new(false),|_|{}).unwrap();
    assert_eq!(plan.photos.len(),3);
    assert!(plan.photos.iter().any(|p|p.path.ends_with("ФОТО.PNG")));
    assert!(plan.photos.iter().any(|p|p.path.ends_with("sub/duplicate.png")));
    assert_eq!(stats.directories,7);
    assert_eq!(stats.unsupported,1);
    assert_eq!(stats.skipped,0);
}
#[test]
fn confidence_presets_keep_best_candidate(){
    use config::Confidence;
    let mut c=Config::default();
    let scores=vec![("cats".into(),0.23),("animals".into(),0.216)];
    c.confidence=Confidence::Strict;
    let (a,b)=c.thresholds();let strict=ai::rank(&scores,a,b);
    assert_eq!(strict.category,"unknown");assert_eq!(strict.best_category,"cats");
    c.confidence=Confidence::Balanced;
    let (a,b)=c.thresholds();assert_eq!(ai::rank(&scores,a,b).category,"cats");
    c.confidence=Confidence::More;
    let (a,b)=c.thresholds();assert!(a<0.18&&b<0.010);
}
#[test]
fn confirmed_people_and_manual_categories_survive_rescan(){
    use photosort_ai::{people,faces};
    let (t,c)=fixture();
    let plan=analyze(&t,&c);
    let hash=plan.photos[0].hash.clone();
    let mut db=catalog::open(&t.path().join("catalog.sqlite3")).unwrap();
    let mut vector=vec![0.;128];vector[0]=1.;
    let f=faces::Face{rect:[0.1,0.1,0.3,0.4],embedding:vector.clone()};
    let alice=people::confirm(&mut db,&hash,Some((0,&f)),"Алиса","family").unwrap();
    let g=people::Gallery::load(&db).unwrap();
    assert_eq!(g.confirmed(&hash,0).unwrap().name,"Алиса");
    assert_eq!(g.suggest(&"b".repeat(64),&vector).unwrap().person,alice);
    assert!(g.suggest(&hash,&vector).is_none());
    assert!(g.confirmed(&"b".repeat(64),0).is_none(),"Proposal is not confirmation");
    let plan=analyze(&t,&c);
    assert!(plan.photos.iter().all(|p|p.category=="family"));
    people::set_category(&db,&hash,Some("events")).unwrap();
    let plan=analyze(&t,&c);
    assert!(plan.photos.iter().all(|p|p.category=="events"&&p.category_origin=="manual"));
    people::set_category(&db,&hash,None).unwrap();
    assert!(analyze(&t,&c).photos.iter().all(|p|p.category=="family"));
    people::remove_face(&db,&hash,0).unwrap();
    assert!(analyze(&t,&c).photos.iter().all(|p|p.category=="unknown"));
    people::confirm(&mut db,&hash,None,"Борис","friends").unwrap();
    assert!(analyze(&t,&c).photos.iter().all(|p|p.category=="friends"));
    people::update_group(&db,"Борис","family").unwrap();
    assert!(analyze(&t,&c).photos.iter().all(|p|p.category=="family"));
    people::remove_tag(&db,&hash,"Борис").unwrap();
    assert!(analyze(&t,&c).photos.iter().all(|p|p.category=="unknown"));
}
#[test]
fn ambiguous_face_match_is_not_proposed(){
    use photosort_ai::{people,faces};
    let t=tempfile::tempdir().unwrap();
    let mut db=catalog::open(&t.path().join("catalog.sqlite3")).unwrap();
    let mut v=vec![0.;128];v[0]=1.;
    let f=faces::Face{rect:[0.,0.,1.,1.],embedding:v.clone()};
    people::confirm(&mut db,&"a".repeat(64),Some((0,&f)),"First","family").unwrap();
    people::confirm(&mut db,&"b".repeat(64),Some((0,&f)),"Second","friends").unwrap();
    let g=people::Gallery::load(&db).unwrap();
    assert!(g.suggest(&"c".repeat(64),&v).is_none());
}

#[cfg(unix)]
#[test]
fn recursive_scan_does_not_follow_links_outside_source(){
    let(t,c)=fixture();
    let external=t.path().join("external");fs::create_dir(&external).unwrap();
    fs::copy(Path::new(&c.source).join("IMG_20240229.png"),external.join("OUTSIDE.png")).unwrap();
    std::os::unix::fs::symlink(external,Path::new(&c.source).join("linked")).unwrap();
    let (p,stats)=scan::run_detailed(&c,t.path(),&AtomicBool::new(false),|_|{}).unwrap();
    assert_eq!(p.photos.len(),2);assert_eq!(stats.skipped,1);
}

#[test]
fn library_survives_plan_clear_rescan_and_restart(){
    let(t,c)=fixture();
    let gpsfile=Path::new(&c.source).join("sub/gps.jpg");
    fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/exif-gps.jpg"),&gpsfile).unwrap();
    let p=analyze(&t,&c);assert_eq!(p.photos.len(),3);
    let dbpath=t.path().join("library.sqlite");
    {
        let mut db=catalog::open(&dbpath).unwrap();
        // Old installation: plan exists, permanent index does not.
        catalog::save_plan(&mut db,&p).unwrap();
        assert!(catalog::load_library(&db).unwrap().is_empty());
        let legacy=catalog::load_plan(&db).unwrap().unwrap();catalog::seed_library(&mut db,&legacy).unwrap();
        assert_eq!(catalog::load_library(&db).unwrap().len(),3);
        catalog::save_scan(&mut db,&p,catalog::ScanStats{directories:2,..Default::default()}).unwrap();
        assert_eq!(catalog::load_library(&db).unwrap().len(),3);
        catalog::clear_plan(&mut db).unwrap();assert!(catalog::load_plan(&db).unwrap().is_none());
    }
    let db=catalog::open(&dbpath).unwrap();
    let mut events=Vec::new();
    let rows=catalog::load_library_with_progress(&db,&AtomicBool::new(false),|p|events.push(p)).unwrap();
    assert_eq!(events.first().unwrap().done,0);
    assert_eq!(events.last().unwrap().fraction(),Some(1.0));
    assert!(catalog::load_library_with_progress(&db,&AtomicBool::new(true),|_|{}).is_err());
    assert_eq!(rows.len(),3);
    assert_eq!(rows.iter().filter(|p|p.meta.gps.is_some_and(photosort_ai::map::valid_gps)).count(),1);
    assert_eq!(rows.iter().filter(|p|p.meta.gps.is_none()).count(),2);
    let gps=rows.iter().find(|p|p.path==gpsfile).or_else(||rows.iter().find(|p|p.meta.gps.is_some())).unwrap();
    assert_eq!(gps.meta.date.unwrap().to_string(),"2024-02-29");
    assert!(rows.iter().all(|p|p.faces.is_empty()&&!p.selected));
    // A second folder adds records rather than replacing the library.
    let other=t.path().join("other");fs::create_dir(&other).unwrap();
    fs::copy(&gpsfile,other.join("other.jpg")).unwrap();
    let c2=Config{source:other.to_string_lossy().into_owned(),..c};
    let p2=analyze(&t,&c2);let mut db=db;
    catalog::save_scan(&mut db,&p2,catalog::ScanStats::default()).unwrap();
    assert_eq!(catalog::load_library(&db).unwrap().len(),4);
    // Rescanning a changed file updates the record in place.
    image::RgbImage::new(8,8).save(other.join("other.jpg")).unwrap();
    catalog::save_scan(&mut db,&analyze(&t,&c2),catalog::ScanStats::default()).unwrap();
    let updated=catalog::load_library(&db).unwrap();assert_eq!(updated.len(),4);
    assert_eq!(updated.iter().filter(|p|p.meta.gps.is_some()).count(),1);
}

#[test]
fn library_resolves_moved_and_undone_files_and_rejects_changed_file(){
    let(t,c)=fixture();let p=analyze(&t,&c);
    let mut db=catalog::open(&t.path().join("library.sqlite")).unwrap();
    catalog::save_scan(&mut db,&p,catalog::ScanStats::default()).unwrap();
    let rows=catalog::load_library(&db).unwrap();
    assert_eq!(operations::apply(&db,&p,&c,Mode::Copy,&AtomicBool::new(false),|_,_,_|{}).unwrap().done,2);
    assert!(rows.iter().all(|p|catalog::resolve_library_file(&db,p).unwrap()==p.path));
    assert_eq!(operations::undo_last(&db,&AtomicBool::new(false),|_,_,_|{}).unwrap().done,2);
    assert_eq!(operations::apply(&db,&p,&c,Mode::Move,&AtomicBool::new(false),|_,_,_|{}).unwrap().done,2);
    catalog::clear_plan(&mut db).unwrap();
    for photo in &rows{
        assert!(!photo.path.exists());let dst=catalog::resolve_library_file(&db,photo).unwrap();
        assert!(dst.starts_with(&p.destination));assert_eq!(media::hash_file(&dst).unwrap(),photo.hash);
    }
    // A rescan of the output is also browseable after undo restores originals.
    let dest2=t.path().join("output2");fs::create_dir(&dest2).unwrap();
    let cfg2=Config{source:c.destination.clone(),destination:dest2.to_string_lossy().into_owned(),..c.clone()};
    catalog::save_scan(&mut db,&analyze(&t,&cfg2),catalog::ScanStats::default()).unwrap();
    let indexed=catalog::load_library(&db).unwrap();
    assert_eq!(indexed.len(),4);
    assert_eq!(operations::undo_last(&db,&AtomicBool::new(false),|_,_,_|{}).unwrap().done,2);
    for photo in &indexed{assert!(catalog::resolve_library_file(&db,photo).unwrap().starts_with(&p.source));}
    fs::write(&rows[0].path,b"changed").unwrap();
    assert!(catalog::resolve_library_file(&db,&rows[0]).is_err());
}

#[test]
fn portable_library_indexes_once_reopens_and_moves_with_files(){
    use photosort_ai::archive;
    let(t,c)=fixture();
    let a=t.path().join("archive");fs::create_dir_all(a.join("2024/Путешествия/deep")).unwrap();
    let path=a.join("2024/Путешествия/deep/gps.jpg");fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/exif-gps.jpg"),&path).unwrap();
    let no_gps=a.join("IMG_20230101.png");image::RgbImage::new(80,40).save(&no_gps).unwrap();
    let local=catalog::open(&t.path().join("local.sqlite")).unwrap();
    let cancel=AtomicBool::new(false);let cities=media::parse_cities(include_str!("../assets/cities.csv")).unwrap();
    assert!(archive::load(&a,&cancel,|_|{}).unwrap().is_none());
    let first=archive::refresh(&a,&local,&c,&cities,&cancel,|_|{}).unwrap();
    assert_eq!((first.indexed,first.reused,first.skipped),(2,0,0));
    assert!(a.join(archive::FILE).exists());
    let rows=archive::load(&a,&cancel,|_|{}).unwrap().unwrap();assert_eq!(rows.len(),2);
    let e=rows.iter().find(|e|e.record.photo.meta.gps.is_some()).unwrap();assert_eq!(e.record.photo.category,"travel");
    assert!(!e.record.photo.path.is_absolute());assert_eq!(e.record.photo.path,e.rel);
    let db=archive::open_read(&a).unwrap().unwrap();assert!(!archive::thumbnail(&db,&e.rel).unwrap().is_empty());drop(db);
    let second=archive::refresh(&a,&local,&c,&cities,&cancel,|_|{}).unwrap();
    assert_eq!((second.indexed,second.reused),(0,2));
    let b=t.path().join("moved-library");fs::rename(&a,&b).unwrap();
    let rows=archive::load(&b,&cancel,|_|{}).unwrap().unwrap();
    for e in &rows{assert!(archive::verified_path(e).unwrap().starts_with(b.canonicalize().unwrap()));}
    fs::remove_file(b.join("IMG_20230101.png")).unwrap();
    // Merely opening DB neither reindexes nor removes entries.
    assert_eq!(archive::load(&b,&cancel,|_|{}).unwrap().unwrap().len(),2);
    let third=archive::refresh(&b,&local,&c,&cities,&cancel,|_|{}).unwrap();assert_eq!(third.removed,1);
    assert_eq!(archive::load(&b,&cancel,|_|{}).unwrap().unwrap().len(),1);
}
#[test]
fn portable_library_preserves_classification_and_names_without_local_db(){
    use photosort_ai::archive;
    let(t,c)=fixture();
    let p=analyze(&t,&c);let mut db=catalog::open(&t.path().join("local.sqlite")).unwrap();
    catalog::save_scan(&mut db,&p,catalog::ScanStats::default()).unwrap();
    let hash=p.photos[0].hash.clone();
    photosort_ai::people::confirm(&mut db,&hash,None,"Alice","family").unwrap();
    photosort_ai::people::set_category(&db,&hash,Some("family")).unwrap();
    let cancel=AtomicBool::new(false);
    assert_eq!(operations::apply(&db,&p,&c,Mode::Copy,&cancel,|_,_,_|{}).unwrap().done,2);
    let dst=Path::new(&c.destination);
    let st=archive::refresh(dst,&db,&c,&[],&cancel,|_|{}).unwrap();assert_eq!(st.indexed,2);
    let empty=catalog::open(&t.path().join("empty.sqlite")).unwrap();
    let rows=archive::load(dst,&cancel,|_|{}).unwrap().unwrap();
    assert!(rows.iter().all(|e|e.record.people_en.contains("Alice")&&e.record.photo.category=="family"));
    assert_eq!(archive::refresh(dst,&empty,&c,&[],&cancel,|_|{}).unwrap().reused,2);
    assert!(archive::load(dst,&cancel,|_|{}).unwrap().unwrap().iter().all(|e|e.record.people_en.contains("Alice")));
    assert_eq!(operations::undo_last(&db,&cancel,|_,_,_|{}).unwrap().done,2);
    assert_eq!(archive::refresh(dst,&db,&c,&[],&cancel,|_|{}).unwrap().removed,2);
}
#[test]
fn library_refresh_cancellation_and_foreign_database_safety(){
    use photosort_ai::archive;use std::sync::atomic::Ordering;
    let(t,c)=fixture();let root=Path::new(&c.source);
    let local=catalog::open(&t.path().join("local.sqlite")).unwrap();
    let cancel=AtomicBool::new(false);
    archive::refresh(root,&local,&c,&[],&cancel,|_|{}).unwrap();
    image::RgbImage::new(31,29).save(root.join("new.png")).unwrap();
    assert!(archive::refresh(root,&local,&c,&[],&cancel,|p|{if p.stage==photosort_ai::progress::Stage::IndexingLibrary&&p.done==1{cancel.store(true,Ordering::Relaxed);}}).is_err());
    cancel.store(false,Ordering::Relaxed);
    assert_eq!(archive::load(root,&cancel,|_|{}).unwrap().unwrap().len(),2);
    let other=t.path().join("foreign");fs::create_dir(&other).unwrap();fs::write(other.join(archive::FILE),b"not sqlite").unwrap();
    assert!(archive::refresh(&other,&local,&c,&[],&cancel,|_|{}).is_err());assert_eq!(fs::read(other.join(archive::FILE)).unwrap(),b"not sqlite");
    let mut cfg=c.clone();cfg.register_library(root).unwrap();cfg.register_library(root).unwrap();
    assert_eq!(cfg.library_roots.len(),1);assert!(cfg.register_library(&root.join("sub")).is_err());
}

#[test]
fn archive_changed_file_reindexed_and_city_reference_local(){
    use photosort_ai::archive;
    let(t,c)=fixture();let root=Path::new(&c.source);
    let local=catalog::open(&t.path().join("local.sqlite")).unwrap();
    let cancel=AtomicBool::new(false);let cities=media::local_cities(t.path()).unwrap();
    assert!(cities.len()>350);
    assert!(media::nearest_city((42.8746,74.5698),&cities).is_some());
    archive::refresh(root,&local,&c,&cities,&cancel,|_|{}).unwrap();
    let rows=archive::load(root,&cancel,|_|{}).unwrap().unwrap();
    let e=&rows[0];let path=e.path();let old=e.record.photo.hash.clone();
    image::RgbImage::new(33,45).save(&path).unwrap();
    assert!(archive::verified_path(e).is_err());
    let st=archive::refresh(root,&local,&c,&cities,&cancel,|_|{}).unwrap();assert_eq!((st.indexed,st.reused),(1,1));
    let next=archive::load(root,&cancel,|_|{}).unwrap().unwrap();
    assert_ne!(next.iter().find(|n|n.rel==e.rel).unwrap().record.photo.hash,old);
}
