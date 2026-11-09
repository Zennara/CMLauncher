param([Parameter(Mandatory = $true)][string]$OutputDirectory)
$ErrorActionPreference = 'Stop'
$output = [IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { throw 'Use a new isolated output directory.' }
New-Item -ItemType Directory -Path $output | Out-Null
$profileRoot = Join-Path $output 'Data'
$local = Join-Path $profileRoot 'AppData/Local'
$roaming = Join-Path $profileRoot 'AppData/Roaming'
New-Item -ItemType Directory -Path $local, $roaming -Force | Out-Null
$source = @'
using System;
class Probe {
    static void Main() {
        Console.WriteLine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData));
        Console.WriteLine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData));
        Console.WriteLine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile));
    }
}
'@
[IO.File]::WriteAllText((Join-Path $output 'Probe.cs'), $source)
$compiler = Join-Path $env:WINDIR 'Microsoft.NET/Framework/v4.0.30319/csc.exe'
$previousLocal = $env:LOCALAPPDATA
$previousRoaming = $env:APPDATA
$previousProfile = $env:USERPROFILE
Push-Location -LiteralPath $output
try {
    & $compiler /nologo /out:Probe.exe Probe.cs
    if ($LASTEXITCODE -ne 0) { throw 'Framework probe compilation failed.' }
    $env:LOCALAPPDATA = $local
    $env:APPDATA = $roaming
    $env:USERPROFILE = $profileRoot
    $actual = @(& .\Probe.exe)
    if ($LASTEXITCODE -ne 0 -or $actual.Count -ne 3) { throw 'Framework probe failed.' }
    # AppData is the game's save API. UserProfile is observed only: Windows
    # resolves that known folder independently of the USERPROFILE environment.
    $expected = @($local, $roaming)
    for ($index = 0; $index -lt 2; $index++) {
        if ([IO.Path]::GetFullPath($actual[$index]) -ine [IO.Path]::GetFullPath($expected[$index])) {
            throw "Framework folder $index escaped the isolated profile."
        }
    }
    @{ passed = $true; runtime = '.NET Framework CLR 4, x86'; expectedAppData = $expected; actual = $actual; userProfileIsIsolated = ($actual[2] -ieq $profileRoot) } |
        ConvertTo-Json | Set-Content -LiteralPath (Join-Path $output 'report.json') -Encoding UTF8
    Write-Output 'Framework AppData save-path probe passed. UserProfile is observational, not a sandbox guarantee.'
} finally {
    $env:LOCALAPPDATA = $previousLocal
    $env:APPDATA = $previousRoaming
    $env:USERPROFILE = $previousProfile
    Pop-Location
}
