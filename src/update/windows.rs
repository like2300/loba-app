//! Installateur Windows. Un programme ouvert ne peut pas être remplacé : l'installation attend la relance.

use crate::platform;
use anyhow::{Context, Result};
use std::{fs, path::{Path, PathBuf}, process::Command};

pub fn name(version: &str) -> String {
    format!("loba_{version}_windows.exe")
}

/// Vrai si l'installateur a mis Loba en place : il laisse son programme de retrait à côté.
pub fn installed() -> bool {
    platform::beside_program("unins000.exe").is_some()
}

fn waiting() -> PathBuf {
    platform::cache_dir().join("loba-installateur.exe")
}

/// Garde l'installateur vérifié jusqu'à la relance.
pub fn install(file: &Path) -> Result<()> {
    fs::rename(file, waiting()).context("Impossible de garder l'installateur")
}

/// Lance l'installateur. L'appelant ferme ensuite Loba. L'installateur ouvre la nouvelle version à la fin.
pub fn restart() -> Result<()> {
    Command::new(waiting())
        .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/FORCECLOSEAPPLICATIONS", "/RELANCER=1"])
        .spawn()
        .context("Impossible de lancer l'installateur. Téléchargez-le sur le site de Loba.")?;
    Ok(())
}
