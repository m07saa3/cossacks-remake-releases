[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$SourceRoot,
    [Parameter(Mandatory)][ValidatePattern('^v(0|[1-9][0-9]*)[.](0|[1-9][0-9]*)[.](0|[1-9][0-9]*)$')][string]$Version
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $SourceRoot).Path
$out = Join-Path $root "dist/public-$Version"
$zip = Join-Path $root "dist/Cossacks-Remake-Windows-x64-$Version.zip"
if ((Test-Path -LiteralPath $zip) -or (Test-Path -LiteralPath $out)) {
    throw 'Use a new version or output directory. Existing files are never replaced.'
}
function Assert-ReleaseScan([string]$Path) {
    $defender = Get-MpComputerStatus -ErrorAction Stop
    if (!$defender.AntivirusEnabled -or !$defender.RealTimeProtectionEnabled) {
        throw 'Microsoft Defender must be active for release verification.'
    }
    Start-MpScan -ScanType CustomScan -ScanPath $Path -ErrorAction Stop
    $detections = Get-MpThreatDetection -ErrorAction Stop |
        Where-Object { $_.Resources -match [regex]::Escape($Path) }
    if ($detections -or !(Test-Path -LiteralPath $Path)) {
        throw 'Release blocked by antivirus. Investigate before proceeding.'
    }
}
$old = $env:REMAKE_BUILD
$oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
$oldTarget = $env:CARGO_TARGET_DIR
Push-Location -LiteralPath $root
try {
    $env:REMAKE_BUILD = $Version
    $env:CARGO_TARGET_DIR = Join-Path $root 'target/public-release'
    $env:CARGO_ENCODED_RUSTFLAGS = @("--remap-path-prefix=$env:USERPROFILE=/user","--remap-path-prefix=$root=/workspace") -join [char]31
    & ./dist.ps1 -OutputDirectory $out
    $runner = Join-Path $env:CARGO_TARGET_DIR 'release/headless-runner.exe'
    Assert-ReleaseScan $runner
    Assert-ReleaseScan $out
    $blocked = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'blocked-sha256.txt')
    foreach ($program in 'net-host.exe','cossacks-remake.exe') {
        $hash = (Get-FileHash -LiteralPath (Join-Path $out $program) -Algorithm SHA256).Hash
        if ($hash -in $blocked) { throw "Blocked executable: $program" }
    }
    & ./tools/verify-dist.ps1 -OutputDirectory $out
    foreach ($file in 'LICENSE','NOTICE','THIRD-PARTY-NOTICES.txt','CHANGELOG.md') {
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot $file) -Destination $out
    }
    $names = @('cossacks-remake.exe','net-host.exe','OFL-FiraSans.txt','README-player.md','Test-Battle.cmd','LICENSE','NOTICE','THIRD-PARTY-NOTICES.txt','CHANGELOG.md')
    $paths = $names | ForEach-Object {Join-Path $out $_}
    Compress-Archive -LiteralPath $paths -DestinationPath $zip -CompressionLevel Optimal
    Assert-ReleaseScan $zip
    $digest = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
    "$digest  $([IO.Path]::GetFileName($zip))" | Set-Content -LiteralPath "$zip.sha256" -Encoding ascii
    Write-Output $zip
} finally {
    $env:REMAKE_BUILD = $old
    $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
    $env:CARGO_TARGET_DIR = $oldTarget
    Pop-Location
}
