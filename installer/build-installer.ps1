param(
    [switch]$SkipBuild,
    [string]$Version
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

if (-not $Version) {
    $cargoToml = Get-Content (Join-Path $root 'Cargo.toml') -Raw
    if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
        $Version = $Matches[1]
    } else {
        throw "Cargo.toml içinden sürüm okunamadı."
    }
}

if (-not $SkipBuild) {
    $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
    Push-Location $root
    try {
        cargo build --locked --release --workspace
        if ($LASTEXITCODE -ne 0) { throw "cargo build başarısız oldu." }
    } finally {
        Pop-Location
    }
}

$iscc = Get-Command iscc -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source
if (-not $iscc) {
    $candidates = @(
        "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
        "C:\Program Files\Inno Setup 6\ISCC.exe",
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
    )
    $iscc = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $iscc) {
    throw "Inno Setup 6 (ISCC.exe) bulunamadı. Kurmak için: winget install --id JRSoftware.InnoSetup -e"
}

$issPath = Join-Path $PSScriptRoot 'all-in-one.iss'
& $iscc "/DMyAppVersion=$Version" $issPath
if ($LASTEXITCODE -ne 0) { throw "ISCC kurulum derlemesi başarısız oldu." }

$distDir = Join-Path $root 'dist'
$setupExe = Join-Path $distDir 'Antigravity-Manager-Setup-x64.exe'

$hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $setupExe).Hash.ToLowerInvariant()
$sumsPath = Join-Path $distDir 'SHA256SUMS.txt'
[System.IO.File]::WriteAllLines($sumsPath, @("$hash  Antigravity-Manager-Setup-x64.exe"), [System.Text.UTF8Encoding]::new($false))

Write-Host "Hazır:"
Write-Host "  $setupExe"
Write-Host "  $sumsPath"
