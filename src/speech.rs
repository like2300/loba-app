//! Création des voix, avec un cache sur le disque : une réplique n'est jamais payée deux fois.

use crate::{
    ai::{Ai, Exhausted},
    cast::Cast,
    config::Config,
    providers::Kind,
    subs::Cue,
    task::Task,
    voices::{self, Engine, Local, engine, pick},
};
use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::PathBuf};

const STYLE: &str = "Expressive French anime dubbing, natural acting";
/// Limites d'un bloc : assez grand pour le quota, assez petit pour un découpage sûr.
const MAX_LINES: usize = 30;
const MAX_CHARS: usize = 2400;

pub fn cache_dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| ".".into()).join("loba")
}

pub fn hash(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_le_bytes());
        h.update(p.as_bytes());
    }
    h.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect()
}

struct Line {
    text: String,
    file: PathBuf,
}

/// Voix permises quand la voix d'un personnage principal n'a plus de quota.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backup {
    /// Aucune : on attend.
    None,
    /// L'autre service de voix en ligne.
    Online,
    /// L'autre service en ligne, puis une voix locale.
    Local,
}

/// Un personnage principal n'a plus de voix disponible. Les voix déjà créées sont gardées.
#[derive(Debug)]
pub struct Paused(String);

impl std::fmt::Display for Paused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Paused {}

/// Renvoie le son de chaque réplique, dans l'ordre, et les personnages à voix provisoire.
///
/// Un personnage garde une seule voix dans toute la vidéo, même si le quota finit au milieu.
pub fn generate(
    cues: &[Cue],
    cast: &Cast,
    config: &Config,
    ai: &Ai,
    backup: Backup,
    task: &Task,
) -> Result<(Vec<PathBuf>, Vec<String>)> {
    let dir = cache_dir().join("voix");
    fs::create_dir_all(&dir)?;
    let mut files = vec![PathBuf::new(); cues.len()];
    let mut temporary = Vec::new();
    let mut used: BTreeMap<String, usize> = BTreeMap::new();
    for c in &cast.characters {
        *used.entry(c.voice.clone()).or_default() += 1;
    }
    let mut maker = Maker { ai, task, local: None, done: 0, total: cues.len() };

    // Les personnages principaux d'abord : les autres ne prennent pas leur quota.
    let mut order: Vec<usize> = (0..cast.characters.len()).collect();
    order.sort_by_key(|i| {
        let c = &cast.characters[*i];
        (!c.main, engine(&c.voice) == Engine::Local)
    });
    for i in order {
        let c = &cast.characters[i];
        let mine: Vec<usize> = (0..cues.len()).filter(|n| cast.lines[*n] == i).collect();
        if mine.is_empty() {
            continue;
        }
        let own = engine(&c.voice);
        let mut others = Vec::new();
        if c.main && backup != Backup::None {
            others.extend([(Engine::Gemini, Kind::Google), (Engine::Mistral, Kind::Mistral)]
                .into_iter()
                .filter(|(e, kind)| *e != own && ai.has_voice(*kind))
                .map(|(e, _)| e));
        }
        if own != Engine::Local && (!c.main || backup == Backup::Local) {
            others.push(Engine::Local);
        }
        let mut others = others.into_iter();
        let mut voice = c.voice.clone();
        loop {
            let model = match engine(&voice) {
                Engine::Gemini => config.tts_model.as_str(),
                Engine::Mistral => config.mistral_tts_model.as_str(),
                Engine::Local => voices::LOCAL_MODEL,
            };
            let lines: Vec<Line> = mine
                .iter()
                .map(|n| {
                    let text = cues[*n].text.clone();
                    let file = dir.join(format!("{}.wav", hash(&[model, STYLE, &voice, &text])));
                    Line { text, file }
                })
                .collect();
            let error = match maker.make(&voice, &lines) {
                Ok(()) => {
                    for (n, line) in mine.iter().zip(lines) {
                        files[*n] = line.file;
                    }
                    break;
                }
                Err(e) if e.is::<Exhausted>() => e,
                Err(e) => return Err(e),
            };
            let access = config.mistral_access();
            let Some(other) = others.find_map(|e| pick(&[e], access, c.gender, c.young, &used)) else {
                return Err(Paused(format!("{} attend sa voix.\n{error}", c.name)).into());
            };
            voice = other;
            *used.entry(voice.clone()).or_default() += 1;
        }
        if voice != c.voice {
            temporary.push(c.name.clone());
        }
        maker.advance(mine.len());
    }
    Ok((files, temporary))
}

struct Maker<'a> {
    ai: &'a Ai,
    task: &'a Task,
    /// Chargé seulement si une voix locale sert.
    local: Option<Local>,
    done: usize,
    total: usize,
}

impl Maker<'_> {
    fn advance(&mut self, lines: usize) {
        self.done += lines;
        self.show(0);
    }

    fn show(&self, extra: usize) {
        let n = self.done + extra;
        let text = format!("Création des voix : {n} sur {}", self.total);
        self.task.progress(&text, n as f32 / self.total.max(1) as f32);
    }

    /// Crée les répliques absentes du cache.
    fn make(&mut self, voice: &str, lines: &[Line]) -> Result<()> {
        let mut todo: Vec<Line> = Vec::new();
        for line in lines {
            if !line.file.exists() && !todo.iter().any(|l| l.file == line.file) {
                todo.push(Line { text: line.text.clone(), file: line.file.clone() });
            }
        }
        let mut made = lines.len() - todo.len();
        self.show(made);
        let name = voice.split_once(':').map_or(voice, |v| v.1);
        match engine(voice) {
            Engine::Gemini => {
                for block in blocks(&todo) {
                    speak_block(self.ai, name, block, self.task)?;
                    made += block.len();
                    self.show(made);
                }
            }
            Engine::Mistral => {
                for line in &todo {
                    let clip = self.ai.speak_mistral(&line.text, name, self.task)?;
                    clip.to_working_rate(1.0).trimmed().save(&line.file)?;
                    made += 1;
                    self.show(made);
                }
            }
            Engine::Local => {
                if !todo.is_empty() && self.local.is_none() {
                    if !voices::local_ready() {
                        voices::install_local(self.task)?;
                    }
                    self.local = Some(Local::load()?);
                }
                for line in &todo {
                    self.task.check()?;
                    let local = self.local.as_ref().expect("chargé au-dessus");
                    local.speak(voice, &line.text)?.trimmed().save(&line.file)?;
                    made += 1;
                    self.show(made);
                }
            }
        }
        Ok(())
    }
}

fn blocks(lines: &[Line]) -> Vec<&[Line]> {
    let mut out = Vec::new();
    let (mut from, mut chars) = (0, 0);
    for (i, line) in lines.iter().enumerate() {
        let n = line.text.chars().count();
        if i > from && (i - from >= MAX_LINES || chars + n > MAX_CHARS) {
            out.push(&lines[from..i]);
            (from, chars) = (i, 0);
        }
        chars += n;
    }
    if from < lines.len() {
        out.push(&lines[from..]);
    }
    out
}

/// Lit un bloc en une seule demande, puis le coupe aux pauses.
/// Si le découpage n'est pas sûr, on recommence avec deux blocs plus petits.
fn speak_block(ai: &Ai, voice: &str, lines: &[Line], task: &Task) -> Result<()> {
    let text = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n<long pause>\n");
    let clip = ai.speak_gemini(&text, voice, STYLE, task)?.to_working_rate(1.0);
    let weights: Vec<f64> = lines.iter().map(|l| l.text.chars().count() as f64).collect();
    if let Some(parts) = clip.split(&weights) {
        for (line, part) in lines.iter().zip(parts) {
            part.save(&line.file)?;
        }
        return Ok(());
    }
    if lines.len() == 1 {
        return Err(anyhow::anyhow!("son vide"))
            .with_context(|| format!("Gemini n'a pas lu cette réplique : {}", lines[0].text));
    }
    let (a, b) = lines.split_at(lines.len() / 2);
    speak_block(ai, voice, a, task)?;
    speak_block(ai, voice, b, task)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_respect_limits_and_keep_every_line() {
        let lines: Vec<Line> =
            (0..70).map(|i| Line { text: "a".repeat(10 + i * 3), file: PathBuf::new() }).collect();
        let b = blocks(&lines);
        assert_eq!(b.iter().map(|b| b.len()).sum::<usize>(), 70);
        assert!(b.iter().all(|b| b.len() <= MAX_LINES
            && b.iter().map(|l| l.text.len()).sum::<usize>() <= MAX_CHARS));
    }
}
