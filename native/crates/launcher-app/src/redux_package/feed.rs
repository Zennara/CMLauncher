use super::*;
use crate::release_version::parse as version;
use reqwest::blocking::{Client, Response};

const RELEASES: &str = "https://api.github.com/repos/Zennara/CMZ-Redux-Releases/releases";
const PAGE_LIMIT: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReleaseTarget {
    Stable,
    Preview,
    Pinned(String),
}

impl ReleaseTarget {
    pub(crate) fn accepts(&self, tag: &str, prerelease: bool) -> bool {
        match self {
            Self::Stable => !prerelease,
            Self::Preview => true,
            Self::Pinned(pin) => pin == tag,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseChoice {
    pub tag: String,
    pub prerelease: bool,
}

pub struct PatchNote {
    pub release: ReleaseChoice,
    pub body: String,
}

impl ReleaseChoice {
    pub(crate) fn supersedes(&self, installed: &str, installed_preview: bool) -> bool {
        matches!((version(&self.tag), version(installed)), (Some(new), Some(old))
            if new > old || (new == old && installed_preview && !self.prerelease))
    }
}

fn eligible(release: &Release, target: Option<&ReleaseTarget>, manifest_name: &str) -> bool {
    !release.draft
        && simple_name(&release.tag_name)
        && release.assets.iter().any(|a| a.name == manifest_name)
        && target.is_none_or(|t| t.accepts(&release.tag_name, release.prerelease))
}

#[derive(Debug)]
struct NoCompatibleRelease(ReleaseTarget);

impl std::fmt::Display for NoCompatibleRelease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            ReleaseTarget::Stable => f.write_str(
                "No compatible stable CMZ Redux release is available for this platform yet.",
            ),
            ReleaseTarget::Preview => f.write_str(
                "No compatible CMZ Redux release is available for this platform yet.",
            ),
            ReleaseTarget::Pinned(tag) => {
                write!(f, "CMZ Redux {tag} is unavailable for this platform.")
            }
        }
    }
}
impl std::error::Error for NoCompatibleRelease {}

fn candidates(releases: Vec<Release>, target: Option<&ReleaseTarget>) -> Result<Vec<Release>> {
    let name = format!("redux-{}.json", platform()?);
    Ok(ordered(
        releases.into_iter().filter(|r| eligible(r, target, &name)),
    ))
}

fn ordered(releases: impl Iterator<Item = Release>) -> Vec<Release> {
    let mut candidates: Vec<_> = releases
        .filter_map(|r| version(&r.tag_name).map(|v| (v, r)))
        .collect();
    candidates.sort_by(|(a, ar), (b, br)| {
        b.cmp(a)
            .then_with(|| ar.prerelease.cmp(&br.prerelease))
            .then_with(|| br.tag_name.cmp(&ar.tag_name))
    });
    candidates.dedup_by(|a, b| a.1.tag_name == b.1.tag_name);
    candidates.into_iter().map(|(_, release)| release).collect()
}

pub(super) fn client(timeout: Duration) -> Result<Client> {
    Ok(Client::builder()
        .user_agent("CMLauncher-Redux-installer/2")
        .connect_timeout(Duration::from_secs(5))
        .timeout(timeout)
        .https_only(true)
        .build()?)
}

pub fn lookup_unavailable(error: &anyhow::Error) -> bool {
    error.is::<NoCompatibleRelease>()
        || error.chain().any(|e| {
            e.downcast_ref::<reqwest::Error>()
                .is_some_and(|e| match e.status() {
                    Some(status) => {
                        status.is_server_error() || matches!(status.as_u16(), 403 | 408 | 429)
                    }
                    None => e.is_connect() || e.is_timeout() || e.is_body() || e.is_request(),
                })
        })
}

fn json_body<T: serde::de::DeserializeOwned>(response: Response) -> Result<T> {
    let mut bytes = Vec::new();
    response
        .error_for_status()?
        .take(PAGE_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= PAGE_LIMIT,
        "Oversized GitHub release response"
    );
    Ok(serde_json::from_slice(&bytes)?)
}

fn release_feed(client: &Client, target: Option<&ReleaseTarget>) -> Result<Vec<Release>> {
    if let Some(ReleaseTarget::Pinned(tag)) = target {
        ensure!(
            simple_name(tag) && version(tag).is_some(),
            "Invalid Redux release tag"
        );
        let response = client.get(format!("{RELEASES}/tags/{tag}")).send()?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(Vec::new());
        }
        return Ok(vec![json_body(response)?]);
    }
    release_pages(client, RELEASES)
}

fn release_pages(client: &Client, endpoint: &str) -> Result<Vec<Release>> {
    let mut releases = Vec::new();
    for page in 1.. {
        let response = client
            .get(format!("{endpoint}?per_page=25&page={page}"))
            .send()?;
        let has_next = response
            .headers()
            .get(reqwest::header::LINK)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|link| link.contains("rel=\"next\""));
        releases.extend(json_body::<Vec<Release>>(response)?);
        if !has_next {
            break;
        }
    }
    Ok(releases)
}

pub(super) fn manifest(
    release: &Release,
    read: &mut dyn FnMut(&str) -> Result<Box<dyn Read>>,
) -> Result<Option<ReleaseMetadata>> {
    let name = format!("redux-{}.json", platform()?);
    let mut bytes = Vec::new();
    download(read, asset(release, &name)?, &mut bytes, 65536, &mut |_| {})?;
    // An older launcher can skip manifest schemas and converter ABIs it cannot consume.
    let manifest: serde_json::Value = serde_json::from_slice(&bytes)?;
    if manifest["schema"].as_u64() != Some(1) || manifest["converter_abi"].as_u64() != Some(1) {
        return Ok(None);
    }
    let metadata: ReleaseMetadata = serde_json::from_value(manifest)?;
    ensure!(
        metadata.release_tag == release.tag_name,
        "Redux release manifest identity mismatch"
    );
    if validate(&metadata).is_err() || metadata.platform != platform()? {
        return Ok(None);
    }
    for file in &metadata.files {
        if !release.assets.iter().any(|a| a.name == file.asset_name) {
            return Ok(None);
        }
        let listed = asset(release, &file.asset_name)?;
        ensure!(
            listed.size == file.size
                && listed
                    .digest
                    .as_deref()
                    .and_then(|d| d.strip_prefix("sha256:"))
                    == Some(file.sha256.as_str()),
            "Redux package metadata disagrees with the GitHub asset: {}",
            file.asset_name
        );
    }
    Ok(Some(metadata))
}

fn reader(client: &Client) -> impl FnMut(&str) -> Result<Box<dyn Read>> + '_ {
    |url| Ok(Box::new(client.get(url).send()?.error_for_status()?))
}

fn published(feed: Vec<Release>) -> (Vec<Release>, Vec<PatchNote>) {
    let mut releases = ordered(feed.into_iter().filter(|r| !r.draft));
    let notes = releases
        .iter_mut()
        .map(|r| PatchNote {
            release: ReleaseChoice {
                tag: r.tag_name.clone(),
                prerelease: r.prerelease,
            },
            body: r.body.take().unwrap_or_default(),
        })
        .collect();
    (releases, notes)
}

pub fn smoke_patch_notes() -> Result<Vec<PatchNote>> {
    let releases: Vec<Release> = match std::env::var_os("CMZ_REDUX_SMOKE_RELEASES") {
        Some(path) => {
            let input = std::io::BufReader::new(File::open(path)?.take(PAGE_LIMIT));
            serde_json::from_reader(input)?
        }
        None => Vec::new(),
    };
    Ok(published(releases).1)
}

pub fn list_releases(on_notes: impl FnOnce(Vec<PatchNote>)) -> Result<Vec<ReleaseChoice>> {
    let client = client(Duration::from_secs(15))?;
    let (releases, notes) = published(release_feed(&client, None)?);
    // Publish the history before fetching manifests. Older or unavailable packages
    // still have useful notes, and a failed manifest can't hide the history.
    on_notes(notes);
    let name = format!("redux-{}.json", platform()?);
    let mut result = Vec::new();
    for release in releases.into_iter().filter(|r| eligible(r, None, &name)) {
        if manifest(&release, &mut reader(&client))?.is_some() {
            result.push(ReleaseChoice {
                tag: release.tag_name,
                prerelease: release.prerelease,
            });
        }
    }
    Ok(result)
}

fn compatible(
    client: &Client,
    releases: Vec<Release>,
    target: &ReleaseTarget,
) -> Result<(Release, ReleaseMetadata)> {
    for release in candidates(releases, Some(target))? {
        if let Some(metadata) = manifest(&release, &mut reader(client))? {
            return Ok((release, metadata));
        }
    }
    Err(NoCompatibleRelease(target.clone()).into())
}

pub(super) fn selected(target: &ReleaseTarget) -> Result<(Release, ReleaseMetadata)> {
    let client = client(Duration::from_secs(15))?;
    compatible(&client, release_feed(&client, Some(target))?, target)
}

pub(crate) fn resolve(target: &ReleaseTarget, installed: Option<&str>) -> Result<Selection> {
    let client = client(Duration::from_secs(15))?;
    let releases = release_feed(&client, Some(target))?;
    let installed_preview = releases.iter().any(|release| {
        Some(release.tag_name.as_str()) == installed && !release.draft && release.prerelease
    });
    let (release, metadata) = compatible(&client, releases, target)?;
    let candidate = ReleaseChoice {
        tag: release.tag_name.clone(),
        prerelease: release.prerelease,
    };
    Ok(match installed {
        Some(tag) if tag != candidate.tag && !candidate.supersedes(tag, installed_preview) => {
            Selection::pinned(tag.to_owned())
        }
        _ => Selection {
            tag: candidate.tag,
            resolved: Some(Box::new((release, metadata))),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_updates_only_move_forward_within_the_selected_channel() {
        let release_is_newer = |candidate: &str, installed: &str| {
            ReleaseChoice {
                tag: candidate.into(),
                prerelease: candidate.contains('-'),
            }
            .supersedes(installed, installed.contains('-'))
        };
        assert!(release_is_newer("v1.0.0-preview.10", "v1.0.0-preview.2"));
        assert!(release_is_newer("v0.2.0", "v0.2.0-preview.1"));
        assert!(release_is_newer("v0.2.1-preview.1", "v0.2.0"));
        assert!(release_is_newer("v1.0.0.1", "v1.0.0"));
        assert!(!release_is_newer("v1.0.0", "v1.0.0.0"));
        assert!(!release_is_newer("v1.0.0-preview.2", "v1.0.0-preview.10"));
        assert!(!release_is_newer("v1.0.0-preview.10", "v1.0.0"));
        assert!(!release_is_newer("v1.0.0", "custom"));
        let stable = ReleaseChoice {
            tag: "v0.2.0".into(),
            prerelease: false,
        };
        let preview = ReleaseChoice {
            tag: "v0.2.0.0".into(),
            prerelease: true,
        };
        assert!(stable.supersedes(&preview.tag, true));
        assert!(!preview.supersedes(&stable.tag, false));
        assert!(lookup_unavailable(&anyhow::Error::new(
            NoCompatibleRelease(ReleaseTarget::Stable)
        )));
        assert!(!lookup_unavailable(&anyhow::anyhow!("corrupt manifest")));
    }

    fn release(tag: &str, prerelease: bool) -> Release {
        Release {
            tag_name: tag.into(),
            body: None,
            draft: false,
            prerelease,
            assets: vec![Asset {
                name: format!("redux-{}.json", platform().unwrap()),
                browser_download_url: String::new(),
                size: 1,
                digest: None,
            }],
        }
    }

    fn tags(target: Option<&ReleaseTarget>) -> Vec<String> {
        let mut draft = release("v9.0.0", false);
        draft.draft = true;
        let mut wrong_platform = release("v8.0.0", false);
        wrong_platform.assets.clear();
        candidates(
            vec![
                draft,
                wrong_platform,
                release("v0.9.0", false),
                release("v0.10.0-preview.2", true),
                release("v0.10.0-preview.10", true),
                release("v0.11.0-preview.1", true),
                release("v0.10.0", false),
                release("v0.10.0.0", true),
                release("v0.10.0.2", false),
                release("v0.10.0", false),
                release("broken", false),
            ],
            target,
        )
        .unwrap()
        .into_iter()
        .map(|r| r.tag_name)
        .collect()
    }

    #[test]
    fn notes_include_unavailable_packages_but_exclude_drafts_and_duplicate_tags() {
        let mut draft = release("v1.0.0", false);
        draft.draft = true;
        let mut old = release("v0.2.0", false);
        old.assets.clear();
        old.body = Some("Original **release**.".into());
        let feed = vec![
            old,
            draft,
            release("bad-tag", false),
            release("v0.10.0-beta.2", true),
            release("v0.10.0-beta.10", true),
            release("v0.10.0-beta.2", true),
        ];
        let (releases, notes) = published(feed);
        let visible: Vec<_> = notes
            .iter()
            .map(|n| (n.release.tag.as_str(), n.release.prerelease))
            .collect();
        assert_eq!(
            visible,
            [
                ("v0.10.0-beta.10", true),
                ("v0.10.0-beta.2", true),
                ("v0.2.0", false)
            ]
        );
        assert_eq!(notes[2].body, "Original **release**.");
        assert_eq!(candidates(releases, None).unwrap().len(), 2);
    }

    #[test]
    #[ignore = "contacts the public CMZ Redux GitHub releases API and package manifests"]
    fn live_redux_patch_notes() {
        let mut notes = Vec::new();
        let catalog = list_releases(|entries| notes = entries);
        let tags: Vec<_> = notes.iter().map(|n| n.release.tag.as_str()).collect();
        println!("Redux patch notes: {tags:?}");
        assert!(notes.iter().any(|n| !n.body.trim().is_empty()));
        assert!(tags
            .windows(2)
            .all(|pair| version(pair[0]) >= version(pair[1])));
        for choice in catalog.unwrap() {
            assert!(tags.contains(&choice.tag.as_str()));
        }
    }

    #[test]
    fn channels_and_pins_filter_and_sort_by_version() {
        assert_eq!(
            tags(Some(&ReleaseTarget::Stable)),
            ["v0.10.0.2", "v0.10.0", "v0.9.0"]
        );
        assert_eq!(tags(Some(&ReleaseTarget::Preview)), tags(None));
        assert_eq!(
            tags(Some(&ReleaseTarget::Pinned("v0.9.0".into()))),
            ["v0.9.0"]
        );
        assert!(tags(Some(&ReleaseTarget::Pinned("v9.0.0".into()))).is_empty());
        assert_eq!(
            tags(None),
            [
                "v0.11.0-preview.1",
                "v0.10.0.2",
                "v0.10.0",
                "v0.10.0.0",
                "v0.10.0-preview.10",
                "v0.10.0-preview.2",
                "v0.9.0"
            ]
        );
    }

    #[test]
    fn rejects_malformed_release_versions() {
        for tag in [
            "v1.0",
            "v1.00.0",
            "v1.0.0.0.1",
            "v1.0.0-",
            "v1.0.0-preview..3",
            "../v1.0.0",
        ] {
            assert!(version(tag).is_none(), "{tag}");
        }
    }

    #[test]
    fn requests_each_page_from_the_same_feed() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/releases", server.local_addr().unwrap());
        let task = std::thread::spawn(move || {
            for page in 1..=2 {
                let (mut connection, _) = server.accept().unwrap();
                let mut request = String::new();
                std::io::BufRead::read_line(
                    &mut std::io::BufReader::new(&connection),
                    &mut request,
                )
                .unwrap();
                assert!(request.starts_with(&format!("GET /releases?per_page=25&page={page} ")));
                let body = format!(
                    r#"[{{"tag_name":"v1.0.{page}","draft":false,"prerelease":false,"assets":[]}}]"#
                );
                let link = if page == 1 {
                    "Link: <https://ignored.invalid/next>; rel=\"next\"\r\n"
                } else {
                    ""
                };
                write!(connection, "HTTP/1.1 200 OK\r\n{link}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let pages = release_pages(&client, &endpoint).unwrap();
        task.join().unwrap();
        assert_eq!(
            pages.into_iter().map(|r| r.tag_name).collect::<Vec<_>>(),
            ["v1.0.1", "v1.0.2"]
        );
    }
}
