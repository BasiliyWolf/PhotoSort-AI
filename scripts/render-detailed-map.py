"""Create bundled regional map and geographic label points.
Usage: /usr/bin/python3 scripts/render-detailed-map.py /usr/share/qgis/resources/data/world_map.gpkg /usr/share/zoneinfo/zone.tab
QGIS simplified Natural Earth 1:10m v4.1.0 (public domain), tzdb zone.tab (public domain).
Timezone locations are representative places, not a comprehensive city directory.
"""
from pathlib import Path
import sys
import re
import numpy as np
from osgeo import gdal, ogr
from PIL import Image
root=Path(__file__).resolve().parent.parent
src=ogr.Open(sys.argv[1])
w,h=8192,4096
def raster(layer):
    r=gdal.GetDriverByName("MEM").Create("",w,h,1,gdal.GDT_UInt16)
    r.SetGeoTransform((-180,360/w,0,90,0,-180/h))
    r.SetProjection(layer.GetSpatialRef().ExportToWkt())
    ds=ogr.GetDriverByName("Memory").CreateDataSource("")
    l=ds.CreateLayer("features",layer.GetSpatialRef(),ogr.wkbMultiPolygon)
    l.CreateField(ogr.FieldDefn("code",ogr.OFTInteger))
    for i,f in enumerate(layer,1):
        row=ogr.Feature(l.GetLayerDefn());row.SetGeometry(f.GetGeometryRef());row.SetField("code",i);l.CreateFeature(row)
    gdal.RasterizeLayer(r,[1],l,options=["ATTRIBUTE=code"])
    layer.ResetReading()
    return r.ReadAsArray()
countries=src.GetLayerByName("countries")
regions=src.GetLayerByName("states_provinces")
a=raster(countries);b=raster(regions)
rgb=np.zeros((h,w,3),dtype=np.uint8)
rgb[:]=[211,230,243];rgb[a>0]=[227,235,211]
def edges(values):
    e=np.zeros((h,w),dtype=bool)
    e[:,1:] |= values[:,1:]!=values[:,:-1];e[1:,:] |= values[1:,:]!=values[:-1,:]
    return e
rgb[edges(b)&(a>0)]=[176,190,170]
rgb[edges(a)]=[105,137,137]
Image.fromarray(rgb).save(root/"assets/world-detail.png",optimize=True)
del rgb,a,b
out=["# kind;name;latitude;longitude;area_deg2 (approximate priority)"]
for layer,field,kind in [(countries,"NAME","country"),(regions,"name","region")]:
    for f in layer:
        name=(f.GetField(field) or "").replace(";",",").strip()
        g=f.GetGeometryRef()
        if not name or g is None or g.IsEmpty():continue
        point=g.PointOnSurface()
        if point is None or point.IsEmpty():continue
        lon,lat=point.GetX(),point.GetY()
        if abs(lat)<=90 and abs(lon)<=180:out.append(f"{kind};{name};{lat:.5f};{lon:.5f};{g.GetArea():.6f}")
def coord(s,deglen):
    sign=-1 if s[0]=="-" else 1
    s=s[1:];d=int(s[:deglen]);m=int(s[deglen:deglen+2]);sec=int(s[deglen+2:] or "0")
    return sign*(d+m/60+sec/3600)
for line in Path(sys.argv[2]).read_text().splitlines():
    if not line or line.startswith("#"):continue
    _,xy,zone,*_=line.split("\t")
    lat,lon=re.findall(r"[+-]\d+",xy)
    name=zone.split("/")[-1].replace("_"," ")
    out.append(f"city;{name};{coord(lat,2):.5f};{coord(lon,3):.5f};0")
(root/"assets/map-places.csv").write_text("\n".join(out)+"\n",encoding="utf-8")
print("Generated",len(out)-1,"map labels")
