# Пакет для друга. Существующие каталоги не перезаписываем.
param(
    [ValidateNotNullOrEmpty()]
    [string]$OutputDirectory = (Join-Path $PSScriptRoot 'dist')
)
$ErrorActionPreference = 'Stop'
$dist = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if (Test-Path -LiteralPath $dist) {
    throw "Путь занят: $dist. Укажите новый каталог через -OutputDirectory."
}

# headless-runner нужен локально для tools/verify-dist.ps1.
Push-Location -LiteralPath $PSScriptRoot
try {
    $target = if ($env:CARGO_TARGET_DIR) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($env:CARGO_TARGET_DIR) } else { Join-Path $PSScriptRoot "target" }
    cargo build --locked --release --target-dir $target -p client -p server -p headless-runner
    if ($LASTEXITCODE -ne 0) { throw 'Сборка провалена' }
} finally {
    Pop-Location
}

New-Item -ItemType Directory -Path $dist | Out-Null
foreach ($name in 'cossacks-remake.exe', 'net-host.exe') {
    [IO.File]::Copy((Join-Path $target "release/$name"), (Join-Path $dist $name))
}
[IO.File]::Copy((Join-Path $PSScriptRoot 'crates/client/assets/fonts/OFL.txt'),
    (Join-Path $dist 'OFL-FiraSans.txt'))

[IO.File]::Copy((Join-Path $PSScriptRoot 'tools/README-player.md'), (Join-Path $dist 'README-player.md'))
[IO.File]::Copy((Join-Path $PSScriptRoot 'Test-Battle.cmd'), (Join-Path $dist 'Test-Battle.cmd'))
Write-Host "Пакет готов: $dist" -ForegroundColor Green
