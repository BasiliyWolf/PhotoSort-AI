# Patch 004 — Operation progress and CLIP input compatibility

Commit: `fix(ai): handle optional attention mask and report operation progress`

## Changes (EN)

- Fix `Invalid input name: attention_mask`: inspect the loaded ONNX text graph and only provide inputs it declares. Support CLIP exports with either `input_ids` alone or `input_ids` plus `attention_mask`; use the tokenizer's real mask if requested.
- Add a unified Russian/English progress panel with themed progress bars, current stage, file name, elapsed time, processed/total counts, percentages, rate and estimated remaining time.
- Add separate total and per-file bars during model downloads, track actual received network bytes independently of validated cached models, and show average transfer speed.
- Determine total sizes from HTTP headers when available; show indeterminate progress rather than invented percentages or ETA for unknown sizes.
- Show connection, cache checking, integrity verification, photo discovery, AI initialization, analysis, catalog saving, copy, move and undo stages.
- Coalesce worker progress updates so large collections do not flood the Slint event loop. Distinguish completed, stopped, failed and completed-with-errors states.
- Keep existing download checksums, temporary file publication, verified copy/move and undo safeguards. Preserve existing configuration and database formats.
- Add regression tests for model input detection, progress math, scan/copy/undo events and cancellation.

## Apply

Extract the ZIP directly over the existing PhotoSort AI source repository, after patches 001–003. Commit and push. The version remains 1.0.0. No dependency, database migration, or model-weight changes are required. After a successful build, replace executable/runtime files of the portable installation, retaining its data directory and portable.flag.

## Manual verification (Windows)

1. Start the portable build with existing models. Analyze a folder containing a few sample images with AI enabled; the former input-name error must not occur. Test classification results as well as successful model loading.
2. To exercise a fresh download without deleting existing models, use a separate new portable folder and data directory. Start the download. Check the filename, file number, overall/current-file bars, received bytes, elapsed time, speed and ETA.
3. Stop a download, wait for the worker to stop, and restart it. Verified complete files should be reused; partial files restart from zero. The GUI must remain responsive while waiting on network I/O. If the server omits sizes, check the indeterminate bar and no guessed ETA.
4. Analyze a directory containing multiple images (including a duplicate), then copy and undo the result. Check discovery, AI initialization, per-file progress and final summary. Use disposable files to test move and cancellation.
5. Test both languages and Light/Dark/System appearance modes at normal and high display scaling.
6. Run the existing GitHub Actions workflow, then use workflow_dispatch with `onnx_smoke=true` to run real CLIP inference.

## Limitations

- Transfer rate is the measured average for the current HTTP body; the remaining time is an estimate based on that rate, excluding future connection and integrity-check overhead.
- Unknown lengths or stalled transfers may make ETA unavailable; cancellation is cooperative and cannot interrupt a blocking read, ONNX inference, or verified file transaction in the middle.
- All stages use native file counts or bytes, not a fictional weighted percentage across unrelated stages.
- Rust/Slint compilation, tests, real ONNX inference and Windows launch are not executed in this preparation environment (no Rust toolchain or Windows runtime). The offline source checks and ZIP integrity are verified independently.
