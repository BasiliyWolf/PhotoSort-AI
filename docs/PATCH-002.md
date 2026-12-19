# Patch 002 — Windows ONNX Runtime build fix

Commit: `fix(build): resolve ONNX Runtime DLL setup and improve repository hygiene`

## Changes (EN)

- Disable the failing automatic `ort-sys` native download and DLL copying.
- Use an explicitly prepared Microsoft ONNX Runtime 1.22.0 x64 CPU release and dynamic loading.
- Package the required runtime DLLs and upstream notices with portable and installer builds; disable runtime telemetry.
- Add a Windows ONNX initialization test that does not require CLIP model weights.
- Refresh the dependency lockfile when necessary before locked test/build steps.
- Clean up unused callback-binding warnings.
- Improve .gitignore and add .gitattributes; preserve source assets, tests and Cargo.lock.
- Update the build documentation and contributor instructions.

## Validation

Before this patch: GitHub Actions compiled the metadata-only build and passed all 14 core tests. AI compilation stopped in ort-sys. After applying this patch, rerun CI; the patched Windows build is not yet verified. Full CLIP inference remains a separate opt-in test.

## Apply

Extract into the same repository root, overwrite the listed files, then commit and push. Do not delete the previous patch or regenerate the source tree; Patch 001 remains applied.
