# Catapult

Catapult is the launcher for CastleMiner Z, CastleMiner Warfare and their
community rewrites. It is an unofficial fan project, not affiliated with DigitalDNA.

The native Rust launcher is in [`native/`](native/README.md), with its C#
SteamKit2 helper in [`src/SteamHelper/`](src/SteamHelper/README.md). It targets
Windows, desktop Linux, and Steam Deck without the DepotDownloader executable.
The legacy WPF launcher (CMLauncher.NET) described below is retained during validation; see the native documentation
for build instructions and remaining live-account/game compatibility checks.

## Overview

CMLauncher.NET is a Windows desktop application that lets users download, manage, and launch multiple versions of the *CastleMiner Z* and *CastleMiner Warfare* games. It solves the problem of Steam's single-version constraint by integrating directly with Steam's content delivery infrastructure to fetch and cache any historical game build.

## Why This Exists

The official Steam client only maintains a single, current installation of each game. CMLauncher.NET fills the gap for the CastleMiner modding and preservation community, who need access to specific historical builds, beta releases, and parallel installations — each with isolated save data — without disrupting their main Steam installation.

## Tech Stack

- **Language:** C# (.NET 8, WPF)
- **UI Framework:** Windows Presentation Foundation (WPF), built entirely in code-behind (no DataBinding/MVVM)
- **Steam Integration:** Bundled [DepotDownloader](https://github.com/SteamRE/DepotDownloader) (via SteamKit2) for authenticated Steam CDN access
- **Auto-Updates:** AutoUpdaterDotNET, GitHub Releases API
- **Serialization:** System.Text.Json
- **Folder Dialogs:** Ookii.Dialogs.Wpf
- **Manifest Data:** Remote JSON files hosted on GitHub, fetched over HTTP at runtime

## Key Features

- **Multi-version management:** Browse and install any historical or beta build of CastleMiner Z or CastleMiner Warfare from a curated version manifest.
- **Isolated installations:** Each installation maintains a separate `Game/` directory and `Data/` directory (for saves and settings), preventing version conflicts.
- **Steam authentication:** Authenticates against Steam to verify game ownership before allowing downloads, with full Steam Guard and 2FA support.
- **Version cache:** Downloaded builds are cached in `%APPDATA%\.castleminer` so switching between versions does not require re-downloading.
- **Steam installation awareness:** Detects and can launch the user's existing official Steam installation alongside custom-managed ones.
- **Self-updating:** Checks the GitHub Releases API on startup and prompts the user to apply updates when a newer launcher version is available.
- **In-app terminal:** Exposes a console window for direct DepotDownloader interaction when Steam Guard or manual intervention is required.

## Architecture

The project is organized as a single WPF application (`CMLauncher.csproj`) with a bundled copy of DepotDownloader as a sibling project. The UI is structured around a `MainWindow` shell with a sidebar that navigates between pages (`HomePage`, `InstallationsPage`, `ModContentPage`, `SettingsPage`, `ChangelogPage`), all constructed programmatically in code-behind rather than declarative XAML.

`InstallationService` is a large static partial class divided across several files, each handling a distinct concern: credential management, DepotDownloader process invocation, ownership probing, Steam Guard prompt detection, download progress, and auth flow recovery. `ManifestService` fetches version lists from JSON files hosted in the repository itself. `LauncherSettings` persists user preferences and cached credentials to a JSON file in the root data directory. `SteamLocator` reads the Windows registry and Steam VDF files to detect existing local Steam installations.

---

## Installation / Getting Started

### Prerequisites

- Windows 10 or later
- .NET 8 Runtime (or SDK if building from source)
- A Steam account that owns *CastleMiner Z* and/or *CastleMiner Warfare*

### Running a Release Build

1. Download the latest `CMLauncher-*.zip` from the [Releases](https://github.com/Zennara/Catapult/releases) page.
2. Extract the archive to any folder. The `depot-downloader/` subdirectory must remain alongside `CMLauncher.exe`.
3. Run `CMLauncher.exe`. On first launch, the application will prompt for Steam credentials.

### Building from Source

```bash
git clone https://github.com/Zennara/Catapult.git
cd Catapult
dotnet build CMLauncher.NET.sln
```

Publishing the legacy WPF launcher requires Python 3 on PATH for the artwork check. Use a new staging directory for the self-contained ZIP.

```powershell
dotnet publish src/CMLauncher/CMLauncher.csproj -c Release -r win-x64 -p:PublishDir="$PWD/publish-wpf"
```

The launcher expects `depot-downloader/DepotDownloader.exe` to exist relative to its own executable. Ensure the DepotDownloader project is built and placed in that location before running.
