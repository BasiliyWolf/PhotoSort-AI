#![cfg_attr(all(windows,not(debug_assertions)),windows_subsystem="windows")]
use anyhow::{Context,Result,ensure};
use photosort_ai::{ai,archive,catalog::{self,Plan},config::{self,Category,Config,Theme},media,faces,map,people,operations::{self,Mode,Summary},progress::{Progress,Stage,Unit,fraction,eta_seconds},scan};
use slint::{ComponentHandle,Image,Model,ModelRc,Rgba8Pixel,SharedPixelBuffer,VecModel};
use std::{cell::RefCell,fs::{self,File,OpenOptions},path::{Path,PathBuf},rc::Rc,sync::{Arc,Mutex,atomic::{AtomicBool,Ordering},mpsc::{self,Receiver,TryRecvError}},time::{Duration,Instant}};
slint::include_modules!();
const PAGE:usize=100;

enum Outcome{Scan(Plan,catalog::ScanStats),Apply(Summary,String),Undo(Summary,String),Download,Library(LoadedLibrary)}
struct State{
    root:PathBuf,cfg:Config,plan:Option<Plan>,page:usize,selected:Option<usize>,visible:Vec<usize>,
    library:LibraryView,gallery:people::Gallery,stats:Option<catalog::ScanStats>,selected_face:Option<usize>,generation:i32,
    rx:Option<Receiver<Result<Outcome,String>>>,active:Option<Active>,cancel:Arc<AtomicBool>,_lock:File
}
fn tr<'a>(ui:&MainWindow,ru:&'a str,en:&'a str)->&'a str{if ui.get_russian(){ru}else{en}}
fn status(ui:&MainWindow,s:impl Into<slint::SharedString>){ui.set_status(s.into());}
fn error(ui:&MainWindow,e:impl std::fmt::Display){status(ui,format!("{}: {e}",tr(ui,"Ошибка","Error")));}
fn read_cfg(ui:&MainWindow,s:&State)->Config{
    let mut c=s.cfg.clone();c.theme=Theme::from_index(ui.get_theme_mode());c.russian=ui.get_russian();
    c.source=ui.get_source().to_string();c.destination=ui.get_destination().to_string();
    c.ai=ui.get_use_ai()&&cfg!(feature="ai");c.face_ai=ui.get_use_faces()&&cfg!(feature="ai");
    c.confidence=config::Confidence::from_index(ui.get_confidence_mode());
    c.month=ui.get_month();c.cities=ui.get_cities();c.use_mtime=ui.get_use_mtime();c
}
fn save_cfg(ui:&MainWindow,s:&mut State)->Result<Config>{let c=read_cfg(ui,s);c.save(&s.root)?;s.cfg=c.clone();Ok(c)}
fn clear_selection(ui:&MainWindow,s:&mut State){
    s.selected=None;s.selected_face=None;s.generation=s.generation.wrapping_add(1);ui.set_preview_generation(s.generation);
    ui.set_selected_index(-1);ui.set_has_selection(false);ui.set_preview(Image::default());ui.set_detail("".into());
    ui.set_category_index(-1);ui.set_face_rows(ModelRc::new(VecModel::<FaceRow>::from(vec![])));
    ui.set_selected_face(-1);ui.set_person_name("".into());ui.set_gps_available(false);ui.set_map_image(Image::default());
    ui.set_photo_title("".into());ui.set_photo_summary("".into());ui.set_best_label("".into());ui.set_can_accept_best(false);
}
fn nav_state(ui:&MainWindow,s:&State){
    let pos=s.selected.and_then(|i|s.visible.iter().position(|&n|n==i));
    ui.set_can_prev(pos.is_some_and(|i|i>0));
    ui.set_can_next(pos.map_or(!s.visible.is_empty(),|i|i+1<s.visible.len()));
    ui.set_nav_label(format!("{} / {}",pos.map_or(0,|i|i+1),s.visible.len()).into());
    ui.set_can_prev_page(s.page>0);ui.set_can_next_page((s.page+1)*PAGE<s.visible.len());
}
fn refresh(ui:&MainWindow,s:&mut State){
    let cfg=read_cfg(ui,s);let ru=cfg.russian;
    let names=cfg.categories.iter().map(|c|slint::SharedString::from(c.label(ru))).collect::<Vec<_>>();
    ui.set_category_names(ModelRc::new(VecModel::from(names)));
    let Some(plan)=&s.plan else{
        s.visible.clear();ui.set_rows(ModelRc::new(VecModel::<PhotoRow>::from(vec![])));ui.set_has_plan(false);ui.set_has_chosen(false);
        ui.set_counts(tr(ui,"Нет результатов анализа","No scan results").into());ui.set_scan_summary("".into());ui.set_page_label("0 / 0".into());nav_state(ui,s);return;
    };
    let q=ui.get_search().to_string().to_lowercase();let mut indices=Vec::new();let(mut chosen,mut dup,mut unknown,mut errors,mut review,mut face_count)=(0,0,0,0,0,0);
    for (i,p) in plan.photos.iter().enumerate(){
        if p.selected&&p.error.is_empty(){chosen+=1;}if !p.duplicate.is_empty(){dup+=1;}if p.category=="unknown"{unknown+=1;}
        if !p.error.is_empty()||!p.ai_error.is_empty()||!p.face_error.is_empty(){errors+=1;}
        if p.needs_review&&p.category_origin=="ai"{review+=1;}
        if s.gallery.unresolved(p){face_count+=1;}
        if ui.get_only_duplicates()&&p.duplicate.is_empty(){continue;}
        if ui.get_only_unknown()&&p.category!="unknown"&&!(p.needs_review&&p.category_origin=="ai"){continue;}
        if ui.get_only_faces()&&!s.gallery.unresolved(p){continue;}
        let hay=format!("{} {} {} {} {} {} {} {}",p.path.display(),cfg.category(&p.category).label(ru),p.category,p.meta.date.map(|d|d.to_string()).unwrap_or_default(),p.city_ru,p.city_en,s.gallery.names(&p.hash,ru),cfg.category(&p.best_category).label(ru)).to_lowercase();
        if q.is_empty()||hay.contains(&q){indices.push(i);}
    }
    let pages=indices.len().div_ceil(PAGE);s.page=s.page.min(pages.saturating_sub(1));
    let rows=indices.iter().skip(s.page*PAGE).take(PAGE).map(|&i|{
        let p=&plan.photos[i];let group=cfg.category(&p.category).label(ru);
        PhotoRow{idx:i as i32,name:p.path.file_name().unwrap_or_default().to_string_lossy().into_owned().into(),
            folder:p.path.parent().and_then(|x|x.strip_prefix(&plan.source).ok()).map(|x|x.display().to_string()).filter(|x|!x.is_empty()).unwrap_or_else(||tr(ui,"Корень","Root").into()).into(),
            date:p.meta.date.map(|d|d.to_string()).unwrap_or_else(||"—".into()).into(),
            category:if p.needs_review&&p.category_origin=="ai"{format!("{group} ?").into()}else{group.into()},
            duplicate:match p.duplicate.as_str(){"exact"=>tr(ui,"Точный","Exact"),"similar"=>tr(ui,"Похожий","Similar"),_=>"—"}.into(),
            selected:p.selected,problem:!p.error.is_empty(),warning:!p.ai_error.is_empty()||!p.face_error.is_empty()}
    }).collect::<Vec<_>>();
    ui.set_rows(ModelRc::new(VecModel::from(rows)));ui.set_has_plan(!plan.photos.is_empty());ui.set_has_chosen(chosen>0);
    ui.set_counts(if ru{format!("Всего: {}  |  Выбрано: {chosen}  |  Дубли: {dup}  |  Не определено: {unknown}  |  Сомнительные: {review}  |  Ошибки: {errors}",plan.photos.len())}
        else{format!("Total: {}  |  Selected: {chosen}  |  Duplicates: {dup}  |  Unknown: {unknown}  |  Review: {review}  |  Errors: {errors}",plan.photos.len())}.into());
    ui.set_scan_summary(if let Some(st)=s.stats{
        if ru{format!("Папки: {}  ·  Другие файлы: {}  ·  Пропуски: {}  ·  Фото с лицами на проверку: {face_count}",st.directories,st.unsupported,st.skipped)}
        else{format!("Folders: {}  ·  Unsupported files: {}  ·  Skipped: {}  ·  Photos with faces to review: {face_count}",st.directories,st.unsupported,st.skipped)}
    }else{format!("{}: {face_count}",tr(ui,"Фото с лицами на проверку","Photos with faces to review"))}.into());
    ui.set_page_label(format!("{} / {}  ·  {}",if pages==0{0}else{s.page+1},pages,indices.len()).into());
    s.visible=indices;
    if s.selected.is_some_and(|i|!s.visible.contains(&i)){clear_selection(ui,s);}
    nav_state(ui,s);
}
fn render_map(ui:&MainWindow,s:&State){
    let gps=s.selected.and_then(|i|s.plan.as_ref()?.photos.get(i)?.meta.gps);
    ui.set_gps_available(gps.is_some_and(map::valid_gps));
    if let Some(gps)=gps.filter(|&gps|map::valid_gps(gps)){
        match map::render(gps,ui.get_map_zoom()){
            Ok(im)=>{let(w,h)=im.dimensions();ui.set_map_image(Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(im.as_raw(),w,h)));},
            Err(e)=>{ui.set_map_image(Image::default());error(ui,e);}
        }
    }else{ui.set_map_image(Image::default());}
}
const LIB_PAGE:usize=48;
#[derive(Default)]
struct LibraryView {
    photos:Vec<archive::Entry>,cities:Vec<media::City>,viewport:map::Viewport,clusters:Vec<map::Cluster>,
    list:Vec<usize>,matched:Vec<usize>,page:usize,selected:Option<usize>,cluster:Option<usize>,generation:i32,
    loaded:bool,last_ids:Vec<usize>,thumb_generation:Arc<std::sync::atomic::AtomicU64>,
    years:Vec<String>,categories:Vec<String>,
    map_drawn:Option<map::Viewport>,map_rx:Option<Receiver<(map::Viewport,Result<image::RgbaImage>)>>,
}
fn city_data(root:&Path)->Result<Vec<media::City>>{media::local_cities(root)}
fn clear_library_preview(ui:&MainWindow,l:&mut LibraryView){
    l.selected=None;l.generation=l.generation.wrapping_add(1);
    ui.set_library_generation(l.generation);ui.set_library_selected(-1);
    ui.set_library_preview(Image::default());ui.set_library_preview_ready(false);
    ui.set_library_preview_note(tr(ui,"Выберите фотографию","Select a photo").into());
    ui.set_library_photo_info("".into());ui.set_library_photo_path("".into());ui.set_library_has_gps(false);
}
fn db_choices(ui:&MainWindow,s:&State){
    let mut names=vec![slint::SharedString::from(tr(ui,"Все базы","All libraries"))];
    names.extend(s.cfg.library_roots.iter().map(|p|p.as_str().into()));
    ui.set_library_dbs(ModelRc::new(VecModel::from(names)));
    ui.set_library_db_index(s.cfg.library_roots.iter().position(|p|p==&s.cfg.library_active).map_or(0,|i|i as i32+1));
    ui.set_manage_dbs(ModelRc::new(VecModel::from(s.cfg.library_roots.iter().map(|p|slint::SharedString::from(p.as_str())).collect::<Vec<_>>())));
    ui.set_manage_index(if s.cfg.library_roots.is_empty(){-1}else{ui.get_manage_index().clamp(0,s.cfg.library_roots.len() as i32-1)});
}
fn filter_choices(ui:&MainWindow,s:&mut State){
    use chrono::Datelike;
    let l=&mut s.library;
    l.years=l.photos.iter().filter_map(|p|p.record.photo.meta.date.map(|d|d.year().to_string())).collect();
    l.years.sort_unstable_by(|a,b|b.cmp(a));l.years.dedup();
    l.categories=l.photos.iter().map(|p|p.label(ui.get_russian()).to_string()).collect();
    l.categories.sort_unstable();l.categories.dedup();
    let mut y=vec![slint::SharedString::from(tr(ui,"Все годы","All years"))];y.extend(l.years.iter().map(|p|p.as_str().into()));
    let mut c=vec![slint::SharedString::from(tr(ui,"Все категории","All categories"))];c.extend(l.categories.iter().map(|p|p.as_str().into()));
    ui.set_library_years(ModelRc::new(VecModel::from(y)));ui.set_library_categories(ModelRc::new(VecModel::from(c)));
    ui.set_library_year_index(0);ui.set_library_category_index(0);
}
fn image_rgba(im:image::RgbaImage)->Image{
    let(w,h)=im.dimensions();Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(im.as_raw(),w,h))
}
fn library_rows(ui:&MainWindow,s:&mut State){
    let l=&mut s.library;let pages=l.list.len().div_ceil(LIB_PAGE);
    l.page=l.page.min(pages.saturating_sub(1));let ru=ui.get_russian();
    let ids=l.list.iter().skip(l.page*LIB_PAGE).take(LIB_PAGE).copied().collect::<Vec<_>>();
    if ids!=l.last_ids {
        l.last_ids=ids.clone();
        let rows=ids.iter().map(|&i|{
            let e=&l.photos[i];let p=&e.record.photo;
            LibraryRow{idx:i as i32,name:e.rel.file_name().unwrap_or_default().to_string_lossy().into_owned().into(),
                info:format!("{} · {}",p.meta.date.map(|d|d.to_string()).unwrap_or_else(||"—".into()),e.label(ru)).into(),thumbnail:Image::default(),ready:false}
        }).collect::<Vec<_>>();
        ui.set_library_rows(ModelRc::new(VecModel::from(rows)));
        let jobs=ids.iter().map(|&i|{let e=&l.photos[i];(e.root.clone(),e.rel.clone())}).collect::<Vec<_>>();
        let token=l.thumb_generation.clone();let gen=token.fetch_add(1,Ordering::Relaxed).wrapping_add(1);
        let weak=ui.as_weak();std::thread::spawn(move||{
            let mut dbs=std::collections::HashMap::<PathBuf,rusqlite::Connection>::new();
            for (pos,(root,rel)) in jobs.into_iter().enumerate(){
                if token.load(Ordering::Relaxed)!=gen{break;}
                if !dbs.contains_key(&root){if let Ok(Some(c))=archive::open_read(&root){dbs.insert(root.clone(),c);}}
                if let Some(im)=dbs.get(&root).and_then(|db|archive::thumbnail(db,&rel).ok()).and_then(|raw|image::load_from_memory(&raw).ok()){
                    let im=im.to_rgba8();let weak=weak.clone();let token=token.clone();
                    let _=slint::invoke_from_event_loop(move||{
                        if token.load(Ordering::Relaxed)!=gen{return;}
                        if let Some(ui)=weak.upgrade(){let rows=ui.get_library_rows();if let Some(mut row)=rows.row_data(pos){
                            row.thumbnail=image_rgba(im);row.ready=true;rows.set_row_data(pos,row);
                        }}
                    });
                }
            }
        });
    }
    ui.set_library_page_label(format!("{} / {}",if pages==0{0}else{l.page+1},pages).into());
    ui.set_library_prev_page(l.page>0);ui.set_library_next_page(l.page+1<pages);
    let pos=l.selected.and_then(|i|l.list.iter().position(|&n|n==i));
    ui.set_library_nav_label(format!("{} / {}",pos.map_or(0,|n|n+1),l.list.len()).into());
    ui.set_library_prev(pos.is_some_and(|n|n>0));ui.set_library_next(pos.map_or(!l.list.is_empty(),|n|n+1<l.list.len()));
    ui.set_library_list_title(format!("{}: {}",if ui.get_screen()==1{if l.cluster.is_some(){tr(ui,"На метке","At marker")}else{tr(ui,"В области карты","In map view")}}else{tr(ui,"Найдено","Found")},l.list.len()).into());
}
fn library_select(ui:&MainWindow,s:&mut State,i:usize){
    let l=&mut s.library;
    let Some(pos)=l.list.iter().position(|&n|n==i)else{return;};
    let e=l.photos[i].clone();let p=&e.record.photo;l.selected=Some(i);l.page=pos/LIB_PAGE;
    l.generation=l.generation.wrapping_add(1);let generation=l.generation;
    ui.set_library_generation(generation);ui.set_library_selected(i as i32);
    ui.set_library_preview(Image::default());ui.set_library_preview_ready(false);
    ui.set_library_preview_note(tr(ui,"Загрузка снимка…","Loading photo…").into());
    let ru=ui.get_russian();let city=if ru{&p.city_ru}else{&p.city_en};
    let gps=p.meta.gps.filter(|&g|map::valid_gps(g));ui.set_library_has_gps(gps.is_some());
    let gps=gps.map(|(lat,lon)|format!("{lat:.6}, {lon:.6}")).unwrap_or_else(||"—".into());
    ui.set_library_photo_info(format!("{} · {}\nGPS: {}  {}\n{}",p.meta.date.map(|d|d.to_string()).unwrap_or_else(||"—".into()),e.label(ru),gps,city,e.names(ru)).trim_end().into());
    ui.set_library_photo_path(e.path().display().to_string().into());
    let weak=ui.as_weak();
    std::thread::spawn(move||{
        let result=(||->Result<_>{let path=archive::verified_path(&e)?;Ok(media::decode(&path,e.record.photo.meta.orientation)?.thumbnail(2560,1600).to_rgba8())})();
        let _=slint::invoke_from_event_loop(move||{
            if let Some(ui)=weak.upgrade(){if ui.get_screen()!=2&&ui.get_library_generation()==generation{
                match result{Ok(im)=>{ui.set_library_preview(image_rgba(im));ui.set_library_preview_ready(true);},
                    Err(_)=>ui.set_library_preview_note(tr(&ui,"Файл недоступен, изменён или не читается","File unavailable, changed or unreadable").into())}
            }}
        });
    });
    library_rows(ui,s);
}
fn set_library_list(ui:&MainWindow,s:&mut State,ids:Vec<usize>,cluster:Option<usize>){
    let l=&mut s.library;l.cluster=cluster;l.list=ids;l.page=0;
    ui.set_library_selected_cluster(cluster.map_or(-1,|i|i as i32));
    clear_library_preview(ui,l);library_rows(ui,s);
}
fn library_cluster(ui:&MainWindow,s:&mut State,i:Option<usize>){
    let l=&s.library;if i.is_some_and(|n|n>=l.clusters.len()){return;}
    let mut ids=if let Some(n)=i{l.clusters[n].ids.clone()}else{l.clusters.iter().flat_map(|c|c.ids.iter().copied()).collect()};
    let order:std::collections::HashMap<_,_>=l.matched.iter().enumerate().map(|(i,&n)|(n,i)).collect();
    ids.sort_by_key(|id|order.get(id).copied().unwrap_or(usize::MAX));
    set_library_list(ui,s,ids,i);
    if i.is_some(){if let Some(id)=s.library.list.first().copied(){library_select(ui,s,id);}}
}
fn filtered_ids(ui:&MainWindow,s:&State)->Vec<usize>{
    use chrono::Datelike;
    let l=&s.library;let q=ui.get_library_search().to_lowercase();
    let year=l.years.get(ui.get_library_year_index().saturating_sub(1) as usize).filter(|_|ui.get_library_year_index()>0);
    let category=l.categories.get(ui.get_library_category_index().saturating_sub(1) as usize).filter(|_|ui.get_library_category_index()>0);
    let mut ids=l.photos.iter().enumerate().filter_map(|(i,e)|{
        let p=&e.record.photo;
        if year.is_some_and(|y|p.meta.date.map(|d|d.year().to_string()).as_ref()!=Some(y)){return None;}
        if category.is_some_and(|c|e.label(ui.get_russian())!=c){return None;}
        if ui.get_library_gps_only()&&!p.meta.gps.is_some_and(map::valid_gps){return None;}
        let hay=format!("{} {} {} {} {} {} {} {} {}",e.rel.display(),e.root.display(),p.meta.date.map(|d|d.to_string()).unwrap_or_default(),p.city_ru,p.city_en,e.record.category_ru,e.record.category_en,e.record.people_ru,e.record.people_en).to_lowercase();
        q.split_whitespace().all(|t|hay.contains(t)).then_some(i)
    }).collect::<Vec<_>>();
    ids.sort_by(|&a,&b|{
        let a=&l.photos[a];let b=&l.photos[b];let da=a.record.photo.meta.date;let db=b.record.photo.meta.date;
        match ui.get_library_sort(){1=>da.cmp(&db),2=>a.rel.cmp(&b.rel),_=>db.cmp(&da)}.then_with(||a.rel.cmp(&b.rel)).then_with(||a.root.cmp(&b.root))
    });
    ids
}
fn draw_library_map(ui:&MainWindow,s:&mut State){
    let l=&mut s.library;
    if ui.get_screen()!=1{return;}
    if l.map_drawn==Some(l.viewport){ui.set_map_ready(true);return;}
    ui.set_map_ready(false);
    if l.map_rx.is_some(){return;}
    let view=l.viewport;let(tx,rx)=mpsc::channel();l.map_rx=Some(rx);
    std::thread::spawn(move||{let _=tx.send((view,view.render()));});
}
fn poll_library_map(ui:&MainWindow,s:&mut State){
    if let Some(res)=s.library.map_rx.as_ref().map(|rx|rx.try_recv()){
        match res{
            Ok((view,result))=>{
                s.library.map_rx=None;
                match result{Ok(im)=>{s.library.map_drawn=Some(view);ui.set_library_image(image_rgba(im));},Err(e)=>{error(ui,e);return;}}
                draw_library_map(ui,s);
            },
            Err(TryRecvError::Disconnected)=>{s.library.map_rx=None;error(ui,"Map worker stopped");},
            Err(TryRecvError::Empty)=>{}
        }
    }
}
fn update_library_map(ui:&MainWindow,s:&mut State){
    let l=&mut s.library;
    let points=l.matched.iter().filter_map(|&i|l.photos[i].record.photo.meta.gps.filter(|&g|map::valid_gps(g)).map(|g|(i,g))).collect::<Vec<_>>();
    let matched=points.len();
    l.clusters=map::clusters(l.viewport,points);
    let visible=l.clusters.iter().map(|c|c.ids.len()).sum::<usize>();
    ui.set_library_map_summary(format!("{}: {matched} · {}: {visible}",tr(ui,"С GPS по фильтру","GPS matching"),tr(ui,"На карте","In view")).into());
    ui.set_library_zoom(l.viewport.zoom());ui.set_library_scale(format!("{}×",1<<l.viewport.zoom()).into());
    let markers=l.clusters.iter().enumerate().map(|(i,c)|MapMarker{idx:i as i32,x:c.x as f32,y:c.y as f32,label:if c.ids.len()==1{"•".into()}else if c.ids.len()>999{"999+".into()}else{c.ids.len().to_string().into()}}).collect::<Vec<_>>();
    ui.set_library_markers(ModelRc::new(VecModel::from(markers)));
    let labels=map::labels(l.viewport,&l.cities,ui.get_russian(),&l.clusters).into_iter().map(|p|MapLabel{x:p.x as f32,y:p.y as f32,name:p.name.into(),city:p.kind=="city",region:p.kind=="region"}).collect::<Vec<_>>();
    ui.set_map_labels(ModelRc::new(VecModel::from(labels)));
    library_cluster(ui,s,None);draw_library_map(ui,s);
}
fn update_library(ui:&MainWindow,s:&mut State){
    s.library.matched=filtered_ids(ui,s);
    let l=&s.library;let gps=l.photos.iter().filter(|e|e.record.photo.meta.gps.is_some_and(map::valid_gps)).count();let total=l.photos.len();let matched=l.matched.len();
    ui.set_library_summary(if ui.get_russian(){format!("Фото: {total}  ·  С GPS: {gps}  ·  Без GPS: {}  ·  Найдено: {matched}",total-gps)}
        else{format!("Photos: {total}  ·  GPS: {gps}  ·  No GPS: {}  ·  Matching: {matched}",total-gps)}.into());
    ui.set_library_full(false);
    if ui.get_screen()==1{update_library_map(ui,s);}else{set_library_list(ui,s,s.library.matched.clone(),None);}
}
fn selected_roots(cfg:&Config)->Vec<String>{
    cfg.library_roots.iter().filter(|p|cfg.library_active.is_empty()||*p==&cfg.library_active).cloned().collect()
}
struct LoadedLibrary{photos:Vec<archive::Entry>,notes:Vec<String>,partial:bool}
fn load_archives(cfg:&Config,cancel:&AtomicBool,slot:&ProgressSlot)->Result<LoadedLibrary>{
    let mut photos=Vec::new();let mut notes=Vec::new();let mut partial=false;
    for path in selected_roots(cfg){
        ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");
        match archive::load(Path::new(&path),cancel,|p|publish(slot,p)){
            Ok(Some(mut rows))=>photos.append(&mut rows),
            Ok(None)=>{partial=true;notes.push(format!("{} — {}",path,if cfg.russian{"база ещё не создана"}else{"not indexed"}));},
            Err(e)=>{ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");partial=true;notes.push(format!("{path}: {e}"));}
        }
    }
    Ok(LoadedLibrary{photos,notes,partial})
}
fn load_library_job(ui:&MainWindow,s:&mut State,refresh_roots:Vec<String>){
    if s.rx.is_some(){return;}
    if !s.library.loaded{
        s.library.photos.clear();s.library.last_ids.clear();s.library.thumb_generation.fetch_add(1,Ordering::Relaxed);
        ui.set_library_rows(ModelRc::new(VecModel::<LibraryRow>::from(vec![])));
        filter_choices(ui,s);update_library(ui,s);
    }
    let cfg=s.cfg.clone();let root=s.root.clone();let index=!refresh_roots.is_empty();
    begin(ui,s,if index{tr(ui,"Обновление базы","Updating library")}else{tr(ui,"Чтение базы","Reading library")},move|cancel,slot|{
        let mut notes=Vec::new();let mut partial=false;
        if index{
            let db=catalog::open(&root.join("catalog.sqlite3"))?;let cities=city_data(&root)?;
            for path in refresh_roots{
                ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");
                match archive::refresh(Path::new(&path),&db,&cfg,&cities,&cancel,|p|publish(&slot,p)){
                    Ok(st)=>{partial|=st.skipped>0;notes.push(if cfg.russian{format!("Новых/изменённых: {}, из кэша: {}, пропусков: {}, удалено записей: {}",st.indexed,st.reused,st.skipped,st.removed)}else{format!("Indexed: {}, reused: {}, skipped: {}, removed: {}",st.indexed,st.reused,st.skipped,st.removed)});},
                    Err(e)=>{ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");partial=true;notes.push(format!("{path}: {e}"));}
                }
            }
        }
        let mut result=load_archives(&cfg,&cancel,&slot)?;notes.append(&mut result.notes);result.notes=notes;result.partial|=partial;Ok(Outcome::Library(result))
    });
}
fn refresh_after_sort(root:&Path,db:&rusqlite::Connection,cfg:&Config,roots:Vec<PathBuf>,cancel:&AtomicBool,slot:&ProgressSlot)->String{
    if cancel.load(Ordering::Relaxed){return if cfg.russian{"Обновите базу в настройках.".into()}else{"Refresh the library in Settings.".into()};}
    let mut warnings=Vec::new();match city_data(root){
        Ok(cities)=>for path in roots{
            match archive::refresh(&path,db,cfg,&cities,cancel,|p|publish(slot,p)){
                Ok(st) if st.skipped>0=>warnings.push(format!("{}: skipped {}",path.display(),st.skipped)),Ok(_)=>{},
                Err(e)=>warnings.push(format!("{}: {e}",path.display())),
            }
        },
        Err(e)=>warnings.push(e.to_string()),
    }
    warnings.join("; ")
}

fn render_people(ui:&MainWindow,s:&State){
    let ru=ui.get_russian();
    ui.set_people_directory(s.gallery.people.iter().map(|p|format!("{} — {}",p.name,p.group_label(ru))).collect::<Vec<_>>().join("\n").into());
    let Some(p)=s.selected.and_then(|i|s.plan.as_ref()?.photos.get(i))else{return;};
    let old=ui.get_face_rows();
    let rows=p.faces.iter().enumerate().map(|(idx,f)|{
        let person=s.gallery.confirmed(&p.hash,idx);
        let proposal=if person.is_none(){s.gallery.suggest(&p.hash,&f.embedding)}else{None};
        let label=person.map(|p|format!("{} — {}",p.name,p.group_label(ru))).unwrap_or_else(||format!("{} {}",tr(ui,"Лицо","Face"),idx+1));
        let suggestion=proposal.and_then(|m|s.gallery.person(m.person).map(|p|format!("{}: {} ({:.2})",tr(ui,"Вариант","Suggested"),p.name,m.similarity))).unwrap_or_else(||if person.is_some(){tr(ui,"Подтверждено","Confirmed").into()}else{tr(ui,"Не подтверждено","Not confirmed").into()});
        FaceRow{idx:idx as i32,thumbnail:old.row_data(idx).map(|r|r.thumbnail).unwrap_or_default(),label:label.into(),suggestion:suggestion.into(),confirmed:person.is_some()}
    }).collect::<Vec<_>>();
    ui.set_face_rows(ModelRc::new(VecModel::from(rows)));
    ui.set_confirmed_people(s.gallery.names(&p.hash,ru).into());
    ui.set_manual_people(s.gallery.manual_people(&p.hash).iter().map(|p|p.name.as_str()).collect::<Vec<_>>().join(", ").into());
    ui.set_face_note(if !p.face_error.is_empty(){format!("{}: {}",tr(ui,"Ошибка детектора","Detector error"),p.face_error)}
        else if p.faces.is_empty(){tr(ui,"Лица не обнаружены или анализ лиц выключен. Можно отметить человека вручную.","No faces detected or face analysis is disabled. You can tag a person manually.").into()}
        else{format!("{}: {}",tr(ui,"Найдено лиц","Faces detected"),p.faces.len())}.into());
}
fn choose_face(ui:&MainWindow,s:&mut State,index:i32){
    let Some(p)=s.selected.and_then(|i|s.plan.as_ref()?.photos.get(i))else{return;};
    if index<0{
        s.selected_face=None;ui.set_selected_face(-1);ui.set_person_name("".into());ui.set_person_group(3);return;
    }
    let i=index as usize;let Some(face)=p.faces.get(i)else{return;};
    s.selected_face=Some(i);ui.set_selected_face(index);
    let person=s.gallery.confirmed(&p.hash,i).or_else(||s.gallery.suggest(&p.hash,&face.embedding).and_then(|m|s.gallery.person(m.person)));
    ui.set_person_name(person.map(|p|p.name.as_str()).unwrap_or("").into());
    ui.set_person_group(person.map(|p|people::group_index(&p.group)).unwrap_or(3));
}
fn show_photo(ui:&MainWindow,s:&mut State,i:usize,load_image:bool){
    let cfg=read_cfg(ui,s);let Some(p)=s.plan.as_ref().and_then(|p|p.photos.get(i))else{return;};
    s.selected=Some(i);ui.set_selected_index(i as i32);ui.set_has_selection(true);
    ui.set_category_index(cfg.categories.iter().position(|c|c.id==p.category).map(|i|i as i32).unwrap_or(-1));
    let gps=p.meta.gps.filter(|&g|map::valid_gps(g));let gps_text=gps.map(|(a,b)|format!("{a:.6}, {b:.6}")).unwrap_or_else(||"—".into());
    let city=if cfg.russian{&p.city_ru}else{&p.city_en};let relative=operations::relative_path(p,&cfg);
    ui.set_gps_available(gps.is_some());ui.set_gps_text(format!("GPS: {gps_text}  {city}").into());
    ui.set_photo_title(p.path.file_name().unwrap_or_default().to_string_lossy().into_owned().into());
    let cat=cfg.category(&p.category).label(cfg.russian);
    ui.set_photo_summary(format!("{}  ·  {}  ·  {}",p.meta.date.map(|d|d.to_string()).unwrap_or_else(||"—".into()),cat,if city.is_empty(){tr(ui,"Без города","No city")}else{city}).into());
    let best=p.best_category!="unknown"&&!p.best_category.is_empty()&&cfg.categories.iter().any(|c|c.id==p.best_category);
    ui.set_best_label(if best{format!("{}: {}   ({:.3}, Δ {:.3})",tr(ui,"Вариант AI","AI suggestion"),cfg.category(&p.best_category).label(cfg.russian),p.score,p.margin)}else{tr(ui,"Нет предложения AI","No AI suggestion").into()}.into());
    ui.set_can_accept_best(best&&p.category_origin!="manual"&&p.best_category!=p.category);
    let origin=match p.category_origin.as_str(){"manual"=>tr(ui,"Вручную","Manual"),"people"=>tr(ui,"Подтверждённые люди","Confirmed people"),"ai"=>if p.needs_review{tr(ui,"AI: требуется проверка","AI: review suggested")}else{"AI"},_=>tr(ui,"Не определено","Unclassified")};
    let detail=format!("{}: {}\n{}: {} ({})\n{}: {}\nGPS: {}  {}\n{}: {} ({})\n{}\n{}: {}\nCLIP: {:.3} / Δ {:.3}\n{}: {}\nSHA-256: {}\n{}: {}\n{}\n{}\n{}",
        tr(ui,"Файл","File"),p.path.display(),tr(ui,"Дата","Date"),p.meta.date.map(|d|d.to_string()).unwrap_or_else(||"—".into()),p.meta.date_source,
        tr(ui,"Размер","Size"),p.bytes,gps_text,city,tr(ui,"Категория","Category"),cat,origin,ui.get_best_label(),tr(ui,"Люди","People"),s.gallery.names(&p.hash,cfg.russian),p.score,p.margin,
        tr(ui,"Дубликат","Duplicate"),p.duplicate_of.as_ref().map(|p|p.display().to_string()).unwrap_or_else(||"—".into()),p.hash,tr(ui,"Путь результата (до коллизий)","Output path (before collisions)"),relative.display(),p.error,p.ai_error,p.face_error);
    ui.set_detail(detail.into());
    if load_image{
        s.generation=s.generation.wrapping_add(1);let generation=s.generation;ui.set_preview_generation(generation);
        s.selected_face=None;ui.set_selected_face(-1);ui.set_person_name("".into());ui.set_person_group(3);
        ui.set_face_rows(ModelRc::new(VecModel::<FaceRow>::from(vec![])));ui.set_preview(Image::default());ui.set_map_image(Image::default());
        let path=p.path.clone();let orientation=p.meta.orientation;let faces=p.faces.clone();let weak=ui.as_weak();
        std::thread::spawn(move||{
            if let Ok(im)=media::decode(&path,orientation){
                let thumbs=faces.iter().map(|f|{let im=faces::crop(&im,f).to_rgba8();let(w,h)=im.dimensions();(im.into_raw(),w,h)}).collect::<Vec<_>>();
                let preview=im.thumbnail(1600,1200).to_rgba8();let(w,h)=preview.dimensions();let raw=preview.into_raw();
                let _=slint::invoke_from_event_loop(move||{
                    if let Some(ui)=weak.upgrade(){if ui.get_preview_generation()==generation{
                        ui.set_preview(Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&raw,w,h)));
                        let rows=ui.get_face_rows();
                        for (idx,(raw,w,h)) in thumbs.into_iter().enumerate(){if let Some(mut row)=rows.row_data(idx){
                            row.thumbnail=Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&raw,w,h));rows.set_row_data(idx,row);
                        }}
                    }}
                });
            }
        });
    }
    render_people(ui,s);if ui.get_view_tab()==1{render_map(ui,s);}nav_state(ui,s);
}
fn next_visible(visible:&[usize],selected:Option<usize>,delta:i32)->Option<(usize,usize)>{
    let pos=selected.and_then(|i|visible.iter().position(|&n|n==i));
    let next=match pos{Some(i)=>i.checked_add_signed(delta as isize),None if delta>0=>Some(0),_=>None};
    next.and_then(|n|visible.get(n).copied().map(|i|(n,i)))
}
fn navigate(ui:&MainWindow,s:&mut State,delta:i32){
    if let Some((pos,i))=next_visible(&s.visible,s.selected,delta){
        s.page=pos/PAGE;show_photo(ui,s,i,true);refresh(ui,s);
    }
}
fn reload_gallery(ui:&MainWindow,s:&mut State)->Result<()>{
    s.gallery=people::Gallery::load(&catalog::open(&s.root.join("catalog.sqlite3"))?)?;
    if let Some(plan)=s.plan.as_mut(){for p in &mut plan.photos{s.gallery.categorize(p,&s.cfg);}}
    let previous=s.selected;
    refresh(ui,s);
    if let Some(i)=s.selected{show_photo(ui,s,i,false);}
    else if let Some(old)=previous{
        if let Some((pos,i))=s.visible.iter().enumerate().find(|(_,i)|**i>old).or_else(||s.visible.iter().enumerate().last()){
            let (pos,i)=(pos,*i);s.page=pos/PAGE;show_photo(ui,s,i,true);refresh(ui,s);
        }
    }
    Ok(())
}
type ProgressSlot=Arc<Mutex<Option<Progress>>>;
struct Active {
    name:String, started:Instant, stage_started:Instant, updated:Instant,
    current:Progress, slot:ProgressSlot,
}
fn publish(slot:&ProgressSlot,p:Progress){
    *slot.lock().unwrap_or_else(|e|e.into_inner())=Some(p);
}
fn stage_text(ui:&MainWindow,stage:Stage)->&'static str {
    match stage {
        Stage::Preparing=>tr(ui,"Подготовка","Preparing"),
        Stage::Discovering=>tr(ui,"Поиск фотографий","Finding photos"),
        Stage::LoadingAi=>tr(ui,"Загрузка AI в память","Loading AI into memory"),
        Stage::Analyzing=>tr(ui,"Анализ фотографий","Analyzing photos"),
        Stage::IndexingLibrary=>tr(ui,"Индексация базы фотографий","Indexing photo library"),
        Stage::LoadingLibrary=>tr(ui,"Чтение фототеки","Reading photo library"),
        Stage::SavingCatalog=>tr(ui,"Сохранение каталога","Saving catalog"),
        Stage::CheckingModels=>tr(ui,"Проверка моделей и размеров","Checking models and sizes"),
        Stage::Connecting=>tr(ui,"Подключение к серверу","Connecting to server"),
        Stage::Downloading=>tr(ui,"Загрузка файла","Downloading file"),
        Stage::VerifyingModel=>tr(ui,"Проверка скачанного файла","Verifying downloaded file"),
        Stage::Copying=>tr(ui,"Копирование","Copying"),
        Stage::Moving=>tr(ui,"Перемещение","Moving"),
        Stage::Undoing=>tr(ui,"Отмена пакета","Undoing batch"),
        Stage::Finalizing=>tr(ui,"Завершение","Finalizing"),
    }
}
fn duration(seconds:u64)->String{
    format!("{:02}:{:02}:{:02}",seconds/3600,(seconds/60)%60,seconds%60)
}
fn bytes(ui:&MainWindow,n:u64)->String{
    let (value,unit)=if n>=1024*1024*1024{(n as f64/(1024.0*1024.0*1024.0),tr(ui,"ГиБ","GiB"))}
    else if n>=1024*1024{(n as f64/(1024.0*1024.0),tr(ui,"МиБ","MiB"))}
    else if n>=1024{(n as f64/1024.0,tr(ui,"КиБ","KiB"))}
    else{return format!("{n} {}",tr(ui,"Б","B"));};
    format!("{value:.2} {unit}")
}
fn render_active(ui:&MainWindow,active:&mut Active,cancelling:bool){
    let next=active.slot.lock().unwrap_or_else(|e|e.into_inner()).take();
    if let Some(p)=next{
        if p.stage!=active.current.stage{active.stage_started=Instant::now();}
        active.current=p;active.updated=Instant::now();
    }
    let p=&active.current;
    let title=if cancelling {format!("{} — {}",active.name,tr(ui,"Остановка…","Stopping…"))}
        else{format!("{} — {}",active.name,stage_text(ui,p.stage))};
    ui.set_progress_title(title.into());
    ui.set_progress_detail(p.detail.as_str().into());
    let ratio=p.fraction();
    ui.set_progress_indeterminate(ratio.is_none());
    ui.set_progress(ratio.unwrap_or(0.0));
    ui.set_progress_percent(ratio.map(|v|format!("{:.1}%",v*100.0)).unwrap_or_else(||"…".into()).into());
    let phase=(active.started.elapsed().as_millis()%1800) as f32/900.0;
    ui.set_progress_pulse(if phase<=1.0{phase}else{2.0-phase});
    let count=match p.unit{
        Unit::None=>String::new(),
        Unit::Files=>match p.total{
            Some(total)=>format!("{}: {} / {total}",tr(ui,"Файлы","Files"),p.done),
            None=>format!("{}: {}",tr(ui,"Найдено файлов","Files found"),p.done),
        },
        Unit::Bytes=>format!("{}: {} / {}",tr(ui,"Общий объём моделей","All model data"),bytes(ui,p.done),p.total.map(|t|bytes(ui,t)).unwrap_or_else(||"?".into())),
    };
    ui.set_progress_count(count.into());
    let mut metrics=vec![format!("{}: {}",tr(ui,"Прошло","Elapsed"),duration(active.started.elapsed().as_secs()))];
    ui.set_model_progress_visible(p.model.is_some());
    if let Some(model)=&p.model{
        let ratio=fraction(model.done,model.total);
        ui.set_model_progress(ratio.unwrap_or(0.0));
        ui.set_model_indeterminate(ratio.is_none());
        ui.set_model_caption(format!("{} {}/{}: {} / {}{}",tr(ui,"Файл","File"),model.index,model.count,bytes(ui,model.done),model.total.map(|t|bytes(ui,t)).unwrap_or_else(||"?".into()),ratio.map(|r|format!(" ({:.1}%)",r*100.0)).unwrap_or_default()).into());
        metrics.push(format!("{}: {}",tr(ui,"Скачано из сети","Network received"),bytes(ui,model.transferred)));
        let rate=if p.stage==Stage::Downloading&&active.updated.elapsed()<Duration::from_secs(3){model.bytes_per_second.filter(|r|r.is_finite()&&*r>0.0)}else{None};
        metrics.push(format!("{}: {}",tr(ui,"Скорость","Speed"),rate.map(|r|format!("{}/{}",bytes(ui,r as u64),tr(ui,"с","s"))).unwrap_or_else(||"—".into())));
        let overall_eta=rate.and_then(|r|eta_seconds(p.done,p.total,r));
        let file_eta=rate.and_then(|r|eta_seconds(model.done,model.total,r));
        metrics.push(if let Some(t)=overall_eta{format!("{} ≈ {}",tr(ui,"Осталось","Remaining"),duration(t))}
            else if let Some(t)=file_eta{format!("{} ≈ {}",tr(ui,"Осталось для файла","File remaining"),duration(t))}
            else{format!("{}: —",tr(ui,"Осталось","Remaining"))});
        if p.stage==Stage::Downloading&&active.updated.elapsed()>=Duration::from_secs(3){metrics.push(tr(ui,"Ожидание данных…","Waiting for data…").into());}
    }else if p.unit==Unit::Files&&p.total.is_some()&&matches!(p.stage,Stage::Analyzing|Stage::Copying|Stage::Moving|Stage::Undoing|Stage::IndexingLibrary|Stage::LoadingLibrary){
        let elapsed=active.stage_started.elapsed().as_secs_f64();
        let rate=if elapsed>=1.0&&p.done>0{Some(p.done as f64/elapsed)}else{None};
        metrics.push(format!("{}: {}",tr(ui,"Скорость","Speed"),rate.map(|r|format!("{r:.1} {}",tr(ui,"файл/с","files/s"))).unwrap_or_else(||"—".into())));
        metrics.push(format!("{}: {}",tr(ui,"Осталось","Remaining"),rate.and_then(|r|eta_seconds(p.done,p.total,r)).map(|t|format!("≈ {}",duration(t))).unwrap_or_else(||"—".into())));
    }
    ui.set_progress_metrics(metrics.join("  ·  ").into());
}
fn begin(ui:&MainWindow,s:&mut State,name:&str,job:impl FnOnce(Arc<AtomicBool>,ProgressSlot)->Result<Outcome>+Send+'static){
    if s.rx.is_some(){return;}
    let (tx,rx)=mpsc::channel();s.cancel=Arc::new(AtomicBool::new(false));let cancel=s.cancel.clone();s.rx=Some(rx);
    let slot=Arc::new(Mutex::new(None));let now=Instant::now();
    let mut active=Active{name:name.into(),started:now,stage_started:now,updated:now,current:Progress::unknown(Stage::Preparing,""),slot:slot.clone()};
    ui.set_busy(true);ui.set_progress_visible(true);status(ui,tr(ui,"Выполняется…","Working…"));
    render_active(ui,&mut active,false);s.active=Some(active);
    std::thread::spawn(move||{let result=job(cancel,slot).map_err(|e|format!("{e:#}"));let _=tx.send(result);});
}
fn summary(ui:&MainWindow,s:&Summary)->String{if ui.get_russian(){format!("Пакет #{}: выполнено {}, ошибок {}{}",s.batch,s.done,s.failed,if s.cancelled{"; остановлен"}else{""})}else{format!("Batch #{}: done {}, errors {}{}",s.batch,s.done,s.failed,if s.cancelled{"; stopped"}else{""})}}
fn history(ui:&MainWindow,s:&mut State){clear_selection(ui,s);match catalog::open(&s.root.join("catalog.sqlite3")).and_then(|c|catalog::history(&c)){Ok(t)=>ui.set_detail(if t.is_empty(){tr(ui,"Журнал пуст","History is empty").into()}else{t.into()}),Err(e)=>error(ui,e)}}
fn tick(ui:&MainWindow,s:&mut State){
    poll_library_map(ui,s);
    if let Some(active)=s.active.as_mut(){render_active(ui,active,s.cancel.load(Ordering::Relaxed));}
    let result=match s.rx.as_ref().map(|rx|rx.try_recv()){
        None|Some(Err(TryRecvError::Empty))=>return,
        Some(Ok(result))=>result,
        Some(Err(TryRecvError::Disconnected))=>Err("Worker stopped unexpectedly; inspect history".into()),
    };
    s.rx=None;ui.set_busy(false);ui.set_confirm_move(false);
    let active=s.active.take().map(|mut a|{render_active(ui,&mut a,s.cancel.load(Ordering::Relaxed));a});
    let mut completed=false;let mut stopped=false;let mut partial=false;
    match result{
        Ok(Outcome::Scan(p,stats))=>{let n=p.photos.len();s.plan=Some(p);s.stats=Some(stats);s.page=0;clear_selection(ui,s);refresh(ui,s);completed=true;status(ui,format!("{}: {n}",tr(ui,"Анализ завершён","Analysis complete")));},
        Ok(Outcome::Apply(r,warnings))=>{s.library.loaded=false;s.plan=None;s.stats=None;clear_selection(ui,s);refresh(ui,s);history(ui,s);stopped=r.cancelled;partial=r.failed>0||!warnings.is_empty();completed=!stopped&&!partial;status(ui,format!("{} {}",summary(ui,&r),warnings));},
        Ok(Outcome::Undo(r,warnings))=>{s.library.loaded=false;history(ui,s);stopped=r.cancelled;partial=r.failed>0||!warnings.is_empty();completed=!stopped&&!partial;status(ui,format!("{} {}",summary(ui,&r),warnings));},
        Ok(Outcome::Library(result))=>{
            s.library.photos=result.photos;s.library.loaded=true;s.library.last_ids.clear();
            ui.set_library_rows(ModelRc::new(VecModel::<LibraryRow>::from(vec![])));
            s.library.thumb_generation.fetch_add(1,Ordering::Relaxed);
            filter_choices(ui,s);update_library(ui,s);partial=result.partial;completed=!partial;ui.set_progress_visible(false);
            let notes=if result.notes.is_empty(){tr(ui,"Базы открыты. Повторная индексация не требуется.","Databases opened. No reindexing required.").to_owned()}else{result.notes.join(" | ")};
            status(ui,notes);
        },
        Ok(Outcome::Download)=>{completed=true;status(ui,tr(ui,"Модели готовы. Анализ работает офлайн.","Models ready. Analysis works offline."));},
        Err(e)=>{stopped=s.cancel.load(Ordering::Relaxed)&&e=="Cancelled";if stopped{status(ui,tr(ui,"Операция остановлена","Operation stopped"));}else{error(ui,e);}}
    }
    ui.set_progress_indeterminate(false);ui.set_model_indeterminate(false);ui.set_model_progress_visible(false);
    let final_state=if stopped{tr(ui,"Остановлено","Stopped")}else if partial{tr(ui,"Завершено с ошибками","Finished with errors")}else if completed{tr(ui,"Готово","Complete")}else{tr(ui,"Ошибка","Error")};
    if completed{ui.set_progress(1.0);ui.set_progress_percent("100%".into());}
    if let Some(a)=active{
        if !completed&&a.current.fraction().is_none(){ui.set_progress_percent("—".into());}
        ui.set_progress_title(format!("{} — {final_state}",a.name).into());
        let mut metrics=format!("{}: {}",tr(ui,"Прошло","Elapsed"),duration(a.started.elapsed().as_secs()));
        if let Some(model)=a.current.model{metrics.push_str(&format!("  ·  {}: {}",tr(ui,"Скачано из сети","Network received"),bytes(ui,model.transferred)));}
        ui.set_progress_metrics(metrics.into());
    }
}
fn app()->Result<()> {
    let root=config::data_root()?;let lock=OpenOptions::new().read(true).write(true).create(true).truncate(false).open(root.join("app.lock"))?;
    fs2::FileExt::try_lock_exclusive(&lock).context("Another PhotoSort AI instance is running")?;
    let cfg=Config::load(&root)?;let mut db=catalog::open(&root.join("catalog.sqlite3"))?;
    let gallery=people::Gallery::load(&db)?;let mut plan=catalog::load_plan(&db)?;let stats=catalog::load_scan_stats(&db)?;
    if let Some(p)=plan.as_mut(){catalog::seed_library(&mut db,p)?;for row in &mut p.photos{gallery.categorize(row,&cfg);}}drop(db);
    if !root.join("cities.csv").exists(){fs::write(root.join("cities.csv"),include_str!("../assets/cities.csv"))?;}
    let ui=MainWindow::new()?;ui.set_russian(cfg.russian);ui.set_theme_mode(cfg.theme.index());if cfg.theme!=Theme::System{ui.invoke_apply_theme();}ui.set_source(cfg.source.as_str().into());ui.set_destination(cfg.destination.as_str().into());ui.set_use_ai(cfg.ai&&cfg!(feature="ai"));ui.set_ai_available(cfg!(feature="ai"));ui.set_use_faces(cfg.face_ai&&cfg!(feature="ai"));ui.set_confidence_mode(cfg.confidence.index());ui.set_month(cfg.month);ui.set_cities(cfg.cities);ui.set_use_mtime(cfg.use_mtime);
    let cities=city_data(&root).unwrap_or_else(|_|media::parse_cities(include_str!("../assets/cities.csv")).unwrap_or_default());
    let state=Rc::new(RefCell::new(State{root,cfg,plan,page:0,selected:None,visible:Vec::new(),library:LibraryView{cities,..Default::default()},gallery,stats,selected_face:None,generation:0,rx:None,active:None,cancel:Arc::new(AtomicBool::new(false)),_lock:lock}));
    {let mut s=state.borrow_mut();refresh(&ui,&mut s);db_choices(&ui,&s);filter_choices(&ui,&mut s);update_library(&ui,&mut s);
    if !s.cfg.library_roots.is_empty(){load_library_job(&ui,&mut s,vec![]);}else{status(&ui,tr(&ui,"Подключите базу фотографий в настройках.","Connect a photo library in Settings."));}}
    // All UI callbacks execute on the Slint event loop; workers own only Send data.
    macro_rules! cb {($method:ident, |$u:ident,$s:ident $(,$arg:ident)*| $body:block)=>{{let weak=ui.as_weak();let shared=state.clone();ui.$method(move|$($arg),*|{if let Some($u)=weak.upgrade(){#[allow(unused_mut, unused_variables)] let mut $s=shared.borrow_mut();$body}});}}}
    cb!(on_library_tab,|u,s,screen|{
        u.set_screen(screen.clamp(0,2));u.set_library_full(false);
        if screen!=2{if !s.library.loaded&&!s.cfg.library_roots.is_empty(){load_library_job(&u,&mut s,vec![]);}else{update_library(&u,&mut s);}}
    });
    cb!(on_library_db,|u,s,index|{
        let mut cfg=s.cfg.clone();cfg.library_active=if index>0{cfg.library_roots.get(index as usize-1).cloned().unwrap_or_default()}else{String::new()};
        match cfg.save(&s.root){Ok(())=>{s.cfg=cfg;s.library.loaded=false;db_choices(&u,&s);load_library_job(&u,&mut s,vec![]);},Err(e)=>error(&u,e)}
    });
    cb!(on_library_add,|u,s|{
        if let Some(folder)=rfd::FileDialog::new().pick_folder(){
            let result=(||->Result<(Config,String,bool)>{
                let mut cfg=s.cfg.clone();cfg.register_library(&folder)?;
                let path=folder.canonicalize()?.to_string_lossy().into_owned();
                let registered=cfg.library_roots.iter().find(|r|Path::new(r).canonicalize().is_ok_and(|p|p==Path::new(&path))).cloned().unwrap_or(path);
                let exists=archive::open_read(Path::new(&registered))?.is_some();
                cfg.library_active=registered.clone();cfg.save(&s.root)?;Ok((cfg,registered,exists))
            })();
            match result{Ok((cfg,path,exists))=>{s.cfg=cfg;db_choices(&u,&s);u.set_manage_index(s.cfg.library_roots.iter().position(|p|p==&path).unwrap_or(0) as i32);
                s.library.loaded=false;load_library_job(&u,&mut s,if exists{vec![]}else{vec![path]});},Err(e)=>error(&u,e)}
        }
    });
    cb!(on_library_remove,|u,s|{
        let i=u.get_manage_index();if i<0{return;}let mut cfg=s.cfg.clone();
        if (i as usize)<cfg.library_roots.len(){let path=cfg.library_roots.remove(i as usize);if cfg.library_active==path{cfg.library_active.clear();}
            match cfg.save(&s.root){Ok(())=>{s.cfg=cfg;db_choices(&u,&s);s.library.loaded=false;load_library_job(&u,&mut s,vec![]);},Err(e)=>error(&u,e)}}
    });
    cb!(on_library_refresh,|u,s,all|{
        let roots=if all{s.cfg.library_roots.clone()}else{s.cfg.library_roots.get(u.get_manage_index().max(0) as usize).cloned().into_iter().collect()};
        load_library_job(&u,&mut s,roots);
    });
    cb!(on_import_cities,|u,s|{
        if let Some(path)=rfd::FileDialog::new().add_filter("CSV",&["csv"]).pick_file(){
            let result=(||->Result<()>{use std::io::Write;let raw=fs::read_to_string(&path)?;let cities=media::parse_cities(&raw)?;ensure!(!cities.is_empty(),"Empty city file");
                let mut tmp=tempfile::NamedTempFile::new_in(&s.root)?;tmp.write_all(raw.as_bytes())?;tmp.as_file().sync_all()?;tmp.persist(s.root.join("cities.csv")).map_err(|e|e.error)?;
                s.library.cities=city_data(&s.root)?;Ok(())})();
            match result{Ok(())=>status(&u,tr(&u,"Города импортированы. Обновите базы для поиска новых городов.","Cities imported. Refresh libraries to update city search.")),Err(e)=>error(&u,e)}
        }
    });
    cb!(on_library_filter,|u,s|{update_library(&u,&mut s);});
    cb!(on_library_reset,|u,s|{s.library.viewport=map::Viewport::default();update_library_map(&u,&mut s);});
    cb!(on_library_move,|u,s,x,y,z|{s.library.viewport.pan(x as f64*0.35,y as f64*0.35);s.library.viewport.zoom_by(z);update_library_map(&u,&mut s);});
    cb!(on_library_focus,|u,s,x,y|{s.library.viewport.focus(x as f64,y as f64,1);update_library_map(&u,&mut s);});
    cb!(on_library_wheel,|u,s,x,y,d|{s.library.viewport.zoom_at(x as f64,y as f64,d);update_library_map(&u,&mut s);});
    cb!(on_library_drag,|u,s,x,y|{s.library.viewport.pan(-(x as f64),-(y as f64));update_library_map(&u,&mut s);});
    cb!(on_library_cluster,|u,s,i|{library_cluster(&u,&mut s,usize::try_from(i).ok());});
    cb!(on_library_zoom_cluster,|u,s|{
        if let Some((x,y))=s.library.cluster.and_then(|i|s.library.clusters.get(i).map(|c|(c.x,c.y))){
            s.library.viewport.focus(x,y,1);update_library_map(&u,&mut s);
        }
    });
    cb!(on_library_page,|u,s,delta|{
        s.library.page=s.library.page.saturating_add_signed(delta as isize);
        library_rows(&u,&mut s);if let Some(i)=s.library.list.get(s.library.page*LIB_PAGE).copied(){library_select(&u,&mut s,i);}
    });
    cb!(on_library_navigate,|u,s,d|{if let Some((_,i))=next_visible(&s.library.list,s.library.selected,d){library_select(&u,&mut s,i);}});
    cb!(on_library_choose,|u,s,i|{if i>=0{library_select(&u,&mut s,i as usize);}});
    cb!(on_library_show_location,|u,s|{
        if let Some(id)=s.library.selected{
            if let Some((x,y))=s.library.photos.get(id).and_then(|e|e.record.photo.meta.gps).and_then(map::project){
                u.set_screen(1);u.set_library_full(false);s.library.viewport=map::Viewport::default();s.library.viewport.focus(x,y,4);update_library(&u,&mut s);
                if let Some(i)=s.library.clusters.iter().position(|c|c.ids.contains(&id)){library_cluster(&u,&mut s,Some(i));if s.library.selected!=Some(id){library_select(&u,&mut s,id);}}
            }
        }
    });
    cb!(on_pick_source,|u,s|{if let Some(p)=rfd::FileDialog::new().pick_folder(){u.set_source(p.to_string_lossy().into_owned().into());}});
    cb!(on_pick_destination,|u,s|{if let Some(p)=rfd::FileDialog::new().pick_folder(){u.set_destination(p.to_string_lossy().into_owned().into());}});
    cb!(on_language_changed,|u,s|{u.set_progress_visible(false);if let Err(e)=save_cfg(&u,&mut s){error(&u,e);}refresh(&u,&mut s);db_choices(&u,&s);filter_choices(&u,&mut s);s.library.last_ids.clear();if u.get_screen()!=2{update_library(&u,&mut s);}else if let Some(i)=s.selected{show_photo(&u,&mut s,i,false);}});
    cb!(on_theme_changed,|u,s|{
        let mut cfg=s.cfg.clone();cfg.theme=Theme::from_index(u.get_theme_mode());
        // Changing appearance must not commit unrelated unsaved folder/settings edits.
        match cfg.save(&s.root){Ok(())=>s.cfg=cfg,Err(e)=>error(&u,e)}
    });
    cb!(on_save_settings,|u,s|{match save_cfg(&u,&mut s){Ok(_)=>{refresh(&u,&mut s);if let Some(i)=s.selected{show_photo(&u,&mut s,i,false);}status(&u,tr(&u,"Настройки сохранены","Settings saved"));},Err(e)=>error(&u,e)}});
    cb!(on_layout_changed,|u,s|{if let Some(i)=s.selected{show_photo(&u,&mut s,i,false);}});
    cb!(on_download_models,|u,s|{let dir=s.root.join("models");begin(&u,&mut s,tr(&u,"AI-модели","AI models"),move|cancel,slot|{ai::download_with_progress(&dir,&cancel,|p|publish(&slot,p))?;Ok(Outcome::Download)});});
    cb!(on_scan,|u,s|{let cfg=match save_cfg(&u,&mut s){Ok(c)=>c,Err(e)=>{error(&u,e);return;}};let root=s.root.clone();begin(&u,&mut s,tr(&u,"Анализ","Analysis"),move|cancel,slot|{let (p,stats)=scan::run_detailed(&cfg,&root,&cancel,|p|publish(&slot,p))?;ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");publish(&slot,Progress::unknown(Stage::SavingCatalog,"catalog.sqlite3"));let mut db=catalog::open(&root.join("catalog.sqlite3"))?;catalog::save_scan(&mut db,&p,stats)?;Ok(Outcome::Scan(p,stats))});});
    cb!(on_cancel,|u,s|{s.cancel.store(true,Ordering::Relaxed);status(&u,tr(&u,"Остановка после текущей операции…","Stopping after current operation…"));});
    cb!(on_apply,|u,s|{let result=(||->Result<(Config,Plan,Mode)>{let mut cfg=save_cfg(&u,&mut s)?;let p=s.plan.clone().context("Analyze first")?;let (a,b)=scan::roots(Path::new(&cfg.source),Path::new(&cfg.destination))?;ensure!(a==p.source&&b==p.destination,"Folders changed; analyze again");cfg.register_library(&b)?;cfg.save(&s.root)?;s.cfg=cfg.clone();db_choices(&u,&s);let mode=if u.get_move_mode(){ensure!(u.get_confirm_move(),"Confirm move");Mode::Move}else{Mode::Copy};Ok((cfg,p,mode))})();
        match result{Ok((cfg,p,mode))=>{let root=s.root.clone();begin(&u,&mut s,if mode==Mode::Move{tr(&u,"Перемещение файлов","Moving files")}else{tr(&u,"Копирование файлов","Copying files")},move|cancel,slot|{let mut db=catalog::open(&root.join("catalog.sqlite3"))?;let r=operations::apply_with_progress(&db,&p,&cfg,mode,&cancel,|p|publish(&slot,p))?;catalog::clear_plan(&mut db)?;let mut affected=archive::affected_roots(&db,r.batch,&cfg.library_roots).unwrap_or_default();if !affected.contains(&p.destination){affected.push(p.destination.clone());}let warn=refresh_after_sort(&root,&db,&cfg,affected,&cancel,&slot);Ok(Outcome::Apply(r,warn))});},Err(e)=>error(&u,e)}});
    cb!(on_undo,|u,s|{let root=s.root.clone();let cfg=s.cfg.clone();begin(&u,&mut s,tr(&u,"Отмена операций","Undo operations"),move|cancel,slot|{let db=catalog::open(&root.join("catalog.sqlite3"))?;let r=operations::undo_last_with_progress(&db,&cancel,|p|publish(&slot,p))?;let roots=archive::affected_roots(&db,r.batch,&cfg.library_roots)?;let warn=refresh_after_sort(&root,&db,&cfg,roots,&cancel,&slot);Ok(Outcome::Undo(r,warn))});});
    cb!(on_history,|u,s|{history(&u,&mut s);});
    cb!(on_open_data,|u,s|{#[cfg(windows)] let result=std::process::Command::new("explorer.exe").arg(&s.root).spawn();#[cfg(not(windows))] let result=std::process::Command::new("xdg-open").arg(&s.root).spawn();if let Err(e)=result{error(&u,e);}});
    cb!(on_filter,|u,s|{s.page=0;refresh(&u,&mut s);});
    cb!(on_page,|u,s,delta|{
        s.page=s.page.saturating_add_signed(delta as isize);refresh(&u,&mut s);
        if let Some(i)=s.visible.get(s.page*PAGE).copied(){show_photo(&u,&mut s,i,true);refresh(&u,&mut s);}
    });
    cb!(on_navigate,|u,s,delta|{navigate(&u,&mut s,delta);});
    cb!(on_view_changed,|u,s|{if u.get_view_tab()==1{render_map(&u,&s);}});
    cb!(on_map_changed,|u,s|{render_map(&u,&s);});
    cb!(on_dismiss_progress,|u,s|{u.set_progress_visible(false);});
    cb!(on_download_faces,|u,s|{let dir=s.root.join("models");begin(&u,&mut s,tr(&u,"Модели лиц","Face models"),move|cancel,slot|{faces::download_with_progress(&dir,&cancel,|p|publish(&slot,p))?;Ok(Outcome::Download)});});
    cb!(on_choose_face,|u,s,i|{choose_face(&u,&mut s,i);});
    cb!(on_confirm_person,|u,s|{
        let result=(||->Result<()>{
            let p=s.selected.and_then(|i|s.plan.as_ref()?.photos.get(i)).context("Select a photo")?;
            let face=s.selected_face.and_then(|i|p.faces.get(i).map(|f|(i,f)));
            let mut db=catalog::open(&s.root.join("catalog.sqlite3"))?;
            people::confirm(&mut db,&p.hash,face,u.get_person_name().as_str(),people::group_id(u.get_person_group()))?;
            reload_gallery(&u,&mut s)
        })();
        match result{Ok(())=>status(&u,tr(&u,"Человек подтверждён. Данные сохранены локально.","Person confirmed. Data saved locally.")),Err(e)=>error(&u,e)}
    });
    cb!(on_remove_person,|u,s|{
        let result=(||->Result<()>{
            let p=s.selected.and_then(|i|s.plan.as_ref()?.photos.get(i)).context("Select a photo")?;
            let db=catalog::open(&s.root.join("catalog.sqlite3"))?;
            if let Some(i)=s.selected_face{people::remove_face(&db,&p.hash,i)?;}else{people::remove_tag(&db,&p.hash,u.get_person_name().as_str())?;}
            reload_gallery(&u,&mut s)
        })();
        match result{Ok(())=>{choose_face(&u,&mut s,-1);status(&u,tr(&u,"Отметка удалена","Tag removed"));},Err(e)=>error(&u,e)}
    });
    cb!(on_update_group,|u,s|{
        let result=catalog::open(&s.root.join("catalog.sqlite3")).and_then(|db|people::update_group(&db,u.get_person_name().as_str(),people::group_id(u.get_person_group()))).and_then(|_|reload_gallery(&u,&mut s));
        match result{Ok(())=>status(&u,tr(&u,"Группа человека обновлена","Person group updated")),Err(e)=>error(&u,e)}
    });
    cb!(on_choose,|u,s,i|{if i>=0{show_photo(&u,&mut s,i as usize,true);refresh(&u,&mut s);}});
    cb!(on_toggle_photo,|u,s,i,value|{let dbpath=s.root.join("catalog.sqlite3");if let Some(p)=s.plan.as_mut().and_then(|p|p.photos.get_mut(i as usize)){if p.error.is_empty(){let old=p.selected;p.selected=value;if let Err(e)=catalog::open(&dbpath).and_then(|db|catalog::update_photo(&db,i as usize,p)){p.selected=old;error(&u,e);}}}refresh(&u,&mut s);});
    cb!(on_toggle_all,|u,s,value|{let dbpath=s.root.join("catalog.sqlite3");if let Some(p)=s.plan.as_mut(){let mut next=p.clone();for row in &mut next.photos{row.selected=value&&row.error.is_empty();}match catalog::open(&dbpath).and_then(|mut db|catalog::save_plan(&mut db,&next)){Ok(())=>*p=next,Err(e)=>error(&u,e)}}refresh(&u,&mut s);});
    cb!(on_edit_category,|u,s|{
        let result=(||->Result<()>{
            let idx=u.get_category_index();ensure!(idx>=0,"Select a category");
            let id=s.cfg.categories.get(idx as usize).context("Unknown category")?.id.clone();
            let p=s.selected.and_then(|i|s.plan.as_ref()?.photos.get(i)).context("Select a photo")?;
            people::set_category(&catalog::open(&s.root.join("catalog.sqlite3"))?,&p.hash,Some(&id))?;
            reload_gallery(&u,&mut s)
        })();
        match result{Ok(())=>status(&u,tr(&u,"Категория сохранена","Category saved")),Err(e)=>error(&u,e)}
    });
    cb!(on_accept_best,|u,s|{
        let result=(||->Result<()>{
            let p=s.selected.and_then(|i|s.plan.as_ref()?.photos.get(i)).context("Select a photo")?;
            ensure!(p.best_category!="unknown"&&s.cfg.categories.iter().any(|c|c.id==p.best_category),"No AI suggestion");
            people::set_category(&catalog::open(&s.root.join("catalog.sqlite3"))?,&p.hash,Some(&p.best_category))?;
            reload_gallery(&u,&mut s)
        })();if let Err(e)=result{error(&u,e);}
    });
    cb!(on_reset_category,|u,s|{
        let result=(||->Result<()>{
            let p=s.selected.and_then(|i|s.plan.as_ref()?.photos.get(i)).context("Select a photo")?;
            people::set_category(&catalog::open(&s.root.join("catalog.sqlite3"))?,&p.hash,None)?;
            reload_gallery(&u,&mut s)
        })();if let Err(e)=result{error(&u,e);}
    });
    cb!(on_add_category,|u,s|{let mut cfg=read_cfg(&u,&s);let mut n=1;while cfg.categories.iter().any(|c|c.id==format!("custom_{n}")){n+=1;}cfg.categories.push(Category{id:format!("custom_{n}"),ru:u.get_custom_ru().to_string().trim().into(),en:u.get_custom_en().to_string().trim().into(),prompt:u.get_custom_prompt().to_string().trim().into()});match cfg.save(&s.root){Ok(())=>{s.cfg=cfg;u.set_custom_ru("".into());u.set_custom_en("".into());u.set_custom_prompt("".into());refresh(&u,&mut s);status(&u,tr(&u,"Категория добавлена. Для AI повторите анализ.","Category added. Analyze again for AI."));},Err(e)=>error(&u,e)}});
    let timer=slint::Timer::default();let weak=ui.as_weak();let shared=state.clone();timer.start(slint::TimerMode::Repeated,Duration::from_millis(75),move||{if let Some(u)=weak.upgrade(){tick(&u,&mut shared.borrow_mut());}});
    // Closing while a worker is active could interrupt a journal update. Keep the window open.
    let weak=ui.as_weak();let shared=state.clone();ui.window().on_close_requested(move||{if shared.borrow().rx.is_some(){if let Some(u)=weak.upgrade(){status(&u,tr(&u,"Сначала остановите операцию и дождитесь завершения.","Stop the operation and wait before closing."));}slint::CloseRequestResponse::KeepWindowShown}else{slint::CloseRequestResponse::HideWindow}});
    ui.run()?;Ok(())
}
fn main(){if let Err(e)=app(){let msg=format!("{e:#}");let _=rfd::MessageDialog::new().set_title("PhotoSort AI").set_description(&msg).set_level(rfd::MessageLevel::Error).show();}}

#[cfg(test)]
mod ui_tests{
    use super::*;
    use slint::platform::{Platform,WindowAdapter,software_renderer::{MinimalSoftwareWindow,RepaintBufferType}};
    #[test]
    fn navigation_respects_filters_and_crosses_pages(){
        let filtered=(0..205).map(|i|i*2+1).collect::<Vec<_>>();
        assert_eq!(next_visible(&filtered,None,1),Some((0,1)));
        assert_eq!(next_visible(&filtered,Some(199),1),Some((100,201)));
        assert_eq!(next_visible(&filtered,Some(201),-1),Some((99,199)));
        assert_eq!(next_visible(&filtered,Some(1),-1),None);
        assert_eq!(next_visible(&filtered,Some(409),1),None);
    }
    struct TestPlatform(Rc<MinimalSoftwareWindow>);
    impl Platform for TestPlatform{
        fn create_window_adapter(&self)->std::result::Result<Rc<dyn WindowAdapter>,slint::PlatformError>{Ok(self.0.clone())}
    }
    #[test]
    #[ignore = "requires installed system TTF fonts for headless software rendering"]
    fn render_wide_and_compact_views(){
        let window=MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        slint::platform::set_platform(Box::new(TestPlatform(window.clone()))).unwrap();
        let ui=MainWindow::new().unwrap();
        ui.set_theme_mode(2);ui.invoke_apply_theme();ui.set_russian(true);
        ui.set_source("D:/Фото".into());ui.set_destination("D:/Фотоархив".into());
        ui.set_has_plan(true);ui.set_has_chosen(true);ui.set_has_selection(true);
        ui.set_selected_index(0);ui.set_can_next(true);ui.set_nav_label("1 / 120".into());
        ui.set_counts("Всего: 120  |  Выбрано: 120  |  Дубли: 3  |  Не определено: 7  |  Сомнительные: 8  |  Ошибки: 0".into());
        ui.set_scan_summary("Папки: 15  ·  Другие файлы: 3  ·  Пропуски: 0  ·  Фото с лицами на проверку: 15".into());
        ui.set_page_label("1 / 2 · 120".into());ui.set_can_next_page(true);
        let rows=(0..100).map(|i|PhotoRow{idx:i,name:format!("IMG_20240229_{i:03}.jpg").into(),folder:"2024/Путешествие/День 1".into(),date:"2024-02-29".into(),category:"Путешествия ?".into(),duplicate:"—".into(),selected:true,problem:false,warning:false}).collect::<Vec<_>>();
        ui.set_rows(ModelRc::new(VecModel::from(rows)));
        ui.set_photo_title("IMG_20240229_000.jpg".into());ui.set_photo_summary("2024-02-29 · Путешествия · Москва".into());
        ui.set_category_names(ModelRc::new(VecModel::from(vec![slint::SharedString::from("Путешествия"),"Люди".into(),"Кошки".into()])));
        ui.set_category_index(0);ui.set_best_label("Вариант AI: Путешествия  (0.230, Δ 0.015)".into());
        let im=image::RgbImage::from_fn(640,480,|x,y|image::Rgb([(x/3) as u8,(y/2) as u8,100]));
        let im=image::DynamicImage::ImageRgb8(im).to_rgba8();
        let (w,h)=im.dimensions();ui.set_preview(Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(im.as_raw(),w,h)));
        let map=map::render((55.75,37.62),2).unwrap();let(w,h)=map.dimensions();
        ui.set_map_image(Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(map.as_raw(),w,h)));
        ui.set_gps_available(true);ui.set_map_zoom(2);ui.set_gps_text("GPS: 55.750000, 37.620000  Москва".into());ui.set_detail("EXIF GPS: 55.750000, 37.620000\nCLIP: 0.230".into());
        ui.set_face_note("Найдено лиц: 2".into());ui.set_confirmed_people("Алиса (Семья)".into());ui.set_people_directory("Алиса — Семья\nБорис — Друзья".into());
        ui.set_face_rows(ModelRc::new(VecModel::from(vec![FaceRow{idx:0,thumbnail:ui.get_preview(),label:"Алиса — Семья".into(),suggestion:"Подтверждено".into(),confirmed:true},FaceRow{idx:1,thumbnail:ui.get_preview(),label:"Лицо 2".into(),suggestion:"Вариант: Борис (0.72)".into(),confirmed:false}])));
        let output=std::env::var_os("PHOTOSORT_UI_SNAPSHOTS").map(PathBuf::from);
        let mut view=map::Viewport::default();view.focus(0.69,0.26,3);let im=view.render().unwrap();let(w,h)=im.dimensions();
        ui.set_library_image(Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(im.as_raw(),w,h)));ui.set_map_ready(true);
        let points=[(0,(55.75,37.62)),(1,(55.71,37.60)),(2,(48.85,2.35)),(3,(48.86,2.36)),(4,(40.71,-74.01)),(5,(-33.87,151.21)),(6,(35.67,139.65))];
        let clusters=map::clusters(view,points);
        let cities=media::local_cities(Path::new(".")).unwrap();
        ui.set_map_labels(ModelRc::new(VecModel::from(map::labels(view,&cities,true,&clusters).into_iter().map(|p|MapLabel{x:p.x as f32,y:p.y as f32,name:p.name.into(),city:p.kind=="city",region:p.kind=="region"}).collect::<Vec<_>>())));
        ui.set_library_zoom(view.zoom());ui.set_library_markers(ModelRc::new(VecModel::from(clusters.iter().enumerate().map(|(i,c)|MapMarker{idx:i as i32,x:c.x as f32,y:c.y as f32,label:if c.ids.len()==1{"•".into()}else{c.ids.len().to_string().into()}}).collect::<Vec<_>>())));
        ui.set_library_rows(ModelRc::new(VecModel::from((0..24).map(|i|LibraryRow{idx:i,name:format!("IMG_20240229_{i:03}.jpg").into(),info:"2024-02-29 · Путешествия".into(),thumbnail:ui.get_preview(),ready:true}).collect::<Vec<_>>())));
        ui.set_library_summary("Фото: 120 · С GPS: 90 · Без GPS: 30 · Найдено: 120".into());
        ui.set_library_map_summary("С GPS по фильтру: 90 · На карте: 90".into());
        ui.set_library_dbs(ModelRc::new(VecModel::from(vec![slint::SharedString::from("Все базы"),"D:/Фотоархив".into()])));
        ui.set_manage_dbs(ModelRc::new(VecModel::from(vec![slint::SharedString::from("D:/Фотоархив"),"E:/Семейный архив".into()])));
        ui.set_manage_index(0);
        ui.set_library_years(ModelRc::new(VecModel::from(vec![slint::SharedString::from("Все годы"),"2024".into()])));
        ui.set_library_categories(ModelRc::new(VecModel::from(vec![slint::SharedString::from("Все категории"),"Путешествия".into()])));
        ui.set_library_has_gps(true);
        ui.set_library_list_title("На метке: 2".into());ui.set_library_selected_cluster(0);ui.set_library_selected(0);ui.set_library_scale("8×".into());
        ui.set_library_page_label("1 / 1".into());ui.set_library_nav_label("1 / 2".into());ui.set_library_next(true);
        ui.set_library_preview(ui.get_preview());ui.set_library_preview_ready(true);
        ui.set_library_photo_info("2024-02-29 · Путешествия\nGPS: 55.750000, 37.620000  Москва".into());
        ui.set_library_photo_path("D:/Фото/2024/IMG_20240229_000.jpg".into());
        for (width,height) in [(1920,1080),(1280,800),(1120,720)]{
            window.set_size(slint::PhysicalSize::new(width,height));ui.show().unwrap();
            for (screen,full,view_name) in [(0,false,"gallery"),(0,true,"viewer"),(1,false,"map"),(2,false,"settings")]{
                ui.set_screen(screen);ui.set_library_full(full);ui.set_settings_section(0);
                for theme in [2,1]{
                    ui.set_theme_mode(theme);ui.invoke_apply_theme();slint::platform::update_timers_and_animations();
                    let mut buffer=vec![slint::Rgb8Pixel::default();width as usize*height as usize];
                    window.request_redraw();
                    assert!(window.draw_if_needed(|r|{r.render(&mut buffer,width as usize);}));
                    assert!(buffer.iter().any(|p|p.r!=buffer[0].r||p.g!=buffer[0].g||p.b!=buffer[0].b));
                    if let Some(dir)=&output{fs::create_dir_all(dir).unwrap();
                        let rgb=buffer.iter().flat_map(|p|[p.r,p.g,p.b]).collect::<Vec<_>>();
                        image::save_buffer(dir.join(format!("{width}x{height}_{view_name}_{theme}.png")),&rgb,width,height,image::ColorType::Rgb8).unwrap();
                    }
                }
            }
        }
        // Exercise actual Slint pointer routing, not only projection math.
        use slint::platform::{WindowEvent,PointerEventButton};
        let wheel=Rc::new(std::cell::Cell::new(0));let seen=wheel.clone();
        ui.on_library_wheel(move|_,_,d|seen.set(d));
        let drag=Rc::new(std::cell::Cell::new(0));let seen=drag.clone();
        ui.on_library_drag(move|_,_|seen.set(seen.get()+1));
        ui.set_screen(1);ui.set_library_full(false);
        slint::platform::update_timers_and_animations();window.request_redraw();
        let mut buffer=vec![slint::Rgb8Pixel::default();1120*720];
        window.draw_if_needed(|r|{r.render(&mut buffer,1120);});
        let pos=slint::LogicalPosition::new(300.,430.);
        ui.window().dispatch_event(WindowEvent::PointerScrolled{position:pos,delta_x:0.,delta_y:120.});
        assert_eq!(wheel.get(),1);
        ui.window().dispatch_event(WindowEvent::PointerScrolled{position:pos,delta_x:0.,delta_y:-120.});
        assert_eq!(wheel.get(),-1);
        ui.window().dispatch_event(WindowEvent::PointerPressed{position:pos,button:PointerEventButton::Left});
        let pos2=slint::LogicalPosition::new(410.,455.);
        ui.window().dispatch_event(WindowEvent::PointerMoved{position:pos2});
        ui.window().dispatch_event(WindowEvent::PointerReleased{position:pos2,button:PointerEventButton::Left});
        assert!(drag.get()>0);
        ui.set_screen(2);ui.set_settings_section(1);ui.set_theme_mode(2);ui.invoke_apply_theme();
        slint::platform::update_timers_and_animations();window.request_redraw();
        assert!(window.draw_if_needed(|r|{r.render(&mut buffer,1120);}));
        if let Some(dir)=&output{
            let rgb=buffer.iter().flat_map(|p|[p.r,p.g,p.b]).collect::<Vec<_>>();
            image::save_buffer(dir.join("1120x720_analysis_2.png"),&rgb,1120,720,image::ColorType::Rgb8).unwrap();
        }
        ui.hide().unwrap();
    }
}
