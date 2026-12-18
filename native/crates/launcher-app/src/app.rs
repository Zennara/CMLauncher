mod assets;
mod auth;
mod installation_cards;
mod installation_form;
mod keyboard_input;
mod notes;
mod patch_notes;
mod progress;
pub(crate) mod prompts;
mod redux;
mod redux_versions;
mod shell;
mod updates;

use self::shell::ShellFocus;
use crate::{
    controller::{navigation_event, Action, Controller},
    helper::{self, Helper},
    keyboard,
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
/// One sidebar product.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Entry {
    Port(Port),
    Game(Game),
    Resurrection,
}
impl Entry {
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
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Play,
    PatchNotes,
    Changelog,
    Resurrection,
    Port(Port),
    Library,
    ReduxLibrary,
    ReduxPatchNotes,
    Install,
    Steam,
    Settings,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Name,
    ReduxName,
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
            Self::Name | Self::ReduxName => "Installation name",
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
    Qr,
}
enum Played {
    Original(PathBuf),
    Redux(String),
}
enum Job {
    Artwork(Box<assets::Artwork>),
    ResurrectionReady(Option<assets::TitleArt>),
    Vault(u64, VaultResult),
    Avatar(u64, String, Result<egui::ColorImage, String>),
    Done(Result<String, String>),
    Catalog(Game, Result<Vec<CatalogEntry>, String>, Option<String>),
    Scan(Vec<SteamInstall>),
    GameStarted(Played, String),
    Progress(StoreProgress),
    LauncherUpdate(updates::Event),
    ReduxPatchNotes(patch_notes::ReduxHistory),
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
    account_return: Option<Page>,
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
    keyboard: keyboard_input::KeyboardInput,
    controller: Controller,
    shell_focus: ShellFocus,
    pointer_moved: bool,
    library_nav: installation_cards::Navigation,
    form_nav: installation_form::Navigation,
    play_shortcut: shell::PlayShortcut,
    page_shortcut: Option<(Page, Action)>,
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
    show_password_sign_in: bool,
    qr_sign_in: Option<auth::QrSignIn>,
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
    smoke_capture: Option<Receiver<std::sync::Arc<egui::ColorImage>>>,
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
        let mut style = (*ctx.global_style()).clone();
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
        ctx.set_global_style(style);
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
            account_return: None,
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
            keyboard: Default::default(),
            controller: Controller::new(),
            shell_focus: ShellFocus::Standard,
            pointer_moved: false,
            library_nav: installation_cards::Navigation::default(),
            form_nav: installation_form::Navigation::default(),
            play_shortcut: shell::PlayShortcut::default(),
            page_shortcut: None,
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
            show_password_sign_in: false,
            qr_sign_in: None,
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
            smoke_capture: None,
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
            app.check_launcher_update(updates::CheckSource::Startup);
            app.ensure_redux_catalog();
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
            Page::ReduxLibrary | Page::ReduxPatchNotes => Entry::Port(Port::CmzRedux),
            _ => Entry::Game(self.game),
        }
    }
    /// Pages without Steam installations: a hero and one store or status button.
    fn product_page(&self) -> bool {
        matches!(
            self.page,
            Page::Resurrection | Page::Port(_) | Page::ReduxLibrary | Page::ReduxPatchNotes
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
                self.ensure_redux_catalog();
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
                Job::ReduxPatchNotes(notes) => {
                    self.redux.history = Some(notes);
                    self.redux.history_current = true;
                }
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
                Job::GameStarted(played, timestamp) => {
                    // The game can stay open for hours, and Edit holds its own metadata copy.
                    match played {
                        Played::Original(root) => {
                            for item in self.installations.iter_mut().chain(&mut self.editing) {
                                if item.root == root {
                                    item.metadata.timestamp = Some(timestamp.clone());
                                }
                            }
                        }
                        Played::Redux(id) => {
                            for slot in self.redux.slots.iter_mut().chain(&mut self.redux.slot) {
                                if slot.id == id {
                                    slot.last_played = Some(timestamp.clone());
                                }
                            }
                        }
                    }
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
            self.qr_sign_in = None;
            self.message = "Sign-in canceled.".into();
        } else {
            let id = self.request_id("cancel");
            self.send(json!({"id":id,"command":"cancel"}));
            self.message = "Canceling…".into();
        }
    }
    fn poll_helper(&mut self, ctx: &egui::Context) {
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
                    self.qr_sign_in = None;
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
                        self.qr_sign_in = None;
                        break;
                    }
                    if matches!(&self.login_pending, Some((_, LoginSecret::Qr)))
                        && !event.operations.iter().any(|op| op == "login_qr")
                    {
                        if self.retry_packaged_helper() {
                            continue;
                        }
                        self.cancel();
                        self.error = Some(
                            "This Steam helper does not support QR sign-in. Use password sign-in or reinstall CMLauncher.".into(),
                        );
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
                            LoginSecret::Qr => json!({"id":id,"command":"login_qr"}),
                        };
                        if !self.send(request) {
                            self.qr_sign_in = None;
                        }
                    }
                }
                "qr_challenge" if self.qr_sign_in.is_some() => {
                    if self.set_steam_qr(ctx, &event.qr_url).is_err() {
                        self.cancel();
                        self.error = Some("Steam sent an invalid sign-in code. Try again.".into());
                        break;
                    }
                }
                "status" => {
                    if let Some(session) = &mut self.qr_sign_in {
                        session.apply_status(&event.code, event.qr_session_ms, Instant::now());
                    }
                    self.message = event.message;
                }
                "challenge" => {
                    self.challenge = Some(Challenge {
                        id: event.challenge_id,
                        method: event.method,
                        message: event.message,
                    });
                    self.open_account();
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
                    self.qr_sign_in = None;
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
            self.qr_sign_in = None;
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
        let response = if secret {
            let accept_held = self.keyboard.accept_held;
            let id = ui.scope_id().with("password-field");
            let (editor, eye) = keyboard::password_edit(ui, self.field_value(field), id, false, accept_held);
            self.keyboard.reveal_focused = eye.enabled() && eye.has_focus();
            editor.response.response
        } else {
            ui.add(egui::TextEdit::singleline(self.field_value(field)).desired_width(f32::INFINITY))
        };
        self.remember_keyboard_editor(field, &response, ui.is_rect_visible(response.rect));
    }
    fn field_value(&mut self, field: Field) -> &mut String {
        match field {
            Field::Name => &mut self.name,
            Field::ReduxName => unreachable!("Redux installation names belong to the version dialog"),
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

    fn refresh_version_catalog(&mut self) {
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

    fn library_header(&mut self, ui: &mut egui::Ui) {
        use installation_cards::{library_header, LibraryAction};

        let shortcut = self.take_page_shortcut(ui.ctx());
        match library_header(ui, self.available(), &self.library_nav, shortcut) {
            Some(LibraryAction::New) => {
                self.name = "Unnamed installation".into();
                self.page = Page::Install;
            }
            Some(LibraryAction::Refresh) => {
                self.refresh();
                self.artwork_dirty = true;
            }
            None => {}
        }
    }

    fn library(&mut self, ui: &mut egui::Ui) {
        use installation_cards::{CardAction, CardKind, InstallationCard};

        if let Some(steam) = self
            .steam_installs
            .iter()
            .find(|s| s.game == self.game)
            .cloned()
        {
            let card = InstallationCard {
                kind: CardKind::Steam,
                play_id: egui::Id::unique(("steam-card", self.game.app_id())),
                name: "Steam Installation",
                version: "Steam Version",
                icon: "Lantern.png",
                last_played: None,
                selected: self.steam_selected,
                folder_available: true,
                primary: "Play",
                enabled: self.available(),
            };
            match card.show(ui, &self.artwork, &mut self.library_nav, &mut self.play_shortcut) {
                Some(CardAction::Select) => self.steam_selected = true,
                Some(CardAction::Copy) => {
                    self.source = steam.game_path.display().to_string();
                    self.name = "Unnamed installation".into();
                    self.page = Page::Install;
                }
                Some(CardAction::Folder) => self.open_folder(steam.game_path),
                Some(CardAction::Primary) => {
                    if let Err(e) = open::that(format!("steam://rungameid/{}", self.game.app_id()))
                    {
                        self.error = Some(format!("Open Steam: {e}"));
                    }
                }
                _ => {}
            }
        }
        for (index, installation) in self.installations.clone().into_iter().enumerate() {
            let card = InstallationCard {
                kind: CardKind::Original,
                play_id: egui::Id::unique(("installation-card", &installation.root)),
                name: &installation.name,
                version: &installation.metadata.version,
                icon: installation.metadata.icon.as_deref().unwrap_or("Grass.png"),
                last_played: installation.metadata.timestamp.as_deref(),
                selected: index == self.selected_install && !self.steam_selected,
                folder_available: true,
                primary: "Play",
                enabled: self.available(),
            };
            match card.show(ui, &self.artwork, &mut self.library_nav, &mut self.play_shortcut) {
                Some(CardAction::Select) => {
                    self.selected_install = index;
                    self.steam_selected = false;
                }
                Some(CardAction::Edit) => {
                    self.name = installation.name.clone();
                    self.editing = Some(installation);
                }
                Some(CardAction::Duplicate) => {
                    self.name = format!("{} copy", installation.name);
                    self.editing = Some(installation);
                }
                Some(CardAction::Delete) => {
                    self.editing = None;
                    self.delete_confirmation = Some(installation);
                }
                Some(CardAction::Folder) => self.open_folder(installation.game_path()),
                Some(CardAction::Primary) => self.launch(installation),
                _ => {}
            }
        }
        if self.installations.is_empty() && !self.steam_installs.iter().any(|s| s.game == self.game)
        {
            ui.label("No Installations");
        }
        if !self.archived.is_empty() {
            ui.add_space(12.);
            let mut restore_rows = Vec::new();
            let archived_header = ui.collapsing("Archived installations", |ui| {
                ui.small("Archives keep game files and saves. Restore uses the installation name above when supplied.");
                for archived in self.archived.clone() {
                    ui.horizontal(|ui| {
                        ui.label(&archived.name);
                        let restore = ui.add_enabled(self.available(), egui::Button::new("Restore"));
                        restore_rows.push(restore.clone());
                        if restore.clicked() {
                            let store = self.progress_store(); let name = if self.name.trim().is_empty() { archived.name.clone() } else { self.name.clone() };
                            self.job("Restoring installation…", move || { store.restore_archived(archived.game, &archived.root, &name)?; Ok(format!("Restored {name}.")) });
                        }
                    });
                }
            });
            for button in std::iter::once(archived_header.header_response).chain(restore_rows) {
                let mut row = installation_cards::Row::default();
                row.track(0, button.clone());
                self.library_nav.row(row, &button, false);
            }
        }
    }
    fn edit_dialog(&mut self, ctx: &egui::Context) {
        if let Some(installation) = self.editing.clone() {
            let open = installation_form::window(ctx, installation_form::Mode::Edit, |ui| {
                ui.add_enabled_ui(self.available(), |ui| {
                        match installation_form::edit_shortcuts(ui, &mut self.play_shortcut, "Play", "Game files / mods", true, true) {
                            Some(installation_form::Shortcut::Primary) => self.launch(installation.clone()),
                            Some(installation_form::Shortcut::Folder) => self.open_folder(installation.game_path()),
                            Some(installation_form::Shortcut::Saves) => self.open_folder(installation.data_path()),
                            None => {}
                        }
                        if !self.cached.is_empty() {
                            ui.separator();
                            let selected = self.cached.get(self.cached_selection).cloned().unwrap_or_default();
                            let selected_name = self.catalog.iter().find(|v| v.manifest_id == selected).map(|v| v.version.clone()).unwrap_or(selected);
                            installation_form::version_picker(ui, &selected_name, |ui| {
                                for (index, manifest) in self.cached.iter().enumerate() {
                                    let name = self.catalog.iter().find(|v| &v.manifest_id == manifest).map(|v| v.version.as_str()).unwrap_or(manifest);
                                    if ui.selectable_value(&mut self.cached_selection, index, name).clicked() {
                                        ui.close();
                                    }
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
        ui.add_enabled_ui(self.available(), |ui| {
            let selected = self
                .catalog
                .get(self.selected_version)
                .map(|v| v.version.as_str())
                .unwrap_or("No versions");
            self.form_nav.begin(false, self.controller.scroll_axis());
            let editor = installation_form::fields(
                ui,
                &mut self.form_nav,
                &self.artwork.blocks,
                &mut self.selected_icon,
                &mut self.name,
                selected,
                |ui, nav| {
                    installation_form::new_versions(
                        ui, nav, self.game, &self.catalog, &mut self.selected_version,
                    );
                },
            );
            self.remember_keyboard_editor(Field::Name, &editor, ui.is_rect_visible(editor.rect));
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
            match installation_form::footer(ui, "Install", self.can_install_selected(), true, None, None) {
                Some(installation_form::Command::Refresh) => self.refresh_version_catalog(),
                Some(installation_form::Command::Submit) => {
                    self.install_selected();
                    if self.page == Page::Install && (self.busy || !self.operation.is_empty()) {
                        self.page = Page::Library;
                    }
                }
                Some(installation_form::Command::Cancel) => self.page = Page::Library,
                None => {}
            }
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
        #[cfg(windows)]
        if ui.checkbox(&mut self.settings.show_game_console, "Show game console on launch")
            .on_hover_text("Open a separate window for game output. Some versions may print very little.")
            .changed()
        {
            self.save_settings();
        }
        let previous = self.settings.on_screen_keyboard;
        ui.horizontal(|ui| {
            ui.label("On-Screen Keyboard");
            egui::ComboBox::from_id_salt("on-screen-keyboard-setting")
                .selected_text(self.settings.on_screen_keyboard.label())
                .show_ui(ui, |ui| {
                    for value in OnScreenKeyboard::ALL {
                        if ui.selectable_value(&mut self.settings.on_screen_keyboard, value, value.label()).clicked() {
                            ui.close();
                        }
                    }
                });
        });
        if previous != self.settings.on_screen_keyboard { self.save_settings(); }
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
            let mut child = crate::game_console::spawn(plan.command()?, settings.show_game_console)
                .with_context(|| format!("Could not start {}", plan.program.display()))?;
            let now = humantime::format_rfc3339_seconds(std::time::SystemTime::now()).to_string();
            if let Err(error) = store.record_last_played(&installation, &now) {
                eprintln!("Could not record the game launch time: {error:#}");
            }
            let _ = tx.send(Job::GameStarted(Played::Original(installation.root), now));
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
        if let Some(image) = self.smoke_capture.as_ref().and_then(|rx| rx.try_recv().ok()) {
            let path = output.join(format!("screen-{}.png", self.smoke_index));
            if let Err(error) = image::save_buffer(
                &path,
                image.as_raw(),
                image.width() as u32,
                image.height() as u32,
                image::ColorType::Rgba8,
            ) {
                self.error = Some(error.to_string());
            }
            self.smoke_index += 1;
            self.smoke_capture = None;
            self.frames = 0;
            if self.smoke_index == 1 {
                self.proceed_offline();
            }
            // Cover both input layouts in render-only captures.
            self.shell_focus = match self.smoke_index {
                5 | 11 | 16 | 18 => ShellFocus::Controller,
                _ => ShellFocus::Standard,
            };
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
                15..=18 => Page::ReduxLibrary,
                19 => Page::ReduxPatchNotes,
                8 => {
                    self.select_game(Game::Cmw);
                    Page::Play
                }
                _ => Page::Settings,
            };
            if self.smoke_index == 4 {
                self.set_steam_qr(ctx, "https://s.team/q/1/0")
                    .expect("valid QR screenshot fixture");
                self.qr_sign_in.as_mut().unwrap().apply_status(
                    "qr_started",
                    Some(300_000),
                    Instant::now(),
                );
            }
            if self.smoke_index == 5 {
                self.qr_sign_in = None;
            }
            if self.smoke_index == 6 {
                match crate::self_update::smoke_history() {
                    Ok(history) => self.launcher_update_event(updates::Event::Checked(Ok(history))),
                    Err(e) => self.error = Some(format!("Loading release notes fixture: {e:#}")),
                }
            }
            if self.smoke_index == 9 {
                self.offline_mode = false;
                self.show_password_sign_in = true;
                self.password = "sample".into();
            }
            if self.smoke_index == 10 {
                self.finish_keyboard(ctx, keyboard::Outcome::Cancel);
                self.password.clear();
                self.offline_mode = true;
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
            if self.smoke_index == 17 {
                self.redux.catalog = Some(Ok(vec![crate::redux_package::ReleaseChoice {
                    tag: "v0.1.0-preview.1".into(),
                    prerelease: true,
                }]));
                self.open_version_dialog(None);
            }
            if self.smoke_index == 18 {
                let slot = self.redux.slot.clone();
                self.open_version_dialog(slot.as_ref());
            }
            if self.smoke_index == 19 {
                self.redux.dialog = None;
                self.redux.catalog = None;
                self.refresh_redux();
                match crate::redux_package::smoke_patch_notes() {
                    Ok(notes) => {
                        self.redux.history = Some(patch_notes::ReduxHistory::new(notes));
                        self.redux.history_current = true;
                    }
                    Err(e) => {
                        self.error = Some(format!("Loading Redux patch notes fixture: {e:#}"))
                    }
                }
            }
            if self.smoke_index >= 20 {
                let _ = std::fs::write(output.join("report.json"), json!({"screenshots":self.smoke_index,"installations":self.installations.len(),"error":self.error,"scope":"render-only; no login, game launch or library mutation"}).to_string());
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        self.frames += 1;
        if self.frames >= 10 && self.smoke_capture.is_none() && self.smoke_index < 20 {
            let (tx, rx) = mpsc::channel();
            ctx.request_screenshot(move |image| {
                let _ = tx.send(image);
            });
            self.smoke_capture = Some(rx);
        }
        ctx.request_repaint_after(Duration::from_millis(40));
    }
    fn installation_dialog_open(&self) -> bool {
        self.page == Page::Install
            || self.editing.is_some()
            || self.redux.dialog.is_some()
            || self.delete_confirmation.is_some()
    }

    fn dismiss_overlay(&mut self, ctx: &egui::Context) {
        if egui::Popup::is_any_open(ctx) {
            self.library_nav.close_popup(ctx);
            self.form_nav.close_popup(ctx);
            egui::Popup::close_all(ctx);
        } else if self.close_confirmation {
            self.close_confirmation = false;
        } else if self.updates.show_offer || self.installation_dialog_open() {
            self.dismiss_dialog();
        }
    }

    fn dismiss_dialog(&mut self) {
        if self.updates.show_offer {
            if !self.updates.installing() {
                self.updates.show_offer = false;
            }
        } else if self.delete_confirmation.is_some() {
            self.delete_confirmation = None;
        } else if let Some(dialog) = &mut self.redux.dialog {
            if !dialog.back_from_warning() {
                self.redux.dialog = None;
            }
        } else if self.page == Page::Install {
            self.page = Page::Library;
        } else {
            self.editing = None;
        }
    }
    fn launcher_input_available(&self) -> bool {
        (self.signed_in || self.offline_mode)
            && !self.updates.show_offer
            && !self.close_confirmation
            && self.keyboard.builtin.is_none()
            && !self.keyboard_request_pending()
    }

    fn shell_input_available(&self) -> bool {
        self.launcher_input_available() && !self.installation_dialog_open()
    }

    fn can_press_play(&self, ctx: &egui::Context) -> bool {
        self.launcher_input_available()
            && !self.system_keyboard_active()
            && self.available()
            && !self.game_running
            && self.smoke_output.is_none()
            && !egui::Popup::is_any_open(ctx)
    }

    fn take_page_shortcut(&mut self, ctx: &egui::Context) -> Option<Action> {
        let (page, action) = self.page_shortcut.take()?;
        (page == self.page
            && self.shell_input_available()
            && !self.system_keyboard_active()
            && !egui::Popup::is_any_open(ctx)
            && self.available())
            .then_some(action)
    }

    fn take_refresh(&mut self, ctx: &egui::Context) -> bool {
        self.take_page_shortcut(ctx) == Some(Action::North)
    }

    fn controller_input(&mut self, ctx: &egui::Context, input: &mut egui::RawInput, actions: Vec<Action>) {
        self.page_shortcut = None;
        self.form_nav.shortcut = None;
        let direct_input = input.events.iter().any(|event| {
            matches!(event, egui::Event::Key { pressed: true, .. } | egui::Event::PointerButton { .. })
        });
        let start = actions.contains(&Action::Start)
            && input.focused
            && self.shell_focus != ShellFocus::EnterPage
            && self.can_press_play(ctx)
            && actions.iter().all(|a| {
                matches!(a, Action::Start | Action::AcceptReleased)
            })
            && !direct_input;
        self.play_shortcut.begin_input(start);
        if !input.focused {
            self.controller.reset();
            self.cancel_keyboard_request();
            self.keyboard.accept_held = false;
            if let Some((_, keyboard)) = &mut self.keyboard.builtin { keyboard.focus_lost(); }
            return;
        }
        // Inspect real input before adding our own Tab and Enter events.
        // Steam Input can synthesize a primary click with no pointer movement.
        // A real mouse often moves a few frames before the button is pressed.
        self.pointer_moved |= input.events.iter().any(|event| {
            matches!(event, egui::Event::PointerMoved(_) | egui::Event::Touch { .. })
        });
        if actions.contains(&Action::Disconnected) && self.controller.family().is_none() {
            self.shell_focus = ShellFocus::Standard;
        } else if self.controller.scroll_axis() != 0.
            || actions.iter().any(|a| !matches!(a, Action::AcceptReleased | Action::Disconnected))
        {
            self.pointer_moved = false;
            if self.shell_focus != ShellFocus::EnterPage {
                self.shell_focus = ShellFocus::Controller;
            }
        } else if input.events.iter().any(|event| match event {
            egui::Event::PointerButton {
                button: egui::PointerButton::Primary, pressed: true, pos, ..
            } => !self.controller_name_press(ctx, *pos)
                && (self.shell_focus == ShellFocus::Standard || self.pointer_moved),
            egui::Event::Key { pressed: true, .. }
            | egui::Event::PointerButton { pressed: true, .. } => true,
            _ => false,
        }) {
            self.shell_focus = ShellFocus::Standard;
        }
        // Steam Input can report one press as both SDL Back and Escape.
        // Don't let either a duplicate or a key repeat close a second layer.
        let back = actions.contains(&Action::Back);
        input.events.retain(|event| !matches!(event, egui::Event::Key {
            key: egui::Key::Escape, pressed: true, repeat, ..
        } if back || *repeat));
        // SDL can drain A and a direction in either order. A queued Enter
        // must never activate a different installation or control.
        let moving_focus = actions.iter().any(|action| {
            matches!(action, Action::Up | Action::Down | Action::Left | Action::Right)
        });
        let form_ready = self.launcher_input_available() && self.available()
            && !self.system_keyboard_active() && self.delete_confirmation.is_none()
            && (self.redux.dialog.is_some() || self.page == Page::Install);
        if !direct_input && !egui::Popup::is_any_open(ctx) && !self.system_keyboard_active()
            && self.available()
        {
            let mut taps = actions.iter().copied().filter(|a| *a != Action::AcceptReleased);
            match (taps.next(), taps.next()) {
                (Some(action @ (Action::North | Action::Start | Action::Account)), None)
                    if form_ready && self.redux.dialog.is_some() => {
                    self.form_nav.shortcut = Some(action);
                }
                (Some(action @ (Action::North | Action::West)), None)
                    if self.shell_input_available() => {
                    self.page_shortcut = Some((self.page, action));
                }
                _ => {}
            }
        }
        for action in actions {
            if action == Action::Start && self.keyboard.builtin.is_none() {
                continue;
            }
            if action == Action::Accept && moving_focus && self.keyboard.builtin.is_none() {
                continue;
            }
            match action {
                Action::Accept => self.keyboard.accept_held = true,
                Action::AcceptReleased | Action::Disconnected => self.keyboard.accept_held = false,
                _ => {}
            }
            if let Some((_, keyboard)) = &mut self.keyboard.builtin {
                if let Some(outcome) = keyboard.action(action) {
                    self.finish_keyboard(ctx, outcome);
                    break;
                }
            } else if action == Action::Back && self.cancel_keyboard_request() {
                continue;
            } else if action == Action::Accept
                && (self.shell_focus == ShellFocus::EnterPage
                    || self.keyboard.reveal_focused
                    || (form_ready && self.form_nav.reveal_hidden_choice(ctx))
                    || (self.shell_input_available() && self.available()
                        && self.library_nav.guard_accept(ctx, self.page))
                    || (!egui::Popup::is_any_open(ctx) && self.request_focused_keyboard(ctx)))
            {
                continue;
            } else {
                let shell_ready = self.shell_input_available() && !egui::Popup::is_any_open(ctx);
                match action {
                    Action::Back if !shell_ready || self.page != Page::Steam => self.dismiss_overlay(ctx),
                    Action::Back | Action::Account
                        if self.system_keyboard_active() || self.operation_progress_open() => {}
                    Action::Previous | Action::Next | Action::SidebarUp | Action::SidebarDown
                    | Action::Account | Action::Back => {
                        if shell_ready {
                            self.navigate_shell(action);
                        }
                    }
                    Action::Up | Action::Down | Action::Left | Action::Right
                        if form_ready && self.form_nav.navigate(ctx, action) => {}
                    Action::Up | Action::Down | Action::Left | Action::Right
                        if self.shell_input_available() && self.available()
                            && (self.shell_focus == ShellFocus::EnterPage
                                || self.library_nav.navigate(ctx, self.page, action)) => {}
                    _ => {
                        if let Some(event) = navigation_event(action) {
                            input.events.push(event);
                        }
                    }
                }
            }
        }
        // SDL can drain a page change and A in either order in one poll.
        // Never let that press activate the destination's first control.
        if self.shell_focus == ShellFocus::EnterPage {
            input.events.retain(|event| {
                !matches!(
                    event,
                    egui::Event::Key {
                        key: egui::Key::Enter | egui::Key::Space,
                        pressed: true,
                        ..
                    }
                )
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn app() -> Launcher {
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
    fn last_played_updates_the_card_and_open_editor_before_exit() {
        let mut app = app();
        let item = Installation {
            game: Game::Cmz,
            root: app.store.installations_path(Game::Cmz).join("Example"),
            name: "Example".into(),
            metadata: Metadata::default(),
        };
        app.installations = vec![item.clone()];
        app.editing = Some(item.clone());
        let when = "2026-01-01T12:00:00Z";
        app.tx.send(Job::GameStarted(Played::Original(item.root), when.into())).unwrap();
        app.poll_jobs(&egui::Context::default());
        assert!(app.game_running);
        assert_eq!(app.installations[0].metadata.timestamp.as_deref(), Some(when));
        assert_eq!(app.editing.unwrap().metadata.timestamp.as_deref(), Some(when));
    }
    #[test]
    fn controller_keeps_the_current_game_and_returns_to_its_library_from_creation() {
        let mut app = app();
        let ctx = egui::Context::default();
        app.proceed_offline();
        let mut input = egui::RawInput {
            focused: true,
            ..Default::default()
        };
        app.select_game(Game::Cmw);
        app.page = Page::Install;
        app.fake_keyboard_editor(Field::Name).focus(&ctx);
        app.controller_input(
            &ctx,
            &mut input,
            vec![Action::Next, Action::SidebarDown, Action::Accept, Action::Back],
        );
        assert!(app.page == Page::Install);
        assert_eq!(app.game, Game::Cmw);
        app.controller_input(&ctx, &mut input, vec![Action::Back]);
        assert!(app.page == Page::Library);
        app.open_entry(Entry::Port(Port::CmzRedux));
        app.page = Page::ReduxLibrary;
        app.smoke_output = Some(app.store.root().to_path_buf());
        app.open_version_dialog(None);
        app.controller_input(
            &ctx,
            &mut input,
            vec![Action::Previous, Action::SidebarUp, Action::Back],
        );
        assert!(app.page == Page::ReduxLibrary);
        assert!(!app.installation_dialog_open());
    }

    #[test]
    fn controller_back_dismisses_the_close_prompt_and_stays_put_without_a_return_page() {
        let mut app = app();
        let ctx = egui::Context::default();
        app.proceed_offline();
        for page in [
            Page::Play, Page::PatchNotes, Page::Changelog, Page::Resurrection,
            Page::Port(Port::CmzRedux), Page::Library, Page::ReduxLibrary,
            Page::ReduxPatchNotes, Page::Steam, Page::Settings,
        ] {
            let mut input = egui::RawInput { focused: true, ..Default::default() };
            app.page = page;
            app.close_confirmation = true;
            app.controller_input(&ctx, &mut input, vec![Action::Back]);
            assert!(!app.close_confirmation && app.page == page);
            app.controller_input(&ctx, &mut input, vec![Action::Back]);
            assert!(app.page == page && input.events.is_empty());
        }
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
        app.page = Page::ReduxPatchNotes;
        assert_eq!(app.entry(), Entry::Port(Port::CmzRedux));
        assert!(app.product_page());
        app.controller_input(
            &egui::Context::default(),
            &mut egui::RawInput {
                focused: true,
                ..Default::default()
            },
            vec![Action::Back],
        );
        assert!(app.page == Page::ReduxPatchNotes);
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
            "no measured background conversion progress reached CMLauncher"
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
        let receipt_path = installer.data().parent().unwrap().join("installation.json");
        let active_assets = || {
            let receipt: serde_json::Value =
                serde_json::from_slice(&fs::read(&receipt_path).unwrap()).unwrap();
            receipt["assets"].clone()
        };
        let original_assets = active_assets();
        assert!(original_assets.is_string());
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

        assert_eq!(active_assets(), original_assets);
        // Model an existing Latest Preview installation on the prior tag at publication time.
        let mut receipt: serde_json::Value =
            serde_json::from_slice(&fs::read(&receipt_path).unwrap()).unwrap();
        receipt["target"] = serde_json::to_value(ReleaseTarget::Preview).unwrap();
        atomic_json(&receipt_path, &receipt).unwrap();
        assert!(matches!(
            installer.prepare_play(None, &mut |_| {}).unwrap(),
            InstallOutcome::Ready
        ));
        assert_eq!(installer.status().unwrap().version, Some(latest));
        assert_eq!(active_assets(), original_assets);
        if let Some(owned) = std::env::var_os("CM_REDUX_TEST_DEPOT_CONTENT") {
            installer.check_interrupted_asset_repair(std::path::Path::new(&owned));
        }
        assert_eq!(
            fs::read(installer.data().join("keep-test-save")).unwrap(),
            b"saved game"
        );
    }
    #[test]
    fn background_controller_cannot_navigate_activate_or_type() {
        let mut app = app();
        let ctx = egui::Context::default();
        let mut input = egui::RawInput {
            focused: false,
            ..Default::default()
        };
        app.controller_input(
            &ctx,
            &mut input,
            vec![Action::Next, Action::SidebarDown, Action::Accept],
        );
        assert_eq!(app.game, Game::Cmz);
        assert!(app.keyboard.builtin.is_none());
        assert!(input.events.is_empty());
        let editor = app.fake_keyboard_editor(Field::Username);
        app.keyboard.builtin = Some((editor, keyboard::Keyboard::new(String::new(), false)));
        app.controller_input(&ctx, &mut input, vec![Action::Accept]);
        assert!(app.username.is_empty());
        input.focused = true;
        app.controller_input(&ctx, &mut input, vec![Action::Accept, Action::AcceptReleased, Action::Down, Action::Left, Action::Accept]);
        assert_eq!(app.username, "q");
        assert!(app.keyboard.builtin.is_none());
    }
    #[test]
    fn startup_requires_sign_in_or_explicit_offline_choice() {
        let mut app = app();
        assert!(!app.signed_in && !app.offline_mode);
        let mut input = egui::RawInput {
            focused: true,
            ..Default::default()
        };
        app.controller_input(&egui::Context::default(), &mut input, vec![Action::Next, Action::Back]);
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
    fn hidden_launcher_guards_pending_vault_writes_without_drawing() {
        let mut app = app();
        app.vault_pending = 1;
        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        viewport.minimized = Some(true);
        viewport.events.push(egui::ViewportEvent::Close);
        let output = ctx.run_logic(&input, |ctx| {
            eframe::App::logic(&mut app, ctx, &mut eframe::Frame::_new_kittest());
        });
        assert!(app.close_confirmation);
        assert!(output.viewport_commands[&egui::ViewportId::ROOT]
            .iter()
            .any(|cmd| matches!(cmd, egui::ViewportCommand::CancelClose)));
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
        app.poll_helper(&egui::Context::default());
        assert!(app.login_pending.is_none());
        assert!(app.helper.is_none());
        assert!(app.active_request.is_empty());
        assert!(app.available());
        assert!(!app.signed_in);
    }

    #[test]
    fn cancel_qr_login_clears_the_code_and_unlocks_the_password_form() {
        let mut app = app();
        let ctx = egui::Context::default();
        app.operation = "Signing in to Steam".into();
        app.active_request = "login-1".into();
        app.set_steam_qr(&ctx, "https://s.team/q/1/0").unwrap();
        assert!(app.qr_sign_in.is_some());
        app.cancel();
        assert!(app.qr_sign_in.is_none());
        assert!(app.active_request.is_empty());
        assert!(app.available() && !app.signed_in);
    }
}

impl eframe::App for Launcher {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let actions = self.controller.poll(self.keyboard.builtin.is_some());
        self.controller_input(ctx, input, actions);
        self.clear_keyboard_events(ctx, input);
    }
    // A minimized or occluded viewport runs logic without a UI pass.
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.poll_jobs(ctx);
        self.poll_artwork(ctx);
        if self.qr_sign_in.is_some() && self.page != Page::Steam {
            self.cancel();
        }
        self.poll_helper(ctx);
        if self.request_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if ctx.input(|i| i.viewport().close_requested())
            && (self.vault_pending > 0
                || (!self.available() && !self.game_running && self.qr_sign_in.is_none()))
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.close_confirmation = true;
        }
        if let Some(delay) = self.controller.next_erase_delay() {
            ctx.request_repaint_after(delay);
        }
        ctx.request_repaint_after(Duration::from_millis(if self.available() {
            100
        } else {
            40
        }));
    }

    fn ui(&mut self, root: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            if self.qr_sign_in.is_some() {
                self.cancel();
            } else {
                self.dismiss_overlay(ctx);
            }
        }
        self.redux_progress_bar(root);
        if self.error.is_some()
            || (self.redux.progress.is_none() && (self.busy || !self.operation.is_empty()))
        {
            egui::Panel::bottom("status").show(root, |ui| {
                if let Some(error) = &self.error {
                    ui.colored_label(Color32::from_rgb(255, 158, 137), error);
                } else {
                    ui.label(&self.message);
                }
            });
        }
        self.keyboard.editor.clear();
        self.keyboard.reveal_focused = false;
        if self.signed_in || self.offline_mode {
            self.shell(root);
            self.edit_dialog(ctx);
        } else {
            self.sign_in_screen(root);
        }
        if self.close_confirmation {
            egui::Window::new("An operation is running").collapsible(false).resizable(false).show(ctx, |ui| {
                ui.label("Wait for file operations and saved-login updates to finish. Steam downloads can be canceled using the Cancel button.");
                if ui.button("Keep launcher open").clicked() { self.close_confirmation = false; }
            });
        }
        if let Some(installation) = self.delete_confirmation.clone() {
            egui::Modal::new(egui::Id::unique("delete-installation")).show(ctx, |ui| {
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
        if self.smoke_output.is_some() && self.smoke_index == 9 && self.keyboard.builtin.is_none() {
            self.smoke_keyboard(ctx);
        }
        self.show_keyboard(ctx, frame);
        self.smoke(ctx);
    }
}

#[cfg(test)]
fn test_frame(
    ctx: &egui::Context,
    input: egui::RawInput,
    draw: impl FnMut(&mut egui::Ui),
) -> egui::FullOutput {
    let mut output = ctx.run_ui(input, draw);
    // These headless tests inspect shapes and input without a texture renderer.
    output.textures_delta.clear();
    output
}
