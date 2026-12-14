use super::*;
use crate::account;

#[derive(Default)]
pub(super) struct QrSignIn {
    texture: Option<egui::TextureHandle>,
    deadline: Option<Instant>,
}

impl QrSignIn {
    pub(super) fn apply_status(&mut self, code: &str, session_ms: Option<u32>, now: Instant) {
        match code {
            "qr_started" if self.deadline.is_none() => {
                if let Some(ms) = session_ms {
                    self.deadline = Some(now + Duration::from_millis(ms.into()));
                }
            }
            "qr_renewing" => self.texture = None,
            _ => {}
        }
    }

    fn time_left(&self, now: Instant) -> Option<String> {
        let remaining = self.deadline?.saturating_duration_since(now);
        let seconds = remaining.as_secs() + u64::from(remaining.subsec_nanos() != 0);
        Some(format!(
            "Sign-in time left {}:{:02}",
            seconds / 60,
            seconds % 60
        ))
    }
}

fn steam_qr_image(url: &str) -> Result<egui::ColorImage> {
    // Only encode the Steam sign-in URL. Do not open or log the challenge.
    anyhow::ensure!(
        url.len() <= 512
            && url.bytes().all(|byte| byte.is_ascii_graphic())
            && url
                .strip_prefix("https://s.team/q/")
                .is_some_and(|path| !path.is_empty()),
        "Invalid Steam QR challenge"
    );
    let code = qrcode::QrCode::new(url.as_bytes()).context("Invalid Steam QR challenge")?;
    let width = code.width();
    // Four white modules around each edge keep the QR readable against the dark UI.
    let padded = width + 8;
    let mut image = egui::ColorImage::filled([padded; 2], Color32::WHITE);
    for (y, row) in code.to_colors().chunks_exact(width).enumerate() {
        for (x, color) in row.iter().enumerate() {
            if *color == qrcode::types::Color::Dark {
                image[(x + 4, y + 4)] = Color32::BLACK;
            }
        }
    }
    Ok(image)
}

// One queue orders save/delete operations, including logout during an in-flight save.
pub(super) fn run_vault(rx: Receiver<VaultCommand>, tx: Sender<Job>) {
    for command in rx {
        let (epoch, result) = match command {
            VaultCommand::Load(epoch) => (
                epoch,
                VaultResult::Loaded(account::load().map_err(|e| e.to_string())),
            ),
            VaultCommand::Save(epoch, session) => (
                epoch,
                VaultResult::Saved(account::save(&session).map_err(|e| e.to_string())),
            ),
            VaultCommand::Forget(epoch) => (
                epoch,
                VaultResult::Forgotten(account::forget().map_err(|e| e.to_string())),
            ),
        };
        if tx.send(Job::Vault(epoch, result)).is_err() {
            break;
        }
    }
}

impl Launcher {
    pub(super) fn retry_packaged_helper(&mut self) -> bool {
        let bundled = helper::default_path();
        if self.login_pending.is_none()
            || bundled == PathBuf::from(&self.helper_path)
            || !bundled.is_file()
        {
            return false;
        }
        // No credential payload is sent until the replacement's hello is verified.
        self.helper = None;
        let Ok(helper) = Helper::start(&bundled) else {
            return false;
        };
        self.helper = Some(helper);
        self.helper_path = bundled.display().to_string();
        self.helper_ready = false;
        self.last_operation = Instant::now();
        self.settings.helper_path = None;
        if let Err(error) = self.store.save_settings(&self.settings) {
            self.error = Some(format!(
                "Could not clear the outdated helper setting: {error}"
            ));
        }
        let id = self.request_id("hello");
        self.active_request = id.clone();
        self.send(json!({"id":id,"command":"hello"}))
    }
    pub(super) fn queue_vault_write(&mut self, command: VaultCommand) {
        if self.vault_tx.send(command).is_ok() {
            self.vault_pending += 1;
        } else {
            self.error = Some(
                "The secure login storage worker stopped. Saved login was not updated.".into(),
            );
        }
    }
    pub(super) fn vault_result(&mut self, epoch: u64, result: VaultResult) {
        if !matches!(&result, VaultResult::Loaded(_)) {
            self.vault_pending = self.vault_pending.saturating_sub(1);
        }
        if epoch != self.account_epoch {
            if let VaultResult::Forgotten(Err(error)) = result {
                self.error = Some(format!("Could not remove the previous saved login: {error}. It may still be restored next time."));
            }
            return;
        }
        match result {
            VaultResult::Loaded(result) => {
                self.restoring = false;
                match result {
                    Ok(Some(session)) => self.begin_login(
                        session.username,
                        LoginSecret::Refresh(session.refresh_token),
                    ),
                    Ok(None) => {}
                    Err(error) => {
                        self.persistence_notice = format!("Saved login unavailable: {error}")
                    }
                }
            }
            VaultResult::Saved(Ok(())) => {
                self.persistence_notice = "Login saved securely for next time.".into()
            }
            VaultResult::Saved(Err(error)) => {
                self.persistence_notice =
                    format!("Signed in for this session, but login could not be saved: {error}");
                self.error = Some(self.persistence_notice.clone());
            }
            VaultResult::Forgotten(Ok(())) => {
                self.persistence_notice = "Saved login removed.".into()
            }
            VaultResult::Forgotten(Err(error)) => {
                self.persistence_notice = format!(
                "Could not remove the saved login: {error}. It may still be restored next time."
            );
                self.error = Some(self.persistence_notice.clone());
            }
        }
    }

    pub(super) fn begin_login(&mut self, username: String, secret: LoginSecret) {
        self.account_epoch += 1;
        self.restoring = false;
        self.error = None;
        self.artwork_session = None;
        self.signed_in = false;
        self.helper = None;
        self.helper_ready = false;
        self.qr_sign_in = None;
        self.avatar = None;
        self.avatar_hash.clear();
        self.steam_id.clear();
        self.persona_name.clear();
        self.username = username.clone();
        self.page = Page::Steam;
        match Helper::start(&PathBuf::from(&self.helper_path)) {
            Ok(helper) => {
                self.helper = Some(helper);
                if matches!(secret, LoginSecret::Qr) {
                    self.qr_sign_in = Some(QrSignIn::default());
                }
                self.login_pending = Some((username, secret));
                self.operation = "Signing in to Steam".into();
                self.last_operation = Instant::now();
                let id = self.request_id("hello");
                self.active_request = id.clone();
                if !self.send(json!({"id":id,"command":"hello"})) {
                    self.helper = None;
                    self.login_pending = None;
                    self.qr_sign_in = None;
                }
            }
            Err(e) => self.error = Some(format!("{e:#}")),
        }
    }

    fn begin_qr_login(&mut self) {
        self.show_password_sign_in = false;
        self.password.clear();
        self.guard.clear();
        self.cancel_keyboard_request();
        self.begin_login(String::new(), LoginSecret::Qr);
    }

    pub(super) fn set_steam_qr(&mut self, ctx: &egui::Context, url: &str) -> Result<()> {
        let image = steam_qr_image(url)?;
        let session = self.qr_sign_in.get_or_insert_with(QrSignIn::default);
        if let Some(texture) = &mut session.texture {
            texture.set(image, egui::TextureOptions::NEAREST);
        } else {
            session.texture =
                Some(ctx.load_texture("steam-sign-in-code", image, egui::TextureOptions::NEAREST));
        }
        self.message = "Waiting for Steam Mobile approval.".into();
        Ok(())
    }

    pub(super) fn complete_login(&mut self, event: helper::Event) {
        self.artwork_session = Some(std::sync::Arc::new(()));
        self.signed_in = true;
        self.artwork_dirty = true;
        self.offline_mode = false;
        self.restoring = false;
        self.operation.clear();
        self.challenge = None;
        self.qr_sign_in = None;
        self.show_password_sign_in = false;
        self.guard.clear();
        self.password.clear();
        self.username = event.username.clone();
        self.steam_id = event.steam_id.clone();
        self.accept_profile(&event);
        self.page = Page::Play;
        self.persistence_notice = "Saving login securely...".into();
        if self.account_io_enabled && !event.refresh_token.is_empty() && !event.username.is_empty()
        {
            self.queue_vault_write(VaultCommand::Save(
                self.account_epoch,
                account::SavedSession {
                    username: event.username,
                    refresh_token: event.refresh_token,
                },
            ));
        } else {
            self.persistence_notice = "Login is available for this session only.".into();
        }
        if std::mem::take(&mut self.redux.resume_install) {
            let slot_id = self.redux.slot.as_ref().map(|slot| slot.id.clone());
            self.open_entry(Entry::Port(Port::CmzRedux));
            if self.redux.slot.as_ref().map(|slot| &slot.id) == slot_id.as_ref() {
                if let Some(intent) = self.redux.retry.clone() {
                    self.redux_intent(intent);
                }
            }
        }
    }

    pub(super) fn accept_profile(&mut self, event: &helper::Event) {
        if !event.persona_name.is_empty() {
            self.persona_name = event.persona_name.chars().take(128).collect();
        }
        if event.avatar_hash.is_empty() || event.avatar_hash == self.avatar_hash {
            return;
        }
        self.avatar_hash = event.avatar_hash.clone();
        self.avatar = None;
        if !self.account_io_enabled {
            return;
        }
        let hash = self.avatar_hash.clone();
        let epoch = self.account_epoch;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = account::fetch_avatar(&hash).map_err(|e| e.to_string());
            let _ = tx.send(Job::Avatar(epoch, hash, result));
        });
    }

    pub(super) fn proceed_offline(&mut self) {
        self.account_epoch += 1; // Ignore a late saved-login lookup or avatar response.
        self.restoring = false;
        self.artwork_session = None;
        self.signed_in = false;
        self.offline_mode = true;
        self.helper = None;
        self.helper_ready = false;
        self.login_pending = None;
        self.qr_sign_in = None;
        self.show_password_sign_in = false;
        self.active_request.clear();
        self.operation.clear();
        self.challenge = None;
        self.pending_download = None;
        self.redux.clear_depot();
        self.redux.resume_install = false;
        self.password.clear();
        self.guard.clear();
        self.avatar = None;
        self.avatar_hash.clear();
        self.steam_id.clear();
        self.persona_name.clear();
        self.page = Page::Play;
        self.error = None;
    }

    pub(super) fn sign_out(&mut self) {
        self.proceed_offline();
        self.offline_mode = false;
        self.username.clear();
        self.persistence_notice = "Removing saved login...".into();
        if self.account_io_enabled {
            self.queue_vault_write(VaultCommand::Forget(self.account_epoch));
        }
    }

    pub(super) fn can_install_selected(&self) -> bool {
        self.available()
            && self
                .catalog
                .get(self.selected_version)
                .is_some_and(|version| self.signed_in || self.cached.contains(&version.manifest_id))
    }

    pub(super) fn account_form(&mut self, ui: &mut egui::Ui) {
        ui.heading(if self.signed_in {
            "Steam account"
        } else {
            "Sign in to Steam"
        });
        ui.add_space(10.);
        if self.signed_in {
            ui.horizontal(|ui| {
                self.profile_picture(ui, 64.);
                ui.vertical(|ui| {
                    ui.strong(if self.persona_name.is_empty() {
                        &self.username
                    } else {
                        &self.persona_name
                    });
                    ui.label(&self.steam_id);
                });
            });
            if ui
                .add_enabled(
                    self.available(),
                    egui::Button::new("Sign out and forget login"),
                )
                .clicked()
            {
                self.sign_out();
            }
        } else {
            ui.label("Sign in to download Steam versions, or proceed offline to use local games.");
            if self.restoring {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Restoring saved login...");
                });
            }
            if self.show_password_sign_in {
                ui.add_enabled_ui(self.available(), |ui| {
                    self.text_field(ui, Field::Username, false);
                    self.text_field(ui, Field::Password, true);
                    if ui.add(sign_in_button("Sign in")).clicked() {
                        self.login();
                    }
                    if ui.button("Use QR code instead").clicked() {
                        self.begin_qr_login();
                    }
                });
            } else {
                self.qr_form(ui);
            }
            if let Some(challenge) = &self.challenge {
                let id = challenge.id.clone();
                let approval = challenge.method == "approval";
                ui.separator();
                ui.strong("Steam Guard");
                ui.label(&challenge.message);
                if !approval {
                    self.text_field(ui, Field::Guard, false);
                    if ui.button("Submit code").clicked() {
                        let request_id = self.request_id("guard");
                        let value = std::mem::take(&mut self.guard);
                        self.send(json!({"id":request_id,"command":"auth_response","challenge_id":id,"value":value}));
                        self.challenge = None;
                    }
                }
            }
            if self.show_password_sign_in
                && self.settings.on_screen_keyboard != OnScreenKeyboard::None
                && ui.small_button("On-screen keyboard").clicked()
            {
                self.request_keyboard(false);
            }
            ui.add_space(8.);
            if ui.button("Proceed offline").clicked() {
                self.proceed_offline();
            }
            ui.small("Offline mode supports local games and cached versions. Steam downloads require sign-in.");
            if self.show_password_sign_in {
                ui.small("Your password is never saved.");
            }
        }
        if !self.persistence_notice.is_empty() {
            ui.add_space(8.);
            ui.label(&self.persistence_notice);
        }
    }

    fn qr_form(&mut self, ui: &mut egui::Ui) {
        if let Some(session) = &self.qr_sign_in {
            if let Some(texture) = &session.texture {
                ui.vertical_centered(|ui| {
                    ui.label("Scan with the Steam Mobile app, then approve the sign-in.");
                    let scale = ui.ctx().pixels_per_point();
                    let modules = texture.resolution()[0] as f32;
                    let module_pixels = (ui.available_width().min(224.) * scale / modules)
                        .floor()
                        .max(1.);
                    let side = modules * module_pixels / scale;
                    ui.image((texture.id(), egui::Vec2::splat(side)));
                });
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Requesting a Steam sign-in code...");
                });
            }
            if let Some(time_left) = session.time_left(Instant::now()) {
                ui.vertical_centered(|ui| ui.label(time_left));
            }
        } else if ui
            .add_enabled(self.available(), sign_in_button("Sign in with QR code"))
            .clicked()
        {
            self.begin_qr_login();
        }
        if self.qr_sign_in.is_some() && ui.button("Cancel QR sign-in").clicked() {
            self.cancel();
        }
        if ui
            .add_enabled(
                self.available() || self.qr_sign_in.is_some(),
                egui::Button::new("Sign in with password"),
            )
            .clicked()
        {
            if self.qr_sign_in.is_some() {
                self.cancel();
            }
            self.error = None;
            self.show_password_sign_in = true;
        }
    }

    pub(super) fn profile_picture(&self, ui: &mut egui::Ui, size: f32) {
        if let Some(avatar) = &self.avatar {
            ui.add(egui::Image::new(avatar).fit_to_exact_size(egui::vec2(size, size)));
        } else {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
            ui.painter().rect_filled(rect, 0., Color32::from_gray(60));
        }
    }

    pub(super) fn sign_in_screen(&mut self, root: &mut egui::Ui) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_gray(21))
                    .inner_margin(20.),
            )
            .show(root, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add_space((ui.available_height() - 410.).max(0.) / 2.);
                    ui.horizontal(|ui| {
                        ui.add_space((ui.available_width() - 420.).max(0.) / 2.);
                        egui::Frame::new()
                            .fill(Color32::from_gray(27))
                            .inner_margin(20.)
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(380.);
                                    self.account_form(ui);
                                });
                            });
                    });
                });
            });
    }
}

fn sign_in_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).color(Color32::WHITE))
        .fill(Color32::from_rgb(183, 28, 28))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_regeneration_keeps_the_original_session_deadline() {
        let start = Instant::now();
        let mut session = QrSignIn::default();
        session.apply_status("qr_started", Some(300_000), start);
        let renewed = start + Duration::from_secs(63);
        session.apply_status("qr_renewing", None, renewed);
        assert_eq!(
            session.time_left(renewed).as_deref(),
            Some("Sign-in time left 3:57")
        );
        let expiry = start + Duration::from_secs(300);
        let just_before = expiry - Duration::from_millis(1);
        assert_eq!(
            session.time_left(just_before).as_deref(),
            Some("Sign-in time left 0:01")
        );
        assert_eq!(
            session.time_left(expiry).as_deref(),
            Some("Sign-in time left 0:00")
        );
    }
}
