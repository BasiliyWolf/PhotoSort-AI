//! Offline GPS overview. The raster is a Natural Earth equirectangular map.
//! Geographic coordinates never leave the app; no map HTTP client is used.
use anyhow::{ensure,Result};
use image::{Rgba,RgbaImage};
use std::sync::OnceLock;
use crate::media::City;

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
/// Shared viewport for the library map. Longitude wraps, latitude is clamped.
#[derive(Debug,Clone,Copy,PartialEq)]
pub struct Viewport { cx:f64,cy:f64,zoom:i32 }
impl Default for Viewport {fn default()->Self{Self{cx:0.5,cy:0.5,zoom:0}}}
impl Viewport {
    pub const MAX_ZOOM:i32=6;
    pub fn zoom(self)->i32{self.zoom}
    fn span(self)->f64{2.0f64.powi(-self.zoom)}
    fn bounds(self)->(f64,f64,f64){
        let span=self.span();
        (if self.zoom==0{0.0}else{self.cx-span/2.0},(self.cy-span/2.0).clamp(0.0,1.0-span),span)
    }
    pub fn pan(&mut self,x:f64,y:f64){
        let s=self.span();self.cx=(self.cx+x*s).rem_euclid(1.0);self.cy=(self.cy+y*s).clamp(s/2.0,1.0-s/2.0);
    }
    pub fn zoom_by(&mut self,delta:i32){
        self.zoom=self.zoom.saturating_add(delta).clamp(0,Self::MAX_ZOOM);
        if self.zoom==0{*self=Self::default();}else{self.pan(0.0,0.0);}
    }
    /// Pointer-anchored wheel zoom: keep the geographic point under the cursor.
    pub fn zoom_at(&mut self,x:f64,y:f64,delta:i32){
        let x=x.clamp(0.,1.);let y=y.clamp(0.,1.);
        let(left,top,old)=self.bounds();let zoom=self.zoom.saturating_add(delta).clamp(0,Self::MAX_ZOOM);
        if zoom==self.zoom{return;}if zoom==0{*self=Self::default();return;}
        self.zoom=zoom;let new=self.span();
        self.cx=(left+x*old+(0.5-x)*new).rem_euclid(1.);
        self.cy=(top+y*old+(0.5-y)*new).clamp(new/2.,1.-new/2.);
    }
    pub fn focus(&mut self,x:f64,y:f64,delta:i32){
        let(left,top,span)=self.bounds();
        self.cx=(left+x.clamp(0.0,1.0)*span).rem_euclid(1.0);
        self.cy=(top+y.clamp(0.0,1.0)*span).clamp(0.0,1.0);
        self.zoom_by(delta);
    }
    pub fn screen(self,gps:(f64,f64))->Option<(f64,f64)>{
        let(x,y)=project(gps)?;let(left,top,span)=self.bounds();
        let dx=if self.zoom==0{x}else{(x-left).rem_euclid(1.0)};let dy=y-top;
        (dx>=0.0&&dx<=span&&dy>=0.0&&dy<=span).then_some((dx/span,dy/span))
    }
    pub fn render(self)->Result<RgbaImage>{
        let map=base()?;
        // Downsample the full world with antialiasing once, so thin national
        // borders are not lost when the 4K map is displayed at desktop sizes.
        if self.zoom==0{
            static WORLD:OnceLock<RgbaImage>=OnceLock::new();
            return Ok(WORLD.get_or_init(||image::imageops::resize(map,1920,960,image::imageops::FilterType::Triangle)).clone());
        }
        // Higher-detail provincial boundaries for regional views. Decoded
        // only when requested and kept separate from the overview raster.
        let map=if self.zoom>=2{
            static DETAIL:OnceLock<Option<RgbaImage>>=OnceLock::new();
            DETAIL.get_or_init(||image::load_from_memory(include_bytes!("../assets/world-detail.png")).ok().map(|im|im.to_rgba8())).as_ref().unwrap_or(map)
        }else{map};
        let(mw,mh)=map.dimensions();let(left,top,span)=self.bounds();
        Ok(RgbaImage::from_fn(1536,768,|x,y|{
            let sx=((left+(x as f64+0.5)/1536.0*span).rem_euclid(1.0)*mw as f64-0.5).rem_euclid(mw as f64);
            let sy=((top+(y as f64+0.5)/768.0*span)*mh as f64-0.5).clamp(0.0,(mh-1) as f64);
            let ix=sx.floor() as u32;let iy=sy.floor() as u32;
            let fx=(sx-ix as f64) as f32;let fy=(sy-iy as f64) as f32;
            let a=map.get_pixel(ix,iy);let b=map.get_pixel((ix+1)%mw,iy);
            let c=map.get_pixel(ix,(iy+1).min(mh-1));let d=map.get_pixel((ix+1)%mw,(iy+1).min(mh-1));
            let mut pixel=[255;4];
            for channel in 0..3{
                let u=a[channel] as f32*(1.0-fx)+b[channel] as f32*fx;
                let v=c[channel] as f32*(1.0-fx)+d[channel] as f32*fx;
                pixel[channel]=(u*(1.0-fy)+v*fy).round() as u8;
            }
            Rgba(pixel)
        }))
    }
}
#[derive(Debug,Clone)]
pub struct Cluster {pub x:f64,pub y:f64,pub ids:Vec<usize>}
/// Screen-space clustering. Stable anchors remain at real photo locations;
/// neighboring buckets are searched to avoid splitting close points merely
/// because they cross a grid edge. Every visible photo belongs to one marker.
pub fn clusters(view:Viewport,points:impl IntoIterator<Item=(usize,(f64,f64))>)->Vec<Cluster>{
    use std::collections::HashMap;
    const R:f64=56.0;
    let mut grid:HashMap<(i32,i32),Vec<usize>>=HashMap::new();
    let mut out:Vec<Cluster>=Vec::new();
    for (id,gps) in points{
        let Some((x,y))=view.screen(gps)else{continue;};
        let k=((x*960.0/R) as i32,(y*480.0/R) as i32);
        let mut best=None;let mut distance=R*R;
        for i in k.0-1..=k.0+1{for j in k.1-1..=k.1+1{
            for &n in grid.get(&(i,j)).into_iter().flatten(){
                let c=&out[n];let d=((c.x-x)*960.0).powi(2)+((c.y-y)*480.0).powi(2);
                if d<distance{best=Some(n);distance=d;}
            }
        }}
        if let Some(n)=best{out[n].ids.push(id);}
        else{grid.entry(k).or_default().push(out.len());out.push(Cluster{x,y,ids:vec![id]});}
    }
    out
}

#[derive(Debug,Clone)]
pub struct PlaceLabel {pub x:f64,pub y:f64,pub name:String,pub kind:String}
#[derive(Debug)]
struct Place{kind:String,name:String,gps:(f64,f64),rank:f64}
fn places()->&'static [Place]{
    static PLACES:OnceLock<Vec<Place>>=OnceLock::new();
    PLACES.get_or_init(||include_str!("../assets/map-places.csv").lines().filter_map(|line|{
        if line.starts_with('#'){return None;}let v=line.split(';').collect::<Vec<_>>();
        if v.len()!=5{return None;}let gps=(v[2].parse().ok()?,v[3].parse().ok()?);
        valid_gps(gps).then(||Place{kind:v[0].into(),name:v[1].into(),gps,rank:v[4].parse().unwrap_or(0.)})
    }).collect())
}
/// Place labels are selected using projected screen-space collisions, with
/// user-imported city names (and the built-in curated cities) preferred.
pub fn labels(view:Viewport,cities:&[City],ru:bool,markers:&[Cluster])->Vec<PlaceLabel>{
    let zoom=view.zoom();
    let mut candidates=Vec::new();
    for p in places(){
        let visible=match p.kind.as_str(){"country"=>zoom<=3&&(zoom>0||p.rank>=40.),"region"=>zoom>=3,"city"=>zoom>=2,_=>false};
        if visible{if let Some((x,y))=view.screen(p.gps){candidates.push((p.rank.min(10000.),PlaceLabel{x,y,name:p.name.clone(),kind:p.kind.clone()}));}}
    }
    if zoom>=1{for c in cities{
        if let Some((x,y))=view.screen((c.lat,c.lon)){candidates.push((20000.+c.radius,PlaceLabel{x,y,name:if ru{c.ru.clone()}else{c.en.clone()},kind:"city".into()}));}
    }}
    candidates.sort_by(|a,b|b.0.total_cmp(&a.0));
    let mut out:Vec<PlaceLabel>=Vec::new();
    for (_,p) in candidates{
        if p.x<0.04||p.x>0.93||p.y<0.03||p.y>0.96{continue;}
        if markers.iter().any(|m|(p.x-m.x).abs()<0.06&&(p.y-m.y).abs()<0.045){continue;}
        if out.iter().any(|q|(p.x-q.x).abs()<0.135&&(p.y-q.y).abs()<0.065){continue;}
        out.push(p);if out.len()>=130{break;}
    }
    out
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
    #[test]fn library_clusters_and_zoom(){
        let mut view=Viewport::default();
        let points=[(0,(50.,30.)),(1,(50.,31.)),(2,(-30.,140.)),(3,(91.,0.))];
        let groups=clusters(view,points);
        assert_eq!(groups.len(),2);assert_eq!(groups[0].ids,vec![0,1]);
        view.focus(groups[0].x,groups[0].y,5);
        let groups=clusters(view,points);
        assert_eq!(groups.iter().map(|c|c.ids.len()).sum::<usize>(),2);
        assert_eq!(groups.len(),2);
        view.zoom_by(-5);assert_eq!(view.zoom(),0);
        assert_eq!(clusters(view,points).len(),2);
    }
    #[test]fn library_wrap_and_poles(){
        let mut view=Viewport::default();view.focus(0.999,0.5,3);
        assert!(view.screen((0.,-179.)).is_some());
        assert!(view.screen((0.,179.)).is_some());
        assert!(view.screen((0.,0.)).is_none());
        view.pan(0.,-100.);assert!(view.screen((90.,179.)).is_some());
        assert_eq!(view.render().unwrap().dimensions(),(1536,768));
    }
    #[test]fn wheel_anchor_and_labels(){
        let mut v=Viewport::default();let gps=(42.8746,74.5698);let (x,y)=v.screen(gps).unwrap();
        v.zoom_at(x,y,2);let (nx,ny)=v.screen(gps).unwrap();
        assert!((nx-x).abs()<1e-8&&(ny-y).abs()<1e-8);
        let cities=crate::media::parse_cities(include_str!("../assets/cities.csv")).unwrap();
        let names=labels(v,&cities,true,&[]);assert!(names.iter().any(|p|p.name=="Бишкек")||names.iter().any(|p|p.name=="Алматы"));
        assert!(places().len()>1000);
    }
    #[test]fn map_with_pin(){
        for gps in [(55.75,37.62),(0.,179.99),(-90.,-180.)]{
            let im=render(gps,3).unwrap();assert_eq!(im.dimensions(),(960,480));
            assert!(im.pixels().any(|p|p.0==[208,42,52,255]));
        }
    }
}
