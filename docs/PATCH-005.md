# Patch 005 — Offline GPS map, people review and responsive navigation

Commit: `feat: add offline GPS map, local people review and photo navigation`

## Changes (EN)

- Embed a Natural Earth world map; render the EXIF GPS location with local zoom and coordinates, without requesting map tiles or sending location data.
- Add optional local YuNet face detection and SFace embeddings, with separate checksum-verified model downloads. Show detected face thumbnails, editable proposed names and user-confirmed reference examples. Do not auto-confirm identities or infer relationships.
- Store named people, family/friends/colleagues/other groups, confirmed face references, whole-photo tags and category corrections in additive SQLite tables keyed by exact photo hash. Preserve them across rescans, duplicates and clearing the current plan.
- Add People, Friends and Events categories; determine family/friends grouping only from confirmed tags, not visual guesses. Keep event/travel and other scene labels, and give manual corrections priority.
- Add Strict, Balanced and More categories confidence presets, display best CLIP candidate and cosine score even when rejected, flag lower-confidence accepted classifications and allow manual review. Do not force uncertain categories.
- Report recursive discovery including folder counts, unsupported files and skipped links/reparse points; display relative subfolder paths and search people names.
- Improve the maximized/compact layout. Add photo/map/people/details views, previous/next photo arrow controls across filtered pages, page controls, collapsible settings and dismissible completed progress.
- Extend the existing optional GitHub Actions ONNX smoke test to test the real face models, and add regression tests for recursion, confidence presets, verified people/group persistence, ambiguous matches and UI navigation.

## Apply

Extract this patch in the existing source root after patches 001–004. The application remains 1.0.0. Commit and push. Keep your existing Cargo.lock and existing portable data; there are no new Rust dependencies. New SQLite tables are created on open, and old photo JSON/settings are loaded with defaults. Back up the portable data directory before upgrading.

After a successful GitHub build, replace the app/runtime files from the new portable ZIP, retaining data and portable.flag. To enable face detection, click "Face models", download the two model files once, enable "Detect faces locally", then analyze again. Existing CLIP models are reused. An optional PowerShell offline-preparation path is `scripts/download-models.ps1 -ModelDir <path> -IncludeFaces`.

## Manual verification

1. Open a GPS-tagged photo and select Map. Zoom; verify coordinates against EXIF. Disable network access and verify the map still displays. Test a photo without GPS.
2. Enable local face analysis after downloading models. Choose a photo, select an individual face thumbnail, type a name and group, and confirm. Use another photo of that person; inspect the suggested name and confirm or correct it. No suggested name should silently change a category. Confirm several clear references of the same person from different viewpoints.
3. Review and remove an incorrect face assignment. Tag a photo manually without a detected face. Search confirmed names and group labels; verify after restart/reanalysis. Change a group explicitly if needed.
4. Compare Strict and Balanced modes on the same disposable set. The best rejected CLIP candidate must remain visible. Verify the review filter and persistence of manual category overrides.
5. Analyze several nested folders, including uppercase extensions and Unicode filenames. Compare found files, paths, unsupported count and skipped links. Test previous/next on filtered results spanning more than 100 rows.
6. On Windows, maximize at 1920×1080 and test 1366×768, 125%/150% scaling, both languages and themes. Check the separate tabs, compact settings and progress panel. Test safe copy/move/undo with disposable files.

## Validation and limitations

- The official model artifacts were downloaded in the preparation environment and SHA-256 matched all four ONNX files. Existing CLIP inference and YuNet/SFace model contract tests passed using ONNX Runtime 1.22.0 on Linux x64; the face test detects a public-domain test image and compares its resized copy, not the identity of the person.
- Rust and Slint checked/compiled on Linux x64; 30 ordinary tests passed in each of the AI and metadata-only configurations, plus two real model smoke tests and one explicitly run headless GUI test. Headless software rendering was exercised at 1920×1080, 1280×800 and 1120×720. Native Windows launch, MSVC release packaging, high-DPI rendering and real user-image accuracy remain unverified.
- Face detection is optional; names are proposals from known references, not guaranteed identification. Small/distant/occluded faces may be missed. Face vectors, file hashes and names are private data; the local SQLite file is not encrypted. No biometric templates or user photos ship in the patch. The public-domain test fixture is documented separately.
- The local map is geographic overview only (countries/coastlines); no street or satellite map is included. Coordinates are not altered.
- Unsupported formats such as HEIC and most RAW files are not decoded in this version. File links and reparse points are intentionally skipped rather than following targets outside the source.
- No Windows executable is delivered or represented as tested.
