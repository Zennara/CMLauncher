# Third-party components

The native UI uses egui/eframe (MIT OR Apache-2.0), statically linked SDL3 (Zlib),
and the dependencies locked in `Cargo.lock`. Their source, license declarations,
and notices are available through the corresponding crates.io packages.

- egui/eframe: https://github.com/emilk/egui
- SDL3: https://github.com/libsdl-org/SDL
- sdl3-sys: https://crates.io/crates/sdl3-sys
- Rust package index: https://crates.io

The independently replaceable SteamKit2 library is LGPL-2.1-only. The helper
ships the full license and upstream notices under `steam-helper/third-party/`.
Its source is available at https://github.com/SteamRE/SteamKit. Helper packaging
must preserve those files and permit replacement of the SteamKit2 assembly.

.NET runtime distributions contain their upstream license and third-party notices;
retain them in the published helper directory. The helper does not embed
DepotDownloader source or invoke its executable.

Game names, logos, and game files retain their owners' rights. Game files are
obtained through the user's authorized Steam account or supplied local install;
the launcher package does not include game depots.

Before a public release, generate a complete dependency license bundle from the
locked Rust packages and verify notices for the exact packaged .NET dependencies.
