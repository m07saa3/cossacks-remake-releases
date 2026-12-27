[CmdletBinding(SupportsShouldProcess)]
param(
    [Parameter(Mandatory)][string]$Archive,
    [Parameter(Mandatory)][ValidatePattern('^v(0|[1-9][0-9]*)[.](0|[1-9][0-9]*)[.](0|[1-9][0-9]*)$')][string]$Version
)
$ErrorActionPreference = 'Stop'
$repository = 'm07saa3/cossacks-remake-releases'
$path = (Resolve-Path -LiteralPath $Archive).Path
if ([IO.Path]::GetFileName($path) -cne "Cossacks-Remake-Windows-x64-$Version.zip") {
    throw 'Archive name must match the declared release version.'
}
$hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
$checksum = (Get-Content -Raw -LiteralPath "$path.sha256").TrimEnd()
if ($checksum -cne "$hash  $([IO.Path]::GetFileName($path))") { throw 'Checksum mismatch.' }
$blocked = @(Get-Content -LiteralPath (Join-Path $PSScriptRoot 'blocked-sha256.txt'))
$names = @('cossacks-remake.exe','net-host.exe','OFL-FiraSans.txt','README-player.md','Test-Battle.cmd','LICENSE','NOTICE','THIRD-PARTY-NOTICES.txt','CHANGELOG.md')
if ($hash -in $blocked) { throw 'Archive is blocked.' }
$zip = [IO.Compression.ZipFile]::OpenRead($path)
try {
    if ($zip.Entries.Count -ne $names.Count) { throw 'Unexpected entry count.' }
    foreach ($name in $names) {
        $items = @($zip.Entries | Where-Object { $_.FullName -ceq $name })
        if ($items.Count -ne 1 -or $items[0].Length -le 0 -or $items[0].Length -gt 256MB) {
            throw "Unexpected archive member: $name"
        }
        $entry = $items[0].Open()
        try {
            $memberHash = (Get-FileHash -InputStream $entry -Algorithm SHA256).Hash
            if ($memberHash -in $blocked) { throw "Blocked file: $name" }
            if ($name -in 'CHANGELOG.md','LICENSE','NOTICE','THIRD-PARTY-NOTICES.txt') {
                $expected = Get-FileHash -LiteralPath (Join-Path $PSScriptRoot $name) -Algorithm SHA256
                if ($memberHash -ne $expected.Hash) { throw "Release document mismatch: $name" }
            }
        } finally { $entry.Dispose() }
    }
} finally { $zip.Dispose() }
# PowerShell 7 autoloads Defender via a Windows PowerShell compatibility module.
# Validate even in preview mode. Only the GitHub upload uses ShouldProcess.
function Assert-DraftScan([string]$Path) {
    $WhatIfPreference = $false
    $state = Get-MpComputerStatus -ErrorAction Stop
    if (!$state.AntivirusEnabled -or !$state.RealTimeProtectionEnabled) { throw 'Defender is required.' }
    Start-MpScan -ScanType CustomScan -ScanPath $path -ErrorAction Stop
    if (Get-MpThreatDetection -ErrorAction Stop | Where-Object { $_.Resources -match [regex]::Escape($path) }) {
        throw 'Release blocked by antivirus.'
    }
}
Assert-DraftScan $path
if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $hash) { throw 'Archive changed during validation.' }
$dirty = git -C $PSScriptRoot status --porcelain
if ($LASTEXITCODE -ne 0 -or $dirty) { throw 'The release checkout must be clean.' }
$commit = git -C $PSScriptRoot rev-parse HEAD
if ($LASTEXITCODE -ne 0) { throw 'Cannot resolve release commit.' }
if ($PSCmdlet.ShouldProcess("$repository $Version", 'Upload private draft for manual review')) {
    $flags = @()
    if ($Version -like 'v0.1.*') { $flags += '--prerelease' }
    gh release create $Version $path "$path.sha256" --repo $repository --target $commit --draft @flags --title "Cossacks Remake $Version" --notes-file (Join-Path $PSScriptRoot 'CHANGELOG.md')
    if ($LASTEXITCODE -ne 0) { throw 'GitHub draft creation failed.' }
}
