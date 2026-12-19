//! Offline GPS overview. The raster is a Natural Earth equirectangular map.
//! Geographic coordinates never leave the app; no map HTTP client is used.
use anyhow::{ensure,Result};
use image::{Rgba,RgbaImage};
use std::sync::OnceLock;

pub fn valid_gps((lat,lon):(f64,f64))->bool {
    lat.is_finite()&&lon.is_finite()&&lat.abs()<=90.0&&lon.abs()<=180.0
}

/// Normalized map coordinates (north at the top) for valid WGS84 lat/lon.
pub fn project((lat,lon):(f64,f64))->Option<(f64,f64)> {
    valid_gps((lat,lon)).then_some(((lon+180.0)/360.0,(90.0-lat)/180.0))
}

fn base()->Result<&'static RgbaImage>{
    static BASE:OnceLock<Option<RgbaImage>>=OnceLock::new();
    BASE.get_or_init(||image::load_from_memory(include_bytes!("../assets/world-map.png")).ok().map(|im|im.to_rgba8()))
        .as_ref().ok_or_else(||anyhow::anyhow!("Offline map could not be decoded"))
}

/// Zoom levels 0..=5 (world down to a regional overview). Clamp latitude at the
/// poles and wrap longitude across the date line. Marker uses EXIF, not city.
pub fn render(gps:(f64,f64),zoom:i32)->Result<RgbaImage>{
    let (px,py)=project(gps).ok_or_else(||anyhow::anyhow!("Invalid GPS coordinate"))?;
    let map=base()?;let (mw,mh)=map.dimensions();
    ensure!(mw>=2&&mh>=2,"Invalid offline map dimensions");
    let z=2.0f64.powi(zoom.clamp(0,5));
    let view_w=mw as f64/z;let view_h=mh as f64/z;
    let cx=(px*mw as f64).clamp(0.0,mw as f64-1.0);
    let cy=(py*mh as f64).clamp(0.0,mh as f64-1.0);
    let left=if z==1.0{0.0}else{cx-view_w/2.0};
    let top=(cy-view_h/2.0).clamp(0.0,mh as f64-view_h);
    let (w,h)=(960u32,480u32);
    let mut out=RgbaImage::from_fn(w,h,|x,y|{
        let sx=(left+(x as f64+0.5)*view_w/w as f64).floor().rem_euclid(mw as f64) as u32;
        let sy=((top+(y as f64+0.5)*view_h/h as f64).floor() as u32).min(mh-1);
        *map.get_pixel(sx,sy)
    });
    let x=((cx-left)*w as f64/view_w).round().clamp(0.0,(w-1) as f64) as i32;
    let y=((cy-top)*h as f64/view_h).round().clamp(0.0,(h-1) as f64) as i32;
    // A high contrast red-and-white marker with crosshair and centre dot.
    for dy in -14i32..=14 {for dx in -14i32..=14 {
        let (a,b)=(x+dx,y+dy);
        if a<0||b<0||a>=w as i32||b>=h as i32{continue;}
        let r2=dx*dx+dy*dy;
        let color=if (dx==0||dy==0)&&r2<=196{Some([46,55,68,255])}
            else if (81..=121).contains(&r2){Some([255,255,255,255])}
            else if r2<=80{Some([208,42,52,255])}else{None};
        if let Some(c)=color{out.put_pixel(a as u32,b as u32,Rgba(c));}
    }}
    Ok(out)
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn coordinates(){
        assert_eq!(project((0.,0.)),Some((0.5,0.5)));
        assert_eq!(project((90.,-180.)),Some((0.,0.)));
        assert_eq!(project((-90.,180.)),Some((1.,1.)));
        assert!(project((91.,0.)).is_none());
        assert!(project((f64::NAN,0.)).is_none());
    }
    #[test]fn map_with_pin(){
        for gps in [(55.75,37.62),(0.,179.99),(-90.,-180.)]{
            let im=render(gps,3).unwrap();assert_eq!(im.dimensions(),(960,480));
            assert!(im.pixels().any(|p|p.0==[208,42,52,255]));
        }
    }
}
