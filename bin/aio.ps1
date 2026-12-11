$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$candidates = @(
    (Join-Path $root 'target/release/aio.exe'),
    (Join-Path $root 'target/debug/aio.exe')
)
foreach ($candidate in $candidates) {
    if (Test-Path -LiteralPath $candidate -PathType Leaf) {
        & $candidate @args
        exit $LASTEXITCODE
    }
}
Write-Error 'Rust uygulaması derlenmemiş. Proje dizininde cargo build --locked --release --workspace komutunu çalıştırın.'
exit 127
