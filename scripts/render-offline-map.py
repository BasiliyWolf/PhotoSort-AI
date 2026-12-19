"""Build the equirectangular map with QGIS' Natural Earth public-domain geography.
Requires GDAL / numpy / Pillow. Usage: python render-offline-map.py path/to/world_map.gpkg
The checked-in PNG is all the application needs at runtime.
"""
import sys
from pathlib import Path
import numpy as np
from osgeo import gdal, ogr
from PIL import Image
src = ogr.Open(sys.argv[1])
layer = src.GetLayerByName("countries")
w,h = 4096,2048
mem = ogr.GetDriverByName("Memory").CreateDataSource("")
shapes = mem.CreateLayer("land", layer.GetSpatialRef(), ogr.wkbMultiPolygon)
shapes.CreateField(ogr.FieldDefn("code", ogr.OFTInteger))
for i, f in enumerate(layer, 1):
    row = ogr.Feature(shapes.GetLayerDefn())
    row.SetGeometry(f.GetGeometryRef())
    row.SetField("code", i)
    shapes.CreateFeature(row)
r = gdal.GetDriverByName("MEM").Create("",w,h,1,gdal.GDT_UInt16)
r.SetGeoTransform((-180,360/w,0,90,0,-180/h))
r.SetProjection(layer.GetSpatialRef().ExportToWkt())
gdal.RasterizeLayer(r,[1],shapes,options=["ATTRIBUTE=code"])
a=r.ReadAsArray()
rgb=np.zeros((h,w,3),dtype=np.uint8)
rgb[:]=[211,230,243]
rgb[a>0]=[227,235,211]
edges=np.zeros_like(a,dtype=bool)
edges[:,1:] |= a[:,1:]!=a[:,:-1]
edges[1:,:] |= a[1:,:]!=a[:-1,:]
rgb[edges]=[139,158,156]
out=Path(__file__).resolve().parent.parent/"assets/world-map.png"
Image.fromarray(rgb).save(out,optimize=True)
print(out)
