[CmdletBinding()]
param([switch]$SkipPortableBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not $SkipPortableBuild) { & (Join-Path $PSScriptRoot 'build-portable.ps1') }
$cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue
$iscc = if ($cmd) { $cmd.Source } else { Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe' }
if (-not (Test-Path $iscc)) { throw 'Install Inno Setup 6 (winget install JRSoftware.InnoSetup).' }
& $iscc (Join-Path $root 'installer\PhotoSortAI.iss')
if ($LASTEXITCODE -ne 0) { throw 'Inno Setup compilation failed' }
