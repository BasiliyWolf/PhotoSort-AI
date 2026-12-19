[CmdletBinding()]
param([string]$ModelDir, [switch]$IncludeFaces)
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
if ($IncludeFaces) {
    $faceBase = 'https://huggingface.co/opencv/opencv_zoo/resolve/main/models/'
    $files += @(
        @{Name='face_detection_yunet_2023mar.onnx'; Remote='face_detection_yunet/face_detection_yunet_2023mar.onnx'; Hash='8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4'; Base=$faceBase},
        @{Name='face_recognition_sface_2021dec.onnx'; Remote='face_recognition_sface/face_recognition_sface_2021dec.onnx'; Hash='0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79'; Base=$faceBase}
    )
}
foreach ($f in $files) {
    $fileBase = if ($f.Base) { $f.Base } else { $base }
    $out = Join-Path $ModelDir $f.Name
    if ((Test-Path $out) -and $f.Hash -and ((Get-FileHash $out -Algorithm SHA256).Hash -eq $f.Hash)) { continue }
    $tmp = "$out.$PID.part"
    try {
        & curl.exe --fail --location --retry 3 --connect-timeout 30 --output $tmp ($fileBase + $f.Remote)
        if ($LASTEXITCODE -ne 0) { throw "Download failed: $($f.Name)" }
        if ($f.Hash -and ((Get-FileHash $tmp -Algorithm SHA256).Hash -ne $f.Hash)) { throw "SHA256 mismatch: $($f.Name)" }
        if (-not $f.Hash) { $tokenizer = Get-Content $tmp -Raw -Encoding UTF8 | ConvertFrom-Json; if (-not $tokenizer.model) { throw 'Invalid tokenizer JSON' } }
        Move-Item $tmp $out -Force
    } finally { if (Test-Path $tmp) { Remove-Item $tmp -Force } }
}
Write-Host "Models: $ModelDir"
