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
