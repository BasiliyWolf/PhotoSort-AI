# Patch 006 — Persistent offline photo library map

## Changes (English)

- Add a dedicated library-wide map view, with offline Natural Earth map rendering, zoom, panning, GPS marker clustering, local search, paginated photo lists and previous/next navigation.
- Persist the photo index in SQLite independently of the current sort plan. Completed scans update existing paths and add new folders atomically with the plan and scan counters.
- Migrate the currently saved plan automatically on upgrade.
- Keep indexed photos accessible after copy, move, restart and undo; verify SHA-256 and follow published journal paths to locate the matching image, without changing files.
- Show total indexed files, photos with/without valid EXIF GPS, search matches and visible photos. No coordinates are fabricated.
- Search by date/year, file, category, city or confirmed person; provide local preview and RU/EN controls.
- Add persistence, rescan, journal resolution, viewport and clustering tests, and light/dark software-rendered UI checks.
- Preserve existing single-photo map, AI behavior, safe copy default and portable packaging.

## Limitations

The map is an offline geographic overview, not a street map. A photo without valid EXIF GPS cannot be placed on it. The library retains last-known records for externally deleted or disconnected files; a missing/changed file shows an unavailable preview. The same scanned path updates its record; a separately scanned copy is a separate record. Old photos sorted before this patch with no remaining plan must be indexed by analyzing their current folders once. Only source files are included.

## Apply

Extract into the PhotoSort AI repository root (same folder as Cargo.toml), overwriting the listed files. Keep the user data directory on portable upgrade.

```powershell
git add .
git commit -m "feat: add persistent offline photo library map"
git push
```

## Validation

- Linux host, Rust/Slint: `cargo test --locked` — 34 passed, 0 failed; the two real ONNX model smoke tests were not rerun (the model integration is unchanged).
- `cargo test --locked --no-default-features` — 34 passed, 0 failed.
- Explicit headless Slint software-render test — passed, with 1120×720, 1280×800 and 1920×1080 screenshots in both light and dark map themes.
- `python scripts/verify-source.py` and `git diff --check` — passed.
- Windows MSVC build and portable launch remain to be verified by GitHub Actions and on Windows. No executable is included. No dependencies changed; keep the repository's existing Cargo.lock.
