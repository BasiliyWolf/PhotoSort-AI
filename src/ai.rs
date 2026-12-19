use crate::{config::Category,progress::Progress};
use anyhow::Result;
use image::DynamicImage;
use std::{path::Path,sync::atomic::AtomicBool};

#[derive(Debug,Clone)]
pub struct Prediction { pub category:String,pub best_category:String,pub score:f32,pub margin:f32 }

pub fn rank(scores:&[(String,f32)],min_score:f32,min_margin:f32)->Prediction {
    let mut sorted:Vec<_>=scores.iter().filter(|(_,s)|s.is_finite()).collect();
    sorted.sort_by(|a,b|b.1.total_cmp(&a.1));
    let Some((id,score))=sorted.first().copied() else {return Prediction{category:"unknown".into(),best_category:"unknown".into(),score:0.0,margin:0.0};};
    let margin=*score-sorted.get(1).map(|x|x.1).unwrap_or(-1.0);
    Prediction{category:if *score>=min_score && margin>=min_margin {id.clone()} else {"unknown".into()},best_category:id.clone(),score:*score,margin}
}

// ONNX exports of CLIP differ: some accept input_ids only, others also
// expose attention_mask. Never supply a name that the loaded graph lacks.
#[cfg(any(feature="ai",test))]
fn needs_attention_mask(names:&[String])->Result<bool> {
    anyhow::ensure!(names.iter().any(|n|n=="input_ids"),"CLIP text model has no input_ids input");
    anyhow::ensure!(names.iter().all(|n|n=="input_ids"||n=="attention_mask"),"Unsupported CLIP text model inputs: {}",names.join(", "));
    Ok(names.iter().any(|n|n=="attention_mask"))
}

#[cfg(test)]
mod input_tests {
    use super::*;
    #[test] fn clip_input_names() {
        let names=|values:&[&str]|values.iter().map(|v|v.to_string()).collect::<Vec<_>>();
        assert!(!needs_attention_mask(&names(&["input_ids"])).unwrap());
        assert!(needs_attention_mask(&names(&["input_ids","attention_mask"])).unwrap());
        assert!(needs_attention_mask(&names(&["attention_mask"])).is_err());
        assert!(needs_attention_mask(&names(&["input_ids","unexpected"])).is_err());
    }
}

#[cfg(feature="ai")]
mod backend {
    use super::*;
    use anyhow::{anyhow,ensure,Context};
    use ort::{session::Session,value::Tensor};
    use std::{fs,io::{Read,Write},path::PathBuf,sync::{atomic::Ordering,OnceLock},time::{Duration,Instant}};
    use crate::progress::{ModelProgress,Stage,sum_known};
    use sha2::{Digest,Sha256};
    use tokenizers::Tokenizer;
    const BASE:&str="https://huggingface.co/Xenova/clip-vit-base-patch32/resolve/main/";
    const FILES:[(&str,&str,Option<&str>);3]=[
        ("vision_model.onnx","onnx/vision_model.onnx",Some("fd6e1402a588279d1723c7534d4bcba5bc0b14b47dfab0e46f8c47b8270d7d40")),
        ("text_model.onnx","onnx/text_model.onnx",Some("3f6571f5bad13a97c469c1622e1cfc4d9aef78b79fdbfcff804ca357bfada8cc")),
        ("tokenizer.json","tokenizer.json",None),
    ];
    pub fn download(dir:&Path,cancel:&AtomicBool,mut progress:impl FnMut(String))->Result<()> {
        download_with_progress(dir,cancel,|p|progress(format!("{:?}: {} ({}/{})",p.stage,p.detail,p.done,p.total.map(|n|n.to_string()).unwrap_or_else(||"?".into()))))
    }

    pub fn download_with_progress(dir:&Path,cancel:&AtomicBool,progress:impl FnMut(Progress))->Result<()> {
        download_set(dir,BASE,&FILES,cancel,progress)
    }

    pub fn download_set(dir:&Path,base:&str,files:&[(&str,&str,Option<&str>)],cancel:&AtomicBool,mut progress:impl FnMut(Progress))->Result<()> {
        fs::create_dir_all(dir)?;
        let client=reqwest::blocking::Client::builder().connect_timeout(Duration::from_secs(30)).timeout(Duration::from_secs(3600)).build()?;
        let mut sizes=vec![None;files.len()];
        let mut cached=vec![false;files.len()];
        let mut ready_bytes=0u64;
        let mut transferred=0u64;
        // Check the existing cache first. HEAD is best-effort, not a requirement
        // for downloading: when length is unavailable the UI shows an indeterminate total.
        progress(Progress::files(Stage::CheckingModels,0,Some(files.len()),""));
        for (i,(name,remote,expected)) in files.iter().copied().enumerate() {
            ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");
            progress(Progress::files(Stage::CheckingModels,i,Some(files.len()),name));
            let target=dir.join(name);
            if target.is_file() && match expected {Some(h)=>crate::media::hash_file(&target).ok().as_deref()==Some(h),None=>Tokenizer::from_file(&target).is_ok()} {
                let size=fs::metadata(&target)?.len();
                cached[i]=true;sizes[i]=Some(size);ready_bytes=ready_bytes.saturating_add(size);
            } else {
                ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");
                // HEAD's body is empty; parse the actual Content-Length header,
                // rather than Response::content_length() on a HEAD response.
                sizes[i]=client.head(format!("{base}{remote}")).timeout(Duration::from_secs(12)).send().ok()
                    .filter(|r|r.status().is_success())
                    .and_then(|r|r.headers().get(reqwest::header::CONTENT_LENGTH).and_then(|v|v.to_str().ok()).and_then(|v|v.parse::<u64>().ok()))
                    .filter(|&n|n>0);
            }
            progress(Progress::files(Stage::CheckingModels,i+1,Some(files.len()),name));
        }
        for (i,(name,remote,expected)) in files.iter().copied().enumerate() {
            ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");
            if cached[i] {continue;}
            let model=|done,total,network,rate|ModelProgress{index:i+1,count:files.len(),done,total,transferred:network,bytes_per_second:rate};
            progress(Progress::model(Stage::Connecting,ready_bytes,sum_known(sizes.iter().copied()),name,model(0,sizes[i],transferred,None)));
            let target=dir.join(name);
            let mut response=client.get(format!("{base}{remote}")).send()?.error_for_status()?;
            let total=response.content_length().filter(|&n|n>0);
            // GET is authoritative. Retain HEAD only when the body has no
            // advertised length; update to the actual size on EOF.
            sizes[i]=total.or(sizes[i]);
            let mut tmp=tempfile::NamedTempFile::new_in(dir)?;
            let mut hasher=Sha256::new(); let mut bytes=0u64;let mut buf=[0u8;128*1024];
            let started=Instant::now();let mut last_report=started;
            progress(Progress::model(Stage::Downloading,ready_bytes,sum_known(sizes.iter().copied()),name,model(0,sizes[i],transferred,None)));
            loop {
                ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");
                let n=response.read(&mut buf)?;if n==0{break;}
                tmp.write_all(&buf[..n])?;hasher.update(&buf[..n]);bytes+=n as u64;
                if sizes[i].is_some_and(|size|bytes>size){sizes[i]=None;}
                if last_report.elapsed()>=Duration::from_millis(200) {
                    let elapsed=started.elapsed().as_secs_f64();
                    let rate=(elapsed>0.0).then_some(bytes as f64/elapsed);
                    progress(Progress::model(Stage::Downloading,ready_bytes.saturating_add(bytes),sum_known(sizes.iter().copied()),name,model(bytes,sizes[i],transferred.saturating_add(bytes),rate)));
                    last_report=Instant::now();
                }
            }
            ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");
            if let Some(n)=total {ensure!(bytes==n,"Incomplete model download");}
            sizes[i]=Some(bytes);
            progress(Progress::model(Stage::VerifyingModel,ready_bytes.saturating_add(bytes),sum_known(sizes.iter().copied()),name,model(bytes,Some(bytes),transferred.saturating_add(bytes),None)));
            if let Some(h)=expected {ensure!(hex::encode(hasher.finalize())==h,"SHA-256 mismatch for {name}");} else {Tokenizer::from_file(tmp.path()).map_err(|e|anyhow!("Invalid tokenizer: {e}"))?;}
            ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");
            tmp.as_file().sync_all()?;tmp.persist(&target).map_err(|e|e.error)?;
            ready_bytes=ready_bytes.saturating_add(bytes);transferred=transferred.saturating_add(bytes);
        }
        Ok(())
    }
    // The official CPU runtime is packaged alongside the application. During
    // development/CI, ORT_DYLIB_PATH points to the prepared SDK DLL.
    pub fn initialize_runtime()->Result<()> {
        static INIT:OnceLock<std::result::Result<(),String>>=OnceLock::new();
        let result=INIT.get_or_init(||{
            let initialize=||->Result<()> {
                let exe=std::env::current_exe()?;
                let lib_name=format!("{}onnxruntime{}",std::env::consts::DLL_PREFIX,std::env::consts::DLL_SUFFIX);
                let bundled=exe.parent().context("Executable has no parent")?.join(lib_name);
                let path=if bundled.is_file(){bundled}else if let Some(value)=std::env::var_os("ORT_DYLIB_PATH").filter(|s|!s.is_empty()){PathBuf::from(value)}else{bundled};
                ensure!(path.is_absolute()&&path.is_file(),"ONNX Runtime DLL missing: {}. Reinstall PhotoSort AI or prepare the runtime for development.",path.display());
                let path=path.to_str().context("ONNX Runtime path is not valid Unicode")?;
                // Microsoft builds may have telemetry enabled; explicitly opt out.
                ort::init_from(path).with_name("PhotoSort AI").with_telemetry(false).commit()?;
                Ok(())
            };
            // rc.10 can panic if the library or one of its dependencies fails to load.
            match std::panic::catch_unwind(initialize) {
                Ok(result)=>result.map_err(|e|format!("{e:#}")),
                Err(payload)=>{
                    let message=payload.downcast_ref::<String>().map(String::as_str).or_else(||payload.downcast_ref::<&str>().copied()).unwrap_or("unknown runtime initialization error");
                    Err(format!("ONNX Runtime initialization failed: {message}. Check the matching x64 DLL and Visual C++ Redistributable; restart the application."))
                }
            }
        });
        result.as_ref().map(|_|()).map_err(|message|anyhow!("{message}"))
    }
    fn normalized(mut v:Vec<f32>)->Result<Vec<f32>> {
        let norm=v.iter().map(|x|x*x).sum::<f32>().sqrt();ensure!(norm.is_finite()&&norm>0.0,"Invalid CLIP embedding");for x in &mut v{*x/=norm;}Ok(v)
    }
    pub struct Classifier { vision:Session,labels:Vec<(String,Vec<f32>)>,min_score:f32,min_margin:f32 }
    impl Classifier {
        pub fn new(dir:&Path,categories:&[Category],min_score:f32,min_margin:f32)->Result<Self> {
            for (name,_,_) in FILES {ensure!(dir.join(name).is_file(),"Model file missing: {name}. Download models first.");}
            initialize_runtime()?;
            let tokenizer=Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|e|anyhow!("Tokenizer: {e}"))?;
            let mut text=Session::builder()?.commit_from_file(dir.join("text_model.onnx")).context("Load CLIP text model")?;
            let input_names:Vec<_>=text.inputs.iter().map(|input|input.name.clone()).collect();
            let use_mask=needs_attention_mask(&input_names)?;
            let mut labels=Vec::new();
            for c in categories.iter().filter(|c|!matches!(c.id.as_str(),"unknown"|"family"|"friends")) {
                let prompt=format!("an image of {}",c.prompt);
                let enc=tokenizer.encode(prompt,true).map_err(|e|anyhow!("Tokenize: {e}"))?;
                let mut ids:Vec<i64>=enc.get_ids().iter().map(|x|*x as i64).collect();
                if ids.len()>77 {ids.truncate(77);ids[76]=49407;}
                ensure!(!ids.is_empty(),"Empty token sequence");let n=ids.len();
                let outputs=if use_mask {
                    let mask:Vec<i64>=enc.get_attention_mask().iter().take(n).map(|&x|x as i64).collect();
                    text.run(ort::inputs!["input_ids"=>Tensor::from_array(([1usize,n],ids))?,"attention_mask"=>Tensor::from_array(([1usize,n],mask))?])?
                }else{
                    text.run(ort::inputs!["input_ids"=>Tensor::from_array(([1usize,n],ids))?])?
                };
                let out=outputs.get("text_embeds").context("CLIP text_embeds output missing")?;
                let (_,data)=out.try_extract_tensor::<f32>()?;ensure!(data.len()==512,"Unexpected CLIP text embedding size");
                labels.push((c.id.clone(),normalized(data.to_vec())?));
            }
            ensure!(!labels.is_empty(),"No categories for AI");
            drop(text);
            let vision=Session::builder()?.commit_from_file(dir.join("vision_model.onnx")).context("Load CLIP vision model")?;
            Ok(Self{vision,labels,min_score,min_margin})
        }
        pub fn classify(&mut self,im:&DynamicImage)->Result<Prediction> {
            // CLIP: bicubic resize of shortest edge to 224, then center crop; RGB NCHW.
            let rgb=im.resize_to_fill(224,224,image::imageops::FilterType::CatmullRom).to_rgb8();
            let mean=[0.48145466f32,0.4578275,0.40821073];let std=[0.26862954f32,0.26130258,0.27577711];
            let mut data=vec![0f32;3*224*224];
            for (i,p) in rgb.pixels().enumerate(){for c in 0..3{data[c*224*224+i]=(p[c] as f32/255.0-mean[c])/std[c];}}
            let outputs=self.vision.run(ort::inputs!["pixel_values"=>Tensor::from_array(([1usize,3,224,224],data))?])?;
            let (_,v)=outputs.get("image_embeds").context("CLIP image_embeds output missing")?.try_extract_tensor::<f32>()?;
            ensure!(v.len()==512,"Unexpected CLIP vision embedding size");let v=normalized(v.to_vec())?;
            let scores:Vec<_>=self.labels.iter().map(|(id,t)|(id.clone(),v.iter().zip(t).map(|(a,b)|a*b).sum())).collect();
            Ok(rank(&scores,self.min_score,self.min_margin))
        }
    }
}
#[cfg(feature="ai")]
pub use backend::{download,download_with_progress,initialize_runtime,Classifier};
#[cfg(feature="ai")]
pub(crate) use backend::download_set;
#[cfg(not(feature="ai"))]
pub struct Classifier;
#[cfg(not(feature="ai"))]
impl Classifier {
    pub fn new(_: &Path,_:&[Category],_:f32,_:f32)->Result<Self>{anyhow::bail!("AI feature disabled")}
    pub fn classify(&mut self,_:&DynamicImage)->Result<Prediction>{anyhow::bail!("AI feature disabled")}
}
#[cfg(not(feature="ai"))]
pub fn download(_: &Path,_:&AtomicBool,_:impl FnMut(String))->Result<()>{anyhow::bail!("AI feature disabled")}

#[cfg(not(feature="ai"))]
pub fn download_with_progress(_: &Path,_:&AtomicBool,_:impl FnMut(Progress))->Result<()>{anyhow::bail!("AI feature disabled")}
