#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod account;
mod app;
mod controller;
mod helper;
mod keyboard;

fn main() {
    if let Err(error) = run() {
        eprintln!("CMLauncher: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> anyhow::Result<()> {
    let mut options = app::Options::default();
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
            "--smoke-output" => {
                options.smoke_output = Some(
                    args.next()
                        .ok_or_else(|| anyhow::anyhow!("--smoke-output requires a path"))?
                        .into(),
                )
            }
            "--help" | "-h" => {
                println!("CMLauncher [--data-dir PATH] [--helper PATH] [--fullscreen]\nValidation: --data-dir ISOLATED_PATH --smoke-output NEW_DIRECTORY");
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
    let native = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1000., 600.])
            .with_min_inner_size([800., 600.])
            .with_fullscreen(options.fullscreen),
        renderer: eframe::Renderer::Glow,
        vsync: true,
        ..Default::default()
    };
    eframe::run_native(
        "CastleMiner Launcher",
        native,
        Box::new(move |cc| Ok(Box::new(app::Launcher::new(cc, options)))),
    )
    .map_err(|e| anyhow::anyhow!("Open launcher window: {e}"))
}
