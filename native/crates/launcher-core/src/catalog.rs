use crate::{validate_manifest, Game, LauncherStore};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{fs, io::Read, time::Duration};

const MAX_CATALOG_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogEntry {
    #[serde(default)]
    pub version: String,
    pub manifest_id: String,
    #[serde(default = "public_branch")]
    pub branch: String,
    #[serde(default)]
    pub timestamp: Option<String>,
}
fn public_branch() -> String {
    "public".to_owned()
}

#[derive(Debug, Clone)]
pub struct Catalog {
    pub entries: Vec<CatalogEntry>,
    pub source: String,
    pub warning: Option<String>,
}

pub fn parse_catalog(bytes: &[u8]) -> Result<Vec<CatalogEntry>> {
    ensure!(
        bytes.len() <= MAX_CATALOG_BYTES,
        "Version catalog exceeds the size limit"
    );
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Document {
        Array(Vec<CatalogEntry>),
        Wrapped { versions: Vec<CatalogEntry> },
    }
    let entries = match serde_json::from_slice(bytes).context("Invalid version catalog")? {
        Document::Array(entries) | Document::Wrapped { versions: entries } => entries,
    };
    ensure!(!entries.is_empty(), "Version catalog contains no builds");
    for entry in &entries {
        validate_manifest(&entry.manifest_id)?;
        ensure!(
            !entry.branch.is_empty()
                && entry.branch.len() <= 128
                && !entry.branch.chars().any(char::is_control),
            "Invalid Steam branch name"
        );
    }
    Ok(entries)
}

pub fn bundled_catalog(game: Game) -> Result<Vec<CatalogEntry>> {
    parse_catalog(match game {
        Game::Cmz => include_bytes!("../../../../data/cmz-manifests.json"),
        Game::Cmw => include_bytes!("../../../../data/cmw-manifests.json"),
    })
}

/// Network failures retain the previous good catalog, then fall back to bundled data.
/// Call on a background thread; the request is bounded by a 15-second timeout.
pub fn fetch_catalog(store: &LauncherStore, game: Game) -> Result<Catalog> {
    let url = format!("https://raw.githubusercontent.com/Zennara/CMLauncher.NET/refs/heads/main/data/{}-manifests.json", game.folder());
    let cache = store
        .root()
        .join("catalog-cache")
        .join(format!("{}.json", game.folder()));
    let fetched = (|| -> Result<Vec<CatalogEntry>> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent("CastleMinerLauncher/0.1")
            .build()?;
        let response = client.get(url).send()?.error_for_status()?;
        let mut bytes = Vec::new();
        response
            .take((MAX_CATALOG_BYTES + 1) as u64)
            .read_to_end(&mut bytes)?;
        parse_catalog(&bytes)
    })();
    match fetched {
        Ok(entries) => {
            let warning = crate::store::atomic_json(&cache, &entries)
                .err()
                .map(|e| format!("Catalog loaded, but could not save offline cache: {e}"));
            Ok(Catalog {
                entries,
                source: "Steam build catalog".to_owned(),
                warning,
            })
        }
        Err(error) => {
            let warning = Some(format!("Using offline catalog: {error}"));
            crate::ensure_no_links(&cache)?;
            if let Ok(bytes) = fs::read(&cache) {
                if let Ok(entries) = parse_catalog(&bytes) {
                    return Ok(Catalog {
                        entries,
                        source: "Cached catalog".to_owned(),
                        warning,
                    });
                }
            }
            Ok(Catalog {
                entries: bundled_catalog(game)?,
                source: "Bundled catalog".to_owned(),
                warning,
            })
        }
    }
}
