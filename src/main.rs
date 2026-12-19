#![cfg_attr(all(windows,not(debug_assertions)),windows_subsystem="windows")]
use anyhow::{Context,Result,ensure};
use photosort_ai::{ai,catalog::{self,Plan},config::{self,Category,Config,Theme},media,operations::{self,Mode,Summary},progress::{Progress,Stage,Unit,fraction,eta_seconds},scan};
use slint::{ComponentHandle,Image,ModelRc,Rgba8Pixel,SharedPixelBuffer,VecModel};
use std::{cell::RefCell,fs::{self,File,OpenOptions},path::{Path,PathBuf},rc::Rc,sync::{Arc,Mutex,atomic::{AtomicBool,Ordering},mpsc::{self,Receiver,TryRecvError}},time::{Duration,Instant}};
slint::include_modules!();
const PAGE:usize=100;

enum Outcome{Scan(Plan),Apply(Summary),Undo(Summary),Download}
struct State{root:PathBuf,cfg:Config,plan:Option<Plan>,page:usize,selected:Option<usize>,rx:Option<Receiver<Result<Outcome,String>>>,active:Option<Active>,cancel:Arc<AtomicBool>,_lock:File}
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
    }else if p.unit==Unit::Files&&p.total.is_some()&&matches!(p.stage,Stage::Analyzing|Stage::Copying|Stage::Moving|Stage::Undoing){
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
        Ok(Outcome::Scan(p))=>{let n=p.photos.len();s.plan=Some(p);s.page=0;clear_selection(ui,s);refresh(ui,s);completed=true;status(ui,format!("{}: {n}",tr(ui,"Анализ завершён","Analysis complete")));},
        Ok(Outcome::Apply(r))=>{s.plan=None;clear_selection(ui,s);refresh(ui,s);history(ui,s);stopped=r.cancelled;partial=r.failed>0;completed=!stopped;status(ui,summary(ui,&r));},
        Ok(Outcome::Undo(r))=>{history(ui,s);stopped=r.cancelled;partial=r.failed>0;completed=!stopped;status(ui,summary(ui,&r));},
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
    let cfg=Config::load(&root)?;let db=catalog::open(&root.join("catalog.sqlite3"))?;let plan=catalog::load_plan(&db)?;drop(db);
    if !root.join("cities.csv").exists(){fs::write(root.join("cities.csv"),include_str!("../assets/cities.csv"))?;}
    let ui=MainWindow::new()?;ui.set_russian(cfg.russian);ui.set_theme_mode(cfg.theme.index());if cfg.theme!=Theme::System{ui.invoke_apply_theme();}ui.set_source(cfg.source.as_str().into());ui.set_destination(cfg.destination.as_str().into());ui.set_use_ai(cfg.ai&&cfg!(feature="ai"));ui.set_ai_available(cfg!(feature="ai"));ui.set_month(cfg.month);ui.set_cities(cfg.cities);ui.set_use_mtime(cfg.use_mtime);
    let state=Rc::new(RefCell::new(State{root,cfg,plan,page:0,selected:None,rx:None,active:None,cancel:Arc::new(AtomicBool::new(false)),_lock:lock}));
    refresh(&ui,&mut state.borrow_mut());status(&ui,tr(&ui,"Выберите папки. Для AI сначала загрузите модели.","Choose folders. Download models before AI analysis."));
    // All UI callbacks execute on the Slint event loop; workers own only Send data.
    macro_rules! cb {($method:ident, |$u:ident,$s:ident $(,$arg:ident)*| $body:block)=>{{let weak=ui.as_weak();let shared=state.clone();ui.$method(move|$($arg),*|{if let Some($u)=weak.upgrade(){#[allow(unused_mut, unused_variables)] let mut $s=shared.borrow_mut();$body}});}}}
    cb!(on_pick_source,|u,s|{if let Some(p)=rfd::FileDialog::new().pick_folder(){u.set_source(p.to_string_lossy().into_owned().into());}});
    cb!(on_pick_destination,|u,s|{if let Some(p)=rfd::FileDialog::new().pick_folder(){u.set_destination(p.to_string_lossy().into_owned().into());}});
    cb!(on_language_changed,|u,s|{u.set_progress_visible(false);if let Err(e)=save_cfg(&u,&mut s){error(&u,e);}refresh(&u,&mut s);if let Some(i)=s.selected{show_photo(&u,&mut s,i,false);}});
    cb!(on_theme_changed,|u,s|{
        let mut cfg=s.cfg.clone();cfg.theme=Theme::from_index(u.get_theme_mode());
        // Changing appearance must not commit unrelated unsaved folder/settings edits.
        match cfg.save(&s.root){Ok(())=>s.cfg=cfg,Err(e)=>error(&u,e)}
    });
    cb!(on_save_settings,|u,s|{match save_cfg(&u,&mut s){Ok(_)=>{refresh(&u,&mut s);if let Some(i)=s.selected{show_photo(&u,&mut s,i,false);}status(&u,tr(&u,"Настройки сохранены","Settings saved"));},Err(e)=>error(&u,e)}});
    cb!(on_layout_changed,|u,s|{if let Some(i)=s.selected{show_photo(&u,&mut s,i,false);}});
    cb!(on_download_models,|u,s|{let dir=s.root.join("models");begin(&u,&mut s,tr(&u,"AI-модели","AI models"),move|cancel,slot|{ai::download_with_progress(&dir,&cancel,|p|publish(&slot,p))?;Ok(Outcome::Download)});});
    cb!(on_scan,|u,s|{let cfg=match save_cfg(&u,&mut s){Ok(c)=>c,Err(e)=>{error(&u,e);return;}};let root=s.root.clone();begin(&u,&mut s,tr(&u,"Анализ","Analysis"),move|cancel,slot|{let p=scan::run_with_progress(&cfg,&root,&cancel,|p|publish(&slot,p))?;ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");publish(&slot,Progress::unknown(Stage::SavingCatalog,"catalog.sqlite3"));let mut db=catalog::open(&root.join("catalog.sqlite3"))?;catalog::save_plan(&mut db,&p)?;Ok(Outcome::Scan(p))});});
    cb!(on_cancel,|u,s|{s.cancel.store(true,Ordering::Relaxed);status(&u,tr(&u,"Остановка после текущей операции…","Stopping after current operation…"));});
    cb!(on_apply,|u,s|{let result=(||->Result<(Config,Plan,Mode)>{let cfg=save_cfg(&u,&mut s)?;let p=s.plan.clone().context("Analyze first")?;let (a,b)=scan::roots(Path::new(&cfg.source),Path::new(&cfg.destination))?;ensure!(a==p.source&&b==p.destination,"Folders changed; analyze again");let mode=if u.get_move_mode(){ensure!(u.get_confirm_move(),"Confirm move");Mode::Move}else{Mode::Copy};Ok((cfg,p,mode))})();
        match result{Ok((cfg,p,mode))=>{let root=s.root.clone();begin(&u,&mut s,if mode==Mode::Move{tr(&u,"Перемещение файлов","Moving files")}else{tr(&u,"Копирование файлов","Copying files")},move|cancel,slot|{let mut db=catalog::open(&root.join("catalog.sqlite3"))?;let r=operations::apply_with_progress(&db,&p,&cfg,mode,&cancel,|p|publish(&slot,p))?;catalog::clear_plan(&mut db)?;Ok(Outcome::Apply(r))});},Err(e)=>error(&u,e)}});
    cb!(on_undo,|u,s|{let root=s.root.clone();begin(&u,&mut s,tr(&u,"Отмена операций","Undo operations"),move|cancel,slot|{let db=catalog::open(&root.join("catalog.sqlite3"))?;Ok(Outcome::Undo(operations::undo_last_with_progress(&db,&cancel,|p|publish(&slot,p))?))});});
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
