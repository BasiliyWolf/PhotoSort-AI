use crate::config::Category;
use anyhow::Result;
use image::DynamicImage;
use std::{path::Path,sync::atomic::AtomicBool};

#[derive(Debug,Clone)]
pub struct Prediction { pub category:String,pub score:f32,pub margin:f32 }

pub fn rank(scores:&[(String,f32)],min_score:f32,min_margin:f32)->Prediction {
    let mut sorted:Vec<_>=scores.iter().filter(|(_,s)|s.is_finite()).collect();
    sorted.sort_by(|a,b|b.1.total_cmp(&a.1));
    let Some((id,score))=sorted.first().copied() else {return Prediction{category:"unknown".into(),score:0.0,margin:0.0};};
    let margin=*score-sorted.get(1).map(|x|x.1).unwrap_or(-1.0);
    Prediction{category:if *score>=min_score && margin>=min_margin {id.clone()} else {"unknown".into()},score:*score,margin}
}

#[cfg(feature="ai")]
mod backend {
    use super::*;
    use anyhow::{anyhow,ensure,Context};
    use ort::{session::Session,value::Tensor};
    use std::{fs,io::{Read,Write},sync::atomic::Ordering,time::Duration};
    use sha2::{Digest,Sha256};
    use tokenizers::Tokenizer;
    const BASE:&str="https://huggingface.co/Xenova/clip-vit-base-patch32/resolve/main/";
    const FILES:[(&str,&str,Option<&str>);3]=[
        ("vision_model.onnx","onnx/vision_model.onnx",Some("fd6e1402a588279d1723c7534d4bcba5bc0b14b47dfab0e46f8c47b8270d7d40")),
        ("text_model.onnx","onnx/text_model.onnx",Some("3f6571f5bad13a97c469c1622e1cfc4d9aef78b79fdbfcff804ca357bfada8cc")),
        ("tokenizer.json","tokenizer.json",None),
    ];
    pub fn download(dir:&Path,cancel:&AtomicBool,mut progress:impl FnMut(String))->Result<()> {
        fs::create_dir_all(dir)?;
        let client=reqwest::blocking::Client::builder().connect_timeout(Duration::from_secs(30)).timeout(Duration::from_secs(3600)).build()?;
        for (name,remote,expected) in FILES {
            ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");
            let target=dir.join(name);
            if target.is_file() && match expected {Some(h)=>crate::media::hash_file(&target).ok().as_deref()==Some(h),None=>Tokenizer::from_file(&target).is_ok()} {continue;}
            progress(format!("Download: {name}"));
            let mut response=client.get(format!("{BASE}{remote}")).send()?.error_for_status()?;
            let total=response.content_length(); let mut tmp=tempfile::NamedTempFile::new_in(dir)?;
            let mut hasher=Sha256::new(); let mut bytes=0u64; let mut last=0u64;let mut buf=[0u8;128*1024];
            loop {ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");let n=response.read(&mut buf)?;if n==0{break;}tmp.write_all(&buf[..n])?;hasher.update(&buf[..n]);bytes+=n as u64;
                if bytes-last>=1024*1024 {progress(format!("{name}: {} / {} MB",bytes/1_000_000,total.map(|t|(t/1_000_000).to_string()).unwrap_or_else(||"?".into())));last=bytes;}
            }
            if let Some(n)=total {ensure!(bytes==n,"Incomplete model download");}
            if let Some(h)=expected {ensure!(hex::encode(hasher.finalize())==h,"SHA-256 mismatch for {name}");} else {Tokenizer::from_file(tmp.path()).map_err(|e|anyhow!("Invalid tokenizer: {e}"))?;}
            tmp.as_file().sync_all()?;tmp.persist(&target).map_err(|e|e.error)?;
        } Ok(())
    }
    fn normalized(mut v:Vec<f32>)->Result<Vec<f32>> {
        let norm=v.iter().map(|x|x*x).sum::<f32>().sqrt();ensure!(norm.is_finite()&&norm>0.0,"Invalid CLIP embedding");for x in &mut v{*x/=norm;}Ok(v)
    }
    pub struct Classifier { vision:Session,labels:Vec<(String,Vec<f32>)>,min_score:f32,min_margin:f32 }
    impl Classifier {
        pub fn new(dir:&Path,categories:&[Category],min_score:f32,min_margin:f32)->Result<Self> {
            for (name,_,_) in FILES {ensure!(dir.join(name).is_file(),"Model file missing: {name}. Download models first.");}
            let tokenizer=Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|e|anyhow!("Tokenizer: {e}"))?;
            let mut text=Session::builder()?.commit_from_file(dir.join("text_model.onnx")).context("Load CLIP text model")?;
            let mut labels=Vec::new();
            for c in categories.iter().filter(|c|c.id!="unknown") {
                let prompt=format!("an image of {}",c.prompt);
                let enc=tokenizer.encode(prompt,true).map_err(|e|anyhow!("Tokenize: {e}"))?;
                let mut ids:Vec<i64>=enc.get_ids().iter().map(|x|*x as i64).collect();
                if ids.len()>77 {ids.truncate(77);ids[76]=49407;}
                ensure!(!ids.is_empty(),"Empty token sequence");let n=ids.len();
                let mask=vec![1i64;n];
                let outputs=text.run(ort::inputs!["input_ids"=>Tensor::from_array(([1usize,n],ids))?,"attention_mask"=>Tensor::from_array(([1usize,n],mask))?])?;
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
pub use backend::{download,Classifier};
#[cfg(not(feature="ai"))]
pub struct Classifier;
#[cfg(not(feature="ai"))]
impl Classifier {
    pub fn new(_: &Path,_:&[Category],_:f32,_:f32)->Result<Self>{anyhow::bail!("AI feature disabled")}
    pub fn classify(&mut self,_:&DynamicImage)->Result<Prediction>{anyhow::bail!("AI feature disabled")}
}
#[cfg(not(feature="ai"))]
pub fn download(_: &Path,_:&AtomicBool,_:impl FnMut(String))->Result<()>{anyhow::bail!("AI feature disabled")}
