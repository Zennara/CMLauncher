# CMLauncher.NET

CMLauncher.NET is a custom game launcher for the *CastleMiner* series (*CastleMiner Z* and *CastleMiner Warfare*), built with WPF for Windows. It allows users to download, manage, and play multiple different versions of the games, which is particularly useful for the modding community and for experiencing historical builds.

The launcher integrates with Steam for authentication and content delivery, using a bundled version of `DepotDownloader` to fetch specific game versions directly from Steam's CDN.

## Features

*   **Multi-Version Management**: Download and switch between various historical and beta versions of *CastleMiner Z* and *CastleMiner Warfare*.
*   **Isolated Installations**: Create multiple, independent installations for each game. Each installation has its own game files and a separate data directory for saves and settings, preventing conflicts.
*   **Steam Integration**: Authenticates with your Steam account to verify game ownership and download files legally. It can also manage and launch your official Steam installation.
*   **Game Version Cache**: Caches downloaded game versions locally in `%APPDATA%/.castleminer` to avoid re-downloading.
*   **Modern UI**: An intuitive graphical interface to browse, create, and launch your game installations.
*   **Automatic Updates**: The launcher can check for and apply its own updates.

## Getting Started

### Installation

1.  Download the latest `CMLauncher-*.zip` file from the [Releases](https://github.com/Zennara/CMLauncher.NET/releases) page.
2.  Extract the contents of the zip file to a folder on your computer.
3.  Run `CMLauncher.exe`.

### First-Time Setup

On the first launch, the application will prompt you for your Steam credentials. This is necessary to authenticate with Steam's servers to verify that you own the games and to download the game files. Your credentials are used to communicate with the Steam API via the integrated DepotDownloader tool.

## How to Use

### Selecting a Game

Select *CastleMiner Z* or *CastleMiner Warfare* from the main navigation sidebar on the left to manage that game's installations.

### Creating a New Installation

1.  Navigate to the **Installations** tab.
2.  Click the **New Installation** button.
3.  In the dialog, give your installation a name and choose an icon.
4.  Select the desired game version from the dropdown menu. The list is populated with known public and beta builds.
5.  Click **Install**. The launcher will download the selected version (if not already cached) and set up a new isolated installation.

### Launching a Game

1.  Go to the **Play** tab.
2.  From the installation selector at the bottom-left of the window, choose the installation you wish to play.
3.  Click the large **PLAY** button on the bottom-right.

You can also launch, edit, or delete installations directly from the **Installations** tab.

## Building from Source

### Prerequisites

*   .NET 9 SDK
*   Visual Studio 2022 (or another compatible editor)

### Build Steps

1.  Clone the repository:
    ```sh
    git clone https://github.com/Zennara/CMLauncher.NET.git
    ```
2.  Open the solution file `CMLauncher.NET.sln` in Visual Studio.
3.  Build the `CMLauncher` project. The compiled application will be located in `src/CMLauncher/bin/`.

## Project Structure

*   `src/CMLauncher/`: The main WPF application project, containing all UI and core launcher logic.
*   `src/DepotDownloader/`: An embedded library project based on `DepotDownloader` used for communicating with Steam and downloading depot files.
*   `data/`: Contains JSON manifest files (`cmz-manifests.json`, `cmw-manifests.json`) that map version names to Steam depot manifest IDs, populating the version selection dropdowns.
*   `scripts/`: A collection of PowerShell and batch scripts for development and release tasks, such as generating manifests for the auto-updater and packaging release builds.
