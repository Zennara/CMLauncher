use crate::{discover_proton, ensure_no_links, steam_roots, validate_game_tree, Installation};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    path::PathBuf,
    process::{Child, Command},
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Runner {
    #[default]
    Auto,
    Proton,
    Wine,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum OnScreenKeyboard {
    #[default]
    System,
    BuiltIn,
    None,
}

impl OnScreenKeyboard {
    pub const ALL: [Self; 3] = [Self::System, Self::BuiltIn, Self::None];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::BuiltIn => "Built-In",
            Self::None => "None",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LaunchSettings {
    pub runner: Runner,
    pub proton_path: Option<PathBuf>,
    pub wine_path: Option<PathBuf>,
    pub steam_root: Option<PathBuf>,
    pub helper_path: Option<PathBuf>,
    pub close_on_launch: bool,
    pub show_game_console: bool,
    pub show_launcher_update_prompts: bool,
    /// Opt in to pre-release launcher builds. `None` follows the installed build:
    /// pre-release installs default to previews, stable installs to stable.
    pub preview_launcher_updates: Option<bool>,
    pub fullscreen: bool,
    pub ui_scale: f32,
    pub on_screen_keyboard: OnScreenKeyboard,
}
impl Default for LaunchSettings {
    fn default() -> Self {
        Self {
            runner: Runner::Auto,
            proton_path: None,
            wine_path: None,
            steam_root: None,
            helper_path: None,
            close_on_launch: false,
            show_game_console: false,
            show_launcher_update_prompts: true,
            preview_launcher_updates: None,
            fullscreen: false,
            ui_scale: 1.0,
            on_screen_keyboard: OnScreenKeyboard::System,
        }
    }
}

#[cfg(test)]
#[test]
fn game_console_is_opt_in_for_existing_and_new_settings() {
    let mut settings: LaunchSettings = serde_json::from_str(r#"{"close_on_launch":true}"#).unwrap();
    assert!(!settings.show_game_console && !LaunchSettings::default().show_game_console);
    settings.show_game_console = true;
    let saved: LaunchSettings =
        serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert!(saved.close_on_launch && saved.show_game_console);
}

#[cfg(test)]
#[test]
fn keyboard_preference_defaults_and_round_trips() {
    let mut settings: LaunchSettings = serde_json::from_str("{}").unwrap();
    assert_eq!(settings.on_screen_keyboard, OnScreenKeyboard::System);
    for mode in OnScreenKeyboard::ALL {
        settings.on_screen_keyboard = mode;
        let bytes = serde_json::to_vec(&settings).unwrap();
        let decoded: LaunchSettings = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(decoded.on_screen_keyboard, mode);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Linux,
}

#[derive(Debug, Clone)]
pub struct LaunchPlan {
    game: crate::Game,
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub working_directory: PathBuf,
    pub environment: BTreeMap<String, OsString>,
    pub create_directories: Vec<PathBuf>,
}

impl LaunchPlan {
    pub fn for_installation(
        installation: &Installation,
        settings: &LaunchSettings,
    ) -> Result<Self> {
        #[cfg(windows)]
        let platform = Platform::Windows;
        #[cfg(target_os = "linux")]
        let platform = Platform::Linux;
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            anyhow::bail!("Only Windows and Linux game launching is supported");
        }
        #[cfg(any(windows, target_os = "linux"))]
        build_launch_plan(installation, settings, platform)
    }
    /// Explicit user launch only. Building a plan never writes or starts processes.
    pub fn spawn(&self) -> Result<Child> {
        self.command()?
            .spawn()
            .with_context(|| format!("Could not start {}", self.program.display()))
    }

    pub fn command(&self) -> Result<Command> {
        validate_game_tree(&self.working_directory, self.game)?;
        ensure!(
            self.program.is_file(),
            "Configured game runner no longer exists"
        );
        for path in &self.create_directories {
            crate::store::create_safe_dir(path)?;
        }
        let mut command = Command::new(&self.program);
        command
            .args(&self.args)
            .current_dir(&self.working_directory)
            .envs(&self.environment);
        Ok(command)
    }
}

/// Platform parameter permits validating Linux command construction on Windows.
pub fn build_launch_plan(
    installation: &Installation,
    settings: &LaunchSettings,
    platform: Platform,
) -> Result<LaunchPlan> {
    validate_game_tree(&installation.game_path(), installation.game)?;
    ensure_no_links(&installation.data_path())?;
    let game = fs::canonicalize(installation.game_path())?;
    let root = fs::canonicalize(&installation.root)?;
    let data = root.join("Data");
    let executable = game.join(installation.game.executable());
    let mut environment = BTreeMap::new();
    environment.insert(
        "SteamAppId".into(),
        installation.game.app_id().to_string().into(),
    );
    environment.insert(
        "SteamGameId".into(),
        installation.game.app_id().to_string().into(),
    );
    let mut plan = LaunchPlan {
        game: installation.game,
        program: executable.clone(),
        args: vec![],
        working_directory: game.clone(),
        environment,
        create_directories: vec![data.clone()],
    };
    match platform {
        Platform::Windows => {
            let roaming = data.join("AppData/Roaming");
            let local = data.join("AppData/Local");
            plan.environment
                .insert("USERPROFILE".into(), data.into_os_string());
            plan.environment
                .insert("APPDATA".into(), roaming.clone().into_os_string());
            plan.environment
                .insert("LOCALAPPDATA".into(), local.clone().into_os_string());
            plan.environment
                .insert("PWD".into(), game.clone().into_os_string());
            let mut paths = vec![game];
            if let Some(path) = std::env::var_os("PATH") {
                paths.extend(std::env::split_paths(&path));
            }
            plan.environment
                .insert("PATH".into(), std::env::join_paths(paths)?);
            plan.create_directories.extend([roaming, local]);
        }
        Platform::Linux => {
            let steam = settings
                .steam_root
                .clone()
                .or_else(|| steam_roots().into_iter().next());
            let proton = settings
                .proton_path
                .clone()
                .or_else(|| steam.as_ref().and_then(|root| discover_proton(root)));
            let use_proton = settings.runner == Runner::Proton
                || (settings.runner == Runner::Auto && proton.is_some());
            if use_proton {
                let runner = proton.context(
                    "No Proton installation found; select a Proton executable in Settings",
                )?;
                ensure!(runner.is_file(), "Selected Proton executable is missing");
                let steam = steam.context("Select the Steam client directory in Settings")?;
                ensure!(steam.is_dir(), "Steam client directory does not exist");
                let prefix = data.join("proton");
                plan.program = runner;
                plan.args = vec!["run".into(), executable.into_os_string()];
                plan.environment.insert(
                    "STEAM_COMPAT_DATA_PATH".into(),
                    prefix.clone().into_os_string(),
                );
                plan.environment.insert(
                    "STEAM_COMPAT_CLIENT_INSTALL_PATH".into(),
                    steam.into_os_string(),
                );
                plan.environment.insert(
                    "STEAM_COMPAT_APP_ID".into(),
                    installation.game.app_id().to_string().into(),
                );
                plan.environment
                    .insert("STEAM_COMPAT_INSTALL_PATH".into(), game.into_os_string());
                plan.create_directories.push(prefix);
            } else {
                let runner = settings.wine_path.clone().or_else(|| find_on_path("wine"));
                let runner = runner.context("No Proton or Wine runner found; install one and select its executable in Settings")?;
                ensure!(runner.is_file(), "Selected Wine executable is missing");
                let prefix = data.join("wine");
                plan.program = runner;
                plan.args = vec![executable.into_os_string()];
                plan.environment
                    .insert("WINEPREFIX".into(), prefix.clone().into_os_string());
                plan.create_directories.push(prefix);
            }
        }
    }
    for path in &plan.create_directories {
        ensure_no_links(path)?;
    }
    Ok(plan)
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|p| p.join(name))
        .find(|p| p.is_file())
}
