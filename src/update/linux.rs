//! Paquet .deb, installé par apt avec le mot de passe du système.

use anyhow::{Context, Result, bail};
use std::{
    path::Path,
    process::{Command, Stdio},
};

const PROGRAM: &str = "/usr/bin/loba";

pub fn name(version: &str) -> String {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    };
    format!("loba_{version}_{arch}.deb")
}

/// Vrai si Loba vient du paquet .deb : lui seul s'installe automatiquement.
pub fn installed() -> bool {
    Command::new("dpkg-query")
        .args(["-S", PROGRAM])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn install(file: &Path) -> Result<()> {
    let result = Command::new("pkexec")
        .args(["apt-get", "install", "-y", "-q", "-o", "DPkg::Lock::Timeout=60"])
        .arg(file)
        .stdin(Stdio::null())
        .output()
        .context("L'outil « pkexec » manque. Installez le paquet à la main.")?;
    match result.status.code() {
        Some(0) => Ok(()),
        // pkexec : fenêtre fermée, ou mot de passe refusé.
        Some(126 | 127) => bail!("Installation annulée : le mot de passe n'a pas été donné."),
        _ => {
            let text = String::from_utf8_lossy(&result.stderr);
            let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("raison inconnue");
            bail!("L'installation a échoué : {last}")
        }
    }
}

/// Lance la nouvelle version. L'appelant ferme ensuite celle-ci.
pub fn restart() -> Result<()> {
    Command::new(PROGRAM).spawn().context("Impossible de relancer Loba. Ouvrez-le depuis le menu.")?;
    Ok(())
}
