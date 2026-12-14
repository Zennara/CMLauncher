use super::*;

impl Launcher {
    pub(super) fn progress_store(&self) -> LauncherStore {
        let tx = self.tx.clone();
        self.store.clone().with_progress(move |progress| {
            let _ = tx.send(Job::Progress(progress));
        })
    }

    pub(super) fn push_progress_log(&mut self, line: String) {
        if !line.is_empty() && self.progress_log.back() != Some(&line) {
            if self.progress_log.len() >= 200 {
                self.progress_log.pop_front();
            }
            self.progress_log.push_back(line);
        }
    }

    pub(super) fn operation_progress_open(&self) -> bool {
        // Steam Guard must remain accessible. A running game is not a pending
        // file operation and must not leave a progress dialog on screen.
        !self.game_running
            && self.challenge.is_none()
            && self.qr_sign_in.is_none()
            && self.redux.progress.is_none()
            && (self.busy || !self.operation.is_empty() || self.restoring)
    }

    pub(super) fn operation_progress(&mut self, ctx: &egui::Context) {
        if !self.operation_progress_open() {
            return;
        }
        let (completed, total, unit) = if self.busy {
            self.file_progress
                .as_ref()
                .map(|p| (p.completed, p.total, "items"))
                .unwrap_or((0, 0, "items"))
        } else if self.pending_download.is_some() {
            (self.progress.0, self.progress.1, "bytes")
        } else {
            (0, 0, "")
        };
        let status = self
            .file_progress
            .as_ref()
            .filter(|_| self.busy)
            .map(|p| p.phase.to_owned())
            .unwrap_or_else(|| {
                if self.busy {
                    self.message.clone()
                } else if self.restoring {
                    "Restoring Steam session...".into()
                } else {
                    self.operation.clone()
                }
            });
        egui::Window::new("Operation progress")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .default_width(600.)
            .show(ctx, |ui| {
                ui.label(if status.is_empty() {
                    "Preparing..."
                } else {
                    &status
                });
                let fraction = if total > 0 {
                    completed as f64 / total as f64
                } else {
                    0.
                };
                let mut bar = egui::ProgressBar::new(fraction.clamp(0., 1.) as f32)
                    .desired_width(ui.available_width())
                    .desired_height(16.)
                    .fill(Color32::from_rgb(183, 28, 28));
                if total > 0 {
                    bar = bar.text(format!(
                        "{:.0}% ({completed} / {total} {unit})",
                        fraction * 100.
                    ));
                } else {
                    bar = bar.animate(true).text("Working...");
                }
                ui.add(bar);
                ui.add_space(10.);
                egui::Frame::new()
                    .fill(Color32::from_gray(20))
                    .stroke(egui::Stroke::new(1.0_f32, Color32::from_gray(60)))
                    .inner_margin(8.)
                    .show(ui, |ui| {
                        egui::ScrollArea::both()
                            .id_salt("operation-log")
                            .max_height(260.)
                            .min_scrolled_height(160.)
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                ui.set_min_width(540.);
                                if self.busy || self.pending_download.is_some() {
                                    for line in &self.progress_log {
                                        ui.monospace(line);
                                    }
                                } else {
                                    ui.monospace(&status);
                                }
                            });
                    });
                if !self.operation.is_empty() && ui.button("Cancel").clicked() {
                    self.cancel();
                }
            });
    }
}
