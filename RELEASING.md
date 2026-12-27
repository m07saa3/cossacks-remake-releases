# Windows releases

Build from a complete development checkout using Windows x64, the MSVC Rust toolchain pinned in `rust-toolchain.toml`, Visual Studio C++ Build Tools, the Windows SDK and PowerShell 7. Use a fresh version for each upload.

Use `v0.1.N` for test builds, incrementing N once per release. Number 1 is blocked. The first release after the migration is `v0.1.7`.

1. Review changes and update the change log. Keep each gameplay change in a separate commit. Run the full development checks.
2. Run `./Package.ps1 -SourceRoot <checkout> -Version v0.1.7` from this repository. The script builds the client and host together, checks the package against the release binaries and verifies a local match and replay. It outputs a ZIP and SHA-256 file under the checkout's dist directory.
3. Review the ZIP. Keep local settings, invitation files, game data and recordings out of the release. Publish the reviewed commit and create a GitHub Release from that commit with the ZIP and its checksum. Mark previews as pre-releases.
4. Download the release and compare the checksum using `Get-FileHash -Algorithm SHA256 <archive>`.

The source archives generated automatically by GitHub are not the Windows package.
The Windows package and archive must pass Microsoft Defender scans. Never distribute a flagged build. If a detection occurs, stop the release and investigate it.

## Draft review

After pushing a clean release commit, run the following command in PowerShell 7 with GitHub CLI installed and authenticated. Replace the sample path and version with the reviewed release.

```powershell
./New-ReleaseDraft.ps1 -Archive C:\Builds\Cossacks-Remake-Windows-x64-v0.1.7.zip -Version v0.1.7 -WhatIf
```

The check validates the checksum, exact member names, blocked hashes, release documents, antivirus result and clean checkout. Omit `-WhatIf` to upload the files to a **draft**. Review the target commit, assets, changes and preview flag in GitHub before publishing. The script never publishes a draft automatically.
