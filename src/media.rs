use anyhow::{Context, Result};
use chrono::{DateTime, Datelike, Local, NaiveDate};
use exif::{Exif, In, Tag, Value};
use image::{DynamicImage, ImageReader};
use regex::Regex;
use sha2::{Digest,Sha256};
use std::{fs::File, io::{BufReader, Read}, path::Path, sync::OnceLock};
use serde::{Deserialize, Serialize};

#[derive(Debug,Clone,Default,Serialize,Deserialize)]
pub struct Metadata { pub date:Option<NaiveDate>,pub date_source:String,pub gps:Option<(f64,f64)>,pub orientation:u32 }

pub fn hash_file(path:&Path)->Result<String> {
    let mut f=BufReader::new(File::open(path)?); let mut h=Sha256::new(); let mut b=[0u8;128*1024];
    loop {let n=f.read(&mut b)?; if n==0 {break;} h.update(&b[..n]);} Ok(hex::encode(h.finalize()))
}
fn ascii(ex:&Exif,tag:Tag)->Option<String> {
    match &ex.get_field(tag,In::PRIMARY)?.value {Value::Ascii(v)=>Some(String::from_utf8_lossy(v.first()?).trim_matches('\0').trim().to_owned()),_=>None}
}
fn coord(ex:&Exif,tag:Tag,reference:Tag,positive:&str,negative:&str,max:f64)->Option<f64> {
    let Value::Rational(v)=&ex.get_field(tag,In::PRIMARY)?.value else {return None;};
    if v.len()!=3 || v.iter().any(|r|r.denom==0) {return None;}
    let a=v[0].to_f64(); let b=v[1].to_f64(); let c=v[2].to_f64();
    let n=a+b/60.0+c/3600.0;
    if b>=60.0 || c>=60.0 || !n.is_finite() || n>max {return None;}
    match ascii(ex,reference)?.as_str() {x if x==positive=>Some(n),x if x==negative=>Some(-n),_=>None}
}
pub fn filename_date(name:&str)->Option<NaiveDate> {
    static RE:OnceLock<Regex>=OnceLock::new();
    let re=RE.get_or_init(||Regex::new(r"(?:^|[^0-9])((?:19|20)[0-9]{2})[-_.]?([01][0-9])[-_.]?([0-3][0-9])(?:[^0-9]|$)").unwrap());
    re.captures_iter(name).find_map(|c|NaiveDate::from_ymd_opt(c[1].parse().ok()?,c[2].parse().ok()?,c[3].parse().ok()?))
}
pub fn metadata(path:&Path,use_mtime:bool)->Metadata {
    let mut m=Metadata{orientation:1,..Default::default()};
    if let Ok(ex)=File::open(path).ok().and_then(|f|exif::Reader::new().read_from_container(&mut BufReader::new(f)).ok()).ok_or(()) {
        for (tag,source) in [(Tag::DateTimeOriginal,"EXIF original"),(Tag::DateTimeDigitized,"EXIF digitized"),(Tag::DateTime,"EXIF modified")] {
            if let Some(s)=ascii(&ex,tag) {if let Some(d)=s.get(..10).and_then(|x|NaiveDate::parse_from_str(x,"%Y:%m:%d").ok()).filter(|d|(1900..=2100).contains(&d.year())) {m.date=Some(d);m.date_source=source.into();break;}}
        }
        m.orientation=ex.get_field(Tag::Orientation,In::PRIMARY).and_then(|f|f.value.get_uint(0)).unwrap_or(1);
        m.gps=coord(&ex,Tag::GPSLatitude,Tag::GPSLatitudeRef,"N","S",90.0).zip(coord(&ex,Tag::GPSLongitude,Tag::GPSLongitudeRef,"E","W",180.0));
    }
    if m.date.is_none() {m.date=path.file_stem().and_then(|x|x.to_str()).and_then(filename_date);if m.date.is_some(){m.date_source="Filename".into();}}
    if m.date.is_none() && use_mtime {if let Ok(t)=std::fs::metadata(path).and_then(|x|x.modified()) {let t:DateTime<Local>=t.into();m.date=Some(t.date_naive());m.date_source="Filesystem modified (estimate)".into();}}
    m
}
pub fn decode(path:&Path,orientation:u32)->Result<DynamicImage> {
    let mut reader=ImageReader::open(path)?.with_guessed_format()?;
    let mut limits=image::Limits::default(); limits.max_image_width=Some(20000);limits.max_image_height=Some(20000);limits.max_alloc=Some(512*1024*1024);reader.limits(limits);
    let im=reader.decode().with_context(||format!("Decode {}",path.display()))?;
    Ok(match orientation {2=>im.fliph(),3=>im.rotate180(),4=>im.flipv(),5=>im.rotate90().fliph(),6=>im.rotate90(),7=>im.rotate270().fliph(),8=>im.rotate270(),_=>im})
}
pub fn dhash(im:&DynamicImage)->u64 {
    let g=im.resize_exact(9,8,image::imageops::FilterType::Triangle).to_luma8();let mut h=0;
    for y in 0..8 {for x in 0..8 {h=(h<<1)|((g.get_pixel(x,y)[0]>g.get_pixel(x+1,y)[0]) as u64);}} h
}
#[derive(Clone,Debug)]
pub struct City {pub ru:String,pub en:String,pub lat:f64,pub lon:f64,pub radius:f64}
pub fn parse_cities(s:&str)->Result<Vec<City>> {
    let mut out=Vec::new();
    for (i,line) in s.lines().enumerate() {let line=line.trim();if line.is_empty()||line.starts_with('#'){continue;} let a:Vec<_>=line.split(';').map(str::trim).collect();anyhow::ensure!(a.len()==5,"Invalid city line {}",i+1);
        let c=City{ru:a[0].into(),en:a[1].into(),lat:a[2].parse()?,lon:a[3].parse()?,radius:a[4].parse()?};anyhow::ensure!(!c.ru.is_empty()&&!c.en.is_empty()&&c.lat.abs()<=90.0&&c.lon.abs()<=180.0&&c.radius>0.0&&c.radius<=100.0,"Invalid city line {}",i+1);out.push(c);
    } Ok(out)
}
pub fn nearest_city(gps:(f64,f64),cities:&[City])->Option<&City> {
    let (lat,lon)=(gps.0.to_radians(),gps.1.to_radians());
    cities.iter().filter_map(|c|{if (c.lat-gps.0).abs()>c.radius/110.0{return None;}let a=((c.lat.to_radians()-lat)/2.0).sin().powi(2)+lat.cos()*c.lat.to_radians().cos()*((c.lon.to_radians()-lon)/2.0).sin().powi(2);let d=12742.0*a.clamp(0.0,1.0).sqrt().asin();(d<=c.radius).then_some((d,c))}).min_by(|a,b|a.0.total_cmp(&b.0)).map(|(_,c)|c)
}


/// Curated cities, representative public-domain timezone locations and an
/// optional user-imported local GeoNames-compatible CSV. No network lookup.
pub fn local_cities(data:&Path)->Result<Vec<City>>{
    let mut cities=parse_cities(include_str!("../assets/cities.csv"))?;
    let curated=cities.len();
    // Preserve curated bilingual names near the timezone representative.
    for line in include_str!("../assets/map-places.csv").lines().filter(|l|l.starts_with("city;")){
        let cols=line.split(';').collect::<Vec<_>>();
        if cols.len()!=5{continue;}
        let (Ok(lat),Ok(lon))=(cols[2].parse::<f64>(),cols[3].parse::<f64>())else{continue;};
        if !crate::map::valid_gps((lat,lon)){continue;}
        if cities[..curated].iter().any(|c|(c.lat-lat).abs()<0.1&&(c.lon-lon).abs()<0.1){continue;}
        cities.push(City{ru:cols[1].into(),en:cols[1].into(),lat,lon,radius:8.});
    }
    if data.join("cities.csv").is_file(){
        let extra=parse_cities(&std::fs::read_to_string(data.join("cities.csv"))?)?;
        let built=cities.len();
        for c in extra{
            if !cities[..built].iter().any(|o|(o.lat-c.lat).abs()<0.005&&(o.lon-c.lon).abs()<0.005){cities.push(c);}
        }
    }
    Ok(cities)
}
