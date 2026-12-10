use super::files;
use anyhow::{ensure, Context, Result};
use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};
use winreg::{
    enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WOW64_64KEY, KEY_WRITE},
    RegKey,
};

#[derive(Clone)]
pub(super) struct Setup {
    product: &'static str,
    title: &'static str,
    uninstaller: PathBuf,
    menu: PathBuf,
    desktop: PathBuf,
}

impl Setup {
    pub(super) fn from_args(args: &mut impl Iterator<Item = OsString>) -> Result<Self> {
        let (product, title) = match args.next().as_deref().and_then(|s| s.to_str()) {
            Some("CMLauncher") => ("CMLauncher", "CMLauncher"),
            Some("CMLauncherInstallerValidation") => (
                "CMLauncherInstallerValidation",
                "CMLauncher Installer Validation",
            ),
            _ => anyhow::bail!("Invalid CMLauncher setup product."),
        };
        let uninstaller = PathBuf::from(args.next().context("Missing Windows uninstaller")?);
        let name = format!("{title}.lnk");
        let menu = PathBuf::from(args.next().context("Missing Start menu directory")?).join(&name);
        let desktop = PathBuf::from(args.next().context("Missing Desktop directory")?).join(name);
        ensure!(
            uninstaller.is_absolute() && menu.is_absolute() && desktop.is_absolute(),
            "Invalid Windows setup paths."
        );
        Ok(Self {
            product,
            title,
            uninstaller,
            menu,
            desktop,
        })
    }

    fn product_key(&self) -> String {
        format!(r"Software\{}", self.product)
    }

    fn uninstall_key(&self) -> String {
        format!(
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{}",
            self.product
        )
    }

    pub(super) fn registered(&self) -> Result<Option<PathBuf>> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        match hkcu
            .open_subkey_with_flags(self.product_key(), KEY_READ | KEY_WOW64_64KEY)
            .and_then(|key| key.get_value::<String, _>("InstallDir"))
        {
            Ok(path) => Ok(Some(PathBuf::from(path))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub(super) fn registered_version(&self) -> Option<String> {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(self.uninstall_key(), KEY_READ | KEY_WOW64_64KEY)
            .ok()?
            .get_value("DisplayVersion")
            .ok()
    }

    pub(super) fn default_folder(&self) -> Result<PathBuf> {
        Ok(files::destination()?.with_file_name(self.product))
    }

    pub(super) fn register(&self, target: &Path, version: &str, desktop: bool) -> Result<()> {
        let mut shortcuts = vec![self.menu.clone()];
        if desktop || files::owns_shortcut(target, &self.desktop)? {
            shortcuts.push(self.desktop.clone());
        }
        files::windows_shortcuts(target, &shortcuts)?;
        let uninstall = target.join("Uninstall.exe");
        crate::redux_app::atomic_write(&uninstall, &fs::read(&self.uninstaller)?, false)?;
        let target = target
            .to_str()
            .context("The installation folder is not Unicode")?;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (product, _) =
            hkcu.create_subkey_with_flags(self.product_key(), KEY_WRITE | KEY_WOW64_64KEY)?;
        product.set_value("InstallDir", &target)?;
        let (entry, _) =
            hkcu.create_subkey_with_flags(self.uninstall_key(), KEY_WRITE | KEY_WOW64_64KEY)?;
        entry.set_value("DisplayName", &self.title)?;
        entry.set_value("DisplayVersion", &version)?;
        entry.set_value("Publisher", &"CMLauncher")?;
        entry.set_value("InstallLocation", &target)?;
        entry.set_value("UninstallString", &format!("\"{}\"", uninstall.display()))?;
        entry.set_value("NoModify", &1_u32)?;
        entry.set_value("NoRepair", &1_u32)?;
        Ok(())
    }

    pub(super) fn unregister(&self, target: &Path) -> Result<()> {
        if self.registered()?.as_deref() == Some(target) {
            let uninstaller = target.join("Uninstall.exe");
            launcher_core::ensure_no_links(&uninstaller)?;
            match fs::remove_file(&uninstaller) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
            let hkcu = RegKey::predef(HKEY_CURRENT_USER);
            for key in [self.uninstall_key(), self.product_key()] {
                match hkcu.delete_subkey_with_flags(key, KEY_WOW64_64KEY) {
                    Ok(()) => (),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    Err(e) => return Err(e.into()),
                }
            }
        }
        Ok(())
    }
}
