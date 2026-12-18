#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod account;
mod app;
mod block_art;
mod controller;
mod game_console;
mod helper;
mod installer;
mod keyboard;
mod local_art;
mod platform_keyboard;
mod redux_app;
mod redux_install;
mod redux_package;
mod release_version;
mod self_update;

fn main() {
    // SDL 3.4 reads this directly from the process environment when filtering
    // Steam Input gamepads. Match Redux before starting any worker threads.
    const STEAM_PADS: &str = "SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD";
    if std::env::var_os(STEAM_PADS).is_none() {
        std::env::set_var(STEAM_PADS, "1");
    }
    if let Err(error) = run() {
        eprintln!("CMLauncher: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> anyhow::Result<()> {
    #[cfg(windows)]
    match std::env::args_os().nth(1).as_deref().and_then(std::ffi::OsStr::to_str) {
        Some("--game-console") => return game_console::relay(),
        Some("--game-console-window") => return game_console::show(),
        _ => {}
    }
    if installer::run_requested()? {
        return Ok(());
    }
    let _installation_guard = installer::launch_guard()?;
    if self_update::run_pending()? {
        return Ok(());
    }
    let mut options = app::Options::default();
    let mut opengl = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data-dir" => {
                options.data_dir = Some(
                    args.next()
                        .ok_or_else(|| anyhow::anyhow!("--data-dir requires a path"))?
                        .into(),
                )
            }
            "--helper" => {
                options.helper = Some(
                    args.next()
                        .ok_or_else(|| anyhow::anyhow!("--helper requires a path"))?
                        .into(),
                )
            }
            "--fullscreen" => options.fullscreen = true,
            "--opengl" => opengl = true,
            "--smoke-output" => {
                options.smoke_output = Some(
                    args.next()
                        .ok_or_else(|| anyhow::anyhow!("--smoke-output requires a path"))?
                        .into(),
                )
            }
            "--help" | "-h" => {
                println!("cmlauncher [--data-dir PATH] [--helper PATH] [--fullscreen] [--opengl]\nValidation: --data-dir ISOLATED_PATH --smoke-output NEW_DIRECTORY");
                return Ok(());
            }
            _ => anyhow::bail!("Unknown argument: {arg}"),
        }
    }
    if options.smoke_output.is_some() && options.data_dir.is_none() {
        anyhow::bail!("Smoke capture requires an explicit isolated --data-dir");
    }
    if let Some(path) = &options.smoke_output {
        if path.exists() {
            anyhow::bail!("Smoke output must be a new directory");
        }
        std::fs::create_dir_all(path)?;
    }
    let native = native_options(&options, opengl);
    eframe::run_native(
        "CMLauncher",
        native,
        Box::new(move |cc| Ok(Box::new(app::Launcher::new(cc, options)))),
    )
    .map_err(|e| anyhow::anyhow!("Open launcher window: {e}"))?;
    if app::restart_requested() {
        anyhow::ensure!(
            self_update::run_pending()?,
            "Could not restart the updated CMLauncher."
        );
    }
    Ok(())
}

fn native_options(options: &app::Options, _opengl: bool) -> eframe::NativeOptions {
    let native = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/cmlauncher.png"))
                    .expect("embedded CMLauncher icon must decode"),
            )
            .with_inner_size([1000., 600.])
            .with_min_inner_size([800., 600.])
            .with_fullscreen(options.fullscreen),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    #[cfg(windows)]
    if !_opengl {
        let mut native = native;
        native.renderer = eframe::Renderer::Wgpu;
        native.wgpu_options.surface.present_mode = wgpu::PresentMode::Fifo;
        if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut native.wgpu_options.wgpu_setup
        {
            setup.instance_descriptor.backends = wgpu::Backends::DX12;
        }
        return native;
    }
    native
}
