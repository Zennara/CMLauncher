use super::{read_record, Action, Installer, Receipt};
use crate::redux_package::ReleaseTarget;
use anyhow::{ensure, Context, Result};
use launcher_core::{atomic_json, create_safe_dir, ensure_no_links, LauncherStore};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Slot {
    pub id: String,
    pub name: String,
    pub target: ReleaseTarget,
    #[serde(default = "default_icon")]
    pub icon: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_played: Option<String>,
    #[serde(skip)]
    pub has_folder: bool,
    #[serde(skip)]
    pub action: Action,
    #[serde(skip)]
    pub version: Option<String>,
}

fn default_icon() -> String {
    "Grass.png".to_owned()
}

#[derive(Serialize, Deserialize)]
struct Library {
    selected: String,
    slots: Vec<Slot>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            selected: "default".into(),
            slots: vec![Slot {
                id: "default".into(),
                name: "CMZ Redux".into(),
                target: ReleaseTarget::Preview,
                icon: default_icon(),
                last_played: None,
                has_folder: false,
                action: Action::Download,
                version: None,
            }],
        }
    }
}

pub(super) fn valid_id(id: &str) -> bool {
    id == "default" || super::slot_name(id, "slot-")
}

pub(crate) fn validate_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.chars().count() <= 60
            && !name
                .chars()
                .any(|ch| ch.is_control() || r#"<>:"/\|?*"#.contains(ch))
            && !name.ends_with(['.', ' ']),
        "Choose an installation name of 1 to 60 characters without file path characters."
    );
    Ok(())
}

impl Library {
    fn load(root: &Path) -> Result<Self> {
        let path = root.join("slots.json");
        ensure_no_links(&path)?;
        let file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.into()),
        };
        ensure!(
            file.metadata()?.len() <= 4 * 1024 * 1024,
            "Oversized Redux installation library"
        );
        let library: Self =
            serde_json::from_reader(file).context("Read the Redux installation library")?;
        let mut ids = HashSet::new();
        for slot in &library.slots {
            ensure!(
                valid_id(&slot.id) && ids.insert(&slot.id),
                "Invalid or duplicate Redux installation ID"
            );
            validate_name(&slot.name)?;
        }
        ensure!(
            library.slots.iter().any(|s| s.id == library.selected),
            "Selected Redux installation is missing"
        );
        Ok(library)
    }

    fn save(&self, root: &Path) -> Result<()> {
        atomic_json(&root.join("slots.json"), self)
    }
}

impl Installer {
    fn root_for(store: &LauncherStore) -> Result<PathBuf> {
        Ok(std::path::absolute(store.root())?.join("cmz-redux"))
    }

    pub fn new(store: &LauncherStore) -> Result<Self> {
        let root = Self::root_for(store)?;
        let library = Library::load(&root)?;
        let selected = library.selected;
        Self::from_slots(store, root, library.slots, &selected)
    }

    pub fn for_slot(store: &LauncherStore, id: &str) -> Result<Self> {
        let root = Self::root_for(store)?;
        let library = Library::load(&root)?;
        Self::from_slots(store, root, library.slots, id)
    }

    fn from_slots(
        store: &LauncherStore,
        root: PathBuf,
        slots: Vec<Slot>,
        id: &str,
    ) -> Result<Self> {
        let slot = slots
            .into_iter()
            .find(|s| s.id == id)
            .context("Redux installation does not exist")?;
        let mut installer = Self {
            root,
            slot,
            store: store.clone(),
        };
        installer.recover_if_needed()?;
        Self::read_committed_target(&installer.root, &mut installer.slot)?;
        Ok(installer)
    }

    fn read_committed_target(root: &Path, slot: &mut Slot) -> Result<()> {
        // Keep the tracking policy and the prepared game in the same atomic receipt.
        let path = root
            .join("installations")
            .join(&slot.id)
            .join("installation.json");
        if let Some(receipt) = read_record::<Receipt>(&path)? {
            slot.version = Some(receipt.release);
            if let Some(target) = receipt.target {
                slot.target = target;
            }
        } else {
            slot.version = read_record::<String>(&path.with_file_name("download.json"))?;
            if slot.version.is_none() && slot.id == "default" {
                slot.version = crate::redux_package::installed(&root.join("package"))
                    .ok()
                    .flatten()
                    .map(|package| package.metadata.release_tag);
            }
        }
        Ok(())
    }

    pub fn slot(&self) -> &Slot {
        &self.slot
    }

    pub(super) fn slot_installers(&self) -> Result<impl Iterator<Item = Self> + '_> {
        Ok(Library::load(&self.root)?
            .slots
            .into_iter()
            .map(|slot| Self {
                slot,
                store: self.store.clone(),
                root: self.root.clone(),
            }))
    }

    pub fn slots(&self) -> Result<Vec<Slot>> {
        self.slot_installers()?
            .map(|view| {
                let status = view.status()?;
                let has_folder = view.installation_folder().is_ok();
                let mut slot = view.slot;
                Self::read_committed_target(&self.root, &mut slot)?;
                slot.action = status.action;
                slot.has_folder = has_folder;
                Ok(slot)
            })
            .collect()
    }

    pub fn select(&self, id: &str) -> Result<()> {
        let _guard = self.lock()?;
        let mut library = Library::load(&self.root)?;
        ensure!(
            library.slots.iter().any(|s| s.id == id),
            "Redux installation does not exist"
        );
        library.selected = id.to_owned();
        library.save(&self.root)
    }

    pub fn installation_folder(&self) -> Result<PathBuf> {
        let folder = self.installation();
        ensure_no_links(&folder)?;
        ensure!(
            folder.is_dir(),
            "The Redux installation folder does not exist yet."
        );
        Ok(folder)
    }

    // The caller holds the installation lock through spawning the game and updating this slot.
    pub(super) fn record_last_played(&self, time: SystemTime) -> Result<()> {
        time.duration_since(UNIX_EPOCH)?;
        let mut timestamp = String::new();
        write!(
            &mut timestamp,
            "{}",
            humantime::format_rfc3339_seconds(time)
        )?;
        let mut library = Library::load(&self.root)?;
        let slot = library
            .slots
            .iter_mut()
            .find(|s| s.id == self.slot.id)
            .context("Redux installation does not exist")?;
        slot.last_played = Some(timestamp);
        library.save(&self.root)
    }

    pub fn create_with_icon(&self, name: &str, target: ReleaseTarget, icon: &str) -> Result<()> {
        let name = name.trim();
        validate_name(name)?;
        let _guard = self.lock()?;
        let mut library = Library::load(&self.root)?;
        ensure!(
            !library
                .slots
                .iter()
                .any(|s| s.name.eq_ignore_ascii_case(name)),
            "An installation with that name already exists."
        );
        let parent = self.root.join("installations");
        create_safe_dir(&parent)?;
        let dir = tempfile::Builder::new()
            .prefix("slot-")
            .tempdir_in(parent)?;
        let id = dir.path().file_name().unwrap().to_str().unwrap().to_owned();
        library.selected = id.clone();
        library.slots.push(Slot {
            id,
            name: name.into(),
            target,
            icon: icon.to_owned(),
            last_played: None,
            has_folder: false,
            action: Action::Download,
            version: None,
        });
        library.save(&self.root)?;
        let _installation = dir.keep();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_slot_is_retained_and_selected_slots_have_independent_data() {
        let tmp = tempfile::tempdir().unwrap();
        let store = LauncherStore::new(tmp.path().into());
        let original = Installer::new(&store).unwrap();
        let legacy = tmp.path().join("cmz-redux/installations/default/Data");
        assert_eq!(original.data(), legacy);
        assert_eq!(original.slot().target, ReleaseTarget::Preview);
        create_safe_dir(&legacy).unwrap();
        fs::write(legacy.join("world"), b"legacy save").unwrap();
        original
            .create_with_icon(
                "My pinned world",
                ReleaseTarget::Pinned("v0.3.0".into()),
                "Lava.png",
            )
            .unwrap();
        let pinned = Installer::new(&store).unwrap();
        assert_ne!(pinned.data(), original.data());
        assert_eq!(pinned.slot.target, ReleaseTarget::Pinned("v0.3.0".into()));
        assert!(original
            .create_with_icon("my pinned WORLD", ReleaseTarget::Stable, "Grass.png")
            .is_err());
        assert!(original
            .create_with_icon("../outside", ReleaseTarget::Stable, "Grass.png")
            .is_err());
        let id = pinned.slot.id.clone();
        pinned.select("default").unwrap();
        assert_eq!(Installer::new(&store).unwrap().slot.id, "default");
        assert_eq!(
            Installer::for_slot(&store, &id).unwrap().data(),
            pinned.data()
        );
        assert!(pinned.select("../outside").is_err());
        assert_eq!(fs::read(legacy.join("world")).unwrap(), b"legacy save");
    }

    #[test]
    fn old_slot_files_default_icons_and_record_play_only_for_the_launched_slot() {
        let tmp = tempfile::tempdir().unwrap();
        let store = LauncherStore::new(tmp.path().into());
        let file = tmp.path().join("cmz-redux/slots.json");
        atomic_json(
            &file,
            &serde_json::json!({
                "selected": "default",
                "slots": [{"id":"default","name":"CMZ Redux","target":"Preview"}]
            }),
        )
        .unwrap();
        let default = Installer::new(&store).unwrap();
        assert_eq!(default.slot.icon, "Grass.png");
        assert!(default.slot.last_played.is_none());
        default
            .create_with_icon("Lava world", ReleaseTarget::Preview, "Lava.png")
            .unwrap();
        let played = Installer::new(&store).unwrap();
        played.select("default").unwrap();
        {
            let _guard = played.lock().unwrap();
            played
                .record_last_played(UNIX_EPOCH + std::time::Duration::from_secs(86_400))
                .unwrap();
        }
        let reopened = Installer::new(&store).unwrap();
        assert_eq!(reopened.slot.id, "default");
        let slots = reopened.slots().unwrap();
        assert!(slots[0].last_played.is_none());
        assert!(!slots[0].has_folder);
        assert_eq!(slots[1].icon, "Lava.png");
        assert_eq!(
            slots[1].last_played.as_deref(),
            Some("1970-01-02T00:00:00Z")
        );
        assert_eq!(slots[1].action, Action::Download);
        assert!(slots[1].has_folder);
    }

    #[test]
    fn library_never_replaces_damaged_metadata_with_an_empty_default() {
        let tmp = tempfile::tempdir().unwrap();
        let store = LauncherStore::new(tmp.path().into());
        let root = tmp.path().join("cmz-redux");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("slots.json"), b"broken").unwrap();
        assert!(Installer::new(&store).is_err());
        assert_eq!(fs::read(root.join("slots.json")).unwrap(), b"broken");
    }

    #[test]
    fn uncommitted_version_change_keeps_previous_policy_and_saves() {
        let tmp = tempfile::tempdir().unwrap();
        let store = LauncherStore::new(tmp.path().into());
        let slot = Installer::new(&store).unwrap();
        let mut receipt = Receipt {
            registered: true,
            registered_runtime: None,
            source_manifest_id: None,
            release: "v1.0.0".into(),
            assets: "assets-old".into(),
            recipe: "v1".into(),
            format: 1,
            version_cache: true,
            target: Some(ReleaseTarget::Stable),
        };
        atomic_json(&slot.record(), &receipt).unwrap();
        create_safe_dir(&slot.data()).unwrap();
        fs::write(slot.data().join("world"), b"keep").unwrap();
        receipt.release = "v0.9.0".into();
        receipt.target = Some(ReleaseTarget::Pinned(receipt.release.clone()));
        atomic_json(&slot.prepared_record(&receipt.release), &receipt).unwrap();
        assert_eq!(
            Installer::new(&store).unwrap().slot.target,
            ReleaseTarget::Stable
        );
        atomic_json(&slot.record(), &receipt).unwrap();
        assert_eq!(
            Installer::new(&store).unwrap().slot.target,
            ReleaseTarget::Pinned("v0.9.0".into())
        );
        assert_eq!(fs::read(slot.data().join("world")).unwrap(), b"keep");
        assert_eq!(fs::read_dir(slot.data()).unwrap().count(), 1);
    }

    fn seed(slot: &Installer, tag: &str) -> crate::redux_package::VerifiedPackage {
        let cache = slot.cache_for(tag);
        let dir = cache.join("release-fixture");
        create_safe_dir(&dir).unwrap();
        let mut pkg = crate::redux_package::tests::fixture(&dir);
        pkg.metadata.release_tag = tag.into();
        atomic_json(
            &cache.join("current.json"),
            &serde_json::json!({
                "directory": "release-fixture", "metadata": pkg.metadata
            }),
        )
        .unwrap();
        pkg
    }

    #[test]
    fn repair_moves_legacy_package_pointer_and_failed_switch_keeps_it() {
        use crate::redux_install::Action;
        let tmp = tempfile::tempdir().unwrap();
        let store = LauncherStore::new(tmp.path().into());
        let slot = Installer::new(&store).unwrap();
        let old = seed(&slot, "v1.0.0");
        let next = seed(&slot, "v1.1.0");
        create_safe_dir(&slot.data()).unwrap();
        fs::write(slot.data().join("world"), b"player file").unwrap();
        let receipt = Receipt {
            release: old.metadata.release_tag.clone(),
            target: None,
            registered: true,
            registered_runtime: None,
            source_manifest_id: None,
            assets: "assets-original".into(),
            recipe: "legacy".into(),
            format: 1,
            version_cache: false,
        };
        atomic_json(&slot.record(), &receipt).unwrap();
        assert_eq!(slot.status().unwrap().action, Action::Download);
        slot.download(&mut |_| {}).unwrap();
        let repaired = read_record::<Receipt>(&slot.record()).unwrap().unwrap();
        assert!(repaired.version_cache && !repaired.registered);
        assert_eq!(slot.current_package().unwrap().directory, old.directory);
        assert_eq!(slot.status().unwrap().action, Action::Install);
        // The second release has verified bytes but its test converter is not a library.
        let error = slot
            .change_version(
                ReleaseTarget::Pinned(next.metadata.release_tag),
                None,
                &mut |_| {},
            )
            .err()
            .unwrap();
        assert!(format!("{error:#}").contains("Open the CMZ Redux converter"));
        assert!(read_record::<Receipt>(&slot.record()).unwrap().as_ref() == Some(&repaired));
        let reopened = Installer::new(&store).unwrap();
        assert_eq!(reopened.slot.version.as_deref(), Some("v1.0.0"));
        assert_eq!(reopened.slot.target, ReleaseTarget::Preview);
        assert_eq!(
            fs::read(reopened.data().join("world")).unwrap(),
            b"player file"
        );
    }

    #[test]
    fn interrupted_shortcut_activation_finishes_or_restores_the_previous_release() {
        use crate::{redux_app, redux_install::PREPARED_FILES};
        let tmp = tempfile::tempdir().unwrap();
        let store = LauncherStore::new(tmp.path().into());
        let slot = Installer::new(&store).unwrap();
        let old = seed(&slot, "v1.0.0");
        let new = seed(&slot, "v1.1.0");
        let previous = Receipt {
            release: old.metadata.release_tag.clone(),
            target: Some(ReleaseTarget::Stable),
            registered: true,
            registered_runtime: None,
            source_manifest_id: None,
            assets: "assets-fixture".into(),
            recipe: "fixture".into(),
            format: 1,
            version_cache: true,
        };
        let next = Receipt {
            release: new.metadata.release_tag.clone(),
            target: Some(ReleaseTarget::Pinned(new.metadata.release_tag.clone())),
            ..previous.clone()
        };
        let assets = slot.installation().join(&previous.assets);
        for name in PREPARED_FILES {
            let path = assets.join(name);
            create_safe_dir(path.parent().unwrap()).unwrap();
            fs::write(path, b"fixture").unwrap();
        }
        atomic_json(
            &assets.join("asset-format.json"),
            &serde_json::json!({
                "asset_format":1, "platform":std::env::consts::OS, "recipe":"fixture",
                "sources_sha256":"a".repeat(64),
            }),
        )
        .unwrap();
        create_safe_dir(&slot.data()).unwrap();
        fs::write(slot.data().join("world"), b"player save").unwrap();
        let profile = slot.applications_directory().unwrap();
        let old_app = slot.descriptor(&old, &previous);
        let new_app = slot.descriptor(&new, &next);
        slot.commit_activation(&old_app, &previous).unwrap();

        // Interrupted after writing intent, before changing the operating system.
        atomic_json(&slot.activation(), &next).unwrap();
        let reopened = Installer::new(&store).unwrap();
        assert_eq!(reopened.slot.version.as_deref(), Some("v1.0.0"));
        assert!(!slot.activation().exists());

        // Interrupted after the shortcut changes, before committing the game receipt.
        atomic_json(&slot.activation(), &next).unwrap();
        redux_app::register_in(&new_app, &profile).unwrap();
        let reopened = Installer::new(&store).unwrap();
        assert_eq!(reopened.slot.version.as_deref(), Some("v1.1.0"));
        assert_eq!(reopened.slot.target, next.target.clone().unwrap());
        assert!(redux_app::registration_started(&new_app, &profile).unwrap());
        assert!(!slot.activation().exists());

        // An invalid candidate is never activated, even if its shortcut was replaced.
        slot.commit_activation(&old_app, &previous).unwrap();
        atomic_json(&slot.activation(), &next).unwrap();
        redux_app::register_in(&new_app, &profile).unwrap();
        fs::write(&new.game_executable, b"broken program").unwrap();
        let reopened = Installer::new(&store).unwrap();
        assert_eq!(reopened.slot.version.as_deref(), Some("v1.0.0"));
        assert!(redux_app::registration_started(&old_app, &profile).unwrap());
        assert!(!slot.activation().exists());
        assert_eq!(fs::read(slot.data().join("world")).unwrap(), b"player save");
    }

    #[test]
    fn source_manifest_persistence_matches_prior_receipts_and_picks_seed_across_releases() {
        let tmp = tempfile::tempdir().unwrap();
        let store = LauncherStore::new(tmp.path().into());
        let slot = Installer::new(&store).unwrap();
        let old = seed(&slot, "v1.0.0");
        let new = seed(&slot, "v1.1.0");
        let mut stale = seed(&slot, "v1.2.0");
        stale.metadata.source_manifest_id = "different-manifest".into();

        let old_dir = slot.installation().join("assets-v100");
        create_safe_dir(&old_dir).unwrap();
        atomic_json(
            &old_dir.join("asset-format.json"),
            &serde_json::json!({
                "asset_format": old.metadata.asset_format,
                "platform": std::env::consts::OS,
                "recipe": "v1-recipe",
                "sources_sha256": "a".repeat(64),
            }),
        )
        .unwrap();

        let old_receipt = Receipt {
            release: "v1.0.0".into(),
            target: Some(ReleaseTarget::Preview),
            registered: true,
            registered_runtime: None,
            source_manifest_id: Some(old.metadata.source_manifest_id.clone()),
            assets: "assets-v100".into(),
            recipe: "v1-recipe".into(),
            format: old.metadata.asset_format,
            version_cache: true,
        };
        let mismatched_receipt = Receipt {
            release: "v0.9.0".into(),
            source_manifest_id: Some("other-manifest".into()),
            assets: "assets-other".into(),
            ..old_receipt.clone()
        };
        create_safe_dir(&slot.installation().join("prepared")).unwrap();
        atomic_json(&slot.prepared_record("v1.0.0"), &old_receipt).unwrap();
        atomic_json(&slot.record(), &mismatched_receipt).unwrap();

        // Even when active installation.json holds another source_manifest_id, prepared/ records
        // preserve source_manifest_id across tag upgrades.
        let receipts = slot.existing_receipts("v1.1.0").unwrap();
        assert!(slot.same_source_manifest(&old_receipt, &new));
        assert!(!slot.same_source_manifest(&mismatched_receipt, &new));
        assert_eq!(slot.seed_candidate(&receipts, &new), Some(old_dir.clone()));
        assert_eq!(slot.seed_candidate(&receipts, &stale), None);

        // Wrong format disables seed reuse cleanly.
        let mut bad_format_receipt = old_receipt.clone();
        bad_format_receipt.format += 1;
        assert_eq!(slot.seed_candidate(&[bad_format_receipt], &new), None);
    }
}
