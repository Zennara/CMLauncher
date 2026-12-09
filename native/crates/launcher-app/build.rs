use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn git_output(repo_root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo_root)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn watch_git_head(repo_root: &Path) {
    let Some(git_dir_raw) = git_output(repo_root, &["rev-parse", "--git-dir"]) else {
        return;
    };
    let git_dir = PathBuf::from(&git_dir_raw);
    let git_dir = if git_dir.is_absolute() {
        git_dir
    } else {
        repo_root.join(git_dir)
    };
    let head_path = git_dir.join("HEAD");
    println!("cargo:rerun-if-changed={}", head_path.display());
    if let Ok(head) = fs::read_to_string(&head_path) {
        if let Some(ref_rel) = head.trim().strip_prefix("ref: ") {
            let ref_path = git_dir.join(ref_rel);
            if ref_path.exists() {
                println!("cargo:rerun-if-changed={}", ref_path.display());
            }
        }
    }
    let packed_refs = git_dir.join("packed-refs");
    if packed_refs.exists() {
        println!("cargo:rerun-if-changed={}", packed_refs.display());
    }
}

/// `native/VERSION` is the single source of truth. Dev builds append `+<7-char sha>`;
/// `CMLAUNCHER_RELEASE_BUILD=1` keeps the clean version for published packages.
fn embed_version() {
    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR missing"));
    let native_root = manifest_dir
        .join("../..")
        .canonicalize()
        .unwrap_or_else(|_| manifest_dir.join("../.."));
    let version_path = native_root.join("VERSION");
    println!("cargo:rerun-if-changed={}", version_path.display());
    println!("cargo:rerun-if-env-changed=CMLAUNCHER_RELEASE_BUILD");

    let raw_version = fs::read_to_string(&version_path).unwrap_or_else(|err| {
        panic!("Failed to read {}: {err}", version_path.display());
    });
    let base = raw_version.trim();
    assert!(
        !base.is_empty()
            && !base.chars().any(char::is_whitespace)
            && !base.starts_with('v')
            && !base.contains('+'),
        "VERSION must be a clean base version without 'v', '+' or whitespace; got {base:?}"
    );

    let release_build = env::var("CMLAUNCHER_RELEASE_BUILD")
        .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));

    let full_version = if release_build {
        base.to_owned()
    } else {
        watch_git_head(&native_root);
        let suffix = git_output(&native_root, &["rev-parse", "--short=7", "HEAD"])
            .filter(|sha| sha.bytes().all(|b| b.is_ascii_hexdigit()))
            .unwrap_or_else(|| "dev".to_owned());
        format!("{base}+{suffix}")
    };

    println!("cargo:rustc-env=CMLAUNCHER_BASE_VERSION={base}");
    println!("cargo:rustc-env=CMLAUNCHER_VERSION={full_version}");
    println!("cargo:rustc-env=CMLAUNCHER_DISPLAY_VERSION=v{full_version}");
}

fn main() {
    embed_version();
    println!("cargo:rerun-if-changed=cmlauncher.rc");
    println!("cargo:rerun-if-changed=assets/cmlauncher.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("cmlauncher.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed the CMLauncher Windows icon");
    }
}
