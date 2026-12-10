param(
    [Parameter(Mandatory = $true)][string]$OutputDirectory,
    [string]$ArtifactsDirectory = "$env:LOCALAPPDATA/CMLauncher/build",
    [string]$UpdateArchiveDirectory,
    [string]$InstallerDirectory
)
$ErrorActionPreference = 'Stop'
$nativeRoot = Split-Path $PSScriptRoot -Parent
$repoRoot = Split-Path $nativeRoot -Parent
$output = [IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { throw 'OutputDirectory must be new. Existing packages are never overwritten.' }
if ($UpdateArchiveDirectory -or $InstallerDirectory) { $env:CMLAUNCHER_RELEASE_BUILD = '1' }
if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $ArtifactsDirectory 'rust' }
& cargo build --locked --release --manifest-path (Join-Path $nativeRoot 'Cargo.toml') -p cmlauncher
if ($LASTEXITCODE -ne 0) { throw 'Rust build failed.' }
New-Item -ItemType Directory -Path $output | Out-Null
Copy-Item -LiteralPath (Join-Path $env:CARGO_TARGET_DIR 'release/cmlauncher.exe') -Destination $output
& dotnet publish (Join-Path $repoRoot 'src/SteamHelper/SteamHelper.csproj') -c Release -r win-x64 --self-contained true --artifacts-path (Join-Path $ArtifactsDirectory 'dotnet') -o (Join-Path $output 'steam-helper')
if ($LASTEXITCODE -ne 0) { throw 'Steam helper publish failed; partial package retained for inspection.' }
Copy-Item -LiteralPath (Join-Path $nativeRoot 'README.md') -Destination (Join-Path $output 'README.md')
Copy-Item -LiteralPath (Join-Path $nativeRoot 'THIRD-PARTY.md') -Destination $output
Copy-Item -LiteralPath (Join-Path $nativeRoot 'VALIDATION.md') -Destination $output
& python (Join-Path $PSScriptRoot 'collect-licenses.py') (Join-Path $output 'third-party-rust') --target x86_64-pc-windows-msvc
if ($LASTEXITCODE -ne 0) { throw 'License collection failed; package is incomplete.' }
& python (Join-Path $PSScriptRoot 'audit_artwork.py') $output
if ($LASTEXITCODE -ne 0) { throw 'Package artwork audit failed.' }
if ($UpdateArchiveDirectory) {
    & python (Join-Path $PSScriptRoot 'package-update.py') $output windows-x64 $UpdateArchiveDirectory
    if ($LASTEXITCODE -ne 0) { throw 'Native update package failed.' }
}
if ($InstallerDirectory) {
    & python (Join-Path $PSScriptRoot 'package-installer.py') $output windows-x64 $InstallerDirectory
    if ($LASTEXITCODE -ne 0) { throw 'Windows installer packaging failed.' }
}
Write-Output "Built $output. Run cmlauncher.exe. No installation or user-data migration was performed."
