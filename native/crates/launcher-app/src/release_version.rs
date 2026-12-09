//! Published release tags use either three or four numeric components and an optional prerelease.
use semver::Prerelease;

#[derive(Ord, PartialOrd, Eq, PartialEq, Debug)]
pub(crate) struct Version([u64; 4], Prerelease);

impl Version {
    pub(crate) fn is_prerelease(&self) -> bool {
        !self.1.is_empty()
    }
}

pub(crate) fn parse(tag: &str) -> Option<Version> {
    if tag.len() > 96 {
        return None;
    }
    let raw = tag.strip_prefix('v').unwrap_or(tag);
    let (core, suffix) = raw.split_once('-').unwrap_or((raw, ""));
    let parts: Vec<_> = core.split('.').collect();
    if !(3..=4).contains(&parts.len()) {
        return None;
    }
    let mut fields = [0; 4];
    for (index, part) in parts.into_iter().enumerate() {
        if part.is_empty()
            || part.starts_with('0') && part.len() > 1
            || !part.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        fields[index] = part.parse().ok()?;
    }
    if raw.contains('-') && suffix.is_empty() {
        return None;
    }
    Some(Version(fields, Prerelease::new(suffix).ok()?))
}
