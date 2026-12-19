#![cfg_attr(all(windows,not(debug_assertions)),windows_subsystem="windows")]
use anyhow::{Context,Result,ensure};
use photosort_ai::{ai,catalog::{self,Plan},config::{self,Category,Config,Theme},media,operations::{self,Mode,Summary},scan};
use slint::{ComponentHandle,Image,ModelRc,Rgba8Pixel,SharedPixelBuffer,VecModel};
use std::{cell::RefCell,fs::{self,File,OpenOptions},path::{Path,PathBuf},rc::Rc,sync::{Arc,atomic::{AtomicBool,Ordering},mpsc::{self,Receiver,Sender,TryRecvError}},time::Duration};
slint::include_modules!();
const PAGE:usize=100;

enum Outcome{Scan(Plan),Apply(Summary),Undo(Summary),Download}
enum Message{Progress(usize,usize,String),Done(Result<Outcome,String>)}
struct State{root:PathBuf,cfg:Config,plan:Option<Plan>,page:usize,selected:Option<usize>,rx:Option<Receiver<Message>>,cancel:Arc<AtomicBool>,_lock:File}
fn tr<'a>(ui:&MainWindow,ru:&'a str,en:&'a str)->&'a str{if ui.get_russian(){ru}else{en}}
fn status(ui:&MainWindow,s:impl Into<slint::SharedString>){ui.set_status(s.into());}
fn error(ui:&MainWindow,e:impl std::fmt::Display){status(ui,format!("{}: {e}",tr(ui,"Ошибка","Error")));}
fn read_cfg(ui:&MainWindow,s:&State)->Config{let mut c=s.cfg.clone();c.theme=Theme::from_index(ui.get_theme_mode());c.russian=ui.get_russian();c.source=ui.get_source().to_string();c.destination=ui.get_destination().to_string();c.ai=ui.get_use_ai()&&cfg!(feature="ai");c.month=ui.get_month();c.cities=ui.get_cities();c.use_mtime=ui.get_use_mtime();c}
fn save_cfg(ui:&MainWindow,s:&mut State)->Result<Config>{let c=read_cfg(ui,s);c.save(&s.root)?;s.cfg=c.clone();Ok(c)}
fn clear_selection(ui:&MainWindow,s:&mut State){s.selected=None;ui.set_selected_index(-1);ui.set_has_selection(false);ui.set_preview(Image::default());ui.set_detail("".into());ui.set_category_edit("".into());}
fn refresh(ui:&MainWindow,s:&mut State){
    let cfg=read_cfg(ui,s);let ru=cfg.russian;
    ui.set_category_list(cfg.categories.iter().map(|c|format!("{} = {}",c.id,c.label(ru))).collect::<Vec<_>>().join("  ·  ").into());
    let Some(plan)=&s.plan else{ui.set_rows(ModelRc::new(VecModel::<PhotoRow>::from(vec![])));ui.set_has_plan(false);ui.set_has_chosen(false);ui.set_counts(tr(ui,"Нет результатов анализа","No scan results").into());ui.set_page_label("0 / 0".into());return;};
    let q=ui.get_search().to_string().to_lowercase();let mut indices=Vec::new();let mut chosen=0;let mut dup=0;let mut unknown=0;let mut errors=0;
    for (i,p) in plan.photos.iter().enumerate(){if p.selected&&p.error.is_empty(){chosen+=1;}if !p.duplicate.is_empty(){dup+=1;}if p.category=="unknown"{unknown+=1;}if !p.error.is_empty(){errors+=1;}
        if ui.get_only_duplicates()&&p.duplicate.is_empty(){continue;}if ui.get_only_unknown()&&p.category!="unknown"{continue;}
        let hay=format!("{} {} {} {} {} {}",p.path.display(),cfg.category(&p.category).label(ru),p.category,p.meta.date.map(|d|d.to_string()).unwrap_or_default(),p.city_ru,p.city_en).to_lowercase();
        if q.is_empty()||hay.contains(&q){indices.push(i);}
    }
    let pages=indices.len().div_ceil(PAGE);s.page=s.page.min(pages.saturating_sub(1));
    let rows=indices.iter().skip(s.page*PAGE).take(PAGE).map(|&i|{let p=&plan.photos[i];PhotoRow{idx:i as i32,name:p.path.file_name().unwrap_or_default().to_string_lossy().into_owned().into(),date:p.meta.date.map(|d|d.to_string()).unwrap_or_else(||"—".into()).into(),category:cfg.category(&p.category).label(ru).into(),duplicate:match p.duplicate.as_str(){"exact"=>tr(ui,"Точный","Exact"),"similar"=>tr(ui,"Похожий","Similar"),_=>"—"}.into(),selected:p.selected,problem:!p.error.is_empty()}}).collect::<Vec<_>>();
    ui.set_rows(ModelRc::new(VecModel::from(rows)));ui.set_has_plan(!plan.photos.is_empty());ui.set_has_chosen(chosen>0);
    ui.set_counts(if ru{format!("Всего: {}  |  Выбрано: {chosen}  |  Дубли: {dup}  |  Без типа: {unknown}  |  Ошибки: {errors}",plan.photos.len())}else{format!("Total: {}  |  Selected: {chosen}  |  Duplicates: {dup}  |  Unknown: {unknown}  |  Errors: {errors}",plan.photos.len())}.into());
    ui.set_page_label(format!("{} / {}  ·  {}",if pages==0{0}else{s.page+1},pages,indices.len()).into());
}
fn show_photo(ui:&MainWindow,s:&mut State,i:usize,load_image:bool){
    let cfg=read_cfg(ui,s);let Some(p)=s.plan.as_ref().and_then(|p|p.photos.get(i))else{return;};
    s.selected=Some(i);ui.set_selected_index(i as i32);ui.set_has_selection(true);ui.set_category_edit(p.category.as_str().into());
    let gps=p.meta.gps.map(|(a,b)|format!("{a:.6}, {b:.6}")).unwrap_or_else(||"—".into());
    let city=if cfg.russian{&p.city_ru}else{&p.city_en};let relative=operations::relative_path(p,&cfg);
    let detail=format!("{}: {}\n{}: {} ({})\n{}: {}\nGPS: {}  {}\n{}: {}\nCLIP: {:.3} / Δ {:.3}\n{}: {}\nSHA-256: {}\n{}: {}\n{}",
        tr(ui,"Файл","File"),p.path.display(),tr(ui,"Дата","Date"),p.meta.date.map(|d|d.to_string()).unwrap_or_else(||"—".into()),p.meta.date_source,
        tr(ui,"Размер","Size"),p.bytes,gps,city,tr(ui,"Категория","Category"),cfg.category(&p.category).label(cfg.russian),p.score,p.margin,
        tr(ui,"Дубликат","Duplicate"),p.duplicate_of.as_ref().map(|p|p.display().to_string()).unwrap_or_else(||"—".into()),p.hash,tr(ui,"Путь результата (до коллизий)","Output path (before collisions)"),relative.display(),p.error);
    ui.set_detail(detail.into());
    if load_image{ui.set_preview(Image::default());let path=p.path.clone();let orientation=p.meta.orientation;let weak=ui.as_weak();
        std::thread::spawn(move||{if let Ok(im)=media::decode(&path,orientation){let im=im.thumbnail(640,480).to_rgba8();let (w,h)=im.dimensions();let raw=im.into_raw();let _=slint::invoke_from_event_loop(move||{if let Some(ui)=weak.upgrade(){if ui.get_selected_index()==i as i32{let buf=SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&raw,w,h);ui.set_preview(Image::from_rgba8(buf));}}});}});
    }
}
fn begin(ui:&MainWindow,s:&mut State,job:impl FnOnce(Arc<AtomicBool>,Sender<Message>)->Result<Outcome>+Send+'static){
    if s.rx.is_some(){return;}let (tx,rx)=mpsc::channel();s.cancel=Arc::new(AtomicBool::new(false));let cancel=s.cancel.clone();s.rx=Some(rx);ui.set_busy(true);ui.set_progress(0.0);status(ui,tr(ui,"Выполняется…","Working…"));
    std::thread::spawn(move||{let result=job(cancel,tx.clone()).map_err(|e|format!("{e:#}"));let _=tx.send(Message::Done(result));});
}
fn report(tx:&Sender<Message>,n:usize,total:usize,msg:String){let _=tx.send(Message::Progress(n,total,msg));}
fn summary(ui:&MainWindow,s:&Summary)->String{if ui.get_russian(){format!("Пакет #{}: выполнено {}, ошибок {}{}",s.batch,s.done,s.failed,if s.cancelled{"; остановлен"}else{""})}else{format!("Batch #{}: done {}, errors {}{}",s.batch,s.done,s.failed,if s.cancelled{"; stopped"}else{""})}}
fn history(ui:&MainWindow,s:&mut State){clear_selection(ui,s);match catalog::open(&s.root.join("catalog.sqlite3")).and_then(|c|catalog::history(&c)){Ok(t)=>ui.set_detail(if t.is_empty(){tr(ui,"Журнал пуст","History is empty").into()}else{t.into()}),Err(e)=>error(ui,e)}}
fn tick(ui:&MainWindow,s:&mut State){
    // Bound work per frame; progress messages may arrive faster than the UI renders.
    for _ in 0..256{let msg=match s.rx.as_ref(){Some(rx)=>rx.try_recv(),None=>return};match msg{
        Ok(Message::Progress(n,t,m))=>{ui.set_progress(if t==0{0.0}else{(n as f32/t as f32).clamp(0.0,1.0)});status(ui,m);},
        Ok(Message::Done(result))=>{s.rx=None;ui.set_busy(false);ui.set_confirm_move(false);match result{
            Ok(Outcome::Scan(p))=>{let n=p.photos.len();s.plan=Some(p);s.page=0;clear_selection(ui,s);refresh(ui,s);ui.set_progress(1.0);status(ui,format!("{}: {n}",tr(ui,"Анализ завершён","Analysis complete")));},
            Ok(Outcome::Apply(r))=>{s.plan=None;clear_selection(ui,s);refresh(ui,s);history(ui,s);ui.set_progress(1.0);status(ui,summary(ui,&r));},
            Ok(Outcome::Undo(r))=>{history(ui,s);ui.set_progress(1.0);status(ui,summary(ui,&r));},
            Ok(Outcome::Download)=>{ui.set_progress(1.0);status(ui,tr(ui,"Модели готовы. Анализ работает офлайн.","Models ready. Analysis works offline."));},
            Err(e)=>{ui.set_progress(0.0);error(ui,e);}
        }return;},
        Err(TryRecvError::Empty)=>return,Err(TryRecvError::Disconnected)=>{s.rx=None;ui.set_busy(false);error(ui,"Worker stopped unexpectedly; inspect history");return;}
    }}
}
fn app()->Result<()> {
    let root=config::data_root()?;let lock=OpenOptions::new().read(true).write(true).create(true).truncate(false).open(root.join("app.lock"))?;
    fs2::FileExt::try_lock_exclusive(&lock).context("Another PhotoSort AI instance is running")?;
    let cfg=Config::load(&root)?;let db=catalog::open(&root.join("catalog.sqlite3"))?;let plan=catalog::load_plan(&db)?;drop(db);
    if !root.join("cities.csv").exists(){fs::write(root.join("cities.csv"),include_str!("../assets/cities.csv"))?;}
    let ui=MainWindow::new()?;ui.set_russian(cfg.russian);ui.set_theme_mode(cfg.theme.index());if cfg.theme!=Theme::System{ui.invoke_apply_theme();}ui.set_source(cfg.source.as_str().into());ui.set_destination(cfg.destination.as_str().into());ui.set_use_ai(cfg.ai&&cfg!(feature="ai"));ui.set_ai_available(cfg!(feature="ai"));ui.set_month(cfg.month);ui.set_cities(cfg.cities);ui.set_use_mtime(cfg.use_mtime);
    let state=Rc::new(RefCell::new(State{root,cfg,plan,page:0,selected:None,rx:None,cancel:Arc::new(AtomicBool::new(false)),_lock:lock}));
    refresh(&ui,&mut state.borrow_mut());status(&ui,tr(&ui,"Выберите папки. Для AI сначала загрузите модели.","Choose folders. Download models before AI analysis."));
    // All UI callbacks execute on the Slint event loop; workers own only Send data.
    macro_rules! cb {($method:ident, |$u:ident,$s:ident $(,$arg:ident)*| $body:block)=>{{let weak=ui.as_weak();let shared=state.clone();ui.$method(move|$($arg),*|{if let Some($u)=weak.upgrade(){#[allow(unused_mut, unused_variables)] let mut $s=shared.borrow_mut();$body}});}}}
    cb!(on_pick_source,|u,s|{if let Some(p)=rfd::FileDialog::new().pick_folder(){u.set_source(p.to_string_lossy().into_owned().into());}});
    cb!(on_pick_destination,|u,s|{if let Some(p)=rfd::FileDialog::new().pick_folder(){u.set_destination(p.to_string_lossy().into_owned().into());}});
    cb!(on_language_changed,|u,s|{if let Err(e)=save_cfg(&u,&mut s){error(&u,e);}refresh(&u,&mut s);if let Some(i)=s.selected{show_photo(&u,&mut s,i,false);}});
    cb!(on_theme_changed,|u,s|{
        let mut cfg=s.cfg.clone();cfg.theme=Theme::from_index(u.get_theme_mode());
        // Changing appearance must not commit unrelated unsaved folder/settings edits.
        match cfg.save(&s.root){Ok(())=>s.cfg=cfg,Err(e)=>error(&u,e)}
    });
    cb!(on_save_settings,|u,s|{match save_cfg(&u,&mut s){Ok(_)=>{refresh(&u,&mut s);if let Some(i)=s.selected{show_photo(&u,&mut s,i,false);}status(&u,tr(&u,"Настройки сохранены","Settings saved"));},Err(e)=>error(&u,e)}});
    cb!(on_layout_changed,|u,s|{if let Some(i)=s.selected{show_photo(&u,&mut s,i,false);}});
    cb!(on_download_models,|u,s|{let dir=s.root.join("models");begin(&u,&mut s,move|cancel,tx|{ai::download(&dir,&cancel,|m|report(&tx,0,0,m))?;Ok(Outcome::Download)});});
    cb!(on_scan,|u,s|{let cfg=match save_cfg(&u,&mut s){Ok(c)=>c,Err(e)=>{error(&u,e);return;}};let root=s.root.clone();begin(&u,&mut s,move|cancel,tx|{let p=scan::run(&cfg,&root,&cancel,|n,t,m|report(&tx,n,t,m))?;let mut db=catalog::open(&root.join("catalog.sqlite3"))?;catalog::save_plan(&mut db,&p)?;Ok(Outcome::Scan(p))});});
    cb!(on_cancel,|u,s|{s.cancel.store(true,Ordering::Relaxed);status(&u,tr(&u,"Остановка после текущей операции…","Stopping after current operation…"));});
    cb!(on_apply,|u,s|{let result=(||->Result<(Config,Plan,Mode)>{let cfg=save_cfg(&u,&mut s)?;let p=s.plan.clone().context("Analyze first")?;let (a,b)=scan::roots(Path::new(&cfg.source),Path::new(&cfg.destination))?;ensure!(a==p.source&&b==p.destination,"Folders changed; analyze again");let mode=if u.get_move_mode(){ensure!(u.get_confirm_move(),"Confirm move");Mode::Move}else{Mode::Copy};Ok((cfg,p,mode))})();
        match result{Ok((cfg,p,mode))=>{let root=s.root.clone();begin(&u,&mut s,move|cancel,tx|{let mut db=catalog::open(&root.join("catalog.sqlite3"))?;let r=operations::apply(&db,&p,&cfg,mode,&cancel,|n,t,m|report(&tx,n,t,m))?;catalog::clear_plan(&mut db)?;Ok(Outcome::Apply(r))});},Err(e)=>error(&u,e)}});
    cb!(on_undo,|u,s|{let root=s.root.clone();begin(&u,&mut s,move|cancel,tx|{let db=catalog::open(&root.join("catalog.sqlite3"))?;Ok(Outcome::Undo(operations::undo_last(&db,&cancel,|n,t,m|report(&tx,n,t,m))?))});});
    cb!(on_history,|u,s|{history(&u,&mut s);});
    cb!(on_open_data,|u,s|{#[cfg(windows)] let result=std::process::Command::new("explorer.exe").arg(&s.root).spawn();#[cfg(not(windows))] let result=std::process::Command::new("xdg-open").arg(&s.root).spawn();if let Err(e)=result{error(&u,e);}});
    cb!(on_filter,|u,s|{s.page=0;refresh(&u,&mut s);});
    cb!(on_page,|u,s,delta|{s.page=s.page.saturating_add_signed(delta as isize);refresh(&u,&mut s);});
    cb!(on_choose,|u,s,i|{if i>=0{show_photo(&u,&mut s,i as usize,true);refresh(&u,&mut s);}});
    cb!(on_toggle_photo,|u,s,i,value|{let dbpath=s.root.join("catalog.sqlite3");if let Some(p)=s.plan.as_mut().and_then(|p|p.photos.get_mut(i as usize)){if p.error.is_empty(){let old=p.selected;p.selected=value;if let Err(e)=catalog::open(&dbpath).and_then(|db|catalog::update_photo(&db,i as usize,p)){p.selected=old;error(&u,e);}}}refresh(&u,&mut s);});
    cb!(on_toggle_all,|u,s,value|{let dbpath=s.root.join("catalog.sqlite3");if let Some(p)=s.plan.as_mut(){let mut next=p.clone();for row in &mut next.photos{row.selected=value&&row.error.is_empty();}match catalog::open(&dbpath).and_then(|mut db|catalog::save_plan(&mut db,&next)){Ok(())=>*p=next,Err(e)=>error(&u,e)}}refresh(&u,&mut s);});
    cb!(on_edit_category,|u,s|{let name=u.get_category_edit().to_string().trim().to_lowercase();let id=s.cfg.categories.iter().find(|c|c.id.to_lowercase()==name||c.ru.to_lowercase()==name||c.en.to_lowercase()==name).map(|c|c.id.clone());let Some(id)=id else{error(&u,tr(&u,"Неизвестная категория","Unknown category"));return;};let Some(i)=s.selected else{return;};let dbpath=s.root.join("catalog.sqlite3");if let Some(p)=s.plan.as_mut().and_then(|p|p.photos.get_mut(i)){let old=p.category.clone();p.category=id;if let Err(e)=catalog::open(&dbpath).and_then(|db|catalog::update_photo(&db,i,p)){p.category=old;error(&u,e);}}show_photo(&u,&mut s,i,false);refresh(&u,&mut s);});
    cb!(on_add_category,|u,s|{let mut cfg=read_cfg(&u,&s);let mut n=1;while cfg.categories.iter().any(|c|c.id==format!("custom_{n}")){n+=1;}cfg.categories.push(Category{id:format!("custom_{n}"),ru:u.get_custom_ru().to_string().trim().into(),en:u.get_custom_en().to_string().trim().into(),prompt:u.get_custom_prompt().to_string().trim().into()});match cfg.save(&s.root){Ok(())=>{s.cfg=cfg;u.set_custom_ru("".into());u.set_custom_en("".into());u.set_custom_prompt("".into());refresh(&u,&mut s);status(&u,tr(&u,"Категория добавлена. Для AI повторите анализ.","Category added. Analyze again for AI."));},Err(e)=>error(&u,e)}});
    let timer=slint::Timer::default();let weak=ui.as_weak();let shared=state.clone();timer.start(slint::TimerMode::Repeated,Duration::from_millis(75),move||{if let Some(u)=weak.upgrade(){tick(&u,&mut shared.borrow_mut());}});
    // Closing while a worker is active could interrupt a journal update. Keep the window open.
    let weak=ui.as_weak();let shared=state.clone();ui.window().on_close_requested(move||{if shared.borrow().rx.is_some(){if let Some(u)=weak.upgrade(){status(&u,tr(&u,"Сначала остановите операцию и дождитесь завершения.","Stop the operation and wait before closing."));}slint::CloseRequestResponse::KeepWindowShown}else{slint::CloseRequestResponse::HideWindow}});
    ui.run()?;Ok(())
}
fn main(){if let Err(e)=app(){let msg=format!("{e:#}");let _=rfd::MessageDialog::new().set_title("PhotoSort AI").set_description(&msg).set_level(rfd::MessageLevel::Error).show();}}
