[CmdletBinding()]
param([switch]$SkipTests)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw 'Install Rust stable MSVC and Visual Studio C++ Build Tools first.' }
    $target = 'x86_64-pc-windows-msvc'
    & rustup target add $target
    if ($LASTEXITCODE -ne 0) { throw 'rustup target add failed' }
    # Use an existing lockfile when available; first build creates it.
    if (-not (Test-Path Cargo.lock)) { & cargo generate-lockfile; if ($LASTEXITCODE -ne 0) { throw 'cargo generate-lockfile failed' } }
    if (-not $SkipTests) { & cargo test --locked --target $target; if ($LASTEXITCODE -ne 0) { throw 'cargo test failed' } }
    & cargo build --locked --release --target $target
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
    $release = Join-Path $root "target\$target\release"
    $dist = Join-Path $root 'dist'
    $portable = Join-Path $dist 'PhotoSort-AI-1.0.0-portable'
    if (Test-Path (Join-Path $portable "data")) { throw "Existing portable user data found; move the folder out of dist before rebuilding." }
    if (Test-Path $portable) { Remove-Item $portable -Recurse -Force }
    New-Item $portable -ItemType Directory -Force | Out-Null
    Copy-Item (Join-Path $release 'photosort-ai.exe') (Join-Path $portable 'PhotoSortAI.exe')
    # ort-sys copy-dylibs may put the runtime beside the binary or in deps.
    $dlls = @(Get-ChildItem $release -Filter 'onnxruntime*.dll' -File -Recurse | Group-Object Name | ForEach-Object { $_.Group | Select-Object -First 1 })
    foreach ($dll in $dlls) { Copy-Item $dll.FullName $portable }
    # Fail closed if the expected dynamic runtime is not packaged.
    if (-not (Test-Path (Join-Path $portable 'onnxruntime.dll'))) { throw 'onnxruntime.dll not found; inspect ort-sys build output and copy the matching runtime.' }
    Copy-Item README.md, THIRD_PARTY.md, AGENTS.md $portable
    Copy-Item assets\cities.csv (Join-Path $portable "cities.example.csv")
    New-Item (Join-Path $portable 'portable.flag') -ItemType File | Out-Null
    Copy-Item scripts\download-models.ps1,scripts\import-geonames.ps1 $portable
    Copy-Item Cargo.lock (Join-Path $dist 'Cargo.lock')
    $zip = "$portable.zip"
    Compress-Archive -Path "$portable\*" -DestinationPath $zip -Force
    Get-FileHash $zip -Algorithm SHA256 | Format-List
    Write-Host "Portable package: $zip"
} finally { Pop-Location }
