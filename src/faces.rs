//! Local face detection and embeddings. Nothing is identified automatically;
//! embeddings are compared only with user-confirmed references by people.rs.
use anyhow::{ensure,Result};
use serde::{Deserialize,Serialize};
use image::{DynamicImage,RgbImage,Rgb};
use std::{path::Path,sync::atomic::AtomicBool};
use crate::progress::Progress;

pub const YUNET:&str="face_detection_yunet_2023mar.onnx";
pub const SFACE:&str="face_recognition_sface_2021dec.onnx";
pub const FACE_MODELS:[(&str,&str,Option<&str>);2]=[
    (YUNET,"face_detection_yunet/face_detection_yunet_2023mar.onnx",Some("8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4")),
    (SFACE,"face_recognition_sface/face_recognition_sface_2021dec.onnx",Some("0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79")),
];
#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct Face {
    /// Bounding box [left, top, width, height], relative to the oriented image.
    pub rect:[f32;4],
    pub embedding:Vec<f32>,
}
pub fn valid_embedding(v:&[f32])->bool{
    v.len()==128&&v.iter().all(|x|x.is_finite())&&(v.iter().map(|x|x*x).sum::<f32>()-1.0).abs()<0.02
}
pub fn normalize(mut v:Vec<f32>)->Result<Vec<f32>> {
    ensure!(v.len()==128&&v.iter().all(|x|x.is_finite()),"Unexpected SFace embedding");
    let n=v.iter().map(|x|x*x).sum::<f32>().sqrt();ensure!(n.is_finite()&&n>1e-8,"Invalid SFace norm");
    for x in &mut v{*x/=n;}Ok(v)
}
pub fn crop(im:&DynamicImage,face:&Face)->DynamicImage{
    let (w,h)=(im.width(),im.height());
    let [x,y,bw,bh]=face.rect;
    let left=((x-bw*0.12).clamp(0.0,1.0)*w as f32) as u32;
    let top=((y-bh*0.12).clamp(0.0,1.0)*h as f32) as u32;
    let right=(((x+bw*1.12).clamp(0.0,1.0)*w as f32).ceil() as u32).min(w);
    let bottom=(((y+bh*1.12).clamp(0.0,1.0)*h as f32).ceil() as u32).min(h);
    if right<=left||bottom<=top{return im.thumbnail(120,120);}
    im.crop_imm(left,top,right-left,bottom-top).thumbnail(112,112)
}

#[derive(Clone,Debug)]
struct Detection{rect:[f32;4],points:[[f32;2];5],score:f32}
fn iou(a:[f32;4],b:[f32;4])->f32{
    let w=((a[0]+a[2]).min(b[0]+b[2])-a[0].max(b[0])).max(0.);
    let h=((a[1]+a[3]).min(b[1]+b[3])-a[1].max(b[1])).max(0.);
    let i=w*h;let u=a[2]*a[3]+b[2]*b[3]-i;
    if u>0.{i/u}else{0.}
}
fn nms(mut ds:Vec<Detection>)->Vec<Detection>{
    ds.sort_by(|a,b|b.score.total_cmp(&a.score));
    let mut out:Vec<Detection>=Vec::new();
    for d in ds{if out.iter().all(|x|iou(x.rect,d.rect)<0.30){out.push(d);if out.len()==64{break;}}}
    out.sort_by(|a,b|a.rect[0].total_cmp(&b.rect[0]).then_with(||a.rect[1].total_cmp(&b.rect[1])));
    out
}

// Least-squares similarity transform (rotation, translation, scale) from
// five detector landmarks to the standard 112 x 112 SFace alignment.
const TARGET:[[f64;2];5]=[[38.2946,51.6963],[73.5318,51.5014],[56.0252,71.7366],[41.5493,92.3655],[70.7299,92.2041]];
fn align(im:&RgbImage,points:[[f32;2];5])->Result<RgbImage>{
    let src=points.map(|p|[p[0] as f64,p[1] as f64]);
    let mean=|p:&[[f64;2];5]|[p.iter().map(|q|q[0]).sum::<f64>()/5.,p.iter().map(|q|q[1]).sum::<f64>()/5.];
    let (s,t)=(mean(&src),mean(&TARGET));
    let (mut a,mut b,mut norm)=(0.,0.,0.);
    for i in 0..5{
        let (x,y)=(src[i][0]-s[0],src[i][1]-s[1]);let (u,v)=(TARGET[i][0]-t[0],TARGET[i][1]-t[1]);
        a+=x*u+y*v;b+=x*v-y*u;norm+=x*x+y*y;
    }
    ensure!(norm>1e-9,"Degenerate face landmarks");a/=norm;b/=norm;
    let det=a*a+b*b;ensure!(det.is_finite()&&det>1e-12,"Degenerate face transform");
    let tx=t[0]-a*s[0]+b*s[1];let ty=t[1]-b*s[0]-a*s[1];
    Ok(RgbImage::from_fn(112,112,|x,y|{
        let u=x as f64-tx;let v=y as f64-ty;
        let sx=(a*u+b*v)/det;let sy=(-b*u+a*v)/det;
        if sx<0.||sy<0.||sx>=im.width() as f64||sy>=im.height() as f64{return Rgb([0,0,0]);}
        let x0=sx.floor() as u32;let y0=sy.floor() as u32;let x1=(x0+1).min(im.width()-1);let y1=(y0+1).min(im.height()-1);
        let fx=sx-x0 as f64;let fy=sy-y0 as f64;
        Rgb(std::array::from_fn(|c|{
            let m=im.get_pixel(x0,y0)[c] as f64*(1.-fx)+im.get_pixel(x1,y0)[c] as f64*fx;
            let n=im.get_pixel(x0,y1)[c] as f64*(1.-fx)+im.get_pixel(x1,y1)[c] as f64*fx;
            (m*(1.-fy)+n*fy).round().clamp(0.,255.) as u8
        }))
    }))
}

#[cfg(feature="ai")]
pub fn download_with_progress(dir:&Path,cancel:&AtomicBool,progress:impl FnMut(Progress))->Result<()>{
    crate::ai::download_set(dir,"https://huggingface.co/opencv/opencv_zoo/resolve/main/models/",&FACE_MODELS,cancel,progress)
}
#[cfg(not(feature="ai"))]
pub fn download_with_progress(_: &Path,_:&AtomicBool,_:impl FnMut(Progress))->Result<()>{anyhow::bail!("AI feature disabled")}

#[cfg(feature="ai")]
mod backend{
    use super::*;
    use anyhow::Context;
    use ort::{session::Session,value::Tensor};
    const SIDE:usize=640;
    pub struct FaceEngine{detector:Session,recognizer:Session}
    impl FaceEngine{
        pub fn new(dir:&Path)->Result<Self>{
            for (name,_,hash) in FACE_MODELS{
                let path=dir.join(name);
                ensure!(path.is_file(),"Face model missing: {name}. Download face models first.");
                ensure!(crate::media::hash_file(&path)?==hash.unwrap(),"Face model checksum mismatch: {name}");
            }
            crate::ai::initialize_runtime()?;
            let detector=Session::builder()?.commit_from_file(dir.join(YUNET)).context("Load YuNet")?;
            let recognizer=Session::builder()?.commit_from_file(dir.join(SFACE)).context("Load SFace")?;
            ensure!(detector.inputs.len()==1&&recognizer.inputs.len()==1,"Unexpected face model inputs");
            Ok(Self{detector,recognizer})
        }
        /// YuNet 2023mar: fixed 640px BGR NCHW, no normalization, padded
        /// without changing aspect ratio. Decode stride 8/16/32 model heads.
        pub fn detect(&mut self,im:&DynamicImage)->Result<Vec<Face>>{
            let resized=im.resize(SIDE as u32,SIDE as u32,image::imageops::FilterType::Triangle).to_rgb8();
            let (rw,rh)=(resized.width(),resized.height());ensure!(rw>0&&rh>0,"Empty photo");
            let mut data=vec![0f32;3*SIDE*SIDE];
            for (x,y,p) in resized.enumerate_pixels(){let at=y as usize*SIDE+x as usize;for c in 0..3{data[c*SIDE*SIDE+at]=p[2-c] as f32;}}
            let outputs=self.detector.run(ort::inputs![Tensor::from_array(([1usize,3,SIDE,SIDE],data))?])?;
            let mut detections=Vec::new();
            for stride in [8usize,16,32]{
                let cols=SIDE/stride;let count=cols*cols;
                let read=|name:&str,len:usize|->Result<Vec<f32>>{
                    let key=format!("{name}_{stride}");let (_,v)=outputs.get(key.as_str()).with_context(||format!("Missing YuNet output {key}"))?.try_extract_tensor::<f32>()?;
                    ensure!(v.len()==len,"Unexpected YuNet output size: {key}");Ok(v.to_vec())
                };
                let cls=read("cls",count)?;let obj=read("obj",count)?;let bbox=read("bbox",count*4)?;let kps=read("kps",count*10)?;
                for i in 0..count{
                    let score=(cls[i].clamp(0.,1.)*obj[i].clamp(0.,1.)).sqrt();
                    if !score.is_finite()||score<0.75{continue;}
                    let (col,row)=((i%cols) as f32,(i/cols) as f32);let st=stride as f32;
                    let b=&bbox[i*4..i*4+4];let width=b[2].exp()*st;let height=b[3].exp()*st;
                    let x=(col+b[0])*st-width/2.;let y=(row+b[1])*st-height/2.;
                    if [x,y,width,height].iter().any(|v|!v.is_finite())||width<16.||height<16.{continue;}
                    let l=x.clamp(0.,rw as f32);let t=y.clamp(0.,rh as f32);let r=(x+width).clamp(0.,rw as f32);let bot=(y+height).clamp(0.,rh as f32);
                    if r-l<16.||bot-t<16.{continue;}
                    let points=std::array::from_fn(|j|[(col+kps[i*10+j*2])*st,(row+kps[i*10+j*2+1])*st]);
                    if points.iter().flatten().any(|v|!v.is_finite()){continue;}
                    detections.push(Detection{rect:[l,t,r-l,bot-t],points,score});
                }
            }
            drop(outputs);
            let full=im.to_rgb8();let (sx,sy)=(im.width() as f32/rw as f32,im.height() as f32/rh as f32);
            let mut result=Vec::new();
            for d in nms(detections){
                let points=d.points.map(|[x,y]|[x*sx,y*sy]);
                let Ok(aligned)=align(&full,points)else{continue;};
                let embedding=self.embed_aligned(&aligned)?;
                let [x,y,w,h]=d.rect;
                result.push(Face{rect:[x/rw as f32,y/rh as f32,w/rw as f32,h/rh as f32],embedding});
            }
            Ok(result)
        }
        /// The OpenCV SFace model applies mean/scale internally. RGB pixels in
        /// NCHW are supplied at 0..255 after the five-landmark alignment.
        pub fn embed_aligned(&mut self,im:&RgbImage)->Result<Vec<f32>>{
            ensure!(im.dimensions()==(112,112),"SFace requires aligned 112x112 RGB");
            let mut data=vec![0f32;3*112*112];
            for (i,p) in im.pixels().enumerate(){for c in 0..3{data[c*112*112+i]=p[c] as f32;}}
            let outputs=self.recognizer.run(ort::inputs![Tensor::from_array(([1usize,3,112,112],data))?])?;
            let (_,v)=outputs[0].try_extract_tensor::<f32>()?;
            normalize(v.to_vec())
        }
    }
}
#[cfg(feature="ai")] pub use backend::FaceEngine;
#[cfg(not(feature="ai"))]pub struct FaceEngine;
#[cfg(not(feature="ai"))]impl FaceEngine{
    pub fn new(_: &Path)->Result<Self>{anyhow::bail!("AI feature disabled")}
    pub fn detect(&mut self,_:&DynamicImage)->Result<Vec<Face>>{anyhow::bail!("AI feature disabled")}
}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn face_geometry_and_normalization(){
    let d=Detection{rect:[0.,0.,20.,20.],points:[[0.;2];5],score:0.9};
    let mut e=d.clone();e.rect=[1.,1.,20.,20.];e.score=0.8;
    assert_eq!(nms(vec![d,e]).len(),1);
    let im=RgbImage::from_pixel(112,112,Rgb([60,100,200]));
    let aligned=align(&im,TARGET.map(|p|[p[0] as f32,p[1] as f32])).unwrap();
    assert_eq!(aligned.get_pixel(56,56),im.get_pixel(56,56));
    assert!(valid_embedding(&normalize(vec![1.;128]).unwrap()));
 }
}
