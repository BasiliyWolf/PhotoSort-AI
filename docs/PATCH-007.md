# Patch 007 — Multi-library photo gallery and detailed offline map

## English changelog

- Make the photo library the main screen; move analysis, sorting, AI settings and history into Settings.
- Introduce independent portable SQLite databases (`PhotoSort-Library.sqlite3`) inside photo archive folders, multiple configured libraries, and all-library browsing.
- Save relative photo paths, cached JPEG thumbnails, date, EXIF GPS, category and confirmed people metadata. Open existing databases without rescanning image files.
- Incrementally refresh archives by size and modification timestamp, reusing unchanged entries and thumbnails; keep a transactional index and verify full photo previews by SHA-256.
- Connect and refresh destination archives after sorting; refresh affected libraries after undo, without changing the verified filesystem operation journal.
- Add an adaptive thumbnail gallery, year/category/GPS filters, text search across databases, date/name sorting, large image viewer and photo navigation.
- Add pointer-anchored mouse-wheel zoom, drag panning, 64× zoom, high-resolution Natural Earth regional raster, region/country labels and representative city locations, plus local CSV city import. No online map requests.
- Keep Russian and English controls and light/dark themes. No new Cargo dependencies.

## Upgrade and use

1. Extract into the existing project root (requires Patch 006), replacing files.
2. Keep your existing Cargo.lock and portable data directory.
3. Commit and push:
   ```powershell
   git add .
   git commit -m "feat: add portable multi-library gallery and offline regional map"
   git push
   ```
4. After the portable build, open Settings → Photo libraries. The old configured output folder appears automatically; select it and Refresh selected once to create its archive database. Add other folders using Add library; existing archive databases are read directly.
5. Browse Library or Map; select an individual database or All libraries. Use Settings → Analysis and sorting for AI and organization.

## Limitations

- Map is offline regional geography with representative place labels, not street/building or satellite imagery.
- The index is incremental by size/mtime, not a full cryptographic rescan. Full preview verifies the hash. External changes require explicit refresh; unchanged folders are never automatically reindexed on open/map switching.
- The per-archive SQLite database contains photos' metadata and thumbnails (sensitive local data), not original image bytes, the private operation journal or face embeddings. Back up the archive folder and private app data separately if needed. Move a closed archive together with its database.
- Initial archive indexing does not call AI. It reuses previously analyzed classifications by hash, or a matching folder category; otherwise the image stays unclassified. Old Patch 006 photo library records remain in the private catalog.
- Source only; Windows MSVC portable build and actual launch must be checked in GitHub Actions / Windows.

## Validation

- Linux: `cargo test --locked` and `cargo test --locked --no-default-features` passed (39 tests each).
- Explicit headless Slint rendering test passed at 1120×720, 1280×800 and 1920×1080, with light/dark gallery, map, viewer and settings views; wheel and drag GUI events were tested.
- Two model-file-dependent ONNX smoke tests were not rerun for this patch.
- Windows build and native runtime were not tested here. No executable is included, and there are no new Cargo dependencies.
