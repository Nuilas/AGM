param(
    [string]$Executable,
    [switch]$Capture,
    [string]$OutputDirectory,
    [ValidateSet('native', 'extend', 'blur', 'acrylic')][string]$ProbeMode = 'native'
)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../..'))
if (-not $Executable) { $Executable = Join-Path $root 'target/release/aio-desktop.exe' }
$Executable = [IO.Path]::GetFullPath($Executable)
$release = Join-Path $root 'target/release/aio-desktop.exe'
$debug = Join-Path $root 'target/debug/aio-desktop.exe'
if ($Executable -ne $release -and $Executable -ne $debug) {
    throw 'Yalnız bu checkout içindeki target/release veya target/debug/aio-desktop.exe test edilebilir.'
}
$cargo = Get-Command cargo -ErrorAction SilentlyContinue
if ($cargo) { $cargo = $cargo.Source } else { $cargo = Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe' }
if (-not (Test-Path -LiteralPath $cargo -PathType Leaf)) { throw 'Cargo bulunamadı.' }
$profile = @()
if ($Executable -eq $release) { $profile += '--release' }
$manifest = Join-Path $root 'Cargo.toml'
# Önce derleme: eski release exe'sini yeni native material kodu sanarak test etme.
& $cargo build --manifest-path $manifest --locked -p aio-desktop @profile
if ($LASTEXITCODE -ne 0) { throw 'Desktop derlenemedi; native smoke başlatılmadı.' }
if ($Capture) {
    if (-not $OutputDirectory) { $OutputDirectory = Join-Path $root ('target/material-smoke/' + [Guid]::NewGuid().ToString('N')) }
    $OutputDirectory = [IO.Path]::GetFullPath($OutputDirectory)
    if ((Test-Path -LiteralPath $OutputDirectory) -and @(Get-ChildItem -LiteralPath $OutputDirectory -Force).Count -ne 0) {
        throw 'Capture çıktı dizini yeni veya boş olmalıdır.'
    }
    [void](New-Item -ItemType Directory -Path $OutputDirectory -Force)
} elseif ($OutputDirectory) { throw 'OutputDirectory yalnız -Capture ile kullanılabilir.' }
$names = @('AIO_MATERIAL_TEST_EXE', 'AIO_MATERIAL_TEST_OUTPUT', 'AIO_MATERIAL_TEST_MODE')
$before = @{}
foreach ($name in $names) { $before[$name] = [Environment]::GetEnvironmentVariable($name, 'Process') }
try {
    $env:AIO_MATERIAL_TEST_EXE = $Executable
    $env:AIO_MATERIAL_TEST_MODE = $ProbeMode
    if ($Capture) { $env:AIO_MATERIAL_TEST_OUTPUT = $OutputDirectory } else { Remove-Item Env:AIO_MATERIAL_TEST_OUTPUT -ErrorAction SilentlyContinue }
    # Rust RAII sahipleri Err/panic durumunda da yalnız açtıkları demo/probe HWND ve süreçlerini kapatır.
    & $cargo test --manifest-path $manifest --locked -p aio-desktop @profile --test material-probe -- --ignored --nocapture --test-threads=1
    $result = $LASTEXITCODE
} finally {
    foreach ($name in $names) {
        if ($null -eq $before[$name]) { [Environment]::SetEnvironmentVariable($name, $null, 'Process') }
        else { [Environment]::SetEnvironmentVariable($name, $before[$name], 'Process') }
    }
    if ($Capture) {
        # Yalnız yeni/boş test dizininde probun ürettiği WGC bitmap'lerini PNG'ye dönüştür.
        Add-Type -AssemblyName System.Drawing
        foreach ($file in Get-ChildItem -LiteralPath $OutputDirectory -Filter '*.bmp' -File) {
            if ($file.Name -notmatch '^(glass|opaque)-(native|extend|blur|acrylic)-[0-5]\.bmp$') { continue }
            $image = [Drawing.Bitmap]::new($file.FullName)
            try { $image.Save(($file.FullName -replace '\.bmp$', '.png'), [Drawing.Imaging.ImageFormat]::Png) }
            finally { $image.Dispose() }
        }
    }
}
if ($result -ne 0) { throw 'Native malzeme probu başarısız; API kabulü veya blur başarısı iddia edilmiyor.' }
Write-Output 'Native probe: yalnız --demo; gerçek hesap, keyring, Google ağı ve Antigravity süreçlerine erişilmedi.'
Write-Output 'Masaüstü yakalama ve ön plan zorlama kullanılmadı; yalnız testin açtığı süreçler kapatıldı.'
if ($Capture) {
    $reportPath = Join-Path $OutputDirectory ('material-' + $ProbeMode + '.json')
    $report = Get-Content -LiteralPath $reportPath -Raw | ConvertFrom-Json
    foreach ($run in $report.runs) {
        Write-Output ('{0}: DWM isteği={1}, iletim={2}, blur={3}, düz/fine/coarse delta={4:F3}/{5:F3}/{6:F3}' -f $run.case, $run.dwm_system_backdrop, $run.transmission_verified, $run.blur_verified, $run.solid_phase_delta, $run.fine_phase_delta, $run.coarse_phase_delta)
    }
    Write-Output ('Sahipli pencere capture/ölçüm dizini: ' + $OutputDirectory)
    Write-Output 'İletim/blur false ise bu görsel başarı değildir; WGC capture sınırlarını ve fallback kararını ayrıca değerlendirin.'
} else {
    Write-Output 'Capture istenmedi: yalnız demo HWND/API yolu çalıştırıldı; blur veya saydamlık doğrulanmadı.'
}
