//! Réglages et clés API. Tout reste dans ~/.config/loba, ou AppData sur Windows, lisible par l'utilisateur seul.

use crate::{providers::Kind, voices::Access};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::{fs, io::Write, path::PathBuf};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ApiKey {
    pub name: String,
    pub provider: Kind,
    pub key: String,
    /// Modèle de texte choisi par l'utilisateur, à la place du modèle par défaut.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Adresse du service, quand le fournisseur en a plusieurs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// Voix de Mistral ouvertes à cette clé. Vide avant la première vérification.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voices: Option<Access>,
}

/// `LOBA_API_URL` permet de tester l'application avec un faux serveur local.
pub fn base(kind: Kind, chosen: Option<&str>) -> String {
    match std::env::var("LOBA_API_URL") {
        Ok(url) => format!("{url}/{kind:?}").to_lowercase(),
        Err(_) => chosen.unwrap_or(kind.bases()[0]).to_string(),
    }
}

impl ApiKey {
    pub fn base(&self) -> String {
        base(self.provider, self.base.as_deref())
    }

    /// Version affichable : la clé complète ne revient jamais à l'écran.
    pub fn masked(&self) -> String {
        let chars: Vec<char> = self.key.chars().collect();
        if chars.len() < 12 {
            return "••••••••".into();
        }
        let head: String = chars[..4].iter().collect();
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("{head}••••••••{tail}")
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Ancien réglage : la clé utilisée. L'ordre de la liste le remplace.
    #[serde(skip_serializing)]
    pub active: usize,
    pub text_model: String,
    pub tts_model: String,
    pub transcribe_model: String,
    pub mistral_tts_model: String,
    pub mistral_transcribe_model: String,
    /// Attendre la vraie voix des personnages principaux, sans voix provisoire.
    pub wait_for_voice: bool,
    /// Volume du son d'origine pendant que la voix française parle (0 à 1).
    pub duck_level: f32,
    /// Volume du lecteur, de 0 à 1.
    pub volume: f32,
    /// Lumière autour de la vidéo dans le lecteur.
    pub ambience: bool,
    pub subtitles: bool,
    /// Chercher une nouvelle version au démarrage.
    pub check_updates: bool,
    pub keys: Vec<ApiKey>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            active: 0,
            text_model: "gemini-3.8-flash".into(),
            tts_model: "gemini-3.8-flash-tts".into(),
            transcribe_model: "gemini-transcribe-1".into(),
            mistral_tts_model: "voxtral-mini-tts-3-0".into(),
            mistral_transcribe_model: "voxtral-small-transcribe-3-0".into(),
            wait_for_voice: false,
            duck_level: 0.25,
            volume: 1.0,
            ambience: true,
            subtitles: true,
            check_updates: true,
            keys: Vec::new(),
        }
    }
}

fn path() -> PathBuf {
    crate::platform::config_dir().join("config.toml")
}

impl Config {
    pub fn load() -> Result<Self> {
        let path = path();
        match fs::read_to_string(&path) {
            Ok(text) => {
                let mut config: Self = toml::from_str(&text)
                    .with_context(|| format!("Le fichier de réglages est abîmé : {}", path.display()))?;
                let first = std::mem::take(&mut config.active);
                if first < config.keys.len() {
                    config.keys[..=first].rotate_right(1);
                }
                Ok(config)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).context("Impossible de lire les réglages"),
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = path();
        let dir = path.parent().expect("le chemin a un dossier");
        fs::create_dir_all(dir)?;
        let tmp = path.with_extension("tmp");
        // Un ancien fichier temporaire garderait ses propres droits.
        let _ = fs::remove_file(&tmp);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        // Sur Windows, le dossier AppData est déjà fermé aux autres utilisateurs.
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&tmp)?;
        file.write_all(toml::to_string_pretty(self)?.as_bytes())?;
        file.sync_all()?;
        fs::rename(tmp, path).context("Impossible d'enregistrer les réglages")
    }

    /// Voix de Mistral utilisables. Marie marche dans toutes les versions : c'est le choix sûr.
    pub fn mistral_access(&self) -> Access {
        let keys = self.keys.iter().filter(|k| k.provider == Kind::Mistral);
        keys.map(|k| k.voices.unwrap_or(Access::Marie)).max().unwrap_or(Access::Closed)
    }

    pub fn has(&self, kind: Kind) -> bool {
        self.keys.iter().any(|k| k.provider == kind)
    }

    /// Range la clé après les autres clés du même fournisseur. Renvoie sa place.
    pub fn add_key(&mut self, provider: Kind, name: &str, key: &str, model: &str) -> usize {
        let count = self.keys.iter().filter(|k| k.provider == provider).count();
        let name = match name.trim() {
            "" => format!("Clé {}", count + 1),
            n => n.to_string(),
        };
        let model = Some(model.trim().to_string()).filter(|m| !m.is_empty());
        let key = ApiKey { name, provider, key: key.trim().into(), model, base: None, voices: None };
        let at = self.keys.iter().rposition(|k| k.provider == provider).map_or(self.keys.len(), |i| i + 1);
        self.keys.insert(at, key);
        at
    }

    pub fn raise_key(&mut self, index: usize) {
        if index > 0 && index < self.keys.len() {
            self.keys.swap(index, index - 1);
        }
    }

    pub fn remove_key(&mut self, index: usize) {
        if index < self.keys.len() {
            self.keys.remove(index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_of_one_provider_stay_together() {
        let mut c = Config::default();
        c.add_key(Kind::Google, "", "a", "");
        c.add_key(Kind::Mistral, "", "b", "");
        assert_eq!(c.add_key(Kind::Google, "", "c", ""), 1);
        c.raise_key(2);
        let order: String = c.keys.iter().map(|k| k.key.as_str()).collect();
        assert_eq!(order, "abc");
        assert_eq!(c.keys[2].name, "Clé 2");
    }

    #[test]
    fn old_settings_still_open() {
        let old = "active = 1\n[[keys]]\nname = \"x\"\nkey = \"k\"\n";
        let c: Config = toml::from_str(old).unwrap();
        assert!(c.keys[0].provider == Kind::Google);
        assert!(!toml::to_string(&c).unwrap().contains("active"));
    }
}
