# Validation status — source delivery 1.0.0

## Executed in the preparation environment

`python scripts/verify-source.py`:

```text
PASS: Cargo TOML, version, required files and modules
PASS: 19 GUI callback names and property bindings
PASS: SQLite schema and 21 SQL statement preparations
PASS: SQLite reversible-batch selection on sample rows
PASS: ICO header and 7 image entries
PASS: 28 bundled city rows
PASS: model checksum consistency across Rust, PowerShell and README
PASS: workflow YAML syntax
Structural checks complete; Rust, Slint, ONNX and Windows execution are not tested here.
```

The synthetic EXIF JPEG fixture was generated and reopened using Pillow; DateTimeOriginal, orientation 6, and GPS latitude/longitude tags were verified in the fixture. This is not a test of the Rust EXIF reader.

## Prepared, not executed

- 14 Rust core tests in `tests/core.rs`: date validation, safe names, GPS, duplicate index, score threshold, nested-folder rejection, SQLite plan/copy/collision/undo, move/restore, changed source, changed copy, only-copy retention, cancellation, pending-state safety, EXIF/GPS/orientation fixture.
- 1 opt-in ONNX smoke test in `tests/onnx_smoke.rs` using actual model files.
- Windows x64 GitHub Actions workflow, PowerShell packaging, Inno Setup installer script, and manual release checklist.

## Blockers and limitations

The preparation container has no `rustc`, `cargo`, PowerShell or Inno Setup, and the attempt to reach crates.io failed DNS resolution. Therefore dependency resolution, Cargo.lock generation, Rust/Slint compilation, tests, actual ONNX inference, portable packaging and installer compilation could not be performed. GitHub Actions was not run. The archive contains source code only, no EXE, DLL, installer or model weights. The API compatibility of the pinned crates and actual model input/output contract must be confirmed by the first Windows build and ONNX smoke test. Static checks do not establish that the app compiles or runs.

Run the commands in README.md and the manual release checklist in ARCHITECTURE.md before using real photos. CPU inference only; no DirectML, face recognition, reference-photo training, HEIC/RAW, automatic resume, or globally bundled city database. The optional GeoNames import and English AI prompts are design choices. Internal diagnostics may be in English even in Russian UI.


## Patch 002 — 2026-12-19

User-provided Windows GitHub Actions output after Patch 001: metadata-only Rust/Slint build succeeded; all 14 core tests passed. AI-enabled build then failed in ort-sys rc.10 whilst placing native DLLs (Windows OS error 3). This patch stops the upstream automatic DLL download/copy path, selects dynamic loading, prepares the official pinned ONNX Runtime CPU package and directly packages its DLLs and notices. A new no-model runtime initialization test is enabled on Windows.
The patched Windows build, SDK download, PowerShell execution, native initialization and model inference still need CI verification. The archive SHA-256 is logged when fetched; it is not checked against a separately verified upstream digest.
