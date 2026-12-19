[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$version = '1.22.0'
$name = "onnxruntime-win-x64-$version"
$cache = Join-Path $root 'target\onnxruntime-sdk'
$package = Join-Path $cache $name
$dll = Join-Path $package 'lib\onnxruntime.dll'
$license = Join-Path $package 'LICENSE'
$notices = Join-Path $package 'ThirdPartyNotices.txt'

# The only success-stream output is the full DLL path (used by CI and local developers).
if ((Test-Path $dll -PathType Leaf) -and (Test-Path $license -PathType Leaf) -and (Test-Path $notices -PathType Leaf)) {
    Write-Host "Using cached ONNX Runtime $version CPU x64."
    (Get-Item $dll).FullName
    return
}

New-Item $cache -ItemType Directory -Force | Out-Null
$stage = Join-Path $cache ('.download-' + [guid]::NewGuid().ToString('N'))
New-Item $stage -ItemType Directory | Out-Null
try {
    $zip = Join-Path $stage "$name.zip"
    $url = "https://github.com/microsoft/onnxruntime/releases/download/v$version/$name.zip"
    Write-Host "Downloading official ONNX Runtime $version CPU x64."
    & curl.exe --fail --location --retry 3 --connect-timeout 30 --output $zip $url
    if ($LASTEXITCODE -ne 0) { throw 'ONNX Runtime download failed' }
    Write-Host ("ONNX Runtime archive SHA-256: " + (Get-FileHash $zip -Algorithm SHA256).Hash)
    Expand-Archive -Path $zip -DestinationPath $stage
    $unpacked = Join-Path $stage $name
    foreach ($relative in @('lib\onnxruntime.dll','LICENSE','ThirdPartyNotices.txt')) {
        if (-not (Test-Path (Join-Path $unpacked $relative) -PathType Leaf)) {
            throw "Missing expected SDK file: $relative"
        }
    }
    if (Test-Path $package) { Remove-Item -LiteralPath $package -Recurse -Force }
    Move-Item -LiteralPath $unpacked -Destination $package
    (Get-Item $dll).FullName
} finally {
    Remove-Item -LiteralPath $stage -Recurse -Force
}
