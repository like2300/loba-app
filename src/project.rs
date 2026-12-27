//! Enchaînement complet : sous-titres, personnages, voix, vidéo.

use crate::{
    cast::{self, Cast, Character},
    config::Config,
    ai::Ai,
    listen,
    media::Media,
    mix,
    ocr::{self, Area},
    speech::{self, Backup, cache_dir, hash},
    subs::{self, Cue},
    task::Task,
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{fs, path::PathBuf, time::UNIX_EPOCH};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Source {
    File(PathBuf),
    Embedded,
    Burned(Area),
    /// Aucun sous-titre : Gemini écoute la vidéo.
    Listen,
}

#[derive(Clone)]
pub struct Project {
    pub media: Media,
    pub source: Source,
    pub cues: Vec<Cue>,
    pub cast: Cast,
    cast_file: PathBuf,
}

/// Garde un résultat Gemini sur le disque pour ne pas utiliser le quota deux fois.
fn cached<T: Serialize + DeserializeOwned>(
    kind: &str,
    key: &str,
    make: impl FnOnce() -> Result<T>,
) -> Result<(T, PathBuf)> {
    let dir = cache_dir().join(kind);
    let file = dir.join(format!("{key}.json"));
    if let Some(value) = fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
        return Ok((value, file));
    }
    let value = make()?;
    fs::create_dir_all(&dir)?;
    fs::write(&file, serde_json::to_vec(&value)?)?;
    Ok((value, file))
}

/// Reconnaît une vidéo à son chemin, sa taille et sa date.
pub fn identity(media: &Media) -> Result<String> {
    let meta = fs::metadata(&media.path)?;
    let modified = meta.modified()?.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    Ok(hash(&[&media.path.to_string_lossy(), &meta.len().to_string(), &modified.to_string()]))
}

/// `known` : personnages déjà rencontrés dans le même animé.
pub fn analyse(
    media: Media,
    source: Source,
    known: &[Character],
    config: &Config,
    task: &Task,
) -> Result<Project> {
    let ai = Ai::new(config);
    let video = identity(&media)?;
    if let Source::Listen = source {
        let (lines, _) = cached("ecoute", &hash(&[&video, &config.transcribe_model]), || {
            listen::transcribe(&media, &ai, task)
        })?;
        let key = hash(&[&video, &serde_json::to_string(&lines)?]);
        let ((cues, mut cast), _) =
            cached("traduction", &key, || listen::translate(&media, &lines, known, &ai, task))?;
        let file = listen::save(&media.path, &cues)?;
        // Les choix de voix faits à la main sont gardés à part de la traduction.
        let key = hash(&[&video, &serde_json::to_string(&cues)?]);
        let (saved, cast_file) = cached("personnages", &key, || Ok(cast.clone()))?;
        cast = saved;
        cast.renew_voices();
        return Ok(Project { media, source: Source::File(file), cues, cast, cast_file });
    }
    let mut source = source;
    let mut cues = match &source {
        Source::Listen => unreachable!("traité au-dessus"),
        Source::File(path) => subs::load(path)?,
        Source::Embedded => {
            task.progress("Lecture des sous-titres", 0.0);
            let track = media.best_subs().context("Cette vidéo n'a pas de sous-titres.")?;
            if track.is_text() {
                media.extract_subs(track)?
            } else {
                let key = hash(&[&video, "piste", &track.index.to_string()]);
                cached("ocr", &key, || ocr::read_track(&media, track, &ai, task))?.0
            }
        }
        Source::Burned(area) => {
            let key = hash(&[&video, &format!("{area:?}")]);
            cached("ocr", &key, || ocr::read(&media, *area, &ai, task))?.0
        }
    };
    task.check()?;
    if !subs::is_french(&cues) {
        let key = hash(&[&video, &serde_json::to_string(&cues)?]);
        cues = cached("traduction-sous-titres", &key, || listen::translate_subs(&cues, &ai, task))?.0;
        // Le fichier français sert aussi au lecteur et à la prochaine ouverture.
        source = Source::File(listen::save(&media.path, &cues)?);
    }
    task.progress("Recherche des personnages", 0.95);
    let key = hash(&[&video, &serde_json::to_string(&cues)?]);
    let (mut cast, cast_file) =
        cached("personnages", &key, || cast::analyse(&media, &cues, known, &ai, task))?;
    cast.renew_voices();
    Ok(Project { media, source, cues, cast, cast_file })
}

impl Project {
    /// Garde les choix de voix faits à la main.
    pub fn save_cast(&self) -> Result<()> {
        fs::write(&self.cast_file, serde_json::to_vec(&self.cast)?)?;
        Ok(())
    }

    /// Crée la vidéo. Renvoie aussi les personnages qui ont une voix provisoire.
    pub fn render(
        &self,
        config: &Config,
        output: Option<PathBuf>,
        backup: Backup,
        task: &Task,
    ) -> Result<(PathBuf, Vec<String>)> {
        let ai = Ai::new(config);
        let (clips, temporary) = speech::generate(&self.cues, &self.cast, config, &ai, backup, task)?;
        let output = output.unwrap_or_else(|| mix::output_path(&self.media.path));
        let subs_file = match &self.source {
            Source::File(path) => Some(path.as_path()),
            _ => None,
        };
        mix::export(&self.media, &self.cues, &clips, subs_file, config.duck_level, &output, task)?;
        Ok((output, temporary))
    }
}
