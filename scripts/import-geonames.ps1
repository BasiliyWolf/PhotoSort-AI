[CmdletBinding()]
param([string]$Output = (Join-Path $env:LOCALAPPDATA 'PhotoSortAI\cities.csv'))
$ErrorActionPreference = 'Stop'
# Explicitly requested optional download; never uploads GPS or photos.
$tmp = Join-Path ([IO.Path]::GetTempPath()) ('PhotoSortGeo-' + [guid]::NewGuid().ToString('N'))
New-Item $tmp -ItemType Directory | Out-Null
try {
    $zip = Join-Path $tmp 'cities15000.zip'
    & curl.exe --fail --location --retry 3 --output $zip 'https://download.geonames.org/export/dump/cities15000.zip'
    if ($LASTEXITCODE -ne 0) { throw 'GeoNames download failed' }
    Expand-Archive $zip -DestinationPath $tmp
    $lines = [System.Collections.Generic.List[string]]::new()
    $lines.Add('# GeoNames.org cities15000, CC BY 4.0; approximate radius in km; native name;English/ASCII name;lat;lon;radius')
    foreach ($line in [IO.File]::ReadLines((Join-Path $tmp 'cities15000.txt'))) {
        $f = $line.Split("`t")
        if ($f.Length -lt 19) { continue }
        $name = $f[1].Replace(';',','); $en = $f[2].Replace(';',',')
        if (-not $name -or -not $en) { continue }
        $pop = [long]$f[14]
        $radius = if ($pop -ge 5000000) { 35 } elseif ($pop -ge 1000000) { 22 } elseif ($pop -ge 100000) { 12 } else { 6 }
        $lines.Add("$name;$en;$($f[4]);$($f[5]);$radius")
    }
    $parent = Split-Path -Parent ([IO.Path]::GetFullPath($Output))
    New-Item $parent -ItemType Directory -Force | Out-Null
    if (Test-Path $Output) { Copy-Item $Output "$Output.bak" -Force }
    [IO.File]::WriteAllLines([IO.Path]::GetFullPath($Output), $lines, [Text.UTF8Encoding]::new($false))
    Write-Host "Imported $($lines.Count-1) cities to $Output (backup: $Output.bak)"
} finally { Remove-Item $tmp -Recurse -Force }
