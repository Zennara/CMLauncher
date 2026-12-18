# CMLauncher (native launcher)

Rust/egui launcher with a private C# SteamKit2 helper for CastleMiner Z and
CastleMiner Warfare. It does not invoke or link the old DepotDownloader project.
CMLauncher also installs CMZ Redux from its native Windows and Linux releases.

## Install

Download the installer for your platform from the [CMLauncher releases](https://github.com/Zennara/CMLauncher/releases).

The online setup downloads the latest stable compatible launcher by default. If
only previews are available, it defaults to the latest preview. Pick any listed
version to install it. On a computer with a registered copy, open the same setup
file to change versions, repair the installed version, or uninstall. Repair
requires that version to still be available for download. Uninstall works without
internet. After setup, CMLauncher handles updates through its usual update prompt.

- Windows online setup: `CMLauncher-Online-Setup-windows-x64.exe`.
- Linux and SteamOS online setup: `CMLauncher-Online-Install-linux-x64.desktop`.

The complete installers also work offline:

- On Windows, open `CMLauncher-Setup-windows-x64.exe`. Setup installs for the current user, creates a Start menu shortcut, and registers an uninstaller in Installed Apps. Desktop and Steam shortcuts are optional.
- On Linux, Steam Deck, and Steam Machine, open `CMLauncher-Install-linux-x64.desktop` and approve the desktop's launch prompt. This single file contains the complete package and opens graphical setup. The default installation folder is `$XDG_DATA_HOME/cmlauncher/app`, or `~/.local/share/cmlauncher/app`. Setup creates an application menu entry and offers desktop and Steam shortcuts.

For SteamOS Gaming Mode, select **Add CMLauncher to Steam** and choose the Steam account to use. If Steam is open, setup asks permission to close and restart it. Save and close any active games before allowing that restart. Setup keeps the other Steam shortcuts and creates a backup before changing the shortcut file. The new shortcut opens CMLauncher fullscreen, where **Play** launches the selected game.

The included Steam helper is self-contained. Installing CMLauncher does not require a .NET or Rust SDK. Linux still requires the graphical runtime libraries listed below. The launcher uses the same game library and saves after setup and subsequent updates.

Uninstall from Windows Installed Apps, or use the Linux application entry's **Uninstall CMLauncher** action. Linux also supports `cmlauncher --uninstall-launcher`. Uninstall removes application files and matching generated OS shortcuts. Game libraries, saves, edited shortcuts, and Steam shortcut/controller settings are retained.

## Portable packages

Windows: extract the complete package and run `cmlauncher.exe`.
Windows uses Direct3D 12 with synchronized presentation. Use `--opengl` to
compare the previous renderer if troubleshooting display behavior. Linux retains
the OpenGL renderer. Physical display flicker still requires device validation.
Linux: extract the complete package, keep `steam-helper/` beside `cmlauncher`, and
run `./cmlauncher`. Linux packages target x86-64 glibc systems. The .NET helper is
self-contained; users do not need to install the .NET runtime.

The launcher uses the existing `.castleminer` data format. On Windows the default
is `%APPDATA%/.castleminer`; on Linux it is `$XDG_DATA_HOME/.castleminer`, falling
back to `~/.local/share/.castleminer`. Use `--data-dir PATH` for another library.
No saved WPF passwords are imported. Native settings use a separate
`native-launcher-settings.json` file.

At startup, choose **Sign in with QR code**, **Sign in with password**, or
**Proceed offline**. Scan the QR code with Steam Mobile and approve it in the app.
The countdown shows how much time is left in the sign-in session. Steam refreshes
the code during the session.
Password sign-in still supports the verification method Steam requires, including
email codes for accounts that use them. A saved Steam session is restored
automatically. Offline mode allows local games, folder imports, and cached
versions. Open the account header to sign in later.

Games start without a console by default on Windows. Turn on **Settings >
Show game console on launch** to view game output in a separate window.
Closing that window leaves the game running. Some games produce no output.

On the built-in on-screen keyboard, press **X** to delete a character
or hold **X** to keep deleting.

### Launcher artwork

The original CMLauncher app icon is approved for distribution. The launcher
also bundles the RX sidebar icon and a gameplay screenshot for the CMZ Redux
Play tab. Both work offline. Other games use a neutral background and title
text until their artwork loads.
All launcher actions work with these defaults. Artwork discovery runs in the
background. For Resurrection, CMLauncher first uses Steam's local artwork. After
sign-in it downloads a missing logo from DigitalDNA and a missing background
and sidebar icon from Steam. It caches these images under `artwork/resurrection/` for offline play.

For CastleMiner Z and Warfare the launcher reads the named `Logo` sprite from
the installed game's `Content/UI/SpriteSheet.xnb`. It loads the title's menu
background and looks in Steam's library artwork cache for missing images,
including sidebar icons. CMLauncher game installations and cached versions are
also searched. On Linux this includes Steam Deck and Flatpak Steam locations.

The installation picker renders block thumbnails using local CastleMiner Z
terrain or prepared Redux terrain. A local CastleMiner Warfare installation
adds 25 more block icons for any game. They stay available from the local
cache if Warfare is later removed. Each game's thumbnails are cached
separately under `artwork/`. **Refresh** on the
Installations tab checks artwork again after an external Steam installation.
CMLauncher also refreshes it after its own installation work.

### CMZ Redux

1. Choose **CMZ Redux** in the sidebar and select **Download**. CMLauncher fetches
   the native release for Windows or Linux x86-64. This step works without a Steam login.
2. Select **Install**. CMLauncher checks CastleMiner Z in your Steam libraries,
   your CMLauncher installations, and the compatible depot cache. If the 916 original
   files match the release, installation can finish offline. Otherwise, sign in
   with a Steam account that owns CastleMiner Z to fetch the compatible depot.
   The bottom bar shows download and conversion progress.
3. Select **Play**. **Latest Stable** follows the newest compatible regular
   release. **Latest Preview** follows that same release until a higher-version
   preview is available. Both check for updates on Play. The selector shows the installed
   version alongside the channel. When an update is available, CMLauncher downloads
   it, prepares the files, then starts the game. An unreachable release service
   leaves the installed version playable. The Start menu and Linux applications
   menu shortcuts open their registered installations directly.

Open **CMZ Redux > Patch Notes** to read the game's GitHub release notes,
newest version first. **Latest Stable** shows stable releases. **Latest Preview**
includes previews. A pinned installation follows its release's channel. Change
the selected installation in the bottom bar to switch histories. **Refresh**
checks GitHub again without updating the game.

Use **Installations > New installation** to create another installation with its own
saves. Choose a block icon, name the installation, and pick a channel or a specific
release. A pinned installation stays on that version. Existing preview installations retain their saves and follow Latest Preview.
Choose **… > Edit** on an installation card to change its name, block icon or
version. **Save changes** updates the name and icon even offline. Existing
app menu shortcuts keep their original names. If you change the version, review
the current and requested versions before confirming.
Switching keeps the same save folder. Players are responsible for backing up saves
before opening them in another build. A channel with no compatible release yet can
be selected for a new installation and downloaded once a release exists.

CMLauncher lists the game under **CMZ Redux > Installations**. Program files come
from the public [CMZ Redux releases](https://github.com/Zennara/CMZ-Redux-Releases/releases).
On Windows, Install checks for the two legacy DirectX audio libraries used by the game.
If they are missing, follow CMLauncher's **Get the DirectX runtime** link and run Microsoft's
setup. Select **Install** again to finish registering the already-prepared files.

Updates reuse program files when their size and SHA-256 match the new
release. A new package is verified before activation. If the converter
and sources still match, the installation keeps its prepared assets.
Converters with cache validation can also reuse intact groups of textures,
audio, models and icons from previous installs. Saves stay in each install's
own Data folder. If Steam has to repair a partial download, its helper
checks local files against the depot manifest first.

### Original CastleMiner games

1. Choose CastleMiner Z or Warfare from the original game sidebar.
2. Open **Installations > New Installation**, choose an icon, name the installation, and select a historical build.
   The CastleMiner Z version list starts with Modern, Legacy and Classic shortcuts.
   The same three versions also appear in their original catalog positions.
3. Sign in through the account header if that build is not already cached. Steam
   Guard prompts stay in the launcher. Steam checks access to the requested depot.
4. After download verification, the version is cached and copied into its own
   installation. Choose it in the bottom selector and press **PLAY**.

You can also copy an existing game folder without modifying its source, duplicate
an installation including saves, rename it, or switch to a cached version while
retaining the previous Game directory as a backup. The installation's **... > Edit**
menu contains these management controls; **Folder** opens its game files.
Delete installation requires confirmation and removes its files, saves, mods,
and backups. Existing archives remain restorable. There is no online mod catalog.
File operations show a red progress bar and scrolling status log, with measured
entry counts for copying/deletion and an animated indicator for unmeasured phases.

The native UI uses the WPF launcher's charcoal/red palette, 200-pixel game sidebar,
Play/Installations/Patch Notes tabs, original artwork, and bottom play bar. The
Resurrection entry remains the original artwork/wishlist page, not another managed
client. News cards remain placeholders. Patch Notes includes the game's original
29 CMZ release-note sections and all 74 cataloged CMZ builds, including 35 betas,
ordered newest first. Reconstructed public release notes compare the shipped build
with the previous public release. Beta notes compare with the immediately preceding
catalog build. The earliest release serves as the baseline. Original
release summaries retain their original labels instead of being assigned to betas.
The comparisons establish source changes, not runtime or compiled-asset behavior.
Native compatibility settings remain in Launcher Settings.

### CMLauncher updates

At startup CMLauncher checks its public GitHub releases in the background. A newer
native package for this platform opens a popup with the version, changelog, and
GitHub release link. Select **Update and restart** to verify and activate it, or
**Later** to keep using the current version. Select **Don't show again** to turn
off future startup checks. You can turn them back on in **Launcher Settings**.

**What's New** shows the installed launcher version and GitHub release notes
in descending version order. Stable builds show stable releases. Preview builds
also show previews. **Receive preview launcher builds** controls update offers
independently of this list. If startup checks are off, opening **What's New**
loads the notes without opening an update prompt.

Use **What's New → Check for Updates** to refresh the list and check for a newer build. A manual
offer includes **Update and restart** and **Later**. Updating CMLauncher preserves
the game library and saves.

Steam credentials travel through private stdin/stdout pipes, never process
arguments. The launcher stores its refresh token in Windows Credential Manager
or Linux Secret Service, not in settings or plaintext files. Passwords are not
saved. Linux/Steam Deck needs a running session D-Bus and an unlocked Secret
Service keyring (such as GNOME Keyring or a compatible KWallet). If the keyring
is unavailable, sign-in works for the current session and a visible warning
explains that it could not be remembered. There is no plaintext fallback.

**Sign out and forget login** deletes the saved session. The launcher waits for
pending credential writes/deletion before closing and reports deletion failures.
Expired tokens require a fresh sign-in. Choosing offline does not delete a saved
login. Closing the app ends the helper connection, but retains the securely saved
session for next time.

After sign-in, the account header uses the user's Steam persona name and fetched
profile picture in a square. An empty square remains if Steam has not supplied an
avatar or the picture cannot be downloaded. Private beta branch passwords are not supported.
Availability of historical manifests is controlled by Steam; the catalog is not
a guarantee that every manifest remains downloadable.

## Linux and Steam Deck

Install Steam and a compatible Proton version, or configure Wine in Settings.
The launcher discovers common Steam, Flatpak Steam, and Proton locations. Settings
can override the Steam folder and Proton/Wine executable. Proton must point to its
`proton` script, not the Steam executable. Per-installation compatibility prefixes
live in `Data/proton` or `Data/wine`.

For Gaming Mode, add `cmlauncher` as a non-Steam game and set launch options to
`--fullscreen`. Do not force the launcher itself through Proton: it is a Linux
executable. Select a Gamepad layout for native SDL3 input. The launcher and
Redux accept Steam virtual controllers by default and respect an explicit
`SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD` override. Alternatively,
Steam Input can map navigation to Tab, Shift+Tab, Enter and Escape.

- Use the D-pad or left stick to navigate the main area. A selects. B or Escape closes
  the open menu, dialog or keyboard and leaves the current tab selected.
- In Installations, Up and Down select an installation immediately and focus
  its primary action. Left and Right move between the row's available actions.
  X opens New Installation. Y refreshes installations or the current game's
  patch notes. Start plays the selected installation when Play is visible.
- In What's New and Settings, press Y to check for launcher updates.
- When editing a Redux installation, Select opens the installation folder,
  Y refreshes versions, B cancels and Start saves. Use the D-pad or left stick
  to move through the fields or the icon grid. The right stick scrolls the grid.
- Scroll long lists and patch notes with the right stick without moving focus.
- Start (Menu, Options or +) activates Play for the highlighted installation.
  On Resurrection it opens the Steam store page for Wishlist. Start never
  selects Download or Install.
- Button icons use the controller type reported by SDL3. A keyboard press or
  mouse click hides the prompts. Steam Input may report a virtual Xbox controller.
- LB and RB cycle through Play, Installations and Patch Notes on games with tabs.
- Select (View, Share/Create or −) or a click on the account row opens Steam
  Account. Press Select again or B to return to the previous game and tab.
- LT and RT cycle through the games, What's New and Settings, wrapping at
  either end. They stay inactive while Steam Account is open.
- Press A on a text field or tap it on a touchscreen to open the keyboard.
  In controller mode, clicking an installation name also opens the keyboard.
  Navigating past a field or clicking in mouse mode leaves it closed. B dismisses it.
  In Settings, System tries the desktop keyboard and falls back to Built-In.
  Choose Built-In to use the launcher keyboard directly or None to disable it.
  In the built-in keyboard, A types. Hold A and move left or right for a number
  or accent. X erases, Y inserts a space, LB/RB move the caret and LT switches
  to symbols. Start accepts the text. B cancels without changing the field.
  Click the right stick (RS or R3) once for Shift or twice within 300 ms for
  Caps Lock. Click again to turn Caps Lock off.
  Mouse and touch input remain available.
- Steam+X can also open Steam's keyboard.

The launcher being Linux-native does not make the original games Linux-native.
Their XNA/.NET prerequisites, Steam integration and individual builds still need
working compatibility environments. Existing Windows `Data/AppData` saves are
not automatically converted into a Proton/Wine prefix. Keep the original Data
directory and migrate saves explicitly after checking the target game's layout.
Physical Steam Deck/controller and real account checks are listed separately in
the validation record; a Linux build alone does not establish them.

## Build and test

Requires Rust, .NET SDK 10, CMake, and the platform's native build tools. Linux builds also
need pkg-config, libudev, X11/Wayland, xkbcommon, and OpenGL development libraries.
For Ubuntu: `build-essential cmake pkg-config libudev-dev libx11-dev libwayland-dev
libxkbcommon-dev libxkbcommon-x11-0 libgl1-mesa-dev libxcb-shape0-dev libxcb-xfixes0-dev`.
The Linux runtime also needs these shared libraries; missing
`libxkbcommon-x11.so.0` prevents the X11 window from opening.

```text
cargo test --manifest-path native/Cargo.toml --workspace
dotnet build src/SteamHelper/SteamHelper.csproj --artifacts-path <build-cache>
dotnet <build-cache>/bin/SteamHelper/debug/SteamHelper.dll --self-test
```

Set `CM_LAUNCHER_TEST_HELPER` to a built helper and run
`cargo test --manifest-path native/Cargo.toml -p cmlauncher real_helper_pipe -- --ignored`
for the real private-pipe handshake/pre-login rejection test. It does not contact
Steam. Core test fixtures use `CM_LAUNCHER_TEST_ROOT` when configured.
On Windows, the ignored `windows_vault_persists_across_reopened_entries` test
writes, reopens, and deletes a uniquely named validation credential. It never
reads the production Steam session. Running all tests with `--include-ignored`
also runs that isolated OS-vault check.

Package Windows with `native/scripts/build.ps1 -OutputDirectory <new-folder>
-ArtifactsDirectory <build-cache>`, or Linux with
`bash native/scripts/build.sh <new-folder> <build-cache>`. These build local
packages only; they do not push, publish, update the old launcher, or touch saves.
Ship the helper's `third-party/` folder with it.

Add `-InstallerDirectory <new-installer-folder>` to the Windows build to create its setup executable. NSIS must be installed on the build machine. On Linux use `bash native/scripts/build.sh <new-package> <build-cache> "" <new-installer-folder>` to create the self-contained desktop installer. Installer builds use the clean release version from `native/VERSION`. Both installers can also be built from an existing complete package with `python3 native/scripts/package-installer.py <package> windows-x64|linux-x64 <new-installer-folder>`. The packager uses the executable's actual version, including a development commit suffix when present, and writes a SHA-256 file beside the installer.

Add `--bootstrap` to `package-installer.py` to build the online setup file for
that platform. Reuse it across launcher releases. Each new launcher release
still needs the platform update archives described below. Online setup uses
the same archives and verifies the size and SHA-256 reported by GitHub.

Use `cmlauncher --data-dir <isolated-fixture> --smoke-output <new-folder>` for
twenty native screenshots and a JSON report, including Redux installation progress and patch notes,
starting with the sign-in gate and
then explicitly proceeding offline. This mode never accesses the credential vault, authenticates, or
launches a game automatically. It is render validation, not end-to-end download
or game compatibility proof. To render **What's New** offline, set
`CMLAUNCHER_SMOKE_RELEASES` to a local JSON response from the GitHub releases
API. For **CMZ Redux > Patch Notes** (screen 19), set `CMZ_REDUX_SMOKE_RELEASES`
to a local JSON response from the CMZ-Redux-Releases feed. The smoke test
reads only the notes and cannot install an update from either file.

`native/VERSION` is the single version source, for example `0.1.0-alpha`: no
leading `v`, no `+` build metadata. Local builds embed `<version>+<7-char commit>`
and show it as `v<version>+<commit>` in the sidebar and Settings. Setting
`CMLAUNCHER_RELEASE_BUILD=1` drops the commit suffix; the build scripts set it
when an update archive directory is passed. Release tags are `v<version>`.

The in-app updater has a stable and a preview channel ("Receive preview launcher
builds" in Settings). Stable skips releases that GitHub marks as pre-release or whose
tag has a suffix such as `-alpha` or `-rc.1`. Until the user picks a channel, it
follows the installed build: pre-release installs get previews, stable installs do
not. Turning previews off never downgrades; the user waits for the next newer stable.
Still tick "Set as a pre-release" for preview tags so GitHub's "Latest" badge
stays on the newest stable release.

For a native update release, set `native/VERSION` to the intended release version
before building. Pass `-UpdateArchiveDirectory <release-dir>` to the Windows build
or pass `<release-dir>` as the Linux build's third argument. Attach the generated
`cmlauncher-native-windows-x64.tar.gz` and `cmlauncher-native-linux-x64.tar.gz` to
the corresponding CMLauncher GitHub release. Follow the
[player release notes guide](../.github/actions/release-notes/README.md)
to validate the Markdown and show it for review before publishing. Publication
sends the same notes to Discord. Reuse the existing online setup files for routine releases.
Build complete offline installers only when needed. For routine releases, omit
`-InstallerDirectory` on Windows and the fourth build argument on Linux.
