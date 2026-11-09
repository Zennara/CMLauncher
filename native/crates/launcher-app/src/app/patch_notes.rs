use super::*;
use serde::Deserialize;
use std::sync::OnceLock;

#[derive(Deserialize)]
struct ReleaseNotes {
    releases: Vec<Release>,
}

#[derive(Deserialize)]
struct Release {
    version: String,
    changes: Vec<String>,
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
    builds.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    builds
}

impl Launcher {
    pub(super) fn patch_notes(&self, ui: &mut egui::Ui) {
        ui.heading(format!("{} Patch Notes", self.game.title()));
        ui.add_space(8.);
        ui.label("Newest versions first, including beta builds.");
        ui.label("Original release notes are preserved under their original version names. Changes for builds without notes have not yet been verified.");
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
        egui::CollapsingHeader::new(format!("Build history ({} builds)", self.catalog.len()))
            .id_salt(("patch-build-history", self.game.folder()))
            .show(ui, |ui| {
                for build in ordered_builds(&self.catalog) {
                    let branch = if build.branch == "public" {
                        String::new()
                    } else {
                        format!(" ({})", build.branch)
                    };
                    egui::CollapsingHeader::new(format!("{}{branch}", build.version))
                        .id_salt(("patch-build", self.game.folder(), &build.manifest_id))
                        .show(ui, |ui| {
                            if let Some(timestamp) = &build.timestamp {
                                ui.small(timestamp.split('T').next().unwrap_or(timestamp));
                            }
                            ui.label("Patch notes for this build are not available yet.");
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
                    for change in &release.changes {
                        ui.horizontal_top(|ui| {
                            ui.label("\u{2022}");
                            ui.add(egui::Label::new(change).wrap());
                        });
                    }
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
