//! Catalogue des voix Gemini, Mistral et des voix locales Supertonic.

use crate::{task::Task, wav::Clip};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sherpa_onnx::{GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsSupertonicModelConfig};
use std::{collections::BTreeMap, fs, io::Read, path::PathBuf, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Gender {
    Female,
    Male,
}

pub struct Voice {
    /// Identifiant stable : `gemini:Kore`, `mistral:voice_592` ou `local:f1:+`.
    pub id: String,
    pub label: String,
    pub gender: Gender,
    pub young: bool,
}

use Gender::{Female as F, Male as M};

/// Nom, genre, voix jeune, description. L'ordre donne la préférence d'attribution.
const GEMINI: [(&str, Gender, bool, &str); 30] = [
    ("Leda", F, true, "jeune"),
    ("Kore", F, false, "ferme"),
    ("Laomedeia", F, true, "enjouée"),
    ("Aoede", F, false, "légère"),
    ("Zephyr", F, true, "claire"),
    ("Despina", F, false, "douce"),
    ("Autonoe", F, true, "vive"),
    ("Sulafat", F, false, "chaude"),
    ("Achernar", F, true, "tendre"),
    ("Callirrhoe", F, false, "détendue"),
    ("Erinome", F, false, "nette"),
    ("Vindemiatrix", F, false, "gentille"),
    ("Pulcherrima", F, false, "directe"),
    ("Gacrux", F, false, "mûre"),
    ("Puck", M, true, "enjouée"),
    ("Orus", M, false, "ferme"),
    ("Fenrir", M, true, "excitée"),
    ("Charon", M, false, "posée"),
    ("Sadachbia", M, true, "animée"),
    ("Iapetus", M, false, "nette"),
    ("Zubenelgenubi", M, true, "décontractée"),
    ("Algieba", M, false, "douce"),
    ("Achird", M, true, "amicale"),
    ("Enceladus", M, false, "soufflée"),
    ("Umbriel", M, false, "détendue"),
    ("Alnilam", M, false, "décidée"),
    ("Schedar", M, false, "égale"),
    ("Rasalgethi", M, false, "informative"),
    ("Sadaltager", M, false, "savante"),
    ("Algenib", M, false, "rauque"),
];

/// Voix françaises de Mistral : numéro, genre, nom.
const MISTRAL: [(&str, Gender, &str); 6] = [
    ("voice_592", F, "Marie"),
    ("voice_3159", M, "Julien"),
    ("voice_3137", F, "Manon"),
    ("voice_3161", M, "Baptiste"),
    ("voice_589", F, "Léa"),
    ("voice_3141", F, "Camille"),
];

/// Marie, seule voix française de la version 2 de Mistral.
const MARIE: [(&str, &str); 6] = [
    ("fr_marie_neutral", "neutre"),
    ("fr_marie_happy", "joyeuse"),
    ("fr_marie_excited", "enthousiaste"),
    ("fr_marie_curious", "curieuse"),
    ("fr_marie_sad", "triste"),
    ("fr_marie_angry", "en colère"),
];

/// Voix de Mistral ouvertes à un compte.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Closed,
    Marie,
    All,
}

/// Clé, numéro de locuteur, genre. Le genre suit la hauteur mesurée de chaque voix.
const LOCAL: [(&str, i32, Gender); 10] = [
    ("f1", 0, F),
    ("f2", 1, F),
    ("f3", 2, F),
    ("f4", 3, F),
    ("f5", 4, F),
    ("m1", 5, M),
    ("m2", 6, M),
    ("m3", 7, M),
    ("m4", 8, M),
    ("m5", 9, M),
];

/// Variante plus aiguë : elle donne des voix jeunes avec le même modèle.
const PITCHES: [(&str, f64, &str); 2] = [("", 1.0, ""), ("+", 1.12, ", aiguë")];

/// Nom de l'archive des voix locales. Il change avec le modèle : le cache suit.
pub const LOCAL_MODEL: &str = "sherpa-onnx-supertonic-3-tts-int8-2026-05-11";
const LOCAL_FILES: &str = "supertonic-3";
const LOCAL_LICENCE: &str = include_str!("../paquet/licences/supertonic-3.txt");
/// Étapes de calcul : plus il y en a, plus la voix est nette et lente.
const STEPS: i32 = 8;

/// Voix des versions 0.4 et plus anciennes, et leur remplaçante du même genre.
const FORMER: [(&str, &str); 5] = [("siwis", "f1"), ("jessica", "f2"), ("tom", "m1"), ("pierre", "m2"), ("gilles", "m3")];
const FORMER_MODELS: [&str; 4] = ["siwis-medium", "upmc-medium", "tom-medium", "gilles-low"];

/// Remplace une voix locale qui n'existe plus.
pub fn current(id: &str) -> String {
    let mut parts = id.split(':').skip(1);
    let (key, suffix) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    match FORMER.iter().find(|f| engine(id) == Engine::Local && f.0 == key) {
        Some((_, new)) => format!("local:{new}:{}", if suffix == "+" { "+" } else { "" }),
        None => id.into(),
    }
}

pub fn all(mistral: Access) -> Vec<Voice> {
    let gemini = GEMINI.iter().map(|(name, gender, young, tone)| Voice {
        id: format!("gemini:{name}"),
        label: format!("Gemini · {name} ({}, {tone})", if *gender == F { "femme" } else { "homme" }),
        gender: *gender,
        young: *young,
    });
    let marie = MARIE.iter().filter(move |_| mistral >= Access::Marie).map(|(id, mood)| Voice {
        id: format!("mistral:{id}"),
        label: format!("Mistral · Marie, {mood} (femme)"),
        gender: F,
        young: false,
    });
    let mistral = MISTRAL.iter().filter(move |_| mistral == Access::All).map(|(id, gender, name)| Voice {
        id: format!("mistral:{id}"),
        label: format!("Mistral · {name} ({})", if *gender == F { "femme" } else { "homme" }),
        gender: *gender,
        young: false,
    });
    let local = PITCHES.iter().flat_map(|(suffix, _, tone)| {
        LOCAL.iter().map(move |(key, _, gender)| Voice {
            id: format!("local:{key}:{suffix}"),
            label: format!("Locale · {} {}{tone}", if *gender == F { "Femme" } else { "Homme" }, &key[1..]),
            gender: *gender,
            young: *suffix == "+",
        })
    });
    gemini.chain(mistral).chain(marie).chain(local).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Gemini,
    Mistral,
    Local,
}

pub fn engine(id: &str) -> Engine {
    match id.split(':').next() {
        Some("gemini") => Engine::Gemini,
        Some("mistral") => Engine::Mistral,
        _ => Engine::Local,
    }
}

/// Règle fixe : un personnage principal n'a jamais une voix locale.
pub fn allowed(id: &str, main: bool) -> bool {
    !main || engine(id) != Engine::Local
}

/// Voix la moins utilisée parmi ces moteurs, pour ce genre et cet âge.
/// Aucune voix si le compte Mistral n'en a pas pour ce genre.
pub fn pick(
    engines: &[Engine],
    mistral: Access,
    gender: Gender,
    young: bool,
    used: &BTreeMap<String, usize>,
) -> Option<String> {
    all(mistral)
        .into_iter()
        .filter(|v| engines.contains(&engine(&v.id)) && v.gender == gender)
        // Une humeur se choisit à la main. Marie est une seule personne.
        .filter(|v| !v.id.starts_with("mistral:fr_") || (mistral == Access::Marie && v.id.ends_with("neutral")))
        .min_by_key(|v| (used.get(&v.id).copied().unwrap_or(0), v.young != young))
        .map(|v| v.id)
}

fn models_dir() -> PathBuf {
    crate::platform::data_dir().join("voix")
}

pub fn local_ready() -> bool {
    models_dir().join(LOCAL_FILES).join(".complet").exists()
}

/// Télécharge les voix locales, environ 130 Mo, avec leur licence.
pub fn install_local(task: &Task) -> Result<()> {
    let dir = models_dir();
    fs::create_dir_all(&dir)?;
    let url = format!("https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/{LOCAL_MODEL}.tar.bz2");
    let mut res = crate::gemini::http(Duration::from_secs(3600))
        .get(&url)
        .call()
        .context("Téléchargement des voix locales impossible. Vérifiez Internet.")?;
    if res.status() != 200 {
        bail!("Le serveur des voix locales a répondu {}.", res.status());
    }
    let size = res.body().content_length().unwrap_or(129_000_000);
    let reader = Counted {
        inner: res.body_mut().with_config().limit(1 << 30).reader(),
        read: 0,
        on_read: |read: u64| {
            task.progress("Installation des voix locales", (read as f32 / size as f32).min(1.0));
            !task.is_cancelled()
        },
    };
    let tmp = dir.join(format!("{LOCAL_FILES}.part"));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp)?;
    let unpacked = tar::Archive::new(bzip2::read::BzDecoder::new(reader)).unpack(&tmp);
    if let Err(e) = unpacked {
        let _ = fs::remove_dir_all(&tmp);
        task.check()?;
        return Err(e).context("Le téléchargement des voix locales s'est arrêté");
    }
    let target = dir.join(LOCAL_FILES);
    let _ = fs::remove_dir_all(&target);
    fs::rename(tmp.join(LOCAL_MODEL), &target)?;
    // La licence du modèle doit accompagner les voix. Celle de l'archive couvre seulement le code.
    fs::write(target.join("LICENCE-DES-VOIX.txt"), LOCAL_LICENCE)?;
    fs::write(target.join(".complet"), "")?;
    let _ = fs::remove_dir_all(&tmp);
    // Les voix des anciennes versions ne servent plus.
    for old in FORMER_MODELS {
        let _ = fs::remove_dir_all(dir.join(old));
    }
    Ok(())
}

struct Counted<R, F> {
    inner: R,
    read: u64,
    on_read: F,
}

impl<R: Read, F: Fn(u64) -> bool> Read for Counted<R, F> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read += n as u64;
        if !(self.on_read)(self.read) {
            return Err(std::io::Error::other("annulé"));
        }
        Ok(n)
    }
}

/// Moteur local, chargé une seule fois pour toutes les voix.
pub struct Local {
    engine: OfflineTts,
}

impl Local {
    pub fn load() -> Result<Self> {
        let dir = models_dir().join(LOCAL_FILES);
        let file = |name: &str| Some(dir.join(name).to_string_lossy().into_owned());
        let mut config = OfflineTtsConfig::default();
        config.model.supertonic = OfflineTtsSupertonicModelConfig {
            duration_predictor: file("duration_predictor.int8.onnx"),
            text_encoder: file("text_encoder.int8.onnx"),
            vector_estimator: file("vector_estimator.int8.onnx"),
            vocoder: file("vocoder.int8.onnx"),
            tts_json: file("tts.json"),
            unicode_indexer: file("unicode_indexer.bin"),
            voice_style: file("voice.bin"),
        };
        config.model.num_threads =
            std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 4)) as i32;
        let engine = OfflineTts::create(&config).context("Impossible de charger les voix locales")?;
        Ok(Self { engine })
    }

    pub fn speak(&self, id: &str, text: &str) -> Result<Clip> {
        let id = current(id);
        let mut parts = id.split(':').skip(1);
        let key = parts.next().unwrap_or("");
        let suffix = parts.next().unwrap_or("");
        let (_, sid, _) = LOCAL.iter().find(|v| v.0 == key).with_context(|| format!("Voix inconnue : {id}"))?;
        let pitch = PITCHES.iter().find(|p| p.0 == suffix).map_or(1.0, |p| p.1);
        let config = GenerationConfig {
            sid: *sid,
            // Le changement de hauteur raccourcit le son : on parle plus lentement avant.
            speed: (1.0 / pitch) as f32,
            num_steps: STEPS,
            extra: Some([("lang".to_string(), "fr".into())].into()),
            ..Default::default()
        };
        let audio = self
            .engine
            .generate_with_config(text, &config, None::<fn(&[f32], f32) -> bool>)
            .filter(|audio| !audio.samples().is_empty())
            .with_context(|| format!("La voix locale n'a pas pu lire : {text}"))?;
        let clip = Clip { rate: audio.sample_rate() as u32, samples: audio.samples().to_vec() };
        Ok(clip.to_working_rate(pitch))
    }
}

#[cfg(test)]
mod access_tests {
    use super::*;

    /// Télécharge les voix locales si elles manquent. `cargo test voix_locale -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn voix_locale() {
        crate::use_ring();
        if !local_ready() {
            install_local(&Task::new(|_, _| {})).unwrap();
        }
        let start = std::time::Instant::now();
        let local = Local::load().unwrap();
        println!("chargement : {:.1?}", start.elapsed());
        for id in ["local:f1:", "local:m1:"] {
            let start = std::time::Instant::now();
            let clip = local.speak(id, "Bonjour, je suis une voix de Loba.").unwrap();
            let peak = clip.samples.iter().fold(0f32, |p, s| p.max(s.abs()));
            println!("{id} {:.2} s de voix en {:.1?}, niveau {peak:.2}", clip.seconds(), start.elapsed());
            assert!(clip.seconds() > 1.0 && peak > 0.05);
        }
    }

    #[test]
    fn a_limited_mistral_account_has_no_male_voice() {
        let used = BTreeMap::new();
        let pick = |access, gender| pick(&[Engine::Mistral], access, gender, false, &used);
        assert_eq!(pick(Access::Marie, Gender::Female).as_deref(), Some("mistral:fr_marie_neutral"));
        assert_eq!(pick(Access::Marie, Gender::Male), None);
        assert_eq!(pick(Access::Closed, Gender::Female), None);
        assert!(pick(Access::All, Gender::Male).is_some());
    }

    #[test]
    fn former_local_voices_keep_their_gender() {
        for (old, new) in [("local:siwis:", "local:f1:"), ("local:tom:+", "local:m1:+"), ("local:gilles:-", "local:m3:")] {
            assert_eq!(current(old), new);
            assert!(all(Access::Closed).iter().any(|v| v.id == new));
        }
        assert_eq!(current("gemini:Kore"), "gemini:Kore");
        assert_eq!(current("local:f4:+"), "local:f4:+");
    }
}
