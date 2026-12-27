//! Mises à jour : cherche la dernière version publiée sur GitHub, la vérifie et l'installe.

use crate::{gemini::http, task::Task};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

/// Le Play Store interdit à une app de proposer une mise à jour venue d'ailleurs.
pub const PLAY: bool = option_env!("LOBA_PLAY").is_some();
const REPO: &str = "like2300/loba-app";
const PROGRAM: &str = "/usr/bin/loba";

#[derive(Clone, Debug, Deserialize)]
pub struct Release {
    tag_name: String,
    /// Page de la version, pour les systèmes sans installation automatique.
    pub html_url: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Clone, Debug, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    /// « sha256:… », calculé par GitHub à l'envoi du fichier.
    digest: Option<String>,
}

fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.trim_start_matches('v').split('.').map(|p| p.parse().ok());
    let found = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(found)
}

fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((numbers(candidate), numbers(current)), (Some(a), Some(b)) if a > b)
}

/// `LOBA_UPDATE_URL` permet de tester avec un faux serveur local.
fn latest_url() -> String {
    std::env::var("LOBA_UPDATE_URL")
        .unwrap_or_else(|_| format!("https://api.github.com/repos/{REPO}/releases/latest"))
}

/// Dernière version, si elle est plus récente que celle-ci.
pub fn check() -> Result<Option<Release>> {
    let mut res = http(Duration::from_secs(20))
        .get(latest_url())
        .header("accept", "application/vnd.github+json")
        .call()?;
    match res.status().as_u16() {
        200 => {}
        // Aucune version publiée.
        404 => return Ok(None),
        code => bail!("GitHub a répondu {code}."),
    }
    let release: Release = res.body_mut().read_json()?;
    Ok(is_newer(&release.tag_name, env!("CARGO_PKG_VERSION")).then_some(release))
}

/// Vrai si Loba vient du paquet .deb : lui seul s'installe automatiquement.
fn from_package() -> bool {
    Command::new("dpkg-query")
        .args(["-S", PROGRAM])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

impl Release {
    pub fn version(&self) -> &str {
        self.tag_name.trim_start_matches('v')
    }

    fn package(&self) -> Option<&Asset> {
        let arch = match std::env::consts::ARCH {
            "x86_64" => "amd64",
            "aarch64" => "arm64",
            other => other,
        };
        let name = format!("loba_{}_{arch}.deb", self.version());
        self.assets.iter().find(|a| a.name == name)
    }

    pub fn can_install(&self) -> bool {
        self.package().is_some() && from_package()
    }

    /// Télécharge le paquet, le vérifie, puis demande le mot de passe du système pour l'installer.
    pub fn install(&self, task: &Task) -> Result<()> {
        let asset = self.package().context("Cette version n'a pas de paquet pour cet ordinateur.")?;
        let dir = crate::platform::cache_dir().join("mise-a-jour");
        // Un ancien paquet ne sert plus.
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        let file = dir.join(&asset.name);
        let result = asset.download(&file, task).and_then(|()| {
            task.progress("Installation", 1.0);
            install_package(&file)
        });
        let _ = fs::remove_dir_all(&dir);
        result
    }
}

impl Asset {
    fn download(&self, file: &Path, task: &Task) -> Result<()> {
        let expected = self
            .digest
            .as_deref()
            .and_then(|d| d.strip_prefix("sha256:"))
            .context("GitHub ne donne pas l'empreinte du paquet. Loba ne l'installe pas.")?;
        let mut res = http(Duration::from_secs(1800))
            .get(&self.browser_download_url)
            .call()
            .context("Téléchargement impossible. Vérifiez Internet.")?;
        ensure!(res.status() == 200, "GitHub a répondu {}.", res.status());
        let mut reader = res.body_mut().with_config().limit(self.size + 1).reader();
        let mut out = fs::File::create(file)?;
        let mut hash = Sha256::new();
        let mut buffer = vec![0; 64 * 1024];
        let mut read = 0;
        loop {
            let n = reader.read(&mut buffer).context("Le téléchargement s'est arrêté.")?;
            if n == 0 {
                break;
            }
            out.write_all(&buffer[..n])?;
            hash.update(&buffer[..n]);
            read += n as u64;
            task.progress("Téléchargement", read as f32 / self.size.max(1) as f32);
        }
        let found: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        ensure!(found.eq_ignore_ascii_case(expected), "Le paquet reçu est abîmé. Réessayez.");
        Ok(())
    }
}

fn install_package(file: &Path) -> Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_newer_version_counts() {
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(!is_newer("v0.4.1", "0.4.1"));
        assert!(!is_newer("v0.4.0", "0.4.1"));
        assert!(!is_newer("voix-2", "0.4.1"));
        assert!(!is_newer("v1.0.0-beta", "0.4.1"));
    }

    #[test]
    fn reads_a_github_release() {
        let text = r#"{"tag_name":"v9.1.0","html_url":"https://x","assets":[
            {"name":"autre.txt","browser_download_url":"https://x/a","size":1,"digest":null},
            {"name":"loba_9.1.0_amd64.deb","browser_download_url":"https://x/b","size":2,"digest":"sha256:00"},
            {"name":"loba_9.1.0_arm64.deb","browser_download_url":"https://x/c","size":2,"digest":"sha256:00"}]}"#;
        let release: Release = serde_json::from_str(text).unwrap();
        assert_eq!(release.version(), "9.1.0");
        assert!(release.package().unwrap().name.ends_with(".deb"));
    }
}
