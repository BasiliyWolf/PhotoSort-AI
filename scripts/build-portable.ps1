[CmdletBinding()]
param([switch]$SkipTests)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$previousOrt = $env:ORT_DYLIB_PATH
Push-Location $root
try {
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw 'Install Rust stable MSVC and Visual Studio C++ Build Tools first.' }
    $target = 'x86_64-pc-windows-msvc'
    & rustup target add $target
    if ($LASTEXITCODE -ne 0) { throw 'rustup target add failed' }
    # Resolve new feature dependencies while retaining existing locked versions where possible.
    & cargo fetch --target $target
    if ($LASTEXITCODE -ne 0) { throw 'cargo fetch failed' }
    $env:ORT_DYLIB_PATH = & (Join-Path $PSScriptRoot 'prepare-onnxruntime.ps1')
    if (-not (Test-Path $env:ORT_DYLIB_PATH -PathType Leaf)) { throw 'ONNX Runtime preparation failed' }
    $runtimeLib = Split-Path -Parent $env:ORT_DYLIB_PATH
    $runtimePackage = Split-Path -Parent $runtimeLib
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
    # Package only the DLLs from the explicitly prepared CPU SDK, never stale Cargo outputs.
    Get-ChildItem -LiteralPath $runtimeLib -Filter '*.dll' -File | ForEach-Object { Copy-Item -LiteralPath $_.FullName -Destination $portable }
    if (-not (Test-Path (Join-Path $portable 'onnxruntime.dll') -PathType Leaf)) { throw 'onnxruntime.dll not packaged' }
    $noticeDir = Join-Path $portable 'onnxruntime-notices'
    New-Item $noticeDir -ItemType Directory -Force | Out-Null
    foreach ($notice in @('LICENSE', 'ThirdPartyNotices.txt', 'Privacy.md', 'VERSION_NUMBER')) {
        $path = Join-Path $runtimePackage $notice
        if (Test-Path $path -PathType Leaf) { Copy-Item -LiteralPath $path -Destination $noticeDir }
    }
    Copy-Item README.md, THIRD_PARTY.md, AGENTS.md $portable
    Copy-Item assets\cities.csv (Join-Path $portable "cities.example.csv")
    New-Item (Join-Path $portable 'portable.flag') -ItemType File | Out-Null
    Copy-Item scripts\download-models.ps1,scripts\import-geonames.ps1 $portable
    Copy-Item Cargo.lock (Join-Path $dist 'Cargo.lock')
    $zip = "$portable.zip"
    Compress-Archive -Path "$portable\*" -DestinationPath $zip -Force
    Get-FileHash $zip -Algorithm SHA256 | Format-List
    Write-Host "Portable package: $zip"
} finally {
    $env:ORT_DYLIB_PATH = $previousOrt
    Pop-Location
}
