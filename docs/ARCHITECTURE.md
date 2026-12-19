# Architecture and recovery

`main.rs` owns Slint state on the UI thread. Worker threads own the scan, CLIP sessions, downloads and filesystem transactions; a channel reports progress and completion. SQLite stores the last complete scan, a permanent photo index and immutable batch/operation IDs. Per-photo JSON stores path, date, GPS, classification, score, duplicate link and selection. The app uses an exclusive per-data-directory lock to prevent two instances from using the same catalog. Separate portable copies can still access the same photo folder; do not run them concurrently.

## File operation state machine

`pending` (journal entry before publication) → `copied` (verified file published) → `done` (copy complete or original removed in move mode) → `undone`. Failures before known publication are `failed`. Errors after publication retain `copied` or `pending` plus diagnostic text. A batch can be `running`, `done`, `partial`, `cancelled`, `undo_partial` or `undone`.

Undo examines the latest batch containing `done`, `copied` or `pending` rows, newest operation first. `pending` is intentionally ambiguous: a crash could have occurred after publishing the file but before committing the SQLite state. Do not automatically delete or restore these paths. Review the journal and compare SHA-256 with PowerShell `Get-FileHash -Algorithm SHA256`; keep both copies if unsure. Back up the database and photos before any manual journal repair. A pending or conflicting row can block undo of older batches; manual review is required. If destination is absent and original still matches, undo is idempotent. If move source is absent and destination matches, restore without overwrite before removing destination. If both exist and match, remove only destination. If a copied source is missing, retain destination. Changed files are retained. Empty directories are left in place.

No filesystem and SQLite transaction can be made fully atomic across arbitrary volumes. The journal is designed to prefer retaining an extra copy over deleting uncertain data. Power loss, concurrent writers, storage failure, reparse-point races, network shares and NTFS alternate streams are outside the validated guarantees. Keep backups.

## Classification

CLIP uses text embeddings generated once per analysis from user-editable English descriptions. Each image is oriented using EXIF, resized/cropped to 224, normalized and encoded by the vision ONNX model. Cosine scores are ranked; threshold and margin determine whether the best category is accepted. No softmax probability is presented. Exact duplicate files reuse the first result. Near duplicate index uses six disjoint hash bands; Hamming distance ≤5 guarantees at least one shared band, then candidates are checked exactly. The index is in-memory and can grow with the archive. One worker handles inference sequentially; ONNX Runtime can use its internal CPU threads.

## Manual release checklist

1. Resolve dependencies, commit Cargo.lock, run all Rust tests and the real ONNX smoke test. Review model contract if input/output names differ.
2. Launch the portable app on clean Windows 10 and 11 x64; confirm GUI, icon, no console, model download, both languages, Unicode paths, selection and filters.
3. Test copy, move and undo on disposable NTFS directories; collision, modified source/destination, missing source, cancellation and forced termination. Test actual EXIF GPS and rotated JPEGs; compare model classifications with a small licensed labeled set.
4. Verify Inno Setup installation/uninstallation retains user data and launches the app. Verify ONNX DLL and MSVC runtime on a clean VM. Sign EXE and installer if distributing publicly; unsigned builds may trigger SmartScreen.
5. Only publish binaries after the checklist passes; retain build logs and SHA-256 checksums.

## Offline map, people and classification review (Patch 005)

An embedded equirectangular Natural Earth raster is rendered entirely offline; GPS pin uses oriented image metadata coordinates, not guessed city centres. Optional YuNet detection and SFace embedding use dedicated ONNX sessions in the scan worker. Face geometry is normalized to the oriented image; face crops are generated only in memory for UI review. The `face_refs`, `people`, `photo_people` and `photo_labels` tables survive clearing the last plan and key assignments by file content hash. References are created only via explicit confirmation and suggestions compare best cosine per person with a conservative minimum and margin. Unconfirmed suggestions never affect organization. Group-based categories affect only general-people or unknown classifications; explicit manual labels override both CLIP and confirmed groups. Users can remove confirmations, edit groups, and reanalyze. No remote inference, map requests or photo uploads occur.

CLIP presets relax score/margin gates without converting cosine scores to probabilities; low-confidence accepted categories remain reviewable. Best suggestion is retained independently of threshold acceptance. A final scan summary includes folder count, unsupported files and skipped paths; the walk visits all nested directories without following links/reparse points.


## Persistent library map (Patch 006)

`photo_library(path PRIMARY KEY, payload)` is additive and migration-safe. A completed scan writes the plan, statistics and per-path index in one SQLite transaction. Existing plans seed an empty index; clearing the plan does not touch it. The stored Photo snapshot omits face embeddings and selection; existing hash-keyed confirmed people and labels are reapplied at load. Repeated paths are updated, other paths are retained as last-known records. Current files are read only, with SHA-256 checked before preview and durable journal links used to resolve published copies, moves and undo (not pending/failed operations). No photo changes are made from the library view.

The UI loads the index in a worker and decodes only the selected preview in a worker. Preview generation guards discard obsolete results. The map viewport projects only valid WGS84 EXIF coordinates, clamps latitude, wraps longitude, clusters points using neighboring screen-space buckets and exposes each visible record in exactly one cluster. List pagination and arrow navigation keep all group members accessible. The view uses the same compiled-in Natural Earth raster as the single-photo map; no URL, tile cache, GPS lookup or network request is needed. Map state is session-local; the photo index is durable. The map remains an overview with no street-level data.


## Archive-owned databases and gallery (Patch 007)

The existing private catalog, scan plan, hash-keyed labels and durable operations journal keep their previous semantics. The archive-owned `PhotoSort-Library.sqlite3` is a separate application-identified, versioned SQLite database in each configured photo root. Stored paths are relative and validated before joining, and previews check the file SHA-256. A record contains photo metadata, localized category/name snapshots and a small JPEG BLOB. The database can be moved with the archive; it does not hold face embeddings or the original operations journal. Database creation is non-clobber publication, and each explicit incremental refresh uses a transaction. Missing files are pruned only after a complete traversal with no skips; files are never changed. Size plus mtime cache keys avoid rereading unchanged files; this is not a full cryptographic rescan. Hashes are checked when opening a full preview. The UI remembers database locations, supports all or a single database, and loads metadata read-only in a worker; thumbnail reads are page-bounded, and stale preview/thumbnail completions are discarded. Switching the gallery and map uses the same in-memory records, not another filesystem scan.

Sorting and undo still commit to the private operation journal before archive refresh. A failed archive refresh does not roll back or alter successful file operations. If an external change or interrupted refresh leaves a stale index, users can explicitly refresh it in Settings. New images not in the original catalog receive EXIF-derived metadata, local city matching, and a folder-derived category only if its component matches a known category. No inference runs during archive refresh.

The map uses a second bundled 8192×4096 Natural Earth raster for regional views. Country/province representative points and IANA timezone representative places provide labels; imported local CSV cities take precedence where applicable. The viewport supports pointer-anchored wheel zoom and drag, bounded to 64×. Map jobs render in a worker; only one render is active, obsolete views are superseded, and labels/markers are hidden while their matching geographic image is pending. No online map service or coordinates upload occurs.
