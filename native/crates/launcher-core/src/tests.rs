use super::*;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

fn fixture(name: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let base = std::env::var_os("CM_LAUNCHER_TEST_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("cm-launcher-core-tests"));
    let path = base.join(format!(
        "{name}-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn game_source(root: &Path, game: Game, contents: &[u8]) -> PathBuf {
    let source = root.join("source");
    fs::create_dir(&source).unwrap();
    fs::write(source.join(game.executable()), contents).unwrap();
    source
}

#[test]
fn delete_removes_only_the_selected_installation() {
    let root = fixture("delete");
    let source = game_source(&root, Game::Cmz, b"game");
    let store = LauncherStore::new(root.join("library"));
    let installation = store
        .import_installation(Game::Cmz, "Delete", &source, Metadata::default())
        .unwrap();
    let other = store
        .import_installation(Game::Cmz, "Keep", &source, Metadata::default())
        .unwrap();
    fs::write(installation.data_path().join("save"), b"save").unwrap();
    fs::create_dir(installation.root.join("backup")).unwrap();
    fs::write(installation.root.join("backup/mod"), b"mod").unwrap();
    let mut forged = installation.clone();
    forged.root = source.clone();
    assert!(store.delete_installation(&forged).is_err());
    assert!(installation.root.exists());
    store.delete_installation(&installation).unwrap();
    assert!(!installation.root.exists());
    assert!(other.game_path().join(Game::Cmz.executable()).exists());
    assert!(source.join(Game::Cmz.executable()).exists());
    assert!(store.list_archived(Game::Cmz).unwrap().is_empty());
}

#[test]
fn copy_and_delete_progress_report_completed_entries() {
    use std::sync::{Arc, Mutex};
    let root = fixture("operation-progress");
    let source = game_source(&root, Game::Cmz, b"game");
    fs::create_dir(source.join("Content")).unwrap();
    fs::write(source.join("Content/asset"), b"asset").unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let store = LauncherStore::new(root.join("library")).with_progress(move |event| {
        sink.lock().unwrap().push(event);
    });
    let installation = store
        .import_installation(Game::Cmz, "Test", &source, Metadata::default())
        .unwrap();
    {
        let events = events.lock().unwrap();
        assert_eq!(events.first().unwrap().completed, 0);
        let last = events.last().unwrap();
        assert_eq!(last.phase, "Copying game files");
        assert_eq!((last.completed, last.total), (3, 3));
    }
    events.lock().unwrap().clear();
    store.delete_installation(&installation).unwrap();
    let events = events.lock().unwrap();
    assert_eq!(events.first().unwrap().completed, 0);
    let last = events.last().unwrap();
    assert_eq!(last.phase, "Deleting installation");
    assert_eq!(last.completed, last.total);
    assert!(last.total >= 6);
    assert!(!installation.root.exists());
    assert!(source.join("Content/asset").exists());
}

#[cfg(windows)]
#[test]
fn delete_rejects_nested_junction_before_removing_files() {
    let root = fixture("delete-junction");
    let source = game_source(&root, Game::Cmz, b"game");
    let store = LauncherStore::new(root.join("library"));
    let installation = store
        .import_installation(Game::Cmz, "Keep", &source, Metadata::default())
        .unwrap();
    let external = root.join("external");
    fs::create_dir(&external).unwrap();
    fs::write(external.join("save"), b"keep").unwrap();
    let link = installation.data_path().join("linked");
    let result = std::process::Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(link.to_string_lossy().replace('/', "\\"))
        .arg(external.to_string_lossy().replace('/', "\\"))
        .output()
        .unwrap();
    assert!(result.status.success());
    assert!(store.delete_installation(&installation).is_err());
    assert!(installation
        .game_path()
        .join(Game::Cmz.executable())
        .exists());
    assert_eq!(fs::read(external.join("save")).unwrap(), b"keep");
}

#[test]
fn catalog_formats_preserve_manifest_ids_above_javascript_integer_range() {
    let id = "18446744073709551615";
    for json in [
        format!(r#"[{{"version":"v1","manifest_id":"{id}"}}]"#),
        format!(r#"{{"versions":[{{"version":"v1","manifest_id":"{id}"}}]}}"#),
    ] {
        let entries = parse_catalog(json.as_bytes()).unwrap();
        assert_eq!(entries[0].manifest_id, id);
        assert_eq!(entries[0].branch, "public");
    }
    assert!(parse_catalog(br#"[{"manifest_id":18446744073709551615}]"#).is_err());
    assert!(parse_catalog(br#"[{"manifest_id":"18446744073709551616"}]"#).is_err());
    assert!(parse_catalog(br#"[{"manifest_id":"../escape"}]"#).is_err());
    for game in Game::ALL {
        assert!(!bundled_catalog(game).unwrap().is_empty());
    }
}

#[test]
fn discovery_is_read_only_and_legacy_metadata_keeps_unknown_fields() {
    let root = fixture("discovery");
    let store = LauncherStore::new(root.join("not-created"));
    assert!(store.list_installations(Game::Cmz).unwrap().is_empty());
    assert!(!store.root().exists());
    let install = store.installations_path(Game::Cmz).join("Old build");
    fs::create_dir_all(install.join("Game")).unwrap();
    fs::write(
        install.join("installation-info.json"),
        br#"{"version":null,"manifest":"4451772915347819054","custom":{"keep":true}}"#,
    )
    .unwrap();
    let found = store.list_installations(Game::Cmz).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].metadata.version, "");
    let mut metadata = found[0].metadata.clone();
    metadata.version = "Restored name".into();
    store.update_metadata(&found[0], metadata).unwrap();
    let written: serde_json::Value =
        serde_json::from_slice(&fs::read(install.join("installation-info.json")).unwrap()).unwrap();
    assert_eq!(written["custom"]["keep"], true);
}

#[test]
fn recording_last_played_preserves_newer_and_unknown_metadata() {
    let root = fixture("last-played");
    let store = LauncherStore::new(root);
    let install = store.installations_path(Game::Cmz).join("Managed");
    fs::create_dir_all(install.join("Game")).unwrap();
    let snapshot = store.list_installations(Game::Cmz).unwrap().remove(0);
    let info = install.join("installation-info.json");
    fs::write(&info, br#"{"version":"edited","custom":true}"#).unwrap();
    let when = "2026-01-01T12:00:00Z";
    store.record_last_played(&snapshot, when).unwrap();
    let updated: serde_json::Value = serde_json::from_slice(&fs::read(&info).unwrap()).unwrap();
    assert_eq!(updated, serde_json::json!({"version":"edited","custom":true,"timestamp":when}));
    fs::write(&info, b"broken").unwrap();
    assert!(store.record_last_played(&snapshot, when).is_err());
    assert_eq!(fs::read(&info).unwrap(), b"broken");
}

#[test]
fn replacement_preserves_data_and_retains_old_mods_in_backup() {
    let root = fixture("replace");
    let source = game_source(&root, Game::Cmz, b"old-game");
    fs::write(source.join("user-mod.dll"), b"unique-mod").unwrap();
    let store = LauncherStore::new(root.join("library"));
    let installation = store
        .import_installation(Game::Cmz, "Favorite", &source, Metadata::default())
        .unwrap();
    fs::write(
        installation.data_path().join("save.bin"),
        b"irreplaceable-save",
    )
    .unwrap();
    let version = store.versions_path(Game::Cmz).join("1234");
    fs::create_dir_all(&version).unwrap();
    fs::write(version.join(Game::Cmz.executable()), b"new-game").unwrap();
    let backup = store
        .replace_from_version(
            &installation,
            "1234",
            Metadata {
                version: "new".into(),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        fs::read(installation.data_path().join("save.bin")).unwrap(),
        b"irreplaceable-save"
    );
    assert_eq!(
        fs::read(backup.join("Game/user-mod.dll")).unwrap(),
        b"unique-mod"
    );
    assert_eq!(
        fs::read(backup.join("Game").join(Game::Cmz.executable())).unwrap(),
        b"old-game"
    );
    assert_eq!(
        fs::read(installation.game_path().join(Game::Cmz.executable())).unwrap(),
        b"new-game"
    );
    assert_eq!(
        store.list_installations(Game::Cmz).unwrap()[0]
            .metadata
            .manifest,
        "1234"
    );
    assert!(store
        .replace_from_version(&installation, "missing", Metadata::default())
        .is_err());
    assert_eq!(
        fs::read(installation.game_path().join(Game::Cmz.executable())).unwrap(),
        b"new-game"
    );
}

#[test]
fn clone_and_rename_preserve_saves_and_refuse_collisions_or_escape() {
    let root = fixture("clone");
    let source = game_source(&root, Game::Cmw, b"game");
    let store = LauncherStore::new(root.join("library"));
    let install = store
        .import_installation(Game::Cmw, "Original", &source, Metadata::default())
        .unwrap();
    fs::write(install.data_path().join("save"), b"save").unwrap();
    let copy = store.clone_installation(&install, "Copy").unwrap();
    assert_eq!(fs::read(copy.data_path().join("save")).unwrap(), b"save");
    assert!(store.clone_installation(&install, "original").is_err());
    assert!(store.rename_installation(&copy, "../outside").is_err());
    let renamed = store.rename_installation(&copy, "Renamed").unwrap();
    assert!(!copy.root.exists());
    assert_eq!(fs::read(renamed.data_path().join("save")).unwrap(), b"save");
    let forged = Installation {
        root: source,
        ..install.clone()
    };
    assert!(store.update_metadata(&forged, Metadata::default()).is_err());
    for name in [
        "..",
        ".hidden",
        "a/b",
        "a\\b",
        "C:escape",
        "CON",
        "nul.txt",
        "ends.",
        "trailing ",
        " leading",
    ] {
        assert!(validate_name(name).is_err(), "{name}");
    }
}

#[test]
fn interrupted_download_cannot_be_promoted_or_overwrite_existing_cache() {
    let root = fixture("download");
    let store = LauncherStore::new(root.join("library"));
    let stage = store.prepare_download(Game::Cmz, "1234").unwrap();
    assert_eq!(fs::read_dir(&stage.destination).unwrap().count(), 0);
    fs::write(stage.destination.join(Game::Cmz.executable()), b"game").unwrap();
    assert!(store.finish_download(&stage).is_err());
    let marker = stage.destination.join(".cm-launcher-download.json");
    let mut value = serde_json::json!({"protocol":1,"app_id":253430,"depot_id":253431,"manifest_id":"1234","complete":false});
    fs::write(&marker, serde_json::to_vec(&value).unwrap()).unwrap();
    assert!(store.finish_download(&stage).is_err());
    value["complete"] = true.into();
    fs::write(&marker, serde_json::to_vec(&value).unwrap()).unwrap();
    let cache = store.finish_download(&stage).unwrap();
    assert_eq!(cache, store.versions_path(Game::Cmz).join("1234"));
    assert!(!stage.destination.exists());
    assert!(store.finish_download(&stage).is_err());
    let second = store.prepare_download(Game::Cmz, "1234").unwrap();
    fs::write(
        second.destination.join(Game::Cmz.executable()),
        b"other-game",
    )
    .unwrap();
    fs::write(
        second.destination.join(".cm-launcher-download.json"),
        serde_json::to_vec(&value).unwrap(),
    )
    .unwrap();
    assert!(store.finish_download(&second).is_err());
    assert_eq!(
        fs::read(cache.join(Game::Cmz.executable())).unwrap(),
        b"game"
    );
}

#[test]
fn settings_never_import_legacy_plaintext_credentials() {
    let root = fixture("settings");
    let store = LauncherStore::new(root.clone());
    fs::write(
        root.join("launcher-settings.json"),
        br#"{"SteamPassword":"fake-sensitive-fixture"}"#,
    )
    .unwrap();
    let settings = store.load_settings().unwrap();
    store.save_settings(&settings).unwrap();
    let text = fs::read_to_string(store.settings_path()).unwrap();
    assert!(!text.contains("fake-sensitive-fixture"));
    assert!(!text.contains("SteamPassword"));
}

#[test]
fn launch_plans_keep_paths_as_arguments_and_isolate_platform_saves() {
    let root = fixture("launch");
    let source = game_source(&root, Game::Cmz, b"fixture-not-executable");
    let store = LauncherStore::new(root.join("library"));
    let installation = store
        .import_installation(Game::Cmz, "Space Name", &source, Metadata::default())
        .unwrap();
    let windows =
        build_launch_plan(&installation, &LaunchSettings::default(), Platform::Windows).unwrap();
    assert!(windows.args.is_empty());
    assert!(
        PathBuf::from(&windows.environment["APPDATA"]).ends_with("Space Name/Data/AppData/Roaming")
    );
    assert!(!installation.data_path().join("AppData").exists());
    let runner = root.join("proton fixture");
    fs::write(&runner, "not-executed").unwrap();
    let settings = LaunchSettings {
        runner: Runner::Proton,
        proton_path: Some(runner.clone()),
        steam_root: Some(root.clone()),
        ..Default::default()
    };
    let proton = build_launch_plan(&installation, &settings, Platform::Linux).unwrap();
    assert_eq!(proton.program, runner);
    assert_eq!(proton.args.len(), 2);
    assert_eq!(proton.args[0], "run");
    assert!(PathBuf::from(&proton.environment["STEAM_COMPAT_DATA_PATH"])
        .ends_with("Space Name/Data/proton"));
    assert_eq!(proton.environment["SteamAppId"], "253430");
    assert!(!installation.data_path().join("proton").exists());
    let wine = build_launch_plan(
        &installation,
        &LaunchSettings {
            runner: Runner::Wine,
            wine_path: Some(root.join("proton fixture")),
            ..Default::default()
        },
        Platform::Linux,
    )
    .unwrap();
    assert_eq!(wine.args.len(), 1);
    assert!(PathBuf::from(&wine.environment["WINEPREFIX"]).ends_with("Space Name/Data/wine"));
}

#[test]
fn steam_vdf_parser_handles_modern_and_legacy_libraries_and_escaped_paths() {
    let document = parse_vdf(r#"// comment
        "libraryfolders" { "0" { "path" "C:\\Steam Space" "apps" { "253430" "1000" } } "1" "/mnt/Steam" }
    "#).unwrap();
    let Node::Object(libraries) = &document[0].1 else {
        panic!()
    };
    let Node::Object(first) = &libraries[0].1 else {
        panic!()
    };
    assert_eq!(first[0].1, Node::Text("C:\\Steam Space".into()));
    assert_eq!(libraries[1].1, Node::Text("/mnt/Steam".into()));
    for invalid in [
        r#""root" { "key" "value""#,
        r#""root" { "missing" }"#,
        r#""unterminated"#,
    ] {
        assert!(parse_vdf(invalid).is_err());
    }
}

#[test]
fn steam_discovery_checks_manifest_install_dir_and_actual_executable() {
    let root = fixture("steam");
    let common = root.join("steamapps/common/Original Game");
    fs::create_dir_all(&common).unwrap();
    fs::write(common.join(Game::Cmz.executable()), b"game").unwrap();
    fs::write(
        root.join("steamapps/appmanifest_253430.acf"),
        br#""AppState" { "appid" "253430" "installdir" "Original Game" }"#,
    )
    .unwrap();
    let found = discover_in_steam_root(&root).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].game, Game::Cmz);
    fs::write(
        root.join("steamapps/appmanifest_253430.acf"),
        br#""AppState" { "installdir" "../../escape" }"#,
    )
    .unwrap();
    assert!(discover_in_steam_root(&root).unwrap().is_empty());
}

#[test]
fn import_rejects_links_without_reading_or_mutating_the_target() {
    let root = fixture("links");
    let source = game_source(&root, Game::Cmz, b"game");
    let external = root.join("external");
    fs::create_dir(&external).unwrap();
    fs::write(external.join("unique.txt"), b"keep").unwrap();
    let link = source.join("linked-data");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&external, &link).unwrap();
    #[cfg(windows)]
    {
        let result = std::process::Command::new("cmd.exe")
            .args(["/C", "mklink", "/J"])
            .arg(link.to_string_lossy().replace('/', "\\"))
            .arg(external.to_string_lossy().replace('/', "\\"))
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let store = LauncherStore::new(root.join("library"));
    assert!(store
        .import_installation(Game::Cmz, "Linked", &source, Metadata::default())
        .is_err());
    assert_eq!(fs::read(external.join("unique.txt")).unwrap(), b"keep");
    assert!(!store.installations_path(Game::Cmz).join("Linked").exists());
}

#[test]
fn archive_and_restore_move_all_saves_mods_and_backups_without_overwrite() {
    let root = fixture("archive");
    let source = game_source(&root, Game::Cmz, b"game");
    fs::write(source.join("mod.dll"), b"mod").unwrap();
    let store = LauncherStore::new(root.join("library"));
    let original = store
        .import_installation(
            Game::Cmz,
            "Original",
            &source,
            Metadata {
                version: "Old version".into(),
                ..Default::default()
            },
        )
        .unwrap();
    fs::write(original.data_path().join("save"), b"precious-save").unwrap();
    fs::create_dir(original.root.join(".backup-existing")).unwrap();
    fs::write(
        original.root.join(".backup-existing/unique"),
        b"keep-backup",
    )
    .unwrap();
    let archived = store.archive_installation(&original).unwrap();
    assert!(!original.root.exists());
    assert!(store.list_installations(Game::Cmz).unwrap().is_empty());
    assert_eq!(
        fs::read(archived.join("Data/save")).unwrap(),
        b"precious-save"
    );
    let list = store.list_archived(Game::Cmz).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "Original");
    assert_eq!(list[0].metadata.version, "Old version");
    assert!(store
        .restore_archived(Game::Cmw, &archived, "Restored")
        .is_err());
    assert!(store
        .restore_archived(Game::Cmz, &archived, "../escape")
        .is_err());
    let collision = store
        .import_installation(Game::Cmz, "Taken", &source, Metadata::default())
        .unwrap();
    assert!(store
        .restore_archived(Game::Cmz, &archived, "taken")
        .is_err());
    assert!(collision.root.exists());
    let restored = store
        .restore_archived(Game::Cmz, &archived, "Restored")
        .unwrap();
    assert_eq!(
        fs::read(restored.data_path().join("save")).unwrap(),
        b"precious-save"
    );
    assert_eq!(
        fs::read(restored.game_path().join("mod.dll")).unwrap(),
        b"mod"
    );
    assert_eq!(
        fs::read(restored.root.join(".backup-existing/unique")).unwrap(),
        b"keep-backup"
    );
    assert!(store.list_archived(Game::Cmz).unwrap().is_empty());
}

#[test]
fn replacement_restart_recovers_each_recorded_rename_phase_and_keeps_saves() {
    for phase in 0..=4 {
        let root = fixture(&format!("recovery-{phase}"));
        let source = game_source(&root, Game::Cmz, b"old-game");
        let store = LauncherStore::new(root.join("library"));
        let original = Metadata {
            version: "old".into(),
            manifest: "111".into(),
            ..Default::default()
        };
        let installation = store
            .import_installation(Game::Cmz, "Favorite", &source, original.clone())
            .unwrap();
        fs::write(installation.data_path().join("save"), b"same-save").unwrap();
        let staging = installation.root.join(".replacement-fixture");
        let backup = installation.root.join(".backup-fixture");
        fs::create_dir_all(staging.join("Game")).unwrap();
        fs::create_dir(&backup).unwrap();
        fs::write(
            staging.join("Game").join(Game::Cmz.executable()),
            b"new-game",
        )
        .unwrap();
        let owner = serde_json::json!({"protocol":1,"game":"Cmz","name":"Favorite","transaction":".replacement-fixture"});
        for path in [&staging, &backup] {
            fs::write(
                path.join(".native-transaction.json"),
                serde_json::to_vec(&owner).unwrap(),
            )
            .unwrap();
        }
        let journal = serde_json::json!({
            "protocol":1,"game":"Cmz","name":"Favorite","transaction":".replacement-fixture",
            "staging":".replacement-fixture","backup":".backup-fixture",
            "original_metadata":serde_json::to_value(&original).unwrap(),"committed":phase==4
        });
        fs::write(
            installation.root.join(".native-replacement.json"),
            serde_json::to_vec(&journal).unwrap(),
        )
        .unwrap();
        if phase >= 1 {
            fs::rename(installation.game_path(), backup.join("Game")).unwrap();
        }
        if phase >= 2 {
            fs::rename(staging.join("Game"), installation.game_path()).unwrap();
        }
        if phase >= 3 {
            fs::write(
                installation.root.join("installation-info.json"),
                br#"{"version":"new","manifest":"222"}"#,
            )
            .unwrap();
        }
        assert!(store.verify_installation(&installation).is_err());
        assert!(store.record_last_played(&installation, "2026-01-01T12:00:00Z").is_err());
        assert!(installation.root.join(".native-replacement.json").exists());
        // A fresh store models restart. Listing must recover before exposing the entry.
        let restarted = LauncherStore::new(store.root().to_owned());
        let recovered = restarted.list_installations(Game::Cmz).unwrap();
        assert_eq!(recovered.len(), 1);
        let expected_game = if phase == 4 { b"new-game" } else { b"old-game" };
        assert_eq!(
            fs::read(recovered[0].game_path().join(Game::Cmz.executable())).unwrap(),
            expected_game
        );
        assert_eq!(
            recovered[0].metadata.version,
            if phase == 4 { "new" } else { "old" }
        );
        assert_eq!(
            fs::read(recovered[0].data_path().join("save")).unwrap(),
            b"same-save"
        );
        assert!(!installation.root.join(".native-replacement.json").exists());
        assert!(!restarted.recover_replacement(&recovered[0]).unwrap());
    }
}

#[test]
fn replacement_recovery_refuses_unowned_backup_directories() {
    let root = fixture("recovery-unowned");
    let source = game_source(&root, Game::Cmz, b"old-game");
    let store = LauncherStore::new(root.join("library"));
    let installation = store
        .import_installation(Game::Cmz, "Favorite", &source, Metadata::default())
        .unwrap();
    let journal = serde_json::json!({
        "protocol":1,"game":"Cmz","name":"Favorite","transaction":".replacement-unowned",
        "staging":".replacement-unowned","backup":".backup-unowned","original_metadata":null,"committed":false
    });
    fs::write(
        installation.root.join(".native-replacement.json"),
        serde_json::to_vec(&journal).unwrap(),
    )
    .unwrap();
    fs::create_dir(installation.root.join(".backup-unowned")).unwrap();
    fs::write(installation.root.join(".backup-unowned/keep"), b"unique").unwrap();
    assert!(store.recover_replacement(&installation).is_err());
    assert_eq!(
        fs::read(installation.game_path().join(Game::Cmz.executable())).unwrap(),
        b"old-game"
    );
    assert_eq!(
        fs::read(installation.root.join(".backup-unowned/keep")).unwrap(),
        b"unique"
    );
    assert!(installation.root.join(".native-replacement.json").exists());
}

#[cfg(unix)]
#[test]
fn unix_data_clone_preserves_prefix_symlinks_without_reading_external_targets() {
    use std::os::unix::fs::symlink;
    let root = fixture("unix-prefix");
    let source = game_source(&root, Game::Cmz, b"game");
    let store = LauncherStore::new(root.join("library"));
    let installation = store
        .import_installation(Game::Cmz, "Original", &source, Metadata::default())
        .unwrap();
    let prefix = installation.data_path().join("proton/pfx");
    fs::create_dir_all(prefix.join("dosdevices")).unwrap();
    fs::create_dir(prefix.join("drive_c")).unwrap();
    fs::write(prefix.join("drive_c/save"), b"save").unwrap();
    symlink("../drive_c", prefix.join("dosdevices/c:")).unwrap();
    symlink("/", prefix.join("dosdevices/z:")).unwrap();
    symlink(root.join("does-not-exist"), prefix.join("broken")).unwrap();
    symlink(".", prefix.join("cycle")).unwrap();
    let clone = store.clone_installation(&installation, "Clone").unwrap();
    let cloned = clone.data_path().join("proton/pfx");
    assert_eq!(
        fs::read_link(cloned.join("dosdevices/c:")).unwrap(),
        PathBuf::from("../drive_c")
    );
    assert_eq!(
        fs::read_link(cloned.join("dosdevices/z:")).unwrap(),
        PathBuf::from("/")
    );
    assert_eq!(
        fs::read_link(cloned.join("broken")).unwrap(),
        root.join("does-not-exist")
    );
    assert_eq!(
        fs::read_link(cloned.join("cycle")).unwrap(),
        PathBuf::from(".")
    );
    assert_eq!(fs::read(cloned.join("drive_c/save")).unwrap(), b"save");
    let archived = store.archive_installation(&clone).unwrap();
    let restored = store
        .restore_archived(Game::Cmz, &archived, "Restored")
        .unwrap();
    assert_eq!(
        fs::read_link(restored.data_path().join("proton/pfx/dosdevices/z:")).unwrap(),
        PathBuf::from("/")
    );
    store.delete_installation(&restored).unwrap();
    assert!(!restored.root.exists());
    assert!(installation.root.exists());
    assert!(source.join(Game::Cmz.executable()).exists());
}

#[cfg(unix)]
#[test]
fn unix_clone_refuses_a_linked_data_root() {
    let root = fixture("unix-data-root");
    let source = game_source(&root, Game::Cmz, b"game");
    let store = LauncherStore::new(root.join("library"));
    let installation = store
        .import_installation(Game::Cmz, "Original", &source, Metadata::default())
        .unwrap();
    let external = root.join("external-data");
    fs::rename(installation.data_path(), &external).unwrap();
    fs::write(external.join("save"), b"external-save").unwrap();
    std::os::unix::fs::symlink(&external, installation.data_path()).unwrap();
    assert!(store.clone_installation(&installation, "Clone").is_err());
    assert!(store.archive_installation(&installation).is_err());
    assert!(store.delete_installation(&installation).is_err());
    assert_eq!(fs::read(external.join("save")).unwrap(), b"external-save");
    assert!(!store.installations_path(Game::Cmz).join("Clone").exists());
}
