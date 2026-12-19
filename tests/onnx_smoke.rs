// No model download is needed to verify that the native runtime loads.
#[cfg(all(feature="ai",windows))]
#[test]
fn windows_runtime_initializes() {
    photosort_ai::ai::initialize_runtime().expect("prepare ONNX Runtime first");
    let _builder=ort::session::Session::builder().expect("create ONNX session builder");
}

#[cfg(feature="ai")]
#[test]
#[ignore = "requires ~610 MB of model files; run explicitly"]
fn real_onnx_inference(){
    use photosort_ai::{ai,config};
    use std::{path::PathBuf,sync::atomic::AtomicBool};
    let dir=PathBuf::from(std::env::var_os("PHOTOSORT_MODEL_DIR").expect("set PHOTOSORT_MODEL_DIR"));
    ai::download(&dir,&AtomicBool::new(false),|s|println!("{s}")).unwrap();
    let mut model=ai::Classifier::new(&dir,&config::defaults(),0.20,0.025).unwrap();
    let im=image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(320,240,image::Rgb([80,120,200])));
    let result=model.classify(&im).unwrap();assert!(result.score.is_finite());assert!((-1.0..=1.0).contains(&result.score));assert!(result.margin.is_finite());
}

#[cfg(feature="ai")]
#[test]
#[ignore = "requires YuNet and SFace model files; run explicitly"]
fn real_face_model_contract(){
    use photosort_ai::faces;
    use std::{path::PathBuf,sync::atomic::AtomicBool};
    let dir=PathBuf::from(std::env::var_os("PHOTOSORT_MODEL_DIR").expect("set PHOTOSORT_MODEL_DIR"));
    faces::download_with_progress(&dir,&AtomicBool::new(false),|p|println!("{:?}: {} ({}/{:?})",p.stage,p.detail,p.done,p.total)).unwrap();
    let mut model=faces::FaceEngine::new(&dir).unwrap();
    let blank=image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(400,300,image::Rgb([90,90,90])));
    let detected=model.detect(&blank).unwrap();
    assert!(detected.is_empty(),"Blank image should not be recognized as a face");
    let im=image::RgbImage::from_fn(112,112,|x,y|image::Rgb([(x*2) as u8,(y*2) as u8,((x+y)%255) as u8]));
    let v=model.embed_aligned(&im).unwrap();
    assert!(faces::valid_embedding(&v));
    let v2=model.embed_aligned(&im).unwrap();
    assert!(v.iter().zip(&v2).map(|(a,b)|a*b).sum::<f32>()>0.999);
    // Public-domain NASA image distributed as skimage.data.astronaut. Test
    // detection and normalized embeddings only; no identity is asserted.
    let sample=image::load_from_memory(include_bytes!("fixtures/face-detection-nasa.png")).unwrap();
    let found=model.detect(&sample).unwrap();
    assert!(!found.is_empty(),"Known face fixture must be detected");
    assert!(found.iter().all(|f|faces::valid_embedding(&f.embedding)&&f.rect.iter().all(|x|x.is_finite()&&*x>=0.0&&*x<=1.0)));
    let same=model.detect(&sample.resize(400,400,image::imageops::FilterType::Triangle)).unwrap();
    assert!(!same.is_empty());
    let score=found[0].embedding.iter().zip(&same[0].embedding).map(|(a,b)|a*b).sum::<f32>();
    assert!(score>0.50,"Same-image resize similarity: {score}");
}
