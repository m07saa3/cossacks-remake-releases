# После ./dist.ps1 -OutputDirectory <новый путь> запустите
# ./tools/verify-dist.ps1 -OutputDirectory <тот же путь>
param(
    [ValidateNotNullOrEmpty()]
    [string]$OutputDirectory = (Join-Path $PSScriptRoot '../dist')
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'verify-results.ps1')
$repo = Split-Path -Parent $PSScriptRoot
$target = if ($env:CARGO_TARGET_DIR) { [IO.Path]::GetFullPath([IO.Path]::Combine($repo, $env:CARGO_TARGET_DIR)) } else { Join-Path $repo "target" }
$release = Join-Path $target "release"
$dist = Get-Item -LiteralPath $OutputDirectory -Force
if (!$dist.PSIsContainer) { throw "Ожидался каталог: $OutputDirectory" }

$expected = @{
    'cossacks-remake.exe' = Join-Path $release 'cossacks-remake.exe'
    'net-host.exe' = Join-Path $release 'net-host.exe'
    'OFL-FiraSans.txt' = Join-Path $repo 'crates/client/assets/fonts/OFL.txt'
    'README-player.md' = Join-Path $PSScriptRoot 'README-player.md'
    'Test-Battle.cmd' = Join-Path $repo 'Test-Battle.cmd'
}
$files = @(Get-ChildItem -LiteralPath $dist.FullName -Force)
if ($files.Count -ne $expected.Count) { throw "Ожидалось файлов в пакете: $($expected.Count)" }
foreach ($file in $files) {
    if ($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        $file.Name -cnotin $expected.Keys -or !$file.Length) {
        throw "Недопустимый элемент пакета: $file"
    }
    $source = $expected[$file.Name]
    $hash = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash
    if ((Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash -ne $hash) {
        throw "SHA256 отличается от локального файла: $source"
    }
    Write-Host "$($file.Name) SHA256 $hash"
}

function Invoke-SmokeProcess([string]$Program, [string]$Arguments, [string]$Directory, [string]$RecordDir) {
    $info = [Diagnostics.ProcessStartInfo]::new($Program, $Arguments)
    $info.WorkingDirectory = $Directory
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.StandardOutputEncoding = [Text.Encoding]::UTF8
    foreach ($key in 'APPDATA','LOCALAPPDATA','TEMP','TMP') {
        $info.EnvironmentVariables[$key] = $Directory
    }
    $info.EnvironmentVariables['CR_LOOPBACK_ONLY'] = '1'
    $info.EnvironmentVariables['CR_RECORD_DIR'] = $RecordDir
    $process = [Diagnostics.Process]::Start($info)
    try {
        $output = $process.StandardOutput.ReadToEndAsync()
        if (!$process.WaitForExit(30000)) {
            $process.Kill()
            $process.WaitForExit()
            throw "Превышено время ожидания: $Program"
        }
        $log = $output.GetAwaiter().GetResult()
        Write-Host $log
        if ($process.ExitCode -ne 0) { throw "$Program завершился с кодом $($process.ExitCode)" }
        return $log
    } finally {
        $process.Dispose()
    }
}

# Проверяем хост отдельно, без соседних DLL, настроек и asset-cache.
$temp = [IO.Path]::GetFullPath((Join-Path ([IO.Path]::GetTempPath()) ("m4-" + [guid]::NewGuid())))
if ($temp.StartsWith(($repo + '\'), [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Для изолированного запуска задайте TEMP вне проекта'
}
$runner = (Get-Item -LiteralPath (Join-Path $release 'headless-runner.exe')).FullName
$exe = Join-Path $temp 'net-host.exe'
$replay = Join-Path $temp 'match-42.replay'
New-Item -Path $temp -ItemType Directory | Out-Null
try {
    [IO.File]::Copy((Join-Path $dist.FullName 'net-host.exe'), $exe)
    if ((Get-FileHash -LiteralPath $exe).Hash -ne (Get-FileHash -LiteralPath $expected['net-host.exe']).Hash) {
        throw 'Копия net-host.exe не совпала с release'
    }
    Write-Host "Проверка хоста в $temp"
    # Хост пишет в корень временного каталога, runner получает отдельный путь.
    $log = Invoke-SmokeProcess $exe '--port 0 --scenario battle --per-side 8 --ticks 10 --seed 42 --record .' $temp $temp
    if ($log -notmatch '127\.0\.0\.1:[1-9]\d*' -or $log -notmatch 'лимит 10 тиков достигнут' -or
        !(Get-Item -LiteralPath $replay).Length) {
        throw 'Хост не подтвердил loopback, лимит тиков или запись реплея'
    }
    $result = Invoke-SmokeProcess $runner '--run-replay match-42.replay' $temp (Join-Path $temp 'runner')
    Assert-PackageReplay $result
} finally {
    [IO.File]::Delete($exe)
    [IO.File]::Delete($replay)
    [IO.File]::Delete("$replay.tmp")
    $runnerDir = Join-Path $temp 'runner'
    if ([IO.Directory]::Exists($runnerDir)) { [IO.Directory]::Delete($runnerDir) }
    [IO.Directory]::Delete($temp)
}
Write-Host 'Пакет, loopback и хеш реплея проверены' -ForegroundColor Green
