//! CMLauncher's side of CMZ Redux's version 1 C interface.
use super::Progress;
use crate::redux_package::VerifiedPackage;
use anyhow::{bail, ensure, Context, Result};
use libloading::Library;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    ffi::c_void,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

type Callback = unsafe extern "C" fn(*mut c_void, *const u8, usize);
type Run =
    unsafe extern "C" fn(*const u8, usize, Option<Callback>, *mut c_void, *mut u8, usize) -> i32;

pub(super) struct Converter {
    run: Run,
    pub recipe: String,
    pub cache_checks: bool,
}

impl Converter {
    /// Only load a package after redux_package::verify has authenticated its contents.
    pub fn open(package: &VerifiedPackage) -> Result<Self> {
        // Graphics runtimes can start threads or register callbacks. Keep each immutable
        // release library loaded for the process lifetime, including between installations.
        static LIBRARIES: OnceLock<Mutex<HashMap<PathBuf, &'static Library>>> = OnceLock::new();
        let path = package
            .converter_library
            .canonicalize()
            .context("Locate the Redux converter")?;
        let mut libraries = LIBRARIES
            .get_or_init(Default::default)
            .lock()
            .map_err(|_| anyhow::anyhow!("Redux converter lock failed"))?;
        let lib = if let Some(lib) = libraries.get(&path) {
            *lib
        } else {
            // On Windows search sibling DLLs and the system directory, excluding the CWD.
            #[cfg(windows)]
            let lib: Library =
                unsafe { libloading::os::windows::Library::load_with_flags(&path, 0x100 | 0x800) }?
                    .into();
            #[cfg(not(windows))]
            let lib = unsafe { Library::new(&path) }?;
            let lib: &'static Library = Box::leak(Box::new(lib));
            libraries.insert(path, lib);
            lib
        };
        // SAFETY: the verified release implements the signatures in cmz_prepare.h.
        unsafe {
            let abi = lib.get::<unsafe extern "C" fn() -> u32>(b"cmz_prepare_abi_version")?();
            ensure!(
                abi == 1,
                "Update CMLauncher to use Redux converter ABI {abi}."
            );
            let format = lib.get::<unsafe extern "C" fn() -> u32>(b"cmz_prepare_asset_format")?();
            ensure!(
                format == package.metadata.asset_format,
                "The Redux package and converter disagree on asset format."
            );
            let mut recipe = [0u8; 65];
            let len = lib
                .get::<unsafe extern "C" fn(*mut u8, usize) -> usize>(b"cmz_prepare_recipe_v1")?(
                recipe.as_mut_ptr(),
                recipe.len(),
            );
            ensure!(
                len == 65 && recipe[64] == 0 && recipe[..64].iter().all(u8::is_ascii_hexdigit),
                "Invalid Redux converter recipe."
            );
            Ok(Self {
                run: *lib.get::<Run>(b"cmz_prepare_run_v1")?,
                cache_checks: lib.get::<unsafe extern "C" fn() -> u32>(b"cmz_prepare_cache_version")
                    .is_ok_and(|version| version() == 1),
                recipe: std::str::from_utf8(&recipe[..64])?.into(),
            })
        }
    }

    pub fn verify(
        &self,
        content: &Path,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Option<String>> {
        self.call(
            json!({"operation":"verify","content":utf8(content)?}),
            progress,
        )
    }

    pub fn current(&self, out: &Path, progress: &mut dyn FnMut(Progress)) -> bool {
        if !self.cache_checks {
            return true;
        }
        let Ok(path) = utf8(out) else { return false };
        progress(Progress::waiting("Checking cached Redux assets"));
        self.call(json!({"operation":"check_bundle","output":path}), progress)
            .is_ok_and(|mismatch| mismatch.is_none())
    }

    pub fn prepare(
        &self,
        content: &Path,
        out: &Path,
        seeds: &[PathBuf],
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Option<String>> {
        let mut req = json!({"operation":"prepare","content":utf8(content)?,"output":utf8(out)?});
        if let Some((seed, others)) = seeds.split_first() {
            req["seed"] = Value::String(utf8(seed)?.to_owned());
            if self.cache_checks {
                let mut extra = Vec::new();
                let mut bytes = serde_json::to_vec(&req)?.len() + 32;
                for path in others.iter().take(16).filter_map(|p| p.to_str()) {
                    bytes += serde_json::to_vec(path)?.len() + 1;
                    if bytes > 64 * 1024 { break; }
                    extra.push(path);
                }
                req["seeds"] = json!(extra);
            }
        }
        // Preparation verifies the original files before conversion. Only
        // recheck a failed call to distinguish an unreadable candidate
        // from a conversion error, which must never trigger a download.
        match self.call(req, progress) {
            Err(error) => match self.verify(content, progress) {
                Ok(None) => Err(error),
                Ok(mismatch) => Ok(mismatch),
                Err(source) => Ok(Some(format!("{source:#}"))),
            },
            result => result,
        }
    }

    fn call(&self, request: Value, progress: &mut dyn FnMut(Progress)) -> Result<Option<String>> {
        let request = serde_json::to_vec(&request)?;
        let mut error = vec![0u8; 4096];
        let mut ctx = CallbackContext {
            progress,
            mismatch: None,
            failed: false,
        };
        // The call is synchronous. All buffers and the callback borrow outlive it.
        let status = unsafe {
            (self.run)(
                request.as_ptr(),
                request.len(),
                Some(event),
                (&mut ctx as *mut CallbackContext<'_>).cast(),
                error.as_mut_ptr(),
                error.len(),
            )
        };
        ensure!(
            !ctx.failed,
            "Could not read progress from the Redux converter."
        );
        let end = error.iter().position(|b| *b == 0).unwrap_or(error.len());
        let message = String::from_utf8_lossy(&error[..end]);
        match status {
            0 => Ok(None),
            1 => Ok(Some(ctx.mismatch.unwrap_or_else(|| message.into_owned()))),
            _ => bail!("Redux converter: {message}"),
        }
    }
}

fn utf8(path: &Path) -> Result<&str> {
    path.to_str()
        .context("The Redux converter requires a UTF-8 folder name")
}

struct CallbackContext<'a> {
    progress: &'a mut dyn FnMut(Progress),
    mismatch: Option<String>,
    failed: bool,
}

unsafe extern "C" fn event(context: *mut c_void, bytes: *const u8, len: usize) {
    let ctx = unsafe { &mut *context.cast::<CallbackContext<'_>>() };
    // No Rust panic may cross a C callback boundary.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
        ensure!(
            !bytes.is_null() && len <= 1024 * 1024,
            "Invalid converter event"
        );
        let v: Value = serde_json::from_slice(unsafe { std::slice::from_raw_parts(bytes, len) })?;
        match v["type"].as_str() {
            Some("progress") => {
                let name = v["name"].as_str().context("Missing progress label")?;
                let step = v["step"].as_u64().context("Missing converter step")?;
                let steps = v["steps"]
                    .as_u64()
                    .context("Missing converter step count")?;
                let detail = v["detail"]
                    .as_array()
                    .and_then(|d| Some((d.first()?.as_u64()?, d.get(1)?.as_u64()?)));
                let fraction = detail
                    .filter(|(_, t)| *t > 0)
                    .map_or(0., |(n, t)| n.min(t) as f32 / t as f32);
                let progress = ((step.saturating_sub(1) as f32 + fraction) / steps.max(1) as f32)
                    .clamp(0., 1.);
                (ctx.progress)(Progress {
                    label: format!("{name} ({step}/{steps})"),
                    fraction: Some(progress),
                });
            }
            Some("verification") if v["ok"] == false => {
                let mut errors = Vec::new();
                for (key, label) in [
                    ("missing", "missing"),
                    ("mismatched", "changed"),
                    ("unexpected", "extra"),
                ] {
                    let count = v[format!("{key}_count")].as_u64().unwrap_or(0);
                    if count > 0 {
                        let sample = v[key]
                            .as_array()
                            .and_then(|a| a.first())
                            .and_then(Value::as_str)
                            .unwrap_or("unknown file");
                        errors.push(format!("{count} {label} (including {sample})"));
                    }
                }
                ctx.mismatch = Some(errors.join(", "));
            }
            _ => {}
        }
        Ok(())
    }));
    if !matches!(result, Ok(Ok(()))) {
        ctx.failed = true;
    }
}
