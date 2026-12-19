# Third-party components

This source delivery does not assign a new license to the user's project. Before public distribution, choose a project license and review dependency license obligations; retain required copyright and license notices from the resolved Cargo.lock and native binaries.

- Slint GUI: https://slint.dev/ — licensing options: https://slint.dev/terms-and-conditions.html (check the selected version and distribution conditions; attribution: Built with Slint).
- ONNX Runtime: https://github.com/microsoft/onnxruntime (MIT); Rust bindings ort: https://github.com/pykeio/ort (see repository license).
- CLIP original: https://github.com/openai/CLIP (MIT); ONNX weights: https://huggingface.co/Xenova/clip-vit-base-patch32 (model card lists MIT). Weights are downloaded separately, not redistributed here.
- Hugging Face tokenizers: https://github.com/huggingface/tokenizers (Apache-2.0).
- SQLite: https://sqlite.org/copyright.html (public domain); rusqlite: https://github.com/rusqlite/rusqlite.
- Inno Setup: https://jrsoftware.org/isinfo.php (see license and commercial-use terms).
- Optional GeoNames data: https://www.geonames.org/ (CC BY 4.0, https://creativecommons.org/licenses/by/4.0/). Import script transforms data by selecting names/coordinates and estimating radii; attribution must be retained. The small bundled city list is a manually authored approximate sample, not the full GeoNames database.
- Other Rust crates: see Cargo.toml and resolved Cargo.lock; generate a complete third-party notice list before redistribution, e.g. cargo-about.

The app icon was created for this project.

- Offline map: Natural Earth (public domain; https://www.naturalearthdata.com/about/terms-of-use/). Rasterized from the simplified Natural Earth 1:10m countries layer contained in QGIS' world_map.gpkg (Natural Earth v4.1.0; QGIS data-processing provenance: https://github.com/qgis/QGIS/blob/master/resources/data/README_world_map.md). See scripts/render-offline-map.py. Map boundaries are illustrative, not a legal statement. The application embeds this raster and never requests map tiles.
- Optional YuNet face detector: OpenCV Zoo, MIT model directory; https://github.com/opencv/opencv_zoo/tree/main/models/face_detection_yunet. SFace recognizer: OpenCV Zoo, Apache-2.0 model directory; https://github.com/opencv/opencv_zoo/tree/main/models/face_recognition_sface. Model weights are downloaded separately from the official OpenCV Hugging Face mirror with pinned SHA-256; not redistributed in this patch. Review source/training data terms before commercial distribution.

- Test-only face-detection fixture: NASA public-domain astronaut photograph distributed by scikit-image (`skimage.data.astronaut`, https://scikit-image.org/docs/stable/api/skimage.data.html#skimage.data.astronaut; source: https://github.com/scikit-image/scikit-image/blob/v0.24.0/skimage/data/astronaut.png). Used only to verify that a face is detected and the model returns stable embeddings of a resized copy; no personal identity assertion.

- Detailed offline map: Natural Earth 1:10m Admin-0 and Admin-1 vectors, v4.1.0, public domain, from the QGIS world-map data above; generated regional raster and representative country/region label points via `scripts/render-detailed-map.py`.
- Additional place labels: IANA tzdb `zone.tab` (public domain per its header). Time zone place coordinates are representative points, not a comprehensive gazetteer. Optional local city CSV may be imported by the user; GeoNames data is CC BY 4.0 (credit GeoNames.org). No map requests are made at runtime.
