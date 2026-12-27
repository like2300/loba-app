//! Vidéo sans sous-titres : Gemini écoute, sépare les voix et traduit en français.
//!
//! 1. Le modèle de transcription écrit le japonais, avec l'heure de chaque mot et la voix.
//! 2. Loba regroupe les mots en répliques.
//! 3. Le modèle de texte réécoute, traduit et donne un personnage à chaque réplique.
//! 4. Loba écrit un fichier ASS, qui garde le nom des personnages.

use crate::{
    cast::{Cast, Character, RULES, character_schema, finish, known_names, read_character},
    ai::{Ai, inline},
    media::Media,
    subs::Cue,
    task::Task,
};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Google sépare les voix sur 15 minutes au plus, sans prévenir au-delà.
const PIECE: f64 = 840.0;
/// Les mots proches d'une coupe sont entendus en entier dans le morceau d'avant.
const OVERLAP: f64 = 10.0;
/// Nombre de répliques traduites en une demande.
const BLOCK: usize = 400;

#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub start: f64,
    pub end: f64,
    pub text: String,
    pub speaker: String,
}

/// Une réplique en langue d'origine. `speaker` porte aussi le numéro du morceau écouté.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Line {
    start: f64,
    end: f64,
    text: String,
    speaker: String,
}

pub fn transcribe(media: &Media, ai: &Ai, task: &Task) -> Result<Vec<Line>> {
    if media.audio.is_empty() {
        bail!("Cette vidéo n'a pas de son.");
    }
    // Un petit reste rejoint le dernier morceau plutôt que de former un morceau vide.
    let pieces = ((media.duration - OVERLAP) / PIECE).ceil().max(1.0) as usize;
    let mut words = Vec::new();
    for i in 0..pieces {
        task.progress(&format!("Écoute de la vidéo ({}/{pieces})", i + 1), 0.6 * i as f32 / pieces as f32);
        let from = i as f64 * PIECE;
        let to = if i + 1 == pieces { f64::INFINITY } else { from + PIECE };
        let sound = media.sound(from, PIECE + OVERLAP, "48k")?;
        task.check()?;
        words.extend(ai.transcribe(&sound, task)?.into_iter().filter_map(|w| {
            let start = w.start + from;
            (start < to).then(|| Word {
                start,
                end: w.end + from,
                speaker: format!("{}-{}", i + 1, w.speaker),
                ..w
            })
        }));
    }
    let lines = group(words);
    if lines.is_empty() {
        bail!("Loba n'a entendu aucune parole dans cette vidéo.");
    }
    Ok(lines)
}

/// Coupe quand la voix change, après une pause, à la fin d'une phrase, ou si c'est trop long.
fn group(mut words: Vec<Word>) -> Vec<Line> {
    const PAUSE: f64 = 0.6;
    const LONGEST: f64 = 7.0;
    words.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut lines: Vec<Line> = Vec::new();
    for word in words {
        let text = word.text.trim();
        if text.is_empty() {
            continue;
        }
        if let Some(last) = lines.last_mut() {
            let punctuation = text.chars().all(|c| !c.is_alphanumeric());
            let finished = last.text.ends_with(['。', '？', '！', '.', '?', '!', '…']);
            let same = last.speaker == word.speaker
                && word.start - last.end < PAUSE
                && word.end - last.start < LONGEST;
            if punctuation || (same && !finished) {
                // Le japonais s'écrit sans espaces entre les mots.
                if last.text.ends_with(|c: char| c.is_ascii()) && text.starts_with(|c: char| c.is_ascii_alphanumeric()) {
                    last.text.push(' ');
                }
                last.text.push_str(text);
                last.end = last.end.max(word.end);
                continue;
            }
        }
        lines.push(Line {
            start: word.start,
            end: word.end.max(word.start + 0.1),
            text: text.to_string(),
            speaker: word.speaker,
        });
    }
    lines
}

pub fn translate(
    media: &Media,
    lines: &[Line],
    known: &[Character],
    ai: &Ai,
    task: &Task,
) -> Result<(Vec<Cue>, Cast)> {
    let sound = if media.duration * 4000.0 < 14_000_000.0 {
        Some(inline("audio/mp3", &media.sound(0.0, media.duration, "32k")?))
    } else {
        None
    };
    let schema = json!({
        "type": "OBJECT",
        "properties": {
            "characters": character_schema(),
            "lines": {
                "type": "ARRAY",
                "items": {
                    "type": "OBJECT",
                    "properties": {
                        "n": { "type": "INTEGER" },
                        "id": { "type": "INTEGER" },
                        "text": { "type": "STRING" }
                    },
                    "required": ["n", "id", "text"]
                }
            }
        },
        "required": ["characters", "lines"]
    });
    let mut characters: Vec<(u64, Character)> = Vec::new();
    let mut cues = Vec::new();
    let mut owners = Vec::new();
    let blocks = lines.len().div_ceil(BLOCK);
    for (b, block) in lines.chunks(BLOCK).enumerate() {
        task.progress(
            &format!("Traduction et recherche des personnages ({}/{blocks})", b + 1),
            0.6 + 0.4 * b as f32 / blocks as f32,
        );
        let mut parts: Vec<Value> = sound.iter().cloned().collect();
        parts.push(json!({ "text": format!(
            "{}{}",
            known_names(known),
            prompt(block, b * BLOCK, &characters, sound.is_some())
        ) }));
        let reply = ai.json(parts, schema.clone(), task)?;
        for v in reply["characters"].as_array().into_iter().flatten() {
            let Some(id) = v["id"].as_u64() else { continue };
            // Le premier avis reste, sauf qu'un personnage peut devenir principal plus tard.
            match characters.iter_mut().find(|(known, _)| *known == id) {
                Some((_, c)) => c.main |= v["main"] == true,
                None => characters.push((id, read_character(v))),
            }
        }
        let (answered, block_cues) = read_lines(&reply, block, b * BLOCK, &characters);
        if (block.len() - answered) * 5 > block.len() {
            bail!("L'IA a oublié trop de répliques. Réessayez.");
        }
        for (cue, owner) in block_cues {
            cues.push(cue);
            owners.push(owner);
        }
    }
    if cues.is_empty() {
        bail!("L'IA n'a trouvé aucune réplique à traduire.");
    }
    let characters = characters.into_iter().map(|(_, c)| c).collect();
    let cast = finish(Cast { characters, lines: owners, named: false }, ai.mistral_access());
    for (cue, owner) in cues.iter_mut().zip(&cast.lines) {
        cue.speaker = Some(cast.characters[*owner].name.clone());
    }
    Ok((cues, cast))
}

/// Traduit des sous-titres d'une autre langue. Les heures et les noms ne changent pas.
/// Loba n'envoie que le texte : c'est bien moins de quota qu'une écoute.
pub fn translate_subs(cues: &[Cue], ai: &Ai, task: &Task) -> Result<Vec<Cue>> {
    let schema = json!({
        "type": "ARRAY",
        "items": {
            "type": "OBJECT",
            "properties": { "n": { "type": "INTEGER" }, "text": { "type": "STRING" } },
            "required": ["n", "text"]
        }
    });
    let mut out = cues.to_vec();
    let mut done = 0;
    let blocks = cues.len().div_ceil(BLOCK);
    for (b, block) in cues.chunks(BLOCK).enumerate() {
        task.progress(&format!("Traduction des sous-titres ({}/{blocks})", b + 1), b as f32 / blocks as f32);
        let mut p = String::from(
            "Voici les sous-titres d'un anime. Chaque ligne donne : numéro | durée en secondes | \
             personnage | texte. Traduis chaque ligne en français parlé et naturel, pour un doublage. \
             La phrase doit pouvoir se dire dans la durée donnée. Donne une entrée pour chaque \
             numéro, sans en oublier.\n\n",
        );
        for (i, c) in block.iter().enumerate() {
            let who = c.speaker.as_deref().unwrap_or("?");
            p.push_str(&format!("{} | {:.1} | {who} | {}\n", b * BLOCK + i, c.end - c.start, c.text));
        }
        let reply = ai.json(vec![json!({ "text": p })], schema.clone(), task)?;
        for v in reply.as_array().into_iter().flatten() {
            if let (Some(n), Some(text)) = (v["n"].as_u64(), v["text"].as_str())
                && let Some(cue) = out.get_mut(n as usize)
                && !text.trim().is_empty()
            {
                cue.text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                done += 1;
            }
        }
    }
    if (cues.len().saturating_sub(done)) * 5 > cues.len() {
        bail!("L'IA a oublié trop de répliques. Réessayez.");
    }
    Ok(out)
}

fn prompt(block: &[Line], first: usize, known: &[(u64, Character)], sound: bool) -> String {
    let mut p = format!(
        "Voici la transcription automatique d'un anime{}. Chaque ligne donne : numéro | début en \
         secondes | durée en secondes | voix | texte.\n\
         1. Traduis chaque ligne en français parlé et naturel, pour un doublage. La phrase doit \
         pouvoir se dire dans la durée donnée. Corrige les erreurs évidentes d'écoute.\n\
         2. Trouve le personnage qui parle. L'étiquette de voix est un indice : elle peut se \
         tromper, et elle change à chaque morceau (le premier chiffre). Un même personnage garde \
         toujours le même id. Utilise son nom s'il est dit. Sinon, donne un nom court et unique \
         comme « Homme 1 » ou « Fille 2 ».\n\
         3. Donne une entrée dans lines pour chaque numéro. Laisse text vide pour une chanson, \
         un bruit ou un cri sans mots.\n{RULES}\n",
        if sound { ", avec son audio" } else { "" }
    );
    if !known.is_empty() {
        p.push_str("\nPersonnages déjà trouvés. Garde leurs id :\n");
        for (id, c) in known {
            p.push_str(&format!("id {id} | {}\n", c.name));
        }
    }
    p.push('\n');
    for (i, l) in block.iter().enumerate() {
        p.push_str(&format!(
            "{} | {:.1} | {:.1} | {} | {}\n",
            first + i, l.start, l.end - l.start, l.speaker, l.text
        ));
    }
    p
}

/// Renvoie le nombre de lignes traitées et les répliques à dire, avec leur personnage.
fn read_lines(
    reply: &Value,
    block: &[Line],
    first: usize,
    characters: &[(u64, Character)],
) -> (usize, Vec<(Cue, usize)>) {
    let mut found: Vec<Option<(String, usize)>> = vec![None; block.len()];
    for v in reply["lines"].as_array().into_iter().flatten() {
        let index = v["n"].as_u64().and_then(|n| (n as usize).checked_sub(first));
        let owner = characters.iter().position(|(id, _)| Some(*id) == v["id"].as_u64());
        if let (Some(slot), Some(text)) = (index.and_then(|i| found.get_mut(i)), v["text"].as_str()) {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            // Une ligne vide n'a pas besoin de personnage.
            if text.is_empty() || owner.is_some() {
                *slot = Some((text, owner.unwrap_or(0)));
            }
        }
    }
    let answered = found.iter().flatten().count();
    let mut out = Vec::new();
    for (i, (line, slot)) in block.iter().zip(found).enumerate() {
        let Some((text, owner)) = slot.filter(|(t, _)| t.chars().any(char::is_alphanumeric)) else {
            continue;
        };
        // Un peu de temps de lecture en plus, sans toucher la réplique suivante.
        let next = block.get(i + 1).map_or(f64::INFINITY, |n| n.start);
        let end = (line.end + 0.3).min(next).max(line.end);
        out.push((Cue { start: line.start, end, text, speaker: None }, owner));
    }
    (answered, out)
}

/// Écrit le fichier de sous-titres à côté de la vidéo, ou reprend un fichier identique.
pub fn save(video: &Path, cues: &[Cue]) -> Result<PathBuf> {
    let content = to_ass(cues);
    let same = |p: &Path| std::fs::read_to_string(p).is_ok_and(|old| old == content);
    let path = crate::mix::beside(video, same, |stem, n| match n {
        1 => format!("{stem}.ass"),
        2 => format!("{stem} - Loba.ass"),
        _ => format!("{stem} - Loba ({}).ass", n - 1),
    });
    if !same(&path) {
        std::fs::write(&path, &content)
            .with_context(|| format!("Impossible d'écrire {}", path.display()))?;
    }
    Ok(path)
}

fn to_ass(cues: &[Cue]) -> String {
    let time = |t: f64| {
        let cs = (t.max(0.0) * 100.0).round() as u64;
        format!("{}:{:02}:{:02}.{:02}", cs / 360_000, cs / 6000 % 60, cs / 100 % 60, cs % 100)
    };
    let mut out = String::from(
        "[Script Info]\n; Créé par Loba\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\
         WrapStyle: 0\nScaledBorderAndShadow: yes\n\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
         Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
         Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,64,&H00FFFFFF,&H00FFFFFF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,4,1,2,80,80,60,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for c in cues {
        // Virgule, accolades et barre inverse ont un sens spécial dans ce format.
        let name = c.speaker.as_deref().unwrap_or("").replace([',', '\n'], " ");
        let text = c.text.replace('{', "(").replace('}', ")").replace('\\', "/");
        out.push_str(&format!(
            "Dialogue: 0,{},{},Default,{name},0,0,0,,{text}\n",
            time(c.start), time(c.end)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(start: f64, end: f64, text: &str, speaker: &str) -> Word {
        Word { start, end, text: text.into(), speaker: speaker.into() }
    }

    #[test]
    fn words_become_lines() {
        let lines = group(vec![
            word(1.0, 1.3, "待っ", "a"), word(1.3, 1.6, "て", "a"), word(1.6, 1.6, "。", "a"),
            word(1.7, 2.0, "早く", "a"), word(2.1, 2.4, "はい", "b"),
            word(5.0, 5.3, "OK", "b"), word(5.3, 5.6, "go", "b"),
        ]);
        let texts: Vec<_> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["待って。", "早く", "はい", "OK go"]);
    }

    #[test]
    fn ass_round_trip_keeps_names_and_times() {
        let cues = vec![
            Cue { start: 1.5, end: 3661.25, text: "Oui, {bien} sûr !".into(), speaker: Some("Aiko, la grande".into()) },
        ];
        let back = crate::subs::parse(&to_ass(&cues));
        assert_eq!(back[0].text, "Oui, (bien) sûr !");
        assert_eq!(back[0].speaker.as_deref(), Some("Aiko  la grande"));
        assert_eq!((back[0].start, back[0].end), (1.5, 3661.25));
    }

    #[test]
    fn empty_lines_are_answered_but_not_spoken() {
        let line = |start: f64| Line { start, end: start + 1.0, text: "x".into(), speaker: "1-a".into() };
        let block = [line(0.0), line(1.1), line(5.0)];
        let known = [(7, read_character(&json!({ "name": "Aiko" })))];
        let reply = json!({ "lines": [
            { "n": 400, "id": 7, "text": "Salut" }, { "n": 401, "id": 0, "text": "" }, { "n": 402, "id": 99, "text": "Quoi" }
        ]});
        let (answered, cues) = read_lines(&reply, &block, 400, &known);
        assert_eq!((answered, cues.len()), (2, 1));
        assert!((cues[0].0.end - 1.1).abs() < 1e-9);
    }
}
