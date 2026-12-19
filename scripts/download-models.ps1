[CmdletBinding()]
param([string]$ModelDir)
$ErrorActionPreference = 'Stop'
if (-not $ModelDir) {
    if (Test-Path (Join-Path $PSScriptRoot 'portable.flag')) { $ModelDir = Join-Path $PSScriptRoot 'data\models' }
    else { $ModelDir = Join-Path $env:LOCALAPPDATA 'PhotoSortAI\models' }
}
New-Item $ModelDir -ItemType Directory -Force | Out-Null
$base = 'https://huggingface.co/Xenova/clip-vit-base-patch32/resolve/main/'
$files = @(
    @{Name='vision_model.onnx'; Remote='onnx/vision_model.onnx'; Hash='fd6e1402a588279d1723c7534d4bcba5bc0b14b47dfab0e46f8c47b8270d7d40'},
    @{Name='text_model.onnx'; Remote='onnx/text_model.onnx'; Hash='3f6571f5bad13a97c469c1622e1cfc4d9aef78b79fdbfcff804ca357bfada8cc'},
    @{Name='tokenizer.json'; Remote='tokenizer.json'; Hash=''}
)
foreach ($f in $files) {
    $out = Join-Path $ModelDir $f.Name
    if ((Test-Path $out) -and $f.Hash -and ((Get-FileHash $out -Algorithm SHA256).Hash -eq $f.Hash)) { continue }
    $tmp = "$out.$PID.part"
    try {
        & curl.exe --fail --location --retry 3 --connect-timeout 30 --output $tmp ($base + $f.Remote)
        if ($LASTEXITCODE -ne 0) { throw "Download failed: $($f.Name)" }
        if ($f.Hash -and ((Get-FileHash $tmp -Algorithm SHA256).Hash -ne $f.Hash)) { throw "SHA256 mismatch: $($f.Name)" }
        if (-not $f.Hash) { $tokenizer = Get-Content $tmp -Raw -Encoding UTF8 | ConvertFrom-Json; if (-not $tokenizer.model) { throw 'Invalid tokenizer JSON' } }
        Move-Item $tmp $out -Force
    } finally { if (Test-Path $tmp) { Remove-Item $tmp -Force } }
}
Write-Host "Models: $ModelDir"
