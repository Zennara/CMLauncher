use super::*;
use crate::redux_package::{PatchNote, ReleaseChoice, ReleaseTarget};
use serde::Deserialize;
use std::sync::OnceLock;

pub(super) struct ReduxHistory(Vec<(ReleaseChoice, notes::Notes)>);

impl ReduxHistory {
    pub(super) fn new(entries: Vec<PatchNote>) -> Self {
        Self(
            entries
                .into_iter()
                .map(|entry| (entry.release, notes::Notes::parse(&entry.body)))
                .collect(),
        )
    }

    fn visible(&self, target: &ReleaseTarget) -> impl Iterator<Item = (&str, &notes::Notes)> {
        let channel = match target {
            ReleaseTarget::Pinned(tag) => {
                let preview = self
                    .0
                    .iter()
                    .find(|(r, _)| r.tag == *tag)
                    .map_or_else(|| tag.contains('-'), |(r, _)| r.prerelease);
                if preview {
                    ReleaseTarget::Preview
                } else {
                    ReleaseTarget::Stable
                }
            }
            channel => channel.clone(),
        };
        self.0
            .iter()
            .filter(move |(release, _)| channel.accepts(&release.tag, release.prerelease))
            .map(|(release, body)| (release.tag.as_str(), body))
    }
}

#[derive(Deserialize)]
struct ReleaseNotes {
    releases: Vec<Release>,
}

#[derive(Deserialize)]
struct Release {
    version: String,
    changes: Vec<String>,
}

#[derive(Deserialize)]
struct BuildNotes {
    builds: Vec<BuildNote>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum Assessment {
    SourceReviewed,
    Baseline,
}

#[derive(Deserialize)]
struct BuildNote {
    manifest_id: String,
    previous_manifest_id: Option<String>,
    previous_version: Option<String>,
    version: String,
    changes: Vec<String>,
    evidence: Vec<String>,
    assessment: Assessment,
    #[serde(default)]
    limitations: Vec<String>,
}

fn parse_build_notes(bytes: &[u8]) -> Result<BuildNotes, &'static str> {
    let notes: BuildNotes =
        serde_json::from_slice(bytes).map_err(|_| "The bundled build notes could not be read.")?;
    let catalog =
        bundled_catalog(Game::Cmz).map_err(|_| "The bundled build catalog could not be read.")?;
    let mut chronological = ordered_builds(&catalog);
    chronological.reverse();
    let mut manifests = std::collections::HashSet::new();
    for note in &notes.builds {
        let index = chronological
            .iter()
            .position(|build| build.manifest_id == note.manifest_id)
            .ok_or("The bundled build notes name an unknown build.")?;
        let build = chronological[index];
        if note.version != build.version || !manifests.insert(&note.manifest_id) {
            return Err("The bundled build notes have inconsistent or duplicate build identities.");
        }
        let previous = chronological[..index]
            .iter()
            .rev()
            .find(|candidate| build.branch == "beta" || candidate.branch != "beta");
        match note.assessment {
            Assessment::Baseline => {
                if previous.is_some()
                    || note.previous_manifest_id.is_some()
                    || note.previous_version.is_some()
                {
                    return Err("A comparison baseline cannot have an eligible predecessor.");
                }
            }
            Assessment::SourceReviewed => {
                let previous =
                    previous.ok_or("This build has no eligible comparison predecessor.")?;
                if note.previous_manifest_id.as_deref() != Some(previous.manifest_id.as_str())
                    || note.previous_version.as_deref() != Some(previous.version.as_str())
                    || note.changes.is_empty()
                    || note.changes.iter().any(|change| change.trim().is_empty())
                    || note.evidence.is_empty()
                    || note
                        .evidence
                        .iter()
                        .any(|evidence| evidence.trim().is_empty())
                {
                    return Err("The bundled build notes have an invalid predecessor or incomplete evidence.");
                }
            }
        }
    }
    Ok(notes)
}

fn build_notes() -> Result<&'static BuildNotes, &'static str> {
    static NOTES: OnceLock<Result<BuildNotes, &'static str>> = OnceLock::new();
    NOTES
        .get_or_init(|| parse_build_notes(include_bytes!("../../../../data/build-notes.json")))
        .as_ref()
        .map_err(|error| *error)
}

fn note_for_build<'a>(notes: &'a BuildNotes, game: Game, manifest: &str) -> Option<&'a BuildNote> {
    if game != Game::Cmz {
        return None;
    }
    notes
        .builds
        .iter()
        .find(|note| note.manifest_id == manifest)
}

fn change_list(ui: &mut egui::Ui, changes: &[String]) {
    for change in changes {
        ui.horizontal_top(|ui| {
            ui.label("\u{2022}");
            ui.add(egui::Label::new(change).wrap());
        });
    }
}

fn original_notes() -> Result<&'static ReleaseNotes, &'static str> {
    static NOTES: OnceLock<Result<ReleaseNotes, &'static str>> = OnceLock::new();
    NOTES
        .get_or_init(|| {
            serde_json::from_slice(include_bytes!("../../../../data/release-notes.json"))
                .map_err(|_| "The bundled release notes could not be read.")
        })
        .as_ref()
        .map_err(|error| *error)
}

// Original notes have release labels rather than Steam build dates. Sort them
// numerically in their own section, without assigning them to specific builds.
fn release_key(version: &str) -> [u32; 3] {
    let mut key = [0; 3];
    for (slot, component) in key.iter_mut().zip(version.split('.')) {
        *slot = component
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .unwrap_or(0);
    }
    key
}

fn ordered_builds(catalog: &[CatalogEntry]) -> Vec<&CatalogEntry> {
    let mut builds: Vec<_> = catalog.iter().collect();
    // Catalog timestamps are normalized ISO-8601 UTC strings. Sorting the
    // actual build timestamps preserves branch/beta chronology and identities.
    builds.sort_by(|a, b| {
        b.timestamp
            .cmp(&a.timestamp)
            .then_with(|| b.manifest_id.cmp(&a.manifest_id))
    });
    builds
}

impl Launcher {
    pub(super) fn redux_patch_notes(&mut self, ui: &mut egui::Ui, scroll: f32) -> bool {
        ui.horizontal(|ui| {
            ui.heading("CMZ Redux Patch Notes");
            let can_refresh = self.account_io_enabled
                && self.smoke_output.is_none()
                && self.available()
                && !self.redux.loading_catalog;
            let refresh = prompts::button(
                ui,
                self.play_shortcut.icon,
                prompts::Glyph::North,
                "Refresh",
                can_refresh,
                false,
            );
            if refresh.clicked() || (refresh.enabled() && self.take_refresh(ui.ctx())) {
                self.redux_catalog();
            }
        });
        if let (crate::redux_install::Action::Launch, Some(version)) =
            (self.redux.status.action, &self.redux.status.version)
        {
            ui.label(format!("Installed version: {version}"));
        }
        if !self.redux.history_current {
            if self.redux.loading_catalog {
                ui.label("Loading CMZ Redux patch notes from GitHub...");
            } else if let Some(Err(error)) = &self.redux.catalog {
                ui.label(format!("Could not load CMZ Redux patch notes: {error}"));
            } else if self.redux.history.is_none() {
                ui.label("Select Refresh to load CMZ Redux patch notes from GitHub.");
            }
        }
        let Some(history) = &self.redux.history else {
            return false;
        };
        let slot = self.redux.slot.as_ref();
        let target = slot.map_or(&ReleaseTarget::Preview, |s| &s.target);
        notes::history(
            ui,
            ("redux-history", slot.map(|s| &s.id)),
            history.visible(target),
            scroll,
        )
    }

    pub(super) fn patch_notes(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(format!("{} Patch Notes", self.game.title()));
            let enabled =
                self.available() && self.smoke_output.is_none() && self.account_io_enabled;
            let refresh = prompts::button(
                ui,
                self.play_shortcut.icon,
                prompts::Glyph::North,
                "Refresh",
                enabled,
                false,
            );
            if refresh.clicked() || (refresh.enabled() && self.take_refresh(ui.ctx())) {
                self.refresh_version_catalog();
            }
        });
        ui.add_space(8.);
        ui.label("Newest versions first, including beta builds.");
        ui.label("Original release notes retain their original version names. Reconstructed notes identify the build used for comparison.");
        ui.add_space(12.);
        let notes = match original_notes() {
            Ok(notes) => notes,
            Err(error) => {
                ui.colored_label(Color32::from_rgb(255, 158, 137), error);
                return;
            }
        };
        let releases = if self.game == Game::Cmz {
            notes.releases.as_slice()
        } else {
            &[]
        };
        let reconstructed = match build_notes() {
            Ok(notes) => Some(notes),
            Err(error) => {
                ui.colored_label(Color32::from_rgb(255, 158, 137), error);
                None
            }
        };
        egui::CollapsingHeader::new(format!("Build history ({} builds)", self.catalog.len()))
            .id_salt(("patch-build-history", self.game.folder()))
            .default_open(true)
            .show(ui, |ui| {
                for (index, build) in ordered_builds(&self.catalog).into_iter().enumerate() {
                    let branch = if build.branch == "public" {
                        String::new()
                    } else {
                        format!(" ({})", build.branch)
                    };
                    egui::CollapsingHeader::new(format!("{}{branch}", build.version))
                        .id_salt(("patch-build", self.game.folder(), &build.manifest_id))
                        .default_open(index == 0)
                        .show(ui, |ui| {
                            if let Some(timestamp) = &build.timestamp {
                                ui.small(timestamp.split('T').next().unwrap_or(timestamp));
                            }
                            let note = reconstructed.and_then(|notes| {
                                note_for_build(notes, self.game, &build.manifest_id)
                            });
                            if let Some(note) = note {
                                match note.assessment {
                                    Assessment::SourceReviewed => {
                                        if let Some(previous) = &note.previous_version {
                                            let baseline = if build.branch == "beta" {
                                                "previous build"
                                            } else {
                                                "previous stable release"
                                            };
                                            ui.small(format!("Source changes since {baseline} {previous}."));
                                        }
                                    }
                                    Assessment::Baseline => {
                                        ui.label(if build.branch == "beta" {
                                            "First available build. No earlier build to compare."
                                        } else {
                                            "First available stable release. No earlier stable release to compare."
                                        });
                                    }
                                }
                                change_list(ui, &note.changes);
                                for limitation in &note.limitations {
                                    ui.small(limitation);
                                }
                            } else {
                                ui.label("Patch notes for this build are not available yet.");
                            }
                        });
                }
            });
        ui.add_space(12.);
        ui.heading("Original release notes");
        if releases.is_empty() {
            ui.label("Original release notes for this game are not available yet.");
        }
        let mut originals: Vec<_> = releases.iter().collect();
        originals.sort_by_key(|release| std::cmp::Reverse(release_key(&release.version)));
        for release in originals {
            egui::CollapsingHeader::new(format!("{} - Original release notes", release.version))
                .id_salt(("patch-original", &release.version))
                .default_open(true)
                .show(ui, |ui| {
                    ui.small("From the game's Release Notes screen.");
                    change_list(ui, &release.changes);
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redux_notes_follow_the_selected_channel_and_pin() {
        let history = ReduxHistory::new(
            [("v1.2.0-alpha", true), ("v1.1.0", true), ("v1.0.0", false)]
                .into_iter()
                .map(|(tag, preview)| PatchNote {
                    release: ReleaseChoice {
                        tag: tag.into(),
                        prerelease: preview,
                    },
                    body: "Notes".into(),
                })
                .collect(),
        );
        let tags = |target| {
            history
                .visible(&target)
                .map(|(tag, _)| tag)
                .collect::<Vec<_>>()
        };
        let stable = tags(ReleaseTarget::Stable);
        let preview = tags(ReleaseTarget::Preview);
        assert_eq!(stable, ["v1.0.0"]);
        assert_eq!(preview, ["v1.2.0-alpha", "v1.1.0", "v1.0.0"]);
        assert_eq!(tags(ReleaseTarget::Pinned("v1.0.0".into())), stable);
        assert_eq!(tags(ReleaseTarget::Pinned("v1.1.0".into())), preview);
        assert_eq!(tags(ReleaseTarget::Pinned("v0.9.0-beta".into())), preview);
    }

    #[test]
    fn redux_tab_opens_from_play_and_preserves_notes_after_a_failed_refresh() {
        let mut app = super::super::tests::app();
        app.proceed_offline();
        app.open_entry(Entry::Port(Port::CmzRedux));
        let ctx = egui::Context::default();
        let draw = |app: &mut Launcher, events| {
            crate::app::test_frame(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800., 600.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.shell(ui),
            )
        };
        let frame = draw(&mut app, vec![]);
        let pos = frame
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Patch Notes" => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                _ => None,
            })
            .expect("Redux Play has a Patch Notes tab");
        for pressed in [true, false] {
            draw(
                &mut app,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        pressed,
                        button: egui::PointerButton::Primary,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        assert!(app.page == Page::ReduxPatchNotes);
        let history = ReduxHistory::new(vec![PatchNote {
            release: ReleaseChoice {
                tag: "v1.0.0".into(),
                prerelease: false,
            },
            body: "**Fixed**".into(),
        }]);
        app.tx.send(Job::ReduxPatchNotes(history)).unwrap();
        app.tx
            .send(Job::ReduxCatalog(Err("manifest unavailable".into())))
            .unwrap();
        app.poll_jobs(&ctx);
        let labels = |app: &mut Launcher| {
            draw(app, vec![])
                .shapes
                .into_iter()
                .filter_map(|s| match s.shape {
                    egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let loaded = labels(&mut app);
        assert!(loaded.iter().any(|s| s == "Fixed"));
        assert!(!loaded.iter().any(|s| s.contains("manifest unavailable")));
        app.redux.history_current = false;
        app.tx
            .send(Job::ReduxCatalog(Err("offline".into())))
            .unwrap();
        app.poll_jobs(&ctx);
        let cached = labels(&mut app);
        assert!(cached.iter().any(|s| s == "Fixed"));
        assert!(cached.iter().any(|s| s.contains("offline")));
    }

    #[test]
    fn stable_release_skips_betas_but_beta_uses_adjacent_build() {
        let catalog = bundled_catalog(Game::Cmz).unwrap();
        let accepts = |version: &str, previous_version: &str| {
            let find = |name: &str| catalog.iter().find(|entry| entry.version == name).unwrap();
            let doc = json!({"builds": [{
                "version": version, "manifest_id": find(version).manifest_id,
                "previous_version": previous_version, "previous_manifest_id": find(previous_version).manifest_id,
                "changes": ["Reviewed change"], "evidence": ["Source diff"], "assessment": "source-reviewed"
            }]});
            parse_build_notes(&serde_json::to_vec(&doc).unwrap()).is_ok()
        };
        assert!(accepts("1.9.9.8b1", "1.9.9.7"));
        assert!(!accepts("1.9.9.8b1", "1.9.9.8b3-beta"));
        assert!(accepts("1.9.9.8b3-beta", "1.9.9.8b2-beta"));
        assert!(!accepts("1.9.9.8b3-beta", "1.9.9.7"));
    }

    #[test]
    fn build_notes_use_manifest_identity_and_require_review_evidence() {
        let catalog = bundled_catalog(Game::Cmz).unwrap();
        let ordered = ordered_builds(&catalog);
        let (latest, previous, oldest) = (ordered[0], ordered[1], ordered.last().unwrap());
        let document = json!({"builds": [
            {"manifest_id": latest.manifest_id, "previous_manifest_id": previous.manifest_id,
             "previous_version": previous.version, "version": latest.version,
             "changes": ["Verified change"], "evidence": ["type/method"],
             "assessment": "source-reviewed", "limitations": []},
            {"manifest_id": oldest.manifest_id, "previous_manifest_id": null,
             "previous_version": null, "version": oldest.version,
             "changes": [], "evidence": [], "assessment": "baseline"}
        ]});
        let parse = |document: &serde_json::Value| {
            parse_build_notes(&serde_json::to_vec(document).unwrap())
        };
        let notes = parse(&document).unwrap();
        assert!(note_for_build(&notes, Game::Cmz, "999").is_none());
        assert!(note_for_build(&notes, Game::Cmw, &latest.manifest_id).is_none());
        let reviewed = note_for_build(&notes, Game::Cmz, &latest.manifest_id).unwrap();
        assert!(reviewed.assessment == Assessment::SourceReviewed);
        assert_eq!(
            reviewed.previous_version.as_deref(),
            Some(previous.version.as_str())
        );
        assert!(
            note_for_build(&notes, Game::Cmz, &oldest.manifest_id)
                .unwrap()
                .assessment
                == Assessment::Baseline
        );
        let mut no_evidence = document.clone();
        no_evidence["builds"][0]["evidence"] = json!([]);
        assert!(parse(&no_evidence).is_err());
        let mut duplicate = document.clone();
        duplicate["builds"][1] = duplicate["builds"][0].clone();
        assert!(parse(&duplicate).is_err());
        let mut wrong_predecessor = document.clone();
        wrong_predecessor["builds"][0]["previous_manifest_id"] = json!(oldest.manifest_id);
        wrong_predecessor["builds"][0]["previous_version"] = json!(oldest.version);
        assert!(parse(&wrong_predecessor).is_err());
        let mut wrong_label = document.clone();
        wrong_label["builds"][0]["version"] = json!(previous.version);
        assert!(parse(&wrong_label).is_err());
        let mut recent_baseline = document.clone();
        recent_baseline["builds"][0]["assessment"] = json!("baseline");
        recent_baseline["builds"][0]["previous_manifest_id"] = serde_json::Value::Null;
        recent_baseline["builds"][0]["previous_version"] = serde_json::Value::Null;
        assert!(parse(&recent_baseline).is_err());
        let mut baseline_with_predecessor = document.clone();
        baseline_with_predecessor["builds"][1]["previous_manifest_id"] = json!(latest.manifest_id);
        assert!(parse(&baseline_with_predecessor).is_err());
        assert!(parse(&json!({"builds": []})).is_ok());
    }

    #[test]
    fn imported_notes_preserve_original_content_and_older_releases() {
        let notes = original_notes().unwrap();
        assert_eq!(notes.releases.len(), 29);
        assert_eq!(notes.releases.first().unwrap().version, "1.9.6");
        assert_eq!(notes.releases.last().unwrap().version, "1.0.1");
        assert!(notes.releases[0]
            .changes
            .iter()
            .any(|s| s == "Increased block stack size to 999."));
        assert!(notes.releases.iter().all(|r| !r.changes.is_empty()));
    }

    #[test]
    fn newest_builds_include_betas_without_inheriting_original_notes() {
        let mut catalog = bundled_catalog(Game::Cmz).unwrap();
        catalog.reverse();
        let notes = original_notes().unwrap();
        let builds = ordered_builds(&catalog);
        let reconstructed = build_notes().unwrap();
        assert_eq!(reconstructed.builds.len(), builds.len());
        assert!(builds.iter().all(|build| {
            note_for_build(reconstructed, Game::Cmz, &build.manifest_id).is_some()
        }));
        assert_eq!(builds.len(), catalog.len());
        assert_eq!(builds[0].version, "1.9.9.8b8");
        assert!(builds
            .windows(2)
            .all(|pair| pair[0].timestamp >= pair[1].timestamp));
        assert!(builds.iter().any(|build| build.version == "1.9.5.0-beta"));
        assert!(notes
            .releases
            .iter()
            .all(|release| !release.version.contains("beta")));
    }
}
