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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseChoice {
    pub tag: String,
    pub prerelease: bool,
}

fn eligible(release: &Release, target: Option<&ReleaseTarget>, manifest_name: &str) -> bool {
    !release.draft
        && simple_name(&release.tag_name)
        && release.assets.iter().any(|a| a.name == manifest_name)
        && match target {
            Some(ReleaseTarget::Stable) => !release.prerelease,
            Some(ReleaseTarget::Preview) => release.prerelease,
            Some(ReleaseTarget::Pinned(tag)) => release.tag_name == *tag,
            None => true,
        }
}

pub fn release_is_newer(candidate: &str, installed: &str) -> bool {
    matches!((version(candidate), version(installed)), (Some(new), Some(old)) if new > old)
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
                "No compatible preview CMZ Redux release is available for this platform yet.",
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
    let mut candidates: Vec<_> = releases
        .into_iter()
        .filter(|r| eligible(r, target, &name))
        .filter_map(|r| version(&r.tag_name).map(|v| (v, r)))
        .collect();
    candidates.sort_by(|(a, ar), (b, br)| b.cmp(a).then_with(|| br.tag_name.cmp(&ar.tag_name)));
    candidates.dedup_by(|a, b| a.1.tag_name == b.1.tag_name);
    Ok(candidates.into_iter().map(|(_, release)| release).collect())
}

pub(super) fn client(timeout: Duration) -> Result<Client> {
    Ok(Client::builder()
        .user_agent("Catapult-Redux-installer/2")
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

pub fn list_releases() -> Result<Vec<ReleaseChoice>> {
    let client = client(Duration::from_secs(15))?;
    let mut result = Vec::new();
    for release in candidates(release_feed(&client, None)?, None)? {
        if manifest(&release, &mut reader(&client))?.is_some() {
            result.push(ReleaseChoice {
                tag: release.tag_name,
                prerelease: release.prerelease,
            });
        }
    }
    Ok(result)
}

pub(super) fn selected(target: &ReleaseTarget) -> Result<(Release, ReleaseMetadata)> {
    let client = client(Duration::from_secs(15))?;
    for release in candidates(release_feed(&client, Some(target))?, Some(target))? {
        if let Some(metadata) = manifest(&release, &mut reader(&client))? {
            return Ok((release, metadata));
        }
    }
    Err(NoCompatibleRelease(target.clone()).into())
}

pub fn resolve(target: &ReleaseTarget) -> Result<String> {
    Ok(selected(target)?.0.tag_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_updates_only_move_forward_within_the_selected_channel() {
        assert!(release_is_newer("v1.0.0-preview.10", "v1.0.0-preview.2"));
        assert!(release_is_newer("v1.0.0.1", "v1.0.0"));
        assert!(!release_is_newer("v1.0.0", "v1.0.0.0"));
        assert!(!release_is_newer("v1.0.0-preview.2", "v1.0.0-preview.10"));
        assert!(!release_is_newer("v1.0.0-preview.10", "v1.0.0"));
        assert!(!release_is_newer("v1.0.0", "custom"));
        assert!(lookup_unavailable(&anyhow::Error::new(
            NoCompatibleRelease(ReleaseTarget::Stable)
        )));
        assert!(!lookup_unavailable(&anyhow::anyhow!("corrupt manifest")));
    }

    fn release(tag: &str, prerelease: bool) -> Release {
        Release {
            tag_name: tag.into(),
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
                release("v0.10.0", false),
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
    fn channels_and_pins_filter_and_sort_by_version() {
        assert_eq!(
            tags(Some(&ReleaseTarget::Stable)),
            ["v0.10.0.2", "v0.10.0", "v0.9.0"]
        );
        assert_eq!(
            tags(Some(&ReleaseTarget::Preview)),
            ["v0.10.0-preview.10", "v0.10.0-preview.2"]
        );
        assert_eq!(
            tags(Some(&ReleaseTarget::Pinned("v0.9.0".into()))),
            ["v0.9.0"]
        );
        assert!(tags(Some(&ReleaseTarget::Pinned("v9.0.0".into()))).is_empty());
        assert_eq!(
            tags(None),
            [
                "v0.10.0.2",
                "v0.10.0",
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
