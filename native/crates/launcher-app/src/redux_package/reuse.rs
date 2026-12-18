//! A receipt is a hint. Only a complete match against the new release's
//! independently checked size and SHA-256 can replace a network transfer.
use super::{hash_valid, no_links, platform, read_receipt, validate, PackageFile, Receipt};
use anyhow::Result;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
};

pub(super) struct Sources(Vec<(PathBuf, Receipt)>);

impl Sources {
    pub(super) fn discover(library: &Path, preferred: &Path) -> Self {
        let mut roots = vec![preferred.to_owned(), library.join("package")];
        let versions = library.join("packages");
        if no_links(&versions).is_ok() {
            if let Ok(entries) = fs::read_dir(versions) {
                for item in entries.flatten() {
                    if item.file_name().to_str().is_some_and(hash_valid) && item.path() != preferred
                    {
                        roots.push(item.path());
                    }
                }
            }
        }
        let packages = roots
            .into_iter()
            .filter_map(|root| {
                let r = read_receipt(&root).ok()??;
                if validate(&r.metadata).is_err() || r.metadata.platform != platform().ok()? {
                    return None;
                }
                let dir = root.join(&r.directory);
                no_links(&dir).ok()?;
                Some((dir, r))
            })
            .collect();
        Self(packages)
    }

    pub(super) fn copy(&self, file: &PackageFile, output: &mut File) -> Result<bool> {
        for (dir, record) in &self.0 {
            if !record.metadata.files.iter().any(|old| {
                old.path == file.path && old.size == file.size && old.sha256 == file.sha256
            }) {
                continue;
            }
            let path = dir.join(&file.path);
            if no_links(&path).is_err()
                || !fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() == file.size)
            {
                continue;
            }
            let Ok(mut input) = File::open(path) else {
                continue;
            };
            // Never hardlink a DLL or executable. A damaged new package
            // must not mutate a previous release or its rollback path.
            let mut hash = Sha256::new();
            let mut remaining = file.size;
            let mut buf = [0; 65536];
            while remaining > 0 {
                let limit = remaining.min(buf.len() as u64) as usize;
                let Ok(n) = input.read(&mut buf[..limit]) else {
                    break;
                };
                if n == 0 {
                    break;
                }
                output.write_all(&buf[..n])?;
                hash.update(&buf[..n]);
                remaining -= n as u64;
            }
            if remaining == 0 && format!("{:x}", hash.finalize()) == file.sha256 {
                return Ok(true);
            }
            output.set_len(0)?;
            output.rewind()?;
        }
        Ok(false)
    }
}
