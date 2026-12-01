mod assets;
mod auth;
mod patch_notes;
mod progress;
mod redux;
mod redux_versions;
mod shell;
mod updates;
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
pub(crate) use updates::restart_requested;

#[derive(Default)]
pub struct Options {
    pub data_dir: Option<PathBuf>,
    pub helper: Option<PathBuf>,
    pub fullscreen: bool,
    pub smoke_output: Option<PathBuf>,
}
/// Standalone Rust games with their own sidebar entries and release distribution.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Port {
    CmzRedux,
    CmwRedux,
    CmRedux,
}
/// One sidebar product, in display order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Entry {
    Port(Port),
    Game(Game),
    Resurrection,
}
impl Entry {
    const SIDEBAR: [Entry; 6] = [
        Entry::Port(Port::CmzRedux),
        Entry::Port(Port::CmwRedux),
        Entry::Port(Port::CmRedux),
        Entry::Game(Game::Cmz),
        Entry::Game(Game::Cmw),
        Entry::Resurrection,
    ];
    fn label(self) -> &'static str {
        match self {
            Entry::Port(Port::CmzRedux) => "CMZ Redux",
            Entry::Port(Port::CmwRedux) => "CMW Redux",
            Entry::Port(Port::CmRedux) => "CM Redux",
            Entry::Game(Game::Cmz) => "CastleMiner Z",
            Entry::Game(Game::Cmw) => "CastleMiner Warfare",
            Entry::Resurrection => "CMZ Resurrection",
        }
    }
    /// Prefix for the decorative news placeholders on the hero page.
    fn news_prefix(self) -> &'static str {
        match self {
            Entry::Game(Game::Cmz) => "CMZ",
            Entry::Game(Game::Cmw) => "CMW",
            Entry::Resurrection => "CMZRE",
            Entry::Port(_) => self.label(),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Play,
    PatchNotes,
    Changelog,
    Resurrection,
    Port(Port),
    Library,
    ReduxLibrary,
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
enum VaultCommand {
    Load(u64),
    Save(u64, crate::account::SavedSession),
    Forget(u64),
}
enum VaultResult {
    Loaded(Result<Option<crate::account::SavedSession>, String>),
    Saved(Result<(), String>),
    Forgotten(Result<(), String>),
}
enum LoginSecret {
    Password(String),
    Refresh(String),
}
enum Job {
    Artwork(Box<assets::Artwork>),
    ResurrectionReady(Option<assets::TitleArt>),
    Vault(u64, VaultResult),
    Avatar(u64, String, Result<egui::ColorImage, String>),
    Done(Result<String, String>),
    Catalog(Game, Result<Vec<CatalogEntry>, String>, Option<String>),
    Scan(Vec<SteamInstall>),
    GameStarted,
    Progress(StoreProgress),
    LauncherUpdate(updates::Event),
    ReduxCatalog(Result<Vec<crate::redux_package::ReleaseChoice>, String>),
    ReduxProgress(crate::redux_install::Progress),
    ReduxDone(Result<redux::Outcome, redux::Failure>),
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
    artwork_session: Option<std::sync::Arc<()>>,
    signed_in: bool,
    offline_mode: bool,
    restoring: bool,
    vault_pending: usize,
    account_epoch: u64,
    vault_tx: Sender<VaultCommand>,
    account_io_enabled: bool,
    persistence_notice: String,
    steam_id: String,
    persona_name: String,
    avatar_hash: String,
    avatar: Option<egui::TextureHandle>,
    login_pending: Option<(String, LoginSecret)>,
    operation: String,
    challenge: Option<Challenge>,
    pending_download: Option<PendingDownload>,
    redux: redux::State,
    updates: updates::State,
    progress: (u64, u64),
    file_progress: Option<StoreProgress>,
    progress_log: std::collections::VecDeque<String>,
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
    artwork: assets::Artwork,
    artwork_dirty: bool,
    artwork_loading: bool,
    selected_icon: String,
    steam_selected: bool,
    editing: Option<Installation>,
    archived: Vec<ArchivedInstallation>,
    delete_confirmation: Option<Installation>,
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
        let (vault_tx, vault_rx) = mpsc::channel();
        let account_io_enabled = !cfg!(test) && options.smoke_output.is_none();
        if account_io_enabled {
            let tx = tx.clone();
            std::thread::spawn(move || auth::run_vault(vault_rx, tx));
        }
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
            artwork_session: None,
            signed_in: false,
            offline_mode: false,
            restoring: account_io_enabled,
            vault_pending: 0,
            account_epoch: 0,
            vault_tx,
            account_io_enabled,
            persistence_notice: String::new(),
            steam_id: String::new(),
            persona_name: String::new(),
            avatar_hash: String::new(),
            avatar: None,
            login_pending: None,
            operation: String::new(),
            challenge: None,
            pending_download: None,
            redux: Default::default(),
            updates: Default::default(),
            progress: (0, 0),
            file_progress: None,
            progress_log: Default::default(),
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
            artwork: assets::Artwork::fallback(ctx),
            artwork_dirty: true,
            artwork_loading: false,
            selected_icon: "Grass.png".into(),
            steam_selected: false,
            editing: None,
            archived: vec![],
            delete_confirmation: None,
        };
        if account_io_enabled {
            let _ = app.vault_tx.send(VaultCommand::Load(0));
            app.check_launcher_update();
        }
        app.load_setting_fields();
        app.refresh();
        let tx = app.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Job::Scan(discover_steam_installations()));
        });
        app
    }

    fn available(&self) -> bool {
        !self.updates.installing() && !self.busy && self.operation.is_empty() && !self.restoring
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
    /// The sidebar entry the current page belongs to.
    fn entry(&self) -> Entry {
        match self.page {
            Page::Resurrection => Entry::Resurrection,
            Page::Port(port) => Entry::Port(port),
            Page::ReduxLibrary => Entry::Port(Port::CmzRedux),
            _ => Entry::Game(self.game),
        }
    }
    /// Pages without Steam installations: a hero and one store or status button.
    fn product_page(&self) -> bool {
        matches!(
            self.page,
            Page::Resurrection | Page::Port(_) | Page::ReduxLibrary
        )
    }
    fn open_entry(&mut self, entry: Entry) {
        match entry {
            Entry::Game(game) => {
                self.select_game(game);
                self.page = Page::Play;
            }
            Entry::Resurrection => self.page = Page::Resurrection,
            Entry::Port(Port::CmzRedux) => {
                self.page = Page::Port(Port::CmzRedux);
                self.refresh_redux();
            }
            Entry::Port(port) => self.page = Page::Port(port),
        }
    }
    fn select_game(&mut self, game: Game) {
        self.game = game;
        self.steam_selected = false;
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
        self.file_progress = None;
        self.progress_log.clear();
        self.progress_log.push_back(message.into());
        self.message = message.into();
        self.error = None;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                .map_err(|_| "Operation stopped unexpectedly.".into())
                .and_then(|r| r.map_err(|e| format!("{e:#}")));
            let _ = tx.send(Job::Done(result));
        });
    }
    fn poll_jobs(&mut self, ctx: &egui::Context) {
        while let Ok(job) = self.rx.try_recv() {
            match job {
                Job::Artwork(art) => {
                    if !self.artwork_dirty {
                        self.artwork = *art;
                    }
                }
                Job::ResurrectionReady(art) => {
                    self.artwork_loading = false;
                    if !self.artwork_dirty && self.signed_in {
                        if let Some(art) = art {
                            self.artwork.set_resurrection(art);
                        }
                    }
                }
                Job::LauncherUpdate(event) => self.launcher_update_event(event),
                Job::ReduxCatalog(catalog) => {
                    self.redux.loading_catalog = false;
                    self.redux.catalog = Some(catalog);
                }
                Job::ReduxProgress(p) => self.redux.progress = Some(p),
                Job::ReduxDone(r) => self.redux_done(r),
                Job::Progress(progress) => {
                    if self.busy {
                        self.push_progress_log(format!(
                            "{}: {} / {} entries {}",
                            progress.phase, progress.completed, progress.total, progress.item
                        ));
                        self.file_progress = Some(progress);
                    }
                }
                Job::Vault(epoch, result) => self.vault_result(epoch, result),
                Job::Avatar(epoch, hash, result) => {
                    if epoch == self.account_epoch && self.signed_in && hash == self.avatar_hash {
                        if let Ok(image) = result {
                            self.avatar = Some(ctx.load_texture(
                                "steam-avatar",
                                image,
                                egui::TextureOptions::LINEAR,
                            ));
                        }
                    }
                }
                Job::Done(result) => {
                    self.busy = false;
                    self.game_running = false;
                    match result {
                        Ok(message) => {
                            self.message = message;
                            self.refresh();
                            self.artwork_dirty = true;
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
                    self.redux.progress = None;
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
        let username = self.username.trim().to_owned();
        let password = std::mem::take(&mut self.password);
        self.begin_login(username, LoginSecret::Password(password));
    }
    fn cancel(&mut self) {
        if self.login_pending.is_some()
            || (!self.signed_in && self.pending_download.is_none() && self.redux.depot.is_none())
        {
            self.account_epoch += 1;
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
                    self.artwork_session = None;
                    self.signed_in = false;
                    self.helper = None;
                    self.redux.clear_depot();
                    self.login_pending = None;
                    self.challenge = None;
                    self.pending_download = None;
                    break;
                }
            };
            if event.kind == "profile" {
                if self.signed_in && event.steam_id == self.steam_id {
                    self.accept_profile(&event);
                }
                continue;
            }
            if event.kind == "session" && event.authenticated == Some(false) {
                self.artwork_session = None;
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
                    if event.protocol != Some(2) {
                        if self.retry_packaged_helper() {
                            continue;
                        }
                        self.error = Some(format!("Steam helper protocol is incompatible (expected 2, received {:?}). Helper: {}", event.protocol, self.helper_path));
                        self.helper = None;
                        self.operation.clear();
                        self.login_pending = None;
                        break;
                    }
                    self.helper_ready = true;
                    if let Some((username, secret)) = self.login_pending.take() {
                        let id = self.request_id("login");
                        self.active_request = id.clone();
                        let request = match secret {
                            LoginSecret::Password(password) => {
                                json!({"id":id,"command":"login","username":username,"password":password})
                            }
                            LoginSecret::Refresh(refresh_token) => {
                                json!({"id":id,"command":"login_refresh","username":username,"refresh_token":refresh_token})
                            }
                        };
                        self.send(request);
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
                    if self.redux.depot.is_some() {
                        self.redux.progress = Some(crate::redux_install::Progress::bytes(
                            "Downloading CastleMiner Z from Steam".into(),
                            event.completed,
                            event.total,
                        ));
                    }
                    self.push_progress_log(event.message.clone());
                    self.message = event.message;
                }
                "error" => {
                    if event.code == "auth_expired" && self.account_io_enabled {
                        self.queue_vault_write(VaultCommand::Forget(self.account_epoch));
                    }
                    self.error = Some(self.redux.steam_error(&event.code, event.message));
                    self.operation.clear();
                    self.challenge = None;
                    self.pending_download = None;
                    self.login_pending = None;
                }
                "complete" if event.operation == "login" => {
                    self.complete_login(event);
                }
                "complete" if event.operation == "download" => {
                    self.operation.clear();
                    if let Some(depot) = self.redux.depot.take() {
                        self.finish_redux_depot(depot);
                    } else if let Some(pending) = self.pending_download.take() {
                        let store = self.progress_store();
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
            let store = self.progress_store();
            let name = self.name.clone();
            let game = self.game;
            self.job("Creating installation from cache…", move || {
                store.create_from_version(game, &name, &version.manifest_id, metadata)?;
                Ok(format!("{name} is ready to play."))
            });
            return;
        }
        if !self.signed_in {
            self.error=Some("Sign in to Steam to download this version. Cached versions remain available offline.".into());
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
                self.progress_log.clear();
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
        let value = if let Some(name) = self.redux.dialog.as_mut().and_then(|d| d.editable_name()) {
            name
        } else {
            self.field_value(field)
        };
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
                    self.artwork_dirty = true;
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
                            .artwork
                            .blocks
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
                            self.artwork.blocks.iter().find(|(name, _)| name == icon)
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
                                    if ui.button("Delete installation").clicked() {
                                        self.editing = None;
                                        self.delete_confirmation = Some(installation.clone());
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
                            let store = self.progress_store(); let name = if self.name.trim().is_empty() { archived.name.clone() } else { self.name.clone() };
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
                .artwork
                .blocks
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
                                for (index, (name, image)) in self.artwork.blocks.iter().enumerate()
                                {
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
                                    let store = self.progress_store(); let source = installation.clone(); let mut metadata = source.metadata.clone();
                                    metadata.manifest = manifest.clone(); metadata.version = self.catalog.iter().find(|v| v.manifest_id == manifest).map(|v| v.version.clone()).unwrap_or_else(|| manifest.clone());
                                    self.job("Switching version…", move || { let backup = store.replace_from_version(&source, &manifest, metadata)?; Ok(format!("Version changed. Previous game files retained at {}", backup.display())) });
                                }
                            }
                        }
                        self.text_field(ui, Field::Name, false);
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Duplicate with saves").clicked() {
                                self.editing = None;
                                let store = self.progress_store(); let source = installation.clone(); let name = self.name.clone();
                                self.job("Copying installation…", move || { store.clone_installation(&source, &name)?; Ok(format!("Created {name}.")) });
                            }
                            if ui.button("Rename").clicked() {
                                self.editing = None;
                                let store = self.progress_store(); let source = installation.clone(); let name = self.name.clone();
                                self.job("Renaming installation…", move || { store.rename_installation(&source, &name)?; Ok(format!("Renamed to {name}.")) });
                            }
                            if ui.button("Delete installation").clicked() { self.editing = None; self.delete_confirmation = Some(installation.clone()); }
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
                    let store = self.progress_store();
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
            if !self.signed_in {
                ui.small(
                    "Offline: only cached versions can be installed. Sign in for Steam downloads.",
                );
            }
            ui.horizontal(|ui| {
                if ui.small_button("Refresh versions").clicked() {
                    self.busy = true;
                    self.file_progress = None;
                    self.progress_log.clear();
                    self.message = "Refreshing version catalog...".into();
                    let store = self.progress_store();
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
                        .add_enabled(
                            self.can_install_selected(),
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
        self.account_form(ui);
    }
    fn settings_page(&mut self, ui: &mut egui::Ui) {
        ui.heading("Launcher Settings");
        self.launcher_update_settings(ui);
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
        let store = self.progress_store();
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
        let steam_root = path(&self.steam_root);
        self.artwork_dirty |= self.settings.steam_root != steam_root;
        self.settings.steam_root = steam_root;
        self.settings.helper_path = helper::saved_override(
            std::path::Path::new(&self.helper_path),
            &helper::default_path(),
        );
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
            if self.smoke_index == 1 {
                self.proceed_offline();
            }
            self.page = match self.smoke_index {
                1 => Page::Play,
                2 => Page::Library,
                3 => Page::Install,
                4 => Page::Steam,
                5 => Page::Settings,
                6 => Page::Changelog,
                7 => Page::Resurrection,
                12 => Page::Port(Port::CmzRedux),
                13 => Page::Port(Port::CmwRedux),
                14 => Page::Port(Port::CmRedux),
                15 | 16 => Page::ReduxLibrary,
                8 => {
                    self.select_game(Game::Cmw);
                    Page::Play
                }
                _ => Page::Settings,
            };
            if self.smoke_index == 9 {
                self.keyboard.open = true;
            }
            if self.smoke_index == 10 {
                self.keyboard.open = false;
                self.busy = true;
                self.message = "Copying installation (render preview)".into();
                self.file_progress = Some(StoreProgress {
                    phase: "Copying installation",
                    completed: 42,
                    total: 100,
                    item: "Content".into(),
                });
                self.progress_log
                    .push_back("Render preview only. No files are being changed.".into());
            }
            if self.smoke_index == 11 {
                self.busy = false;
                self.file_progress = None;
                self.select_game(Game::Cmz);
                self.page = Page::PatchNotes;
            }
            if self.smoke_index == 12 {
                self.refresh_redux();
            }
            if self.smoke_index == 15 {
                self.busy = true;
                self.redux.status.action = crate::redux_install::Action::Install;
                self.redux.progress = Some(crate::redux_install::Progress {
                    label: "Preparing item icons (11/12)".into(),
                    fraction: Some(0.85),
                });
            }
            if self.smoke_index == 16 {
                self.busy = false;
                self.redux.progress = None;
                self.redux.status.action = crate::redux_install::Action::Launch;
            }
            if self.smoke_index >= 17 {
                let _ = std::fs::write(output.join("report.json"), json!({"screenshots":self.smoke_index,"installations":self.installations.len(),"error":self.error,"scope":"render-only; no login, game launch or library mutation"}).to_string());
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        self.frames += 1;
        if self.frames >= 10 && !self.smoke_waiting && self.smoke_index < 17 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            self.smoke_waiting = true;
        }
        ctx.request_repaint_after(Duration::from_millis(40));
    }
    fn dismiss_release_dialog(&mut self) {
        if self.updates.show_offer {
            if !self.updates.installing() {
                self.updates.show_offer = false;
            }
        } else {
            self.redux.dialog = None;
        }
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
            } else if self.updates.show_offer || self.redux.dialog.is_some() {
                match action {
                    Action::Back => self.dismiss_release_dialog(),
                    Action::Keyboard if !self.updates.show_offer => {
                        self.keyboard.open = self
                            .redux
                            .dialog
                            .as_mut()
                            .is_some_and(|d| d.editable_name().is_some());
                    }
                    Action::Previous | Action::Next | Action::Keyboard => {}
                    _ => {
                        if let Some(event) = navigation_event(action) {
                            input.events.push(event);
                        }
                    }
                }
            } else {
                match action {
                    Action::Keyboard => self.keyboard.open = true,
                    Action::Previous | Action::Next => {
                        if !self.signed_in && !self.offline_mode {
                            continue;
                        }
                        let current = Entry::SIDEBAR
                            .iter()
                            .position(|&entry| entry == self.entry())
                            .unwrap_or(0);
                        let count = Entry::SIDEBAR.len();
                        let next = if action == Action::Previous {
                            (current + count - 1) % count
                        } else {
                            (current + 1) % count
                        };
                        self.open_entry(Entry::SIDEBAR[next]);
                    }
                    Action::Back => {
                        self.page = Page::Play;
                        self.editing = None;
                        self.delete_confirmation = None;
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
            .unwrap_or_else(|| std::env::temp_dir().join("catapult-app-tests"));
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
    fn redux_starts_with_download_and_keeps_its_own_library() {
        let mut app = app();
        app.proceed_offline();
        app.open_entry(Entry::Port(Port::CmzRedux));
        assert_eq!(
            app.redux.status.action,
            crate::redux_install::Action::Download
        );
        app.page = Page::ReduxLibrary;
        assert_eq!(app.entry(), Entry::Port(Port::CmzRedux));
        app.open_entry(Entry::Game(Game::Cmz));
        assert_eq!(app.entry(), Entry::Game(Game::Cmz));
    }

    #[test]
    #[ignore = "requires a locally packaged native Redux release and an owned CastleMiner Z installation"]
    fn redux_release_round_trip() {
        use crate::redux_install::{Action as Phase, InstallOutcome, Installer};
        use std::{fs, path::Path};
        assert!(std::env::var_os("CM_REDUX_RELEASE_FIXTURE").is_some());
        let ctx = egui::Context::default();
        let mut app = app();
        let root = app.store.root().to_owned();
        println!("Isolated Redux installation: {}", root.display());
        let settle = |app: &mut Launcher| {
            let start = Instant::now();
            let mut saw_measured_progress = false;
            while app.busy || !app.operation.is_empty() {
                app.poll_jobs(&ctx);
                saw_measured_progress |= app
                    .redux
                    .progress
                    .as_ref()
                    .is_some_and(|p| p.fraction.is_some());
                assert!(
                    start.elapsed() < Duration::from_secs(1800),
                    "Timed out: {}",
                    app.message
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(app.error.is_none(), "{:?}", app.error);
            saw_measured_progress
        };
        app.proceed_offline();
        app.open_entry(Entry::Port(Port::CmzRedux));
        assert_eq!(app.redux.status.action, Phase::Download);
        app.redux_primary();
        settle(&mut app);
        assert_eq!(app.redux.status.action, Phase::Install);
        let installer = Installer::new(&app.store).unwrap();
        let legacy = app
            .store
            .installations_path(Game::Cmz)
            .join("Damaged metadata");
        fs::create_dir_all(&legacy).unwrap();
        fs::write(legacy.join("installation-info.json"), b"{").unwrap();

        // An empty source must leave Install available and explain the Steam requirement.
        let InstallOutcome::NeedsSteam(depot) =
            installer.install_from(vec![], &mut |_| {}).unwrap()
        else {
            panic!("empty source accepted")
        };
        assert!(!depot.manifest().is_empty());
        assert!(
            installer.install_from(vec![], &mut |_| {}).is_err(),
            "second installer acquired the same stage"
        );
        app.redux_done(Ok(redux::Outcome::Install(InstallOutcome::NeedsSteam(
            depot,
        ))));
        assert!(app.error.as_deref().unwrap().contains("owns it"));
        assert_eq!(app.redux.status.action, Phase::Install);

        let InstallOutcome::NeedsSteam(depot) =
            installer.install_from(vec![], &mut |_| {}).unwrap()
        else {
            panic!("missing depot")
        };
        app.redux.depot = Some(depot);
        let message = app
            .redux
            .steam_error("depot_access_denied", "Access denied".into());
        assert!(message.contains("CastleMiner Z") && app.redux.depot.is_none());
        app.error = None;
        let saw_progress = if let Some(owned) = std::env::var_os("CM_REDUX_TEST_DEPOT_CONTENT") {
            let InstallOutcome::NeedsSteam(depot) =
                installer.install_from(vec![], &mut |_| {}).unwrap()
            else {
                panic!("missing depot")
            };
            fn copy_tree(source: &Path, dest: &Path) {
                fs::create_dir(dest).unwrap();
                for item in fs::read_dir(source).unwrap() {
                    let item = item.unwrap();
                    let to = dest.join(item.file_name());
                    if item.file_type().unwrap().is_dir() {
                        copy_tree(&item.path(), &to)
                    } else {
                        fs::copy(item.path(), to).unwrap();
                    }
                }
            }
            let content = depot.destination().join("Content");
            copy_tree(Path::new(&owned), &content);
            launcher_core::atomic_json(&depot.destination().join(".cm-launcher-download.json"),&json!({
                "protocol":1,"complete":true,"app_id":253430,"depot_id":253431,"manifest_id":depot.manifest()
            })).unwrap();
            app.finish_redux_depot(depot);
            settle(&mut app)
        } else {
            app.settings.steam_root =
                std::env::var_os("CM_REDUX_TEST_STEAM_ROOT").map(PathBuf::from);
            app.redux_primary();
            settle(&mut app)
        };
        assert!(
            saw_progress,
            "no measured background conversion progress reached Catapult"
        );
        assert_eq!(app.redux.status.action, Phase::Launch);
        fs::write(installer.data().join("keep-test-save"), b"saved game").unwrap();
        drop(app);
        let mut reopened = Launcher::from_context(
            &ctx,
            Options {
                data_dir: Some(root.clone()),
                ..Default::default()
            },
        );
        reopened.proceed_offline();
        reopened.open_entry(Entry::Port(Port::CmzRedux));
        assert_eq!(reopened.redux.status.action, Phase::Launch);
        assert_eq!(
            fs::read(installer.data().join("keep-test-save")).unwrap(),
            b"saved game"
        );
        assert!(fs::read_dir(root.join("cmz-redux/test-applications"))
            .unwrap()
            .filter_map(Result::ok)
            .any(|f| f
                .path()
                .extension()
                .is_some_and(|e| e == "lnk" || e == "desktop")));
        if let Some(output) = std::env::var_os("CM_REDUX_TEST_GAME_SMOKE_DIR") {
            reopened.redux_primary();
            settle(&mut reopened);
            assert_eq!(reopened.message, "CMZ Redux closed.");
            let report: serde_json::Value =
                serde_json::from_slice(&fs::read(Path::new(&output).join("report.json")).unwrap())
                    .unwrap();
            assert!(report["ready_frames"].as_u64().unwrap() > 0);
        }
        check_redux_version_switch(&installer, &root);
    }

    // Exercise the real converter and app registration with a second, synthetic release tag.
    // Both tags intentionally share a recipe, as two binary-only releases can.
    fn check_redux_version_switch(
        installer: &crate::redux_install::Installer,
        root: &std::path::Path,
    ) {
        use crate::{
            redux_install::InstallOutcome,
            redux_package::{self, ReleaseMetadata, ReleaseTarget},
        };
        use std::fs;
        let source = PathBuf::from(std::env::var_os("CM_REDUX_RELEASE_FIXTURE").unwrap());
        let manifest = format!("redux-{}.json", redux_package::platform().unwrap());
        let mut metadata: ReleaseMetadata =
            serde_json::from_slice(&fs::read(source.join(&manifest)).unwrap()).unwrap();
        let previous = "v0.0.0-preview.0";
        let latest = std::mem::replace(&mut metadata.release_tag, previous.into());
        let fixture = tempfile::tempdir_in(root).unwrap();
        for file in &metadata.files {
            let src = source.join(&file.asset_name);
            let dst = fixture.path().join(&file.asset_name);
            if fs::hard_link(&src, &dst).is_err() {
                fs::copy(src, dst).unwrap();
            }
        }
        atomic_json(&fixture.path().join(manifest), &metadata).unwrap();
        redux_package::acquire_fixture(&installer.cache_for(previous), fixture.path(), |_| {})
            .unwrap();
        let previous_target = ReleaseTarget::Pinned(previous.into());
        assert!(matches!(
            installer
                .change_version(previous_target, None, &mut |_| {})
                .unwrap(),
            InstallOutcome::Ready
        ));
        assert!(matches!(
            installer.prepare_play(None, &mut |_| {}).unwrap(),
            InstallOutcome::Ready
        ));
        assert_eq!(
            installer.status().unwrap().version.as_deref(),
            Some(previous)
        );

        // Model an existing Latest Preview installation on the prior tag at publication time.
        let receipt_path = installer.data().parent().unwrap().join("installation.json");
        let mut receipt: serde_json::Value =
            serde_json::from_slice(&fs::read(&receipt_path).unwrap()).unwrap();
        receipt["target"] = serde_json::to_value(ReleaseTarget::Preview).unwrap();
        atomic_json(&receipt_path, &receipt).unwrap();
        assert!(matches!(
            installer.prepare_play(None, &mut |_| {}).unwrap(),
            InstallOutcome::Ready
        ));
        assert_eq!(installer.status().unwrap().version, Some(latest));
        assert_eq!(
            fs::read(installer.data().join("keep-test-save")).unwrap(),
            b"saved game"
        );
    }
    #[test]
    fn update_popup_renders_release_details_and_dismisses_without_installing() {
        let mut app = app();
        let update = crate::self_update::Update::popup_fixture();
        app.launcher_update_event(updates::Event::Checked(Ok(Some(update))));
        let ctx = egui::Context::default();
        let draw =
            |app: &mut Launcher| ctx.run(Default::default(), |ctx| app.launcher_update_dialog(ctx));
        draw(&mut app);
        let frame = draw(&mut app);
        let labels: Vec<_> = frame
            .shapes
            .iter()
            .filter_map(|s| {
                if let egui::Shape::Text(text) = &s.shape {
                    Some(text.galley.text())
                } else {
                    None
                }
            })
            .collect();
        for expected in [
            "Catapult v1.0.1 is available",
            "Added Linux support.",
            "View release on GitHub",
            "Later",
            "Update and restart",
        ] {
            assert!(
                labels.contains(&expected),
                "Missing {expected} in {labels:?}"
            );
        }
        app.dismiss_release_dialog();
        assert!(!app.updates.show_offer && !app.updates.installing());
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
    fn startup_requires_sign_in_or_explicit_offline_choice() {
        let mut app = app();
        assert!(!app.signed_in && !app.offline_mode);
        let mut input = egui::RawInput {
            focused: true,
            ..Default::default()
        };
        app.controller_input(&mut input, vec![Action::Next, Action::Back]);
        assert!(!app.signed_in && !app.offline_mode);
        assert_eq!(app.game, Game::Cmz);
        app.proceed_offline();
        assert!(app.offline_mode && !app.signed_in);
        assert!(!app.can_install_selected());
        app.name = "Offline test".into();
        app.install_selected();
        assert!(app.error.as_deref().unwrap().contains("Sign in to Steam"));
        assert!(app.helper.is_none() && app.pending_download.is_none());
        let manifest = app.catalog[app.selected_version].manifest_id.clone();
        app.cached.push(manifest);
        assert!(app.can_install_selected());
    }
    #[test]
    fn offline_choice_ignores_a_late_saved_login() {
        let mut app = app();
        let epoch = app.account_epoch;
        app.proceed_offline();
        app.vault_result(
            epoch,
            VaultResult::Loaded(Ok(Some(crate::account::SavedSession {
                username: "test".into(),
                refresh_token: "test-only".into(),
            }))),
        );
        assert!(app.offline_mode && app.helper.is_none() && !app.restoring);
    }
    #[test]
    fn successful_login_opens_library_and_sign_out_locks_it_again() {
        let mut app = app();
        let event=serde_json::from_str(r#"{"type":"complete","operation":"login","username":"test-account","steam_id":"76561198000000000","persona_name":"Test player","refresh_token":"test-only"}"#).unwrap();
        app.complete_login(event);
        assert!(app.signed_in && !app.offline_mode && app.page == Page::Play);
        assert_eq!(app.persona_name, "Test player");
        assert!(app.can_install_selected());
        app.sign_out();
        assert!(!app.signed_in && !app.offline_mode && app.avatar.is_none());
        assert!(app.steam_id.is_empty() && app.password.is_empty());
    }
    #[test]
    fn sign_out_orders_deletion_after_save_and_waits_for_both() {
        let mut app = app();
        let (tx, rx) = mpsc::channel();
        app.vault_tx = tx;
        app.account_io_enabled = true;
        app.queue_vault_write(VaultCommand::Save(
            0,
            crate::account::SavedSession {
                username: "test".into(),
                refresh_token: "test-only".into(),
            },
        ));
        app.sign_out();
        assert_eq!(app.vault_pending, 2);
        assert!(matches!(rx.try_recv().unwrap(), VaultCommand::Save(0, _)));
        assert!(matches!(rx.try_recv().unwrap(), VaultCommand::Forget(1)));
        app.vault_result(0, VaultResult::Saved(Ok(())));
        assert_eq!(app.vault_pending, 1);
        app.vault_result(1, VaultResult::Forgotten(Ok(())));
        assert_eq!(app.vault_pending, 0);
    }
    #[test]
    fn offline_choice_does_not_strand_an_outstanding_save() {
        let mut app = app();
        app.vault_pending = 1;
        app.proceed_offline();
        app.vault_result(0, VaultResult::Saved(Ok(())));
        assert_eq!(app.vault_pending, 0);
        assert!(app.offline_mode && app.persistence_notice.is_empty());
    }
    #[test]
    fn forgotten_login_failure_is_visible_after_leaving_the_account_page() {
        let mut app = app();
        app.vault_pending = 1;
        app.proceed_offline();
        app.vault_result(
            0,
            VaultResult::Forgotten(Err("test storage failure".into())),
        );
        assert_eq!(app.vault_pending, 0);
        assert!(app
            .error
            .as_deref()
            .unwrap()
            .contains("previous saved login"));
    }
    #[test]
    fn cancel_before_handshake_discards_pending_credentials_and_request() {
        let mut app = app();
        app.login_pending = Some((
            "test-account".into(),
            LoginSecret::Password("not-a-real-password".into()),
        ));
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
        self.poll_jobs(ctx);
        self.poll_artwork(ctx);
        self.poll_helper();
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.keyboard.open {
                self.keyboard.open = false;
            } else if self.updates.show_offer || self.redux.dialog.is_some() {
                self.dismiss_release_dialog();
            } else {
                self.page = Page::Play;
                self.editing = None;
            }
        }
        if self.request_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if ctx.input(|i| i.viewport().close_requested())
            && (self.vault_pending > 0 || (!self.available() && !self.game_running))
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.close_confirmation = true;
        }
        self.redux_progress_bar(ctx);
        if self.error.is_some()
            || (self.redux.progress.is_none() && (self.busy || !self.operation.is_empty()))
        {
            egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
                if let Some(error) = &self.error {
                    ui.colored_label(Color32::from_rgb(255, 158, 137), error);
                } else {
                    ui.label(&self.message);
                }
            });
        }
        let redux_name = self
            .redux
            .dialog
            .as_mut()
            .and_then(|d| d.editable_name())
            .map(|name| name.clone());
        let keyboard_label = if redux_name.is_some() {
            "Installation name"
        } else {
            self.field.label()
        };
        let preview = if let Some(name) = redux_name {
            name
        } else if self.field == Field::Password {
            "•".repeat(self.password.chars().count())
        } else {
            let field = self.field;
            self.field_value(field).clone()
        };
        if let Some(edit) = self.keyboard.show(ctx, keyboard_label, &preview) {
            self.edit(edit);
        }
        if self.signed_in || self.offline_mode {
            self.shell(ctx);
            self.edit_dialog(ctx);
        } else {
            self.sign_in_screen(ctx);
        }
        if self.close_confirmation {
            egui::Window::new("An operation is running").collapsible(false).resizable(false).show(ctx, |ui| {
                ui.label("Wait for file operations and saved-login updates to finish. Steam downloads can be canceled using the Cancel button.");
                if ui.button("Keep launcher open").clicked() { self.close_confirmation = false; }
            });
        }
        if let Some(installation) = self.delete_confirmation.clone() {
            egui::Modal::new(egui::Id::new("delete-installation")).show(ctx, |ui| {
                ui.heading("Delete installation?");
                ui.label(format!("Permanently delete {}? This removes its game files, saves, mods, and backups. This cannot be undone.", installation.name));
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() { self.delete_confirmation = None; }
                    if ui.add_enabled(self.available(), egui::Button::new("Delete installation")).clicked() {
                        self.delete_confirmation = None; let store = self.progress_store();
                        self.job("Deleting installation...", move || { store.delete_installation(&installation)?; Ok(format!("Deleted {}.", installation.name)) });
                    }
                });
            });
        }
        self.operation_progress(ctx);
        self.redux_version_dialog(ctx);
        self.launcher_update_dialog(ctx);
        self.smoke(ctx);
        ctx.request_repaint_after(Duration::from_millis(if self.available() {
            100
        } else {
            40
        }));
    }
}
