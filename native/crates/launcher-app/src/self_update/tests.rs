use super::*;
fn fixture_asset(bytes: &[u8]) -> Asset {
    Asset {
        name: archive_name().unwrap().into(),
        size: bytes.len() as u64,
        digest: Some(format!("sha256:{:x}", Sha256::digest(bytes))),
    }
}

impl Update {
    pub(crate) fn popup_fixture() -> Self {
        Self {
            version: "v1.0.1".into(),
            changelog: "Added Linux support.".into(),
            url: format!("{REPO}/releases/tag/v1.0.1"),
            preview: false,
            asset: fixture_asset(b"popup fixture"),
        }
    }
}

#[test]
fn only_newer_native_release_assets_trigger_an_update() {
    let current = parse_version("1.0.1.17").unwrap();
    let make = |tag: &str, name: &str| Release {
        tag_name: tag.into(),
        draft: false,
        prerelease: false,
        body: Some("Changed the installation picker.".into()),
        assets: vec![Asset {
            name: name.into(),
            ..fixture_asset(b"archive")
        }],
    };
    let name = archive_name().unwrap();
    assert!(candidate(
        make("v2.3.0", "CMLauncher_2.3.0.zip"),
        &current,
        name,
        false
    )
    .is_none());
    assert!(candidate(make("v1.0.1.16", name), &current, name, false).is_none());
    assert!(candidate(make("../3.0.0", name), &current, name, false).is_none());
    let (_, release) = candidate(make("v1.0.1.18", name), &current, name, false).unwrap();
    assert_eq!(release.url, format!("{REPO}/releases/tag/v1.0.1.18"));
    assert_eq!(release.changelog, "Changed the installation picker.");
    assert!(parse_version("v2.0.0-preview.10") > parse_version("v2.0.0-preview.9"));
    assert!(parse_version("v2.0.0") > parse_version("v2.0.0-preview.10"));
}

#[test]
fn digest_and_size_must_match_before_unpacking() {
    let update = Update {
        asset: fixture_asset(b"correct"),
        changelog: String::new(),
        version: "v1.0.1".into(),
        url: String::new(),
        preview: false,
    };
    for bytes in [&b"short"[..], b"too long!", b"corrupt"] {
        assert!(receive(
            bytes,
            &mut tempfile::tempfile().unwrap(),
            &update,
            &mut |_, _| {}
        )
        .is_err());
    }
    receive(
        &b"correct"[..],
        &mut tempfile::tempfile().unwrap(),
        &update,
        &mut |_, _| {},
    )
    .unwrap();
}

#[test]
fn only_relative_packaged_paths_are_accepted() {
    for path in [
        "steam-helper/../save",
        "steam-helper/CON.txt",
        "steam-helper/COM\u{b9}.dll",
        "steam-helper/LPT\u{b2}",
        "steam-helper/COM\u{b3}",
        "steam-helper/a:b",
        "Saved Games/world",
        "README.md/data",
        "../cmlauncher",
        "/steam-helper/test",
        "third-party-rust/unsafe.",
    ] {
        assert!(!pkg_path(Path::new(path)), "{path}");
    }
    assert!(pkg_path(Path::new("steam-helper/SteamHelper.deps.json")));
    assert!(pkg_path(Path::new(
        "third-party-rust/tar-0.4.46/LICENSE-MIT"
    )));
}

fn archive(entries: &[(&str, &[u8], tar::EntryType)]) -> File {
    let file = tempfile::tempfile().unwrap();
    let gzip = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
    let mut package = tar::Builder::new(gzip);
    for &(name, contents, kind) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(kind);
        header.set_size(contents.len() as u64);
        header.set_mode(0o755);
        package.append_data(&mut header, name, contents).unwrap();
    }
    package.into_inner().unwrap().finish().unwrap()
}

#[test]
fn native_package_extracts_together_and_rejects_missing_helper_or_links() {
    use tar::EntryType::{Regular, Symlink};
    let helper_path = format!("steam-helper/{}", helper());
    let executable = (launcher(), &b"executable"[..], Regular);
    let helper_entry = (helper_path.as_str(), &b"helper"[..], Regular);
    let output = tempfile::tempdir().unwrap();
    extract(&mut archive(&[executable, helper_entry]), output.path()).unwrap();
    assert_eq!(
        fs::read(output.path().join(helper_path.as_str())).unwrap(),
        b"helper"
    );
    for entries in [
        vec![executable],
        vec![
            executable,
            helper_entry,
            ("steam-helper/link", b"", Symlink),
        ],
        vec![executable, helper_entry, executable],
    ] {
        assert!(extract(&mut archive(&entries), tempfile::tempdir().unwrap().path()).is_err());
    }
}

#[test]
fn base_and_versioned_executables_share_one_update_state() {
    let root = tempfile::tempdir().unwrap();
    let state = root.path().join(STATE_DIR);
    let name = format!("bundle-{}", "a".repeat(64));
    assert_eq!(state_dir(&root.path().join(launcher())).unwrap(), state);
    assert_eq!(
        state_dir(&state.join(name).join(launcher())).unwrap(),
        state
    );
}

#[test]
fn pruning_preserves_other_instances_and_unowned_directories() {
    let root = tempfile::tempdir().unwrap();
    let slot_name = |c: &str| format!("bundle-{}", c.repeat(64));
    let active = Active {
        version: "v1.0.0".into(),
        bundle: slot_name("a"),
        previous: Some(slot_name("b")),
    };
    for c in ["a", "b", "c", "d", "e"] {
        let dir = root.path().join(slot_name(c));
        fs::create_dir(&dir).unwrap();
        if c != "e" {
            drop(lock_file(&dir.join("in-use.lock")).unwrap());
        }
    }
    let busy = lock_file(&root.path().join(slot_name("c")).join("in-use.lock")).unwrap();
    FileExt::lock_shared(&busy).unwrap();
    prune(root.path(), &active);
    for c in ["a", "b", "c", "e"] {
        assert!(root.path().join(slot_name(c)).is_dir());
    }
    assert!(!root.path().join(slot_name("d")).exists());
}

#[test]
fn active_release_ignores_same_version_asset_replacements_and_stale_offers() {
    let root = tempfile::tempdir().unwrap();
    let active = Active {
        version: "v1.2.0.4".into(),
        bundle: format!("bundle-{}", "a".repeat(64)),
        previous: None,
    };
    let dir = root.path().join(&active.bundle);
    fs::create_dir(&dir).unwrap();
    assert!(!active.satisfies(root.path(), "v1.2.0.4")); // A missing binary is still repairable.
    fs::write(dir.join(launcher()), b"active-bundle").unwrap();
    assert!(active.satisfies(root.path(), "v1.2.0.4"));
    assert!(active.satisfies(root.path(), "v1.2.0.3"));
    assert!(!active.satisfies(root.path(), "v1.2.0.5"));
}

#[test]
fn embedded_version_comes_from_version_file() {
    let base = env!("CMLAUNCHER_BASE_VERSION");
    let full = env!("CMLAUNCHER_VERSION");
    assert_eq!(base, include_str!("../../../../VERSION").trim());
    assert_eq!(current_version(), base);
    assert!(
        parse_version(base).is_some(),
        "VERSION must parse as a release tag"
    );
    assert_eq!(env!("CMLAUNCHER_DISPLAY_VERSION"), format!("v{full}"));
    assert!(
        full == base
            || full
                .strip_prefix(&format!("{base}+"))
                .is_some_and(|s| !s.is_empty())
    );
}

#[test]
fn prerelease_orders_below_its_release() {
    assert!(parse_version("0.1.0-alpha") < parse_version("0.1.0"));
    assert!(parse_version("0.1.0-alpha") < parse_version("0.1.0-beta"));
    assert!(parse_version("0.1.0") < parse_version("0.1.1-alpha"));
}

fn channel_release(tag: &str, prerelease: bool) -> Release {
    Release {
        tag_name: tag.into(),
        body: None,
        draft: false,
        prerelease,
        assets: vec![fixture_asset(b"archive")],
    }
}

#[test]
fn stable_channel_skips_flagged_and_suffixed_prereleases() {
    let current = parse_version("0.1.0").unwrap();
    let name = archive_name().unwrap();
    for (tag, flagged) in [
        ("v0.2.0-rc.1", true),
        ("v0.2.0-alpha", false),
        ("v0.2.0", true),
    ] {
        assert!(
            candidate(channel_release(tag, flagged), &current, name, false).is_none(),
            "{tag}"
        );
        let (_, update) = candidate(channel_release(tag, flagged), &current, name, true).unwrap();
        assert!(update.preview, "{tag}");
    }
    let (_, update) = candidate(channel_release("v0.2.0", false), &current, name, false).unwrap();
    assert!(!update.preview);
}

#[test]
fn turning_previews_off_never_downgrades() {
    let current = parse_version("0.4.0-rc.2").unwrap();
    let name = archive_name().unwrap();
    assert!(candidate(channel_release("v0.3.9", false), &current, name, false).is_none());
    assert!(candidate(channel_release("v0.4.0-rc.1", true), &current, name, true).is_none());
    assert!(candidate(channel_release("v0.4.0", false), &current, name, false).is_some());
}

#[test]
fn preview_default_follows_the_installed_build() {
    let installed_preview = parse_version(current_version()).unwrap().is_prerelease();
    assert_eq!(previews_enabled(None), installed_preview);
    assert!(previews_enabled(Some(true)));
    assert!(!previews_enabled(Some(false)));
}
