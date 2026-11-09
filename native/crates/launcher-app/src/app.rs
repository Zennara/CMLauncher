mod assets;
mod shell;
use crate::{
    controller::{navigation_event, Action, Controller},
    helper::{self, Helper},
    keyboard::{Edit, Keyboard},
};
use anyhow::{Context, Result};
use eframe::egui::{self, Color32, RichText};
use launcher_core::*;
use serde_json::json;
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Options {
    pub data_dir: Option<PathBuf>,
    pub helper: Option<PathBuf>,
    pub fullscreen: bool,
    pub smoke_output: Option<PathBuf>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Play,
    PatchNotes,
    Changelog,
    Resurrection,
    Library,
    Install,
    Steam,
    Settings,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Name,
    Source,
    Username,
    Password,
    Guard,
    Helper,
    Proton,
    Wine,
    SteamRoot,
}
impl Field {
    fn label(self) -> &'static str {
        match self {
            Self::Name => "Installation name",
            Self::Source => "Game folder",
            Self::Username => "Steam account",
            Self::Password => "Password",
            Self::Guard => "Steam Guard code",
            Self::Helper => "Steam helper",
            Self::Proton => "Proton executable",
            Self::Wine => "Wine executable",
            Self::SteamRoot => "Steam folder",
        }
    }
}
enum Job {
    Done(Result<String, String>),
    Catalog(Game, Result<Vec<CatalogEntry>, String>, Option<String>),
    Scan(Vec<SteamInstall>),
    GameStarted,
}
struct PendingDownload {
    stage: DownloadStage,
    name: String,
    metadata: Metadata,
}
struct Challenge {
    id: String,
    method: String,
    message: String,
}

pub struct Launcher {
    store: LauncherStore,
    game: Game,
    page: Page,
    installations: Vec<Installation>,
    cached: Vec<String>,
    steam_installs: Vec<SteamInstall>,
    catalog: Vec<CatalogEntry>,
    selected_install: usize,
    selected_version: usize,
    name: String,
    source: String,
    username: String,
    password: String,
    guard: String,
    helper_path: String,
    proton_path: String,
    wine_path: String,
    steam_root: String,
    settings: LaunchSettings,
    field: Field,
    keyboard: Keyboard,
    controller: Controller,
    helper: Option<Helper>,
    helper_ready: bool,
    signed_in: bool,
    login_pending: Option<(String, String)>,
    operation: String,
    challenge: Option<Challenge>,
    pending_download: Option<PendingDownload>,
    progress: (u64, u64),
    message: String,
    error: Option<String>,
    busy: bool,
    tx: Sender<Job>,
    rx: Receiver<Job>,
    sequence: u64,
    last_operation: Instant,
    active_request: String,
    game_running: bool,
    request_close: bool,
    cached_selection: usize,
    smoke_output: Option<PathBuf>,
    smoke_index: usize,
    smoke_waiting: bool,
    frames: usize,
    close_confirmation: bool,
    logos: Vec<egui::TextureHandle>,
    backdrops: Vec<egui::TextureHandle>,
    wordarts: Vec<egui::TextureHandle>,
    block_icons: Vec<(String, egui::TextureHandle)>,
    selected_icon: String,
    steam_selected: bool,
    resume_install: bool,
    patch_notes_base: Page,
    editing: Option<Installation>,
    archived: Vec<ArchivedInstallation>,
    archive_confirmation: Option<Installation>,
}

impl Launcher {
    pub fn new(cc: &eframe::CreationContext<'_>, options: Options) -> Self {
        Self::from_context(&cc.egui_ctx, options)
    }
    fn from_context(ctx: &egui::Context, options: Options) -> Self {
        let mut style = (*ctx.style()).clone();
        style.visuals = egui::Visuals::dark();
        style.visuals.panel_fill = Color32::from_gray(26);
        style.visuals.window_fill = Color32::from_gray(27);
        style.visuals.selection.bg_fill = Color32::from_rgb(183, 28, 28);
        style.visuals.widgets.active.bg_fill = Color32::from_rgb(183, 28, 28);
        style.spacing.item_spacing = egui::vec2(8., 8.);
        style.spacing.button_padding = egui::vec2(12., 8.);
        style.spacing.interact_size.y = 30.;
        style.visuals.override_text_color = Some(Color32::from_gray(204));
        style.visuals.widgets.inactive.bg_fill = Color32::from_gray(45);
        style.visuals.widgets.hovered.bg_fill = Color32::from_gray(55);
        style
            .text_styles
            .insert(egui::TextStyle::Heading, egui::FontId::proportional(24.));
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(14.));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(14.));
        if options.smoke_output.is_some() {
            style.animation_time = 0.;
        }
        ctx.set_style(style);
        let store = LauncherStore::new(options.data_dir.unwrap_or_else(default_data_root));
        let settings_result = store.load_settings();
        let error = settings_result
            .as_ref()
            .err()
            .map(|e| format!("Settings could not be loaded: {e:#}"));
        let settings = settings_result.unwrap_or_default();
        ctx.set_zoom_factor(settings.ui_scale.clamp(0.85, 1.5));
        if settings.fullscreen {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        }
        let (tx, rx) = mpsc::channel();
        let logos = assets::textures(ctx, "logo", assets::LOGOS);
        let backdrops = assets::textures(ctx, "backdrop", assets::BACKDROPS);
        let wordarts = assets::textures(ctx, "wordart", assets::WORDARTS);
        let block_icons = assets::BLOCKS
            .iter()
            .map(|(name, bytes)| ((*name).to_owned(), assets::texture(ctx, name, bytes)))
            .collect();
        let mut app = Self {
            store,
            game: Game::Cmz,
            page: Page::Play,
            installations: vec![],
            cached: vec![],
            steam_installs: vec![],
            catalog: bundled_catalog(Game::Cmz).unwrap_or_default(),
            selected_install: 0,
            selected_version: 0,
            name: String::new(),
            source: String::new(),
            username: String::new(),
            password: String::new(),
            guard: String::new(),
            helper_path: options
                .helper
                .or_else(|| settings.helper_path.clone())
                .unwrap_or_else(helper::default_path)
                .display()
                .to_string(),
            proton_path: String::new(),
            wine_path: String::new(),
            steam_root: String::new(),
            settings,
            field: Field::Name,
            keyboard: Keyboard::default(),
            controller: Controller::new(),
            helper: None,
            helper_ready: false,
            signed_in: false,
            login_pending: None,
            operation: String::new(),
            challenge: None,
            pending_download: None,
            progress: (0, 0),
            message: "Your versions. Your installations.".into(),
            error,
            busy: false,
            tx,
            rx,
            sequence: 0,
            last_operation: Instant::now(),
            active_request: String::new(),
            game_running: false,
            request_close: false,
            cached_selection: 0,
            smoke_output: options.smoke_output,
            smoke_index: 0,
            smoke_waiting: false,
            frames: 0,
            close_confirmation: false,
            logos,
            backdrops,
            wordarts,
            block_icons,
            selected_icon: "Grass.png".into(),
            steam_selected: false,
            resume_install: false,
            patch_notes_base: Page::Play,
            editing: None,
            archived: vec![],
            archive_confirmation: None,
        };
        app.load_setting_fields();
        app.refresh();
        let tx = app.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Job::Scan(discover_steam_installations()));
        });
        app
    }

    fn available(&self) -> bool {
        !self.busy && self.operation.is_empty()
    }
    fn refresh(&mut self) {
        match self.store.list_installations(self.game) {
            Ok(items) => {
                self.installations = items;
                self.selected_install = self
                    .selected_install
                    .min(self.installations.len().saturating_sub(1));
            }
            Err(e) => self.error = Some(format!("Read installations: {e:#}")),
        }
        match self.store.list_versions(self.game) {
            Ok(v) => {
                self.cached = v;
                self.cached_selection = self
                    .cached_selection
                    .min(self.cached.len().saturating_sub(1));
            }
            Err(e) => self.error = Some(format!("Read versions: {e:#}")),
        }
        match self.store.list_archived(self.game) {
            Ok(v) => self.archived = v,
            Err(e) => self.error = Some(format!("Read archived installations: {e:#}")),
        }
    }
    fn select_game(&mut self, game: Game) {
        self.game = game;
        self.steam_selected = false;
        self.resume_install = false;
        self.page = Page::Play;
        self.editing = None;
        self.selected_install = 0;
        self.selected_version = 0;
        self.catalog = bundled_catalog(game).unwrap_or_default();
        self.refresh();
    }
    fn job(&mut self, message: &str, work: impl FnOnce() -> Result<String> + Send + 'static) {
        if !self.available() {
            return;
        }
        self.busy = true;
        self.message = message.into();
        self.error = None;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                .map_err(|_| "Operation stopped unexpectedly. Existing installations were not intentionally removed.".into())
                .and_then(|r| r.map_err(|e| format!("{e:#}")));
            let _ = tx.send(Job::Done(result));
        });
    }
    fn poll_jobs(&mut self) {
        while let Ok(job) = self.rx.try_recv() {
            match job {
                Job::Done(result) => {
                    self.busy = false;
                    self.game_running = false;
                    match result {
                        Ok(message) => {
                            self.message = message;
                            self.refresh();
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
                Job::Catalog(game, entries, warning) => {
                    self.busy = false;
                    match entries {
                        Ok(entries) if game == self.game => {
                            self.catalog = entries;
                            self.selected_version = 0;
                            self.message =
                                warning.unwrap_or_else(|| "Version catalog updated.".into());
                        }
                        Err(e) => self.error = Some(e),
                        _ => {}
                    }
                }
                Job::Scan(items) => self.steam_installs = items,
                Job::GameStarted => {
                    self.game_running = true;
                    self.request_close = self.settings.close_on_launch;
                }
            }
        }
    }
    fn request_id(&mut self, prefix: &str) -> String {
        self.sequence += 1;
        format!("{prefix}-{}", self.sequence)
    }
    fn send(&mut self, request: serde_json::Value) -> bool {
        let result = self
            .helper
            .as_mut()
            .context("Steam helper is not running")
            .and_then(|h| h.send(request));
        if let Err(e) = result {
            self.error = Some(format!("{e:#}"));
            self.operation.clear();
            return false;
        }
        true
    }
    fn login(&mut self) {
        if !self.available() {
            return;
        }
        if self.username.trim().is_empty() || self.password.is_empty() {
            self.error = Some("Enter a Steam account and password.".into());
            return;
        }
        self.error = None;
        self.signed_in = false;
        self.helper_ready = false;
        match Helper::start(&PathBuf::from(&self.helper_path)) {
            Ok(helper) => {
                self.helper = Some(helper);
                self.login_pending = Some((
                    self.username.trim().into(),
                    std::mem::take(&mut self.password),
                ));
                self.operation = "Signing in to Steam".into();
                self.last_operation = Instant::now();
                let id = self.request_id("hello");
                self.active_request = id.clone();
                self.send(json!({"id":id,"command":"hello"}));
            }
            Err(e) => self.error = Some(format!("{e:#}")),
        }
    }
    fn cancel(&mut self) {
        if self.login_pending.is_some() {
            self.login_pending = None;
            self.helper = None;
            self.helper_ready = false;
            self.active_request.clear();
            self.operation.clear();
            self.challenge = None;
            self.message = "Sign-in canceled.".into();
        } else {
            let id = self.request_id("cancel");
            self.send(json!({"id":id,"command":"cancel"}));
            self.message = "Canceling…".into();
        }
    }
    fn poll_helper(&mut self) {
        let events: Vec<_> = self
            .helper
            .as_ref()
            .map(|h| h.events.try_iter().collect())
            .unwrap_or_default();
        for result in events {
            let event = match result {
                Ok(e) => e,
                Err(error) => {
                    self.error = Some(error);
                    self.operation.clear();
                    self.signed_in = false;
                    self.helper = None;
                    self.login_pending = None;
                    self.challenge = None;
                    self.pending_download = None;
                    break;
                }
            };
            if event.kind == "session" && event.authenticated == Some(false) {
                self.signed_in = false;
                self.message = event.message;
                continue;
            }
            if event.id != self.active_request {
                if event.kind == "error" {
                    self.error = Some(event.message);
                }
                continue;
            }
            match event.kind.as_str() {
                "hello" => {
                    if event.protocol != Some(1) {
                        self.error = Some("Steam helper protocol is incompatible.".into());
                        self.helper = None;
                        self.operation.clear();
                        self.login_pending = None;
                        break;
                    }
                    self.helper_ready = true;
                    if let Some((username, password)) = self.login_pending.take() {
                        let id = self.request_id("login");
                        self.active_request = id.clone();
                        self.send(json!({"id":id,"command":"login","username":username,"password":password}));
                    }
                }
                "status" => self.message = event.message,
                "challenge" => {
                    self.challenge = Some(Challenge {
                        id: event.challenge_id,
                        method: event.method,
                        message: event.message,
                    });
                    self.page = Page::Steam;
                    self.field = Field::Guard;
                }
                "progress" => {
                    self.progress = (event.completed, event.total);
                    self.message = event.message;
                }
                "error" => {
                    self.error = Some(event.message);
                    self.operation.clear();
                    self.challenge = None;
                    self.pending_download = None;
                    self.login_pending = None;
                }
                "complete" if event.operation == "login" => {
                    self.signed_in = true;
                    self.operation.clear();
                    self.challenge = None;
                    self.guard.clear();
                    self.message = "Signed in. Choose a version to install.".into();
                    self.resume_installation();
                }
                "complete" if event.operation == "download" => {
                    self.operation.clear();
                    if let Some(pending) = self.pending_download.take() {
                        let store = self.store.clone();
                        self.job("Finishing installation…", move || {
                            store.finish_download(&pending.stage)?;
                            store.create_from_version(
                                pending.stage.game,
                                &pending.name,
                                &pending.stage.manifest,
                                pending.metadata,
                            )?;
                            Ok(format!("{} is ready to play.", pending.name))
                        });
                    }
                }
                _ => {}
            }
        }
        if !self.helper_ready
            && self.login_pending.is_some()
            && self.last_operation.elapsed() > Duration::from_secs(20)
        {
            self.helper = None;
            self.login_pending = None;
            self.operation.clear();
            self.error = Some("Steam helper did not respond. Check its path in Settings.".into());
        }
    }
    fn resume_installation(&mut self) {
        if self.resume_install && self.page == Page::Steam {
            self.page = Page::Install;
        }
        self.resume_install = false;
    }
    fn install_selected(&mut self) {
        let Some(version) = self.catalog.get(self.selected_version).cloned() else {
            return;
        };
        if let Err(e) = validate_name(&self.name) {
            self.error = Some(e.to_string());
            return;
        }
        let metadata = Metadata {
            version: version.version.clone(),
            icon: Some(self.selected_icon.clone()),
            manifest: version.manifest_id.clone(),
            ..Default::default()
        };
        if self.cached.contains(&version.manifest_id) {
            let store = self.store.clone();
            let name = self.name.clone();
            let game = self.game;
            self.job("Creating installation from cache…", move || {
                store.create_from_version(game, &name, &version.manifest_id, metadata)?;
                Ok(format!("{name} is ready to play."))
            });
            return;
        }
        if !self.signed_in {
            self.resume_install = true;
            self.page = Page::Steam;
            self.message = "Sign in to download this version. Your selection is kept.".into();
            return;
        }
        match self.store.prepare_download(self.game, &version.manifest_id) {
            Ok(stage) => {
                let id = self.request_id("download");
                self.active_request = id.clone();
                let request = json!({"id":id,"command":"download","app_id":self.game.app_id(),"depot_id":self.game.depot_id(),"manifest_id":version.manifest_id,"branch":version.branch,"destination":stage.destination});
                self.pending_download = Some(PendingDownload {
                    stage,
                    name: self.name.clone(),
                    metadata,
                });
                self.operation = "Downloading from Steam".into();
                self.progress = (0, 0);
                self.error = None;
                if !self.send(request) {
                    self.pending_download = None;
                }
            }
            Err(e) => self.error = Some(format!("Prepare download: {e:#}")),
        }
    }
    fn text_field(&mut self, ui: &mut egui::Ui, field: Field, secret: bool) {
        ui.label(field.label());
        let response = ui.add(
            egui::TextEdit::singleline(self.field_value(field))
                .password(secret)
                .desired_width(f32::INFINITY),
        );
        if response.has_focus() || response.clicked() {
            self.field = field;
        }
    }
    fn field_value(&mut self, field: Field) -> &mut String {
        match field {
            Field::Name => &mut self.name,
            Field::Source => &mut self.source,
            Field::Username => &mut self.username,
            Field::Password => &mut self.password,
            Field::Guard => &mut self.guard,
            Field::Helper => &mut self.helper_path,
            Field::Proton => &mut self.proton_path,
            Field::Wine => &mut self.wine_path,
            Field::SteamRoot => &mut self.steam_root,
        }
    }
    fn edit(&mut self, edit: Edit) {
        let field = self.field;
        let value = self.field_value(field);
        match edit {
            Edit::Text(text) => value.push_str(&text),
            Edit::Backspace => {
                value.pop();
            }
        }
    }
    fn load_setting_fields(&mut self) {
        self.proton_path = self
            .settings
            .proton_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        self.wine_path = self
            .settings
            .wine_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        self.steam_root = self
            .settings
            .steam_root
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
    }

    fn library(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Installations");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("New Installation").color(Color32::WHITE))
                            .fill(Color32::from_rgb(183, 28, 28)),
                    )
                    .clicked()
                {
                    self.name = "Unnamed installation".into();
                    self.page = Page::Install;
                }
                if ui.button("Refresh").clicked() {
                    self.refresh();
                }
            });
        });
        ui.add_space(12.);
        if let Some(steam) = self
            .steam_installs
            .iter()
            .find(|s| s.game == self.game)
            .cloned()
        {
            egui::Frame::new()
                .fill(Color32::from_gray(if self.steam_selected {
                    60
                } else {
                    45
                }))
                .corner_radius(3)
                .inner_margin(15.)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if let Some((_, image)) = self
                            .block_icons
                            .iter()
                            .find(|(name, _)| name == "Lantern.png")
                        {
                            ui.add(egui::Image::new(image).fit_to_exact_size(egui::vec2(48., 48.)));
                        }
                        ui.vertical(|ui| {
                            if ui
                                .selectable_label(
                                    false,
                                    RichText::new("Steam Installation")
                                        .size(16.)
                                        .color(Color32::WHITE),
                                )
                                .clicked()
                            {
                                self.steam_selected = true;
                            }
                            ui.label(RichText::new("Version: Steam Version").size(12.));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .button("Copy")
                                .on_hover_text(
                                    "Create a separate installation from this game folder",
                                )
                                .clicked()
                            {
                                self.source = steam.game_path.display().to_string();
                                self.name = "Unnamed installation".into();
                                self.page = Page::Install;
                            }
                            if ui.button("Folder").clicked() {
                                self.open_folder(steam.game_path);
                            }
                            if ui
                                .add_enabled(
                                    self.available(),
                                    egui::Button::new(RichText::new("Play").color(Color32::WHITE))
                                        .fill(Color32::from_rgb(183, 28, 28)),
                                )
                                .clicked()
                            {
                                if let Err(e) =
                                    open::that(format!("steam://rungameid/{}", self.game.app_id()))
                                {
                                    self.error = Some(format!("Open Steam: {e}"));
                                }
                            }
                        });
                    });
                });
            ui.add_space(2.);
        }
        for (index, installation) in self.installations.clone().into_iter().enumerate() {
            let selected = index == self.selected_install && !self.steam_selected;
            egui::Frame::new()
                .fill(Color32::from_gray(if selected { 60 } else { 45 }))
                .corner_radius(3)
                .inner_margin(15.)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let icon = installation.metadata.icon.as_deref().unwrap_or("Grass.png");
                        if let Some((_, image)) =
                            self.block_icons.iter().find(|(name, _)| name == icon)
                        {
                            ui.add(egui::Image::new(image).fit_to_exact_size(egui::vec2(48., 48.)));
                        } else {
                            ui.add_space(48.);
                        }
                        ui.add_space(4.);
                        ui.vertical(|ui| {
                            if ui
                                .selectable_label(
                                    false,
                                    RichText::new(&installation.name)
                                        .size(16.)
                                        .color(Color32::WHITE),
                                )
                                .clicked()
                            {
                                self.selected_install = index;
                                self.steam_selected = false;
                            }
                            ui.label(
                                RichText::new(format!(
                                    "Version: {}",
                                    installation.metadata.version
                                ))
                                .size(12.),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "Last played: {}",
                                    installation
                                        .metadata
                                        .timestamp
                                        .as_deref()
                                        .unwrap_or("never")
                                ))
                                .size(11.)
                                .color(Color32::GRAY),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add_enabled_ui(self.available(), |ui| {
                                ui.menu_button("...", |ui| {
                                    if ui.button("Edit").clicked() {
                                        self.name = installation.name.clone();
                                        self.editing = Some(installation.clone());
                                        ui.close();
                                    }
                                    if ui.button("Duplicate").clicked() {
                                        self.name = format!("{} copy", installation.name);
                                        self.editing = Some(installation.clone());
                                        ui.close();
                                    }
                                    if ui.button("Archive").clicked() {
                                        self.editing = None;
                                        self.archive_confirmation = Some(installation.clone());
                                        ui.close();
                                    }
                                });
                                if ui
                                    .button("Folder")
                                    .on_hover_text("Open game files / mods")
                                    .clicked()
                                {
                                    self.open_folder(installation.game_path());
                                }
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Play").color(Color32::WHITE),
                                        )
                                        .fill(Color32::from_rgb(183, 28, 28)),
                                    )
                                    .clicked()
                                {
                                    self.launch(installation.clone());
                                }
                            });
                        });
                    });
                });
            ui.add_space(2.);
        }
        if self.installations.is_empty() && !self.steam_installs.iter().any(|s| s.game == self.game)
        {
            ui.label("No Installations");
        }
        if !self.archived.is_empty() {
            ui.add_space(12.);
            ui.collapsing("Archived installations", |ui| {
                ui.small("Archives keep game files and saves. Restore uses the installation name above when supplied.");
                for archived in self.archived.clone() {
                    ui.horizontal(|ui| {
                        ui.label(&archived.name);
                        if ui.add_enabled(self.available(), egui::Button::new("Restore")).clicked() {
                            let store = self.store.clone(); let name = if self.name.trim().is_empty() { archived.name.clone() } else { self.name.clone() };
                            self.job("Restoring installation…", move || { store.restore_archived(archived.game, &archived.root, &name)?; Ok(format!("Restored {name}.")) });
                        }
                    });
                }
            });
        }
    }
    fn icon_picker(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some((_, image)) = self
                .block_icons
                .iter()
                .find(|(name, _)| name == &self.selected_icon)
            {
                ui.add(egui::Image::new(image).fit_to_exact_size(egui::vec2(56., 56.)));
            }
            ui.menu_button("Choose icon", |ui| {
                egui::ScrollArea::vertical()
                    .max_height(260.)
                    .show(ui, |ui| {
                        egui::Grid::new("block-icons")
                            .num_columns(7)
                            .show(ui, |ui| {
                                for (index, (name, image)) in self.block_icons.iter().enumerate() {
                                    if ui
                                        .add(egui::Button::image(
                                            egui::Image::new(image)
                                                .fit_to_exact_size(egui::vec2(40., 40.)),
                                        ))
                                        .on_hover_text(name)
                                        .clicked()
                                    {
                                        self.selected_icon = name.clone();
                                        ui.close();
                                    }
                                    if index % 7 == 6 {
                                        ui.end_row();
                                    }
                                }
                            });
                    });
            });
        });
    }
    fn edit_dialog(&mut self, ctx: &egui::Context) {
        if let Some(installation) = self.editing.clone() {
            let mut open = true;
            egui::Window::new("Edit installation").open(&mut open)
                .anchor(egui::Align2::CENTER_CENTER, [0., 0.]).default_width(420.)
                .collapsible(false).resizable(false).show(ctx, |ui| {
                    ui.add_enabled_ui(self.available(), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            if ui.button(RichText::new("▶  Play").strong()).clicked() { self.launch(installation.clone()); }
                            if ui.button("Game files / mods").clicked() { self.open_folder(installation.game_path()); }
                            if ui.button("Saves").clicked() { self.open_folder(installation.data_path()); }
                        });
                        if !self.cached.is_empty() {
                            ui.separator();
                            let selected = self.cached.get(self.cached_selection).cloned().unwrap_or_default();
                            egui::ComboBox::from_id_salt("cached-switch").selected_text(self.catalog.iter().find(|v| v.manifest_id == selected).map(|v| v.version.clone()).unwrap_or(selected)).show_ui(ui, |ui| {
                                for (index, manifest) in self.cached.iter().enumerate() {
                                    let name = self.catalog.iter().find(|v| &v.manifest_id == manifest).map(|v| v.version.as_str()).unwrap_or(manifest);
                                    ui.selectable_value(&mut self.cached_selection, index, name);
                                }
                            });
                            ui.small("Switching keeps saves and retains the previous Game folder, including mods, as a backup.");
                            if ui.button("Switch to cached version · keep backup").clicked() {
                                if let Some(manifest) = self.cached.get(self.cached_selection).cloned() {
                                    let store = self.store.clone(); let source = installation.clone(); let mut metadata = source.metadata.clone();
                                    metadata.manifest = manifest.clone(); metadata.version = self.catalog.iter().find(|v| v.manifest_id == manifest).map(|v| v.version.clone()).unwrap_or_else(|| manifest.clone());
                                    self.job("Switching version…", move || { let backup = store.replace_from_version(&source, &manifest, metadata)?; Ok(format!("Version changed. Previous game files retained at {}", backup.display())) });
                                }
                            }
                        }
                        self.text_field(ui, Field::Name, false);
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Duplicate with saves").clicked() {
                                self.editing = None;
                                let store = self.store.clone(); let source = installation.clone(); let name = self.name.clone();
                                self.job("Copying installation…", move || { store.clone_installation(&source, &name)?; Ok(format!("Created {name}.")) });
                            }
                            if ui.button("Rename").clicked() {
                                self.editing = None;
                                let store = self.store.clone(); let source = installation.clone(); let name = self.name.clone();
                                self.job("Renaming installation…", move || { store.rename_installation(&source, &name)?; Ok(format!("Renamed to {name}.")) });
                            }
                            if ui.button("Archive").clicked() { self.editing = None; self.archive_confirmation = Some(installation.clone()); }
                        });
                    });
                });
            if !open {
                self.editing = None;
            }
        }
    }
    fn install_page(&mut self, ui: &mut egui::Ui) {
        ui.set_width(360.);
        self.icon_picker(ui);
        ui.add_space(8.);
        ui.add_enabled_ui(self.available(), |ui| {
            self.text_field(ui, Field::Name, false);
            ui.label(RichText::new("Version").strong());
            let selected = self
                .catalog
                .get(self.selected_version)
                .map(|v| v.version.as_str())
                .unwrap_or("No versions");
            egui::ComboBox::from_id_salt("version")
                .selected_text(selected)
                .width(360.)
                .show_ui(ui, |ui| {
                    for (index, version) in self.catalog.iter().enumerate() {
                        ui.selectable_value(&mut self.selected_version, index, &version.version);
                    }
                });
            ui.collapsing("Copy an existing game folder", |ui| {
                self.text_field(ui, Field::Source, false);
                if ui.button("Create from folder").clicked() {
                    let store = self.store.clone();
                    let game = self.game;
                    let name = self.name.clone();
                    let source = PathBuf::from(&self.source);
                    let icon = Some(self.selected_icon.clone());
                    self.job("Copying game files...", move || {
                        store.import_installation(
                            game,
                            &name,
                            &source,
                            Metadata {
                                version: "Imported".into(),
                                icon,
                                ..Default::default()
                            },
                        )?;
                        Ok(format!("{name} is ready to play."))
                    });
                    self.page = Page::Library;
                }
            });
            ui.horizontal(|ui| {
                if ui.small_button("Refresh versions").clicked() {
                    self.busy = true;
                    let store = self.store.clone();
                    let game = self.game;
                    let tx = self.tx.clone();
                    std::thread::spawn(move || {
                        let (entries, warning) = match fetch_catalog(&store, game) {
                            Ok(c) => (Ok(c.entries), c.warning),
                            Err(e) => (Err(format!("{e:#}")), None),
                        };
                        let _ = tx.send(Job::Catalog(game, entries, warning));
                    });
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Install").color(Color32::WHITE))
                                .fill(Color32::from_rgb(183, 28, 28)),
                        )
                        .clicked()
                    {
                        self.install_selected();
                        if self.page == Page::Install && (self.busy || !self.operation.is_empty()) {
                            self.page = Page::Library;
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        self.page = Page::Library;
                    }
                });
            });
        });
    }
    fn steam_page(&mut self, ui: &mut egui::Ui) {
        ui.heading("Steam account");
        if self.resume_install && ui.button("Back to installation").clicked() {
            self.resume_installation();
        }
        ui.label("Steam checks your game ownership before downloading historical builds.");
        if self.signed_in {
            ui.colored_label(
                Color32::from_rgb(117, 215, 175),
                "Signed in for this launcher session",
            );
        }
        ui.add_enabled_ui(self.available(), |ui| {
            self.text_field(ui, Field::Username, false);
            self.text_field(ui, Field::Password, true);
            if ui
                .button(if self.signed_in {
                    "Sign in with another account"
                } else {
                    "Sign in"
                })
                .clicked()
            {
                self.login();
            }
            if self.signed_in && ui.button("Sign out").clicked() {
                self.helper = None;
                self.signed_in = false;
                self.helper_ready = false;
                self.password.clear();
                self.message = "Signed out.".into();
            }
        });
        ui.small("Your password is not saved. Closing the launcher ends this Steam session.");
        if let Some(challenge) = &self.challenge {
            let id = challenge.id.clone();
            let approval = challenge.method == "approval";
            ui.add_space(12.);
            ui.heading("Steam Guard");
            ui.label(&challenge.message);
            if approval {
                ui.label("Approve the sign-in in your Steam mobile app.");
            } else {
                self.text_field(ui, Field::Guard, false);
                if ui.button("Submit code").clicked() {
                    let request_id = self.request_id("guard");
                    let value = std::mem::take(&mut self.guard);
                    self.send(json!({"id":request_id,"command":"auth_response","challenge_id":id,"value":value}));
                    self.challenge = None;
                }
            }
        }
    }
    fn settings_page(&mut self, ui: &mut egui::Ui) {
        ui.heading("Launcher Settings");
        ui.add_space(8.);
        if ui
            .checkbox(
                &mut self.settings.close_on_launch,
                "Close launcher after launching the game",
            )
            .changed()
        {
            self.save_settings();
        }
        ui.add_space(8.);
        ui.label("Library location");
        ui.monospace(self.store.root().display().to_string());
        ui.small("Use --data-dir to select another library. Existing WPF installations are discovered without migrating passwords.");
        ui.add_enabled_ui(self.available(), |ui| {
            self.text_field(ui, Field::Helper, false);
            ui.collapsing("Linux / Steam Deck compatibility", |ui| {
                ui.separator(); ui.heading("Windows game compatibility");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.settings.runner, Runner::Auto, "Auto");
                    ui.selectable_value(&mut self.settings.runner, Runner::Proton, "Proton");
                    ui.selectable_value(&mut self.settings.runner, Runner::Wine, "Wine");
                });
                self.text_field(ui, Field::Proton, false); self.text_field(ui, Field::Wine, false); self.text_field(ui, Field::SteamRoot, false);
                ui.small("Each installation uses its own compatibility prefix under Data. Leave runner paths empty for automatic discovery.");
            });

            if ui.checkbox(&mut self.settings.fullscreen, "Full-screen launcher").changed() { ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.settings.fullscreen)); }
            if ui.add(egui::Slider::new(&mut self.settings.ui_scale, 0.85..=1.5).text("Interface scale")).changed() { ui.ctx().set_zoom_factor(self.settings.ui_scale); }
            if ui.button("Save settings").clicked() { self.save_settings(); }
        });
        ui.separator();
        ui.label("Controller: D-pad or left stick to navigate; A to select; B to go back; X for the on-screen keyboard; LB/RB to switch games.");
        ui.small("In Steam Gaming Mode, enable a Gamepad layout or map Steam Input to Tab, Shift+Tab, Enter and Escape. Steam+X also opens Steam's keyboard.");
        if let Some(error) = &self.controller.error {
            ui.colored_label(Color32::YELLOW, error);
        }
    }
    fn open_folder(&mut self, path: PathBuf) {
        if let Err(e) = open::that(&path) {
            self.error = Some(format!("Open folder: {e}"));
        }
    }
    fn launch(&mut self, installation: Installation) {
        if self.smoke_output.is_some() {
            self.error = Some("Game launches are disabled during smoke capture.".into());
            return;
        }
        let settings = self.settings.clone();
        let tx = self.tx.clone();
        let store = self.store.clone();
        self.job("Game is running. Close it before changing this installation.", move || {
            store.verify_installation(&installation)?;
            let plan = LaunchPlan::for_installation(&installation, &settings)?;
            let mut child = plan.spawn()?;
            let _ = tx.send(Job::GameStarted);
            let status = child.wait().context("Wait for game")?;
            if !status.success() { anyhow::bail!("Game exited with {status}. Check the game's dependencies and compatibility runner."); }
            Ok("Game closed.".into())
        });
    }
    fn save_settings(&mut self) {
        let path = |text: &str| {
            if text.trim().is_empty() {
                None
            } else {
                Some(PathBuf::from(text.trim()))
            }
        };
        self.settings.proton_path = path(&self.proton_path);
        self.settings.wine_path = path(&self.wine_path);
        self.settings.steam_root = path(&self.steam_root);
        self.settings.helper_path = path(&self.helper_path);
        match self.store.save_settings(&self.settings) {
            Ok(()) => self.message = "Settings saved.".into(),
            Err(e) => self.error = Some(format!("Save settings: {e:#}")),
        }
    }
    fn smoke(&mut self, ctx: &egui::Context) {
        let Some(output) = self.smoke_output.clone() else {
            return;
        };
        let screenshots: Vec<_> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| {
                    if let egui::Event::Screenshot { image, .. } = e {
                        Some(image.clone())
                    } else {
                        None
                    }
                })
                .collect()
        });
        for image in screenshots {
            let path = output.join(format!("screen-{}.png", self.smoke_index));
            let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
            if let Err(error) = image::save_buffer(
                &path,
                &bytes,
                image.size[0] as u32,
                image.size[1] as u32,
                image::ColorType::Rgba8,
            ) {
                self.error = Some(error.to_string());
            }
            self.smoke_index += 1;
            self.smoke_waiting = false;
            self.frames = 0;
            self.page = match self.smoke_index {
                1 => Page::Library,
                2 => Page::Install,
                3 => Page::Steam,
                4 => Page::Settings,
                5 => Page::Changelog,
                6 => Page::Resurrection,
                7 => {
                    self.select_game(Game::Cmw);
                    Page::Play
                }
                _ => Page::Settings,
            };
            if self.smoke_index == 8 {
                self.keyboard.open = true;
            }
            if self.smoke_index >= 9 {
                let _ = std::fs::write(output.join("report.json"), json!({"screenshots":self.smoke_index,"installations":self.installations.len(),"error":self.error,"scope":"render-only; no login, game launch or library mutation"}).to_string());
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        self.frames += 1;
        if self.frames >= 10 && !self.smoke_waiting && self.smoke_index < 9 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            self.smoke_waiting = true;
        }
        ctx.request_repaint_after(Duration::from_millis(40));
    }
    fn controller_input(&mut self, input: &mut egui::RawInput, actions: Vec<Action>) {
        if !input.focused {
            self.controller.reset();
            return;
        }
        for action in actions {
            if self.keyboard.open {
                if let Some(edit) = self.keyboard.action(action) {
                    self.edit(edit);
                }
            } else {
                match action {
                    Action::Keyboard => self.keyboard.open = true,
                    Action::Previous | Action::Next => {
                        self.select_game(if self.game == Game::Cmz {
                            Game::Cmw
                        } else {
                            Game::Cmz
                        })
                    }
                    Action::Back => {
                        self.page = Page::Play;
                        self.resume_install = false;
                        self.editing = None;
                        self.archive_confirmation = None;
                        self.close_confirmation = false;
                    }
                    _ => {
                        if let Some(event) = navigation_event(action) {
                            input.events.push(event);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app() -> Launcher {
        let base = std::env::var_os("CM_LAUNCHER_TEST_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("cmlauncher-app-tests"));
        let path = base.join(format!(
            "ui-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        Launcher::from_context(
            &egui::Context::default(),
            Options {
                data_dir: Some(path),
                ..Default::default()
            },
        )
    }
    #[test]
    fn background_controller_cannot_navigate_activate_or_type() {
        let mut app = app();
        let mut input = egui::RawInput {
            focused: false,
            ..Default::default()
        };
        app.controller_input(
            &mut input,
            vec![Action::Next, Action::Keyboard, Action::Accept],
        );
        assert_eq!(app.game, Game::Cmz);
        assert!(!app.keyboard.open);
        assert!(input.events.is_empty());
        app.keyboard.open = true;
        app.field = Field::Name;
        app.controller_input(&mut input, vec![Action::Accept]);
        assert!(app.name.is_empty());
        input.focused = true;
        app.controller_input(&mut input, vec![Action::Accept]);
        assert_eq!(app.name, "1");
    }
    #[test]
    fn sign_in_detour_keeps_installation_selection() {
        let mut app = app();
        app.name = "My modded game".into();
        app.selected_icon = "Lantern.png".into();
        app.selected_version = 1.min(app.catalog.len().saturating_sub(1));
        let version = app.selected_version;
        app.install_selected();
        assert!(app.page == Page::Steam && app.resume_install);
        app.resume_installation();
        assert!(app.page == Page::Install && !app.resume_install);
        assert_eq!(app.name, "My modded game");
        assert_eq!(app.selected_version, version);
        assert_eq!(app.selected_icon, "Lantern.png");
    }
    #[test]
    fn changing_game_abandons_sign_in_return() {
        let mut app = app();
        app.name = "CMZ installation".into();
        app.install_selected();
        app.select_game(Game::Cmw);
        app.resume_installation();
        assert!(app.page == Page::Play && !app.resume_install);
        assert_eq!(app.game, Game::Cmw);
    }
    #[test]
    fn cancel_before_handshake_discards_pending_credentials_and_request() {
        let mut app = app();
        app.login_pending = Some(("test-account".into(), "not-a-real-password".into()));
        app.active_request = "hello-1".into();
        app.operation = "Signing in".into();
        app.cancel();
        app.poll_helper();
        assert!(app.login_pending.is_none());
        assert!(app.helper.is_none());
        assert!(app.active_request.is_empty());
        assert!(app.available());
        assert!(!app.signed_in);
    }
}

impl eframe::App for Launcher {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        let actions = self.controller.poll();
        self.controller_input(input, actions);
    }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_jobs();
        self.poll_helper();
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.keyboard.open = false;
            self.page = Page::Play;
            self.resume_install = false;
            self.editing = None;
        }
        if self.request_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.available() && !self.game_running
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.close_confirmation = true;
        }
        if self.error.is_some() || self.busy || !self.operation.is_empty() {
            egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
                if let Some(error) = &self.error {
                    ui.colored_label(Color32::from_rgb(255, 158, 137), error);
                } else {
                    ui.label(&self.message);
                }
                if self.busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Working…");
                    });
                }
                if !self.operation.is_empty() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(&self.operation);
                        if ui.button("Cancel").clicked() {
                            self.cancel();
                        }
                    });
                    if self.progress.1 > 0 {
                        ui.add(
                            egui::ProgressBar::new(
                                (self.progress.0 as f64 / self.progress.1 as f64).clamp(0., 1.)
                                    as f32,
                            )
                            .show_percentage(),
                        );
                    }
                }
            });
        }
        let preview = if self.field == Field::Password {
            "•".repeat(self.password.chars().count())
        } else {
            let field = self.field;
            self.field_value(field).clone()
        };
        if let Some(edit) = self.keyboard.show(ctx, self.field.label(), &preview) {
            self.edit(edit);
        }
        self.shell(ctx);
        self.edit_dialog(ctx);
        if self.close_confirmation {
            egui::Window::new("An operation is running").collapsible(false).resizable(false).show(ctx, |ui| {
                ui.label("Wait for file operations to finish. Steam downloads can be canceled using the Cancel button.");
                if ui.button("Keep launcher open").clicked() { self.close_confirmation = false; }
            });
        }
        if let Some(installation) = self.archive_confirmation.clone() {
            egui::Window::new("Archive installation?").collapsible(false).resizable(false).show(ctx, |ui| {
                ui.label(format!("Move {} out of your active library? Its game files and saves are kept and can be restored.", installation.name));
                ui.horizontal(|ui| {
                    if ui.button("Keep in library").clicked() { self.archive_confirmation = None; }
                    if ui.add_enabled(self.available(), egui::Button::new("Archive and keep files")).clicked() {
                        self.archive_confirmation = None; let store = self.store.clone();
                        self.job("Archiving installation…", move || { let path = store.archive_installation(&installation)?; Ok(format!("Archived at {}", path.display())) });
                    }
                });
            });
        }
        self.smoke(ctx);
        ctx.request_repaint_after(Duration::from_millis(if self.available() {
            100
        } else {
            40
        }));
    }
}
