# Development preview validation

Verified 2026-11-09. This is a local development preview, not a public release.

### 2026-12-01 native release updates

The launcher popup render test checks the release version, GitHub link, changelog,
and update and dismissal actions. Platform fixtures cover digest and size checks,
archive paths, legacy package exclusion, version ordering, and damaged receipts.
Windows and Linux validation packages were compared against their built files.
Testing used local packages. The public CMLauncher feed currently has only the legacy
.NET release.

### 2026-12-02 Redux release selection

The Windows live resolver selected `v0.2.0` for Latest Stable and Latest Preview
and `v0.1.0-preview.2` for the exact pin. Channel tests cover a newer preview
taking the lead, its regular release taking over, and forward-only updates on Play.
Installation tests cover separate save folders, shortcut identity, interrupted
version changes, and warning dismissal.


## Local launcher artwork, 2026-11-30

The Windows and Linux release packages are built with the legacy artwork
directory absent. Both native packaging scripts run `scripts/audit_artwork.py`
on the completed staging directory. Temporary game files, rendered screens and
the user's thumbnail cache belong outside it.

The owned-game regression tests exercise the actual Steam content. Set
`CMLAUNCHER_TEST_ART_STEAM` to a Steam client with both originals installed,
`CM_TEST_BLOCK_CONTENT` to the CastleMiner Z Content directory, and
`CM_TEST_BLOCK_ASSETS` to the matching prepared Redux assets directory. Run:

```
cargo test --locked -p cmlauncher reads_owned_game_menu_art -- --ignored
cargo test --locked -p cmlauncher owned_content_matches_prepared_terrain -- --ignored
```

CastleMiner Z and Warfare supplied their original 1280×720 backgrounds and
named title sprites. Both matched an independent decode pixel for pixel, and
all 44 block thumbnails matched between original terrain and prepared terrain.
On Linux under WSL2 the 17-screen render check also ran on an empty profile
without Steam content. Physical Steam Deck rendering still needs verification.

## CMZ Redux installer, 2026-11-30

The Windows and Linux integration tests used a packaged release and independently
found the actual CastleMiner Z Steam installation. Both completed the native
conversion, registered the game in an isolated application menu, preserved a
test save, and restored **Launch** after reopening CMLauncher. The source verifier
matched all 916 files in Steam manifest `4451772915347819054`. Release acquisition
tests cover digest mismatches, failed HTTP requests, timeouts, and retries.

The fallback test used the 916 original files from a previously downloaded Steam
depot and a local helper completion receipt. It used the final `v0.1.0-preview.1`
package, reopened the resulting installation, and launched the real Windows game
through CMLauncher. It rendered 90 frames on an RTX 4070 using DX12, exercised save
and graphics recovery, and exited successfully.

The launcher suites include an isolated check for missing Windows DirectX audio libraries.
The packaged Steam helper passed 82 Windows checks and 81 Linux checks, plus
its real-process protocol test on each platform. The 17-screen render check
includes the Redux bottom progress bar and installed state.

Linux validation used Ubuntu 24.04 under WSL2, Xvfb, and Vulkan software rendering.
The game completed its 90-frame smoke run, and the native audio tests exercised
80 authored cues and all 12 streaming tracks. The test release is x86-64.
Physical Steam Deck play and an authenticated Steam CDN transfer remain untested.

## Stable release comparisons, 2026-11-30

The 39 public builds use the previous public manifest as their baseline. The
oldest public build has no predecessor. Each of the 35 beta builds uses the
immediately preceding catalog build. The Steam branch identifies a beta.
Some public version labels also contain a numbered `b` suffix.

Fourteen public releases immediately followed a beta. Their notes were reviewed
against direct public-to-public source and file diffs. For example, the
1.9.6.0 loot table grew from two entries in 1.9.5.0 to 48 at release.
The catalog, original release notes, and individual beta notes are unchanged.

Reproduce the comparisons with `native/scripts/compare-history.py` and the
verified snapshots under `E:/Odin/scratch/cmlauncher/history-20261109/`.
Run `native/scripts/validate-build-notes.py --evidence-root <research-root> --require-complete`
to check the bundled records against those comparisons.

## Reconstructed build notes, 2026-11-09

`native/data/build-notes.json` covers the 74-build CMZ catalog: 73 adjacent source
comparisons and the oldest verified baseline. All 35 beta builds are included.
Every entry retains manifest identity, chronological predecessor, and local
evidence references. The original 29 release-note sections remain separately
preserved. The launcher shows build history newest first and opens the latest
entry by default.

Windows workspace tests: 35 passed, two optional integration tests ignored.
Linux workspace tests: 36 passed, one optional helper integration test ignored.
Final bundled-data parsing and complete evidence validation passed with no missing
builds. Windows and Linux release builds passed; each produced 12 isolated render
captures with no reported error. Patch Notes and operation progress captures were
visually inspected on both platforms. The updated Linux helper passed 81 checks
(Windows: 82). Evidence: `history-20261109/windows-capture/`, `linux-capture/`,
`linux-final.log`, and `helper-linux-tests.log` under the scratch root above.
High-impact source review covered inventory/save handling, multiplayer callbacks,
stamina, settings migration, controls, crafting, and rendering-related wording.
Historical gameplay, save round-trips, multiplayer execution, native DLL behavior,
and compiled shader/model effects were not tested. Physical display flicker and
Steam Deck hardware still require device testing.

## Historical comparison tooling, 2026-11-09

`compare-history.py` inventories SHA-256 for depot files, decompiles managed
assemblies with ILSpy 8.2.0.7535 without PDB variable names, and compares exact
chronological catalog predecessors. Original file hashes and per-type C#/resource
diffs are retained. Semantic comparison requires two Steam-verified snapshots;
old user caches are not accepted as verified inputs. Cached decompilation output
is checked for missing/changed files before reuse. Native code and binary content
changes are not inferred from managed source or from a changed file hash.

Five pipeline regression tests passed, covering content changes, dependency-aware
source identity, predecessor evidence, unverified inputs and corrupted caches.
Source review passed. `validate-build-notes.py` additionally checks exact catalog
identities, predecessors, retained verification evidence, and coverage. Full note
coverage is not claimed until `--require-complete` succeeds.

## Historical snapshot acquisition, 2026-11-09

The research downloader restores the launcher's saved Windows session in memory
and sends it only through the helper pipe. It logs no raw authentication events.
Every snapshot is verified through Steam; completion markers and old caches alone
are not accepted as evidence. Local reuse sources are read-only: size/SHA-1 must
match the Steam manifest and the staged copy is checked again before promotion.
The local archive contains 31 version folders in Downloads, in addition to the
14 cached launcher builds. Originals are left untouched.

The helper's persistent HTTP 401/403 handling rotates hosts after one token
refresh per host; terminal CDN diagnostics contain only phase and numeric status.
Release helper build and 82 self-checks passed, including source preservation,
hash mismatch, missing input, junction refusal, retry decisions and diagnostics.
Live session restoration, local reuse and multiple snapshot downloads succeeded.
All 74 catalog builds were acquired and verified, including 35 beta builds.
Retained snapshots and exact comparisons are under
`E:/Odin/scratch/cmlauncher/history-20261109/`.

The research driver retries temporary HTTP 429/500/502/503/504 failures at most
three times, preserving completed files. Three protocol tests passed for bounded
retries, the helper completion race, and authentication-log redaction. Source
review passed; live HTTP 503 recovery also succeeded during acquisition.

## Operation progress restoration, 2026-11-09

File operations use the original red progress-bar/dark-log treatment. Copy,
create, duplicate, replace and delete report measured entry counts; enumeration,
rename and other unmeasured phases remain indeterminate. Steam uses byte counts.
No operation dialog remains while a game runs or blocks a Steam Guard challenge.
Deletion validates the tree then removes entries post-order with ancestor checks.

Windows workspace: 34 passed, two opt-in account/helper integration tests ignored.
Linux core: 17 passed, including Proton links, deletion safety and progress counts.
Source review, formatting and final Windows release build passed. Twelve isolated
render captures passed; progress and patch-note captures were visually inspected.
Live Steam download progress and physical Steam Deck behavior remain unverified.
Small linked safety fixtures under `E:/Odin/scratch/cmlauncher/progress-20261109/`
are retained as test evidence; the maintained build caches were reused.

## Original patch-note port, 2026-11-09

The Patch Notes tab now renders game notes. All 29 original release sections and
200 entries match CMZ's ReleaseNotesScreen exactly; the dataset retains source
lines and a SHA-256 and the importer is reproducible. A separate build history
keeps all 74 CMZ catalog builds, including beta identities, newest timestamp first.
The original sections use their original version labels and numeric ordering.
Unavailable build notes are marked, never inferred from a stable release label.
Only 14 scattered CMZ snapshots are locally cached: full missing-version source
comparison is unfinished pending the adjacent historical build inputs.

Source/data review, two new note tests and the patch-note render capture passed.
CMW has no imported original notes. This does not claim complete build coverage.

## Windows presentation follow-up, 2026-11-09

Keagan confirmed the continuous-redraw mitigation did not fix the flicker.
Windows now uses wgpu 27 / Direct3D 12 with FIFO synchronized presentation;
`--opengl` selects the previous renderer for comparison. Linux remains OpenGL.
The ineffective continuous redraw loop is removed. The final Windows release
build and twelve isolated render captures passed, including progress and notes.
No display settings changed. Physical flicker improvement is still unverified.
Evidence: `E:/Odin/scratch/cmlauncher/ui-completion-20261109/capture/report.json`.

## Delete installation confirmation, 2026-11-09

Both installation actions now say Delete installation and open a blocking modal
with Cancel and Delete installation. Confirmation permanently removes that
installation's game files, saves, mods, and backups; old archives remain restorable.
The store validates containment and rejects linked roots/Windows junctions before
removal. Unix Proton links inside Data are unlinked without following targets.

Windows workspace tests: 31 passed, two unrelated opt-in integration tests ignored.
Linux core tests: 16 passed under the retained validation WSL distro. Tests cover
selected-only deletion, outside-store refusal, nested Windows junction refusal,
and Unix prefix links and linked Data root refusal. No user installation was
deleted. Popup interaction and physical Steam Deck operation remain unverified.

## Foreground Windows redraw timing, 2026-11-09

Keagan reported subtle flicker. The app polled at 100 ms idle / 40 ms busy while
input and animations could trigger faster redraws. The focused, non-minimized
Windows window now requests continuous repaint with VSync explicitly enabled.
Background/minimized Windows and Linux retain the previous polling behavior.
This is a mitigation for uneven presentation timing, not proof of a VRR cause.
VSync was already eframe's default; the material change is continuous foreground
repaint. Foreground rendering costs more CPU/GPU work than idle polling.

Release build, format/diff checks, source review, and ten isolated render captures
passed (`E:/Odin/scratch/cmlauncher/flicker-20261109/`). Actual monitor flicker and
power impact require confirmation on the user's display; screenshots cannot
establish that a display-level brightness pulse is gone.

## Saved helper-path upgrade fix, 2026-11-09

A live settings file retained the previous preview's absolute helper path. Direct
hello checks confirmed that helper was protocol 1 while the sign-in package's
helper was protocol 2. Clearing the stale override fixes the installed preview.
The launcher now retries its bundled helper once on a mismatched external helper,
without sending pending credentials until protocol 2 is verified. Saving settings
stores no override for the bundled helper, so future package moves follow the new
helper. Custom helper paths remain supported. All 18 Windows app checks passed,
including packaged-helper IPC and the default-path persistence regression; source
review found no issues. Live Steam sign-in remains unverified.

## Sign-in gate, saved sessions, and profile pictures, 2026-11-09

Startup now requires successful Steam sign-in or an explicit offline choice.
Offline mode blocks uncached Steam downloads while retaining local/cached use.
Protocol 2 adds refresh-token authentication and own-account profile metadata.
The square avatar is fetched from a fixed Steam CDN endpoint with bounded HTTPS
downloads and image decoding. Credentials are never stored in launcher settings.

Windows: 30 Rust checks passed (17 app, 13 core), including an isolated real
Credential Manager write/reopen/read/delete using a unique validation entry.
That check never reads or modifies the user's production Steam credential.
Linux: 31 Rust checks passed (16 app, 15 core). Both helper builds pass 60 offline
checks. The suites include real helper IPC, startup/offline restrictions, mock
vault failure handling, stale-login results, FIFO save/logout deletion, and
bounded square-avatar decoding. Source review found no remaining findings after
the credential-write/close and stale deletion-failure races were fixed.

Real Steam password/Guard login, restoration of a real Steam token, and live
own-account avatar delivery remain unverified. Linux Secret Service persistence
has mock coverage but has not been exercised against a real keyring provider;
missing or locked keyrings use an explicitly reported session-only fallback.
Physical Steam Deck/controller and game compatibility checks remain pending.

Current evidence: `E:/Odin/scratch/cmlauncher/signin-20261109/tests-final.log`,
`release.log`, `capture-final/`, `helper/VALIDATION.txt`, and `linux/`.
The earlier sections below describe historical implementation checks.

## Original interface restoration, 2026-11-09

The UI now follows `src/CMLauncher/MainWindow.xaml` and the original installation
pages: 1000x600 default window, 200-pixel game sidebar, charcoal/red styling,
edition tabs, original backdrop/wordart assets, installation cards and block icons,
and the bottom installation selector/PLAY bar. Native-specific settings remain
within Launcher Settings. Archive remains a reversible replacement for deletion;
the native updater is still unconfigured. This is source-based visual restoration,
not a claim of pixel-for-pixel WPF rendering or complete legacy feature parity.

Windows tests: 21 passed (8 app, 13 core). Linux tests: 23 passed (8 app, 15 core).
Both include real helper IPC. Added regression checks cover returning from Steam
sign-in without losing installation inputs and abandoning that return on game
changes. Review found no remaining findings after those fixes and Steam-only
library selection were corrected. Release builds pass on both platforms.

Nine native render captures cover Play, Installations, New Installation, Steam,
Settings, What's New, Resurrection, Warfare, and the keyboard. Inspected images
against source-defined geometry and assets; corrected clipped tabs and crowded
sidebar links with the keyboard open. Existing fixture files remain intact.
Linux desktop used bare Xvfb; its fullscreen invocation still rendered at 1000x600
without a window manager, so actual fullscreen behavior is not established there.

Initial asset tests failed with `Texture "backdrop-2" has size 2408x1354, but the maximum texture side is 2048`.
Embedded artwork now respects the renderer's maximum texture dimension and those
tests pass. The original image files are unchanged.

Evidence: `E:/Odin/scratch/cmlauncher/ui-fidelity-20261109/verified-tests.log`,
`release-final.log`, `capture-delivery/`, and `linux/final/VALIDATION.txt`.
The earlier implementation checks below remain historical evidence. Real Steam,
game, and physical Deck/controller limitations still apply.

## Passed

- Windows Rust 1.99.0: `cargo test --locked --manifest-path native/Cargo.toml --workspace -- --include-ignored`, with `CM_LAUNCHER_TEST_HELPER` pointing to the built helper: 19 tests (6 app, 13 core).
- Ubuntu 24.04 / WSL2, Rust 1.99.1: workspace tests plus the explicit ignored real-helper pipe test: 21 tests (6 app, 15 core).
- Self-contained .NET 9 / SteamKit2 3.3.0 helper: `SteamHelper --self-test`, 37 checks on each platform.
- Windows and Linux release builds; Windows packaging script and Linux packaged ELF/helper validation.
- Five native render captures on each platform, using isolated dummy game fixtures. Linux used Xvfb at 1280x800 with software OpenGL. Both reports have `error: null`; fixture saves were preserved.
- `cargo fmt --all -- --check` and `git diff --check`.
- Source review and regression checks for replacement-journal recovery, Proton Data symlink handling, Steam disconnect state, background controller input, and canceling login before helper startup.
- `scripts/check-windows-save-path.ps1`: .NET Framework CLR 4 x86 `GetFolderPath(LocalApplicationData)` and `GetFolderPath(ApplicationData)` resolve to the prepared installation AppData directories.

The initial broader folder probe failed with `Framework folder 2 escaped the isolated profile.` The UserProfile known-folder API still resolves to the Windows account profile even when the USERPROFILE environment variable changes. The maintained probe records this separately; the launcher is not a filesystem sandbox. CMZ 1.9.9.8's decompiled `GlobalSettings.cs:31` uses LocalApplicationData, but actual game save behavior remains untested.

Linux initially lacked `libxkbcommon-x11.so` and failed at `xkbcommon-dl-0.4.2/src/x11.rs:59:28`. Installing `libxkbcommon-x11-0` resolved it; the runtime requirement is documented in README.md.

## Not verified or not implemented

- Real Steam login, Steam Guard, depot/CDN downloads, and continued historical-manifest availability. Offline tests and real helper IPC do not establish these.
- Actual CMZ/CMW execution, XNA/.NET prerequisites, Steam integration, audio, or saves through Proton/Wine.
- Physical Steam Deck, SteamOS, controller hardware, touchscreen, and older glibc distributions. Linux desktop rendering is verified only in the environment above.
- Automatic migration of Windows saves into Proton/Wine prefixes, private beta passwords, and a native self-update channel are not implemented. Persistent Steam authentication was added in the later sign-in change above.
- Rust dependency declarations and available root license texts are bundled. The collector reports 20 Windows and 21 Linux dependencies without root-level license texts; complete the notice audit before public distribution.
- Clippy was unavailable in the installed Windows toolchain and was not run.

## Retained local evidence

Task root: `E:/Odin/scratch/cmlauncher/remake-20261109`.
Windows: `final-tests.log`, `build-release.log`, `package-windows.log`, `ui-capture-final/report.json`, and `save-path-appdata/report.json`.
Linux: `linux-wsl/VALIDATION.txt`, reproducible shell commands, snapshot hashes, and `linux-wsl/capture-final-3/report.json`.

The isolated `CMLauncher-Validation-20261109` WSL distro is retained for future Linux builds. Its VHD is approximately 6.8 GB and contains the Rust toolchain, roughly 3.1 GiB build cache, and exact validation snapshots. Windows build caches remain under the task root. These become removable after a replacement validation environment exists and unique evidence has been preserved. Do not recursively delete fixtures containing deliberate junctions or unregister the distro as ordinary file cleanup.
