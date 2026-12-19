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
