//! Personnages : qui parle, qui est principal, quelle voix.

use crate::{
    ai::{Ai, inline},
    media::Media,
    subs::Cue,
    task::Task,
    voices::{Access, Engine, Gender, allowed, pick},
};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Character {
    pub name: String,
    pub gender: Gender,
    pub young: bool,
    pub main: bool,
    pub voice: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cast {
    pub characters: Vec<Character>,
    /// Pour chaque réplique, position du personnage dans `characters`.
    pub lines: Vec<usize>,
    /// Vrai si les noms viennent du fichier et non d'une déduction de Gemini.
    pub named: bool,
}

impl Cast {
    /// Remplace les voix locales des anciennes versions de Loba.
    pub fn renew_voices(&mut self) {
        for c in &mut self.characters {
            c.voice = crate::voices::current(&c.voice);
        }
    }

    pub fn count(&self, character: usize) -> usize {
        self.lines.iter().filter(|c| **c == character).count()
    }
}

pub const RULES: &str = "Pour chaque personnage, indique son genre et s'il est jeune (enfant ou adolescent). \
Choisis aussi les personnages principaux (main = true) : ceux qui portent l'histoire, \
d'après leur importance et leur nombre de répliques. Il y en a en général entre 1 et 5.";

/// Demande à Gemini de reprendre les noms des épisodes précédents.
pub fn known_names(known: &[Character]) -> String {
    if known.is_empty() {
        return String::new();
    }
    let mut p = String::from(
        "Personnages déjà rencontrés dans cet animé. Si l'un d'eux parle, reprends exactement \
         son nom. N'utilise pas ces noms pour quelqu'un d'autre :\n",
    );
    for c in known {
        let gender = if c.gender == Gender::Female { "femme" } else { "homme" };
        p.push_str(&format!("- {} ({gender}{})\n", c.name, if c.young { ", jeune" } else { "" }));
    }
    p.push('\n');
    p
}

pub fn analyse(media: &Media, cues: &[Cue], known: &[Character], ai: &Ai, task: &Task) -> Result<Cast> {
    let named = cues.iter().filter(|c| c.speaker.is_some()).count();
    let names: HashSet<_> = cues.iter().filter_map(|c| c.speaker.as_deref()).collect();
    // Un seul nom partout est une valeur par défaut du logiciel de sous-titrage.
    let cast = if named * 10 >= cues.len() * 8 && names.len() > 1 {
        from_names(cues, ai, task)?
    } else {
        from_sound(media, cues, known, ai, task)?
    };
    Ok(finish(cast, ai.mistral_access()))
}

/// Trie les personnages, garantit un personnage principal et donne les voix.
pub fn finish(cast: Cast, mistral: Access) -> Cast {
    let mut cast = sorted(cast);
    // Sans aucun personnage principal, le plus bavard le devient.
    if !cast.characters.iter().any(|c| c.main)
        && let Some(i) = (0..cast.characters.len()).max_by_key(|i| cast.count(*i))
    {
        cast.characters[i].main = true;
    }
    assign_voices(&mut cast, &[], mistral);
    cast
}

pub fn character_schema() -> Value {
    json!({
        "type": "ARRAY",
        "items": {
            "type": "OBJECT",
            "properties": {
                "id": { "type": "INTEGER" },
                "name": { "type": "STRING" },
                "gender": { "type": "STRING", "enum": ["female", "male"] },
                "young": { "type": "BOOLEAN" },
                "main": { "type": "BOOLEAN" }
            },
            "required": ["id", "name", "gender", "young", "main"]
        }
    })
}

pub fn read_character(v: &Value) -> Character {
    Character {
        name: v["name"].as_str().unwrap_or("Inconnu").trim().to_string(),
        gender: if v["gender"] == "female" { Gender::Female } else { Gender::Male },
        young: v["young"] == true,
        main: v["main"] == true,
        voice: String::new(),
    }
}

/// Le fichier donne les noms. Gemini donne seulement le genre, l'âge et l'importance.
fn from_names(cues: &[Cue], ai: &Ai, task: &Task) -> Result<Cast> {
    const UNKNOWN: &str = "Autres voix";
    let name_of = |c: &Cue| c.speaker.clone().unwrap_or_else(|| UNKNOWN.into());
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, cue) in cues.iter().enumerate() {
        groups.entry(name_of(cue)).or_default().push(i);
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by_key(|(_, lines)| std::cmp::Reverse(lines.len()));

    let mut prompt = format!(
        "Voici les personnages d'un anime, avec leur nombre de répliques et des exemples \
         en français. {RULES} Garde exactement les id donnés.\n"
    );
    for (id, (name, lines)) in groups.iter().enumerate() {
        prompt.push_str(&format!("\nid {id} | {name} | {} répliques\n", lines.len()));
        let step = lines.len().div_ceil(6);
        for i in lines.iter().step_by(step) {
            prompt.push_str(&format!("  - {}\n", cues[*i].text));
        }
    }
    let schema = json!({
        "type": "OBJECT",
        "properties": { "characters": character_schema() },
        "required": ["characters"]
    });
    let reply = ai.json(vec![json!({ "text": prompt })], schema, task)?;
    let empty = Vec::new();
    let found = reply["characters"].as_array().unwrap_or(&empty);
    let characters = groups
        .iter()
        .enumerate()
        .map(|(id, (name, _))| {
            let mut c = found
                .iter()
                .find(|v| v["id"].as_u64() == Some(id as u64))
                .map_or_else(|| read_character(&Value::Null), read_character);
            c.name = name.clone();
            c
        })
        .collect();
    let lines = cues
        .iter()
        .map(|c| groups.iter().position(|(n, _)| *n == name_of(c)).unwrap_or(0))
        .collect();
    Ok(Cast { characters, lines, named: true })
}

/// Aucun nom : Gemini écoute le japonais et lit les répliques pour deviner qui parle.
fn from_sound(media: &Media, cues: &[Cue], known: &[Character], ai: &Ai, task: &Task) -> Result<Cast> {
    let mut parts = Vec::new();
    // Une demande Gemini est limitée à environ 20 Mo : un long film passe sans le son.
    if !media.audio.is_empty() && media.duration * 4000.0 < 14_000_000.0 {
        parts.push(inline("audio/mp3", &media.sound(0.0, media.duration, "32k")?));
    }
    let mut prompt = known_names(known);
    prompt.push_str(&format!(
        "Voici les sous-titres français d'un anime{}. Chaque ligne donne : numéro | début en \
         secondes | texte. Trouve qui dit chaque ligne, avec le timbre des voix, le sens et les \
         noms cités. Une même voix garde toujours le même personnage. Si le nom n'est jamais \
         dit, donne un nom court comme « Homme 1 » ou « Fille 2 ». {RULES} \
         Donne ensuite une entrée dans lines pour chaque numéro, sans en oublier.\n\n",
        if parts.is_empty() { "" } else { ", avec le son japonais d'origine" }
    ));
    for (n, cue) in cues.iter().enumerate() {
        prompt.push_str(&format!("{n} | {:.1} | {}\n", cue.start, cue.text));
    }
    parts.push(json!({ "text": prompt }));
    let schema = json!({
        "type": "OBJECT",
        "properties": {
            "characters": character_schema(),
            "lines": {
                "type": "ARRAY",
                "items": {
                    "type": "OBJECT",
                    "properties": { "n": { "type": "INTEGER" }, "id": { "type": "INTEGER" } },
                    "required": ["n", "id"]
                }
            }
        },
        "required": ["characters", "lines"]
    });
    let reply = ai.json(parts, schema, task)?;
    let found = reply["characters"].as_array().context("L'IA n'a trouvé aucun personnage.")?;
    if found.is_empty() {
        bail!("L'IA n'a trouvé aucun personnage.");
    }
    let mut lines: Vec<Option<usize>> = vec![None; cues.len()];
    for line in reply["lines"].as_array().into_iter().flatten() {
        let (Some(n), Some(id)) = (line["n"].as_u64(), line["id"].as_u64()) else { continue };
        if let Some(slot) = lines.get_mut(n as usize) {
            *slot = found.iter().position(|c| c["id"].as_u64() == Some(id));
        }
    }
    let missing = lines.iter().filter(|l| l.is_none()).count();
    if missing * 5 > cues.len() {
        bail!("L'IA a oublié trop de répliques ({missing} sur {}). Réessayez.", cues.len());
    }
    // Une réplique oubliée va au personnage qui parlait juste avant.
    let mut previous = lines.iter().flatten().next().copied().unwrap_or(0);
    let lines: Vec<usize> = lines
        .into_iter()
        .map(|l| {
            previous = l.unwrap_or(previous);
            previous
        })
        .collect();
    Ok(Cast { characters: found.iter().map(read_character).collect(), lines, named: false })
}

/// Retire les personnages sans réplique et met les plus bavards en premier.
fn sorted(cast: Cast) -> Cast {
    let mut order: Vec<usize> =
        (0..cast.characters.len()).filter(|i| cast.count(*i) > 0).collect();
    order.sort_by_key(|i| std::cmp::Reverse(cast.count(*i)));
    let lines =
        cast.lines.iter().map(|l| order.iter().position(|o| o == l).unwrap_or(0)).collect();
    Cast { characters: order.iter().map(|i| cast.characters[*i].clone()).collect(), lines, ..cast }
}

/// Donne une voix à chaque personnage qui n'en a pas du bon type.
/// Un personnage principal reçoit une voix Gemini. Les autres reçoivent une voix Mistral
/// si une clé existe, puis une voix locale quand les voix Mistral sont déjà prises.
/// Une voix déjà choisie reste. Les voix de `reserved` servent à d'autres personnages.
pub fn assign_voices(cast: &mut Cast, reserved: &[&str], mistral: Access) {
    let mut used: BTreeMap<String, usize> = BTreeMap::new();
    let kept = cast.characters.iter().filter(|c| !c.voice.is_empty() && allowed(&c.voice, c.main));
    for voice in reserved.iter().copied().chain(kept.map(|c| c.voice.as_str())) {
        *used.entry(voice.to_string()).or_default() += 1;
    }
    for c in &mut cast.characters {
        if !c.voice.is_empty() && allowed(&c.voice, c.main) {
            continue;
        }
        let engines: &[Engine] = if c.main { &[Engine::Gemini] } else { &[Engine::Mistral, Engine::Local] };
        c.voice = pick(engines, mistral, c.gender, c.young, &used).expect("chaque genre a des voix");
        *used.entry(c.voice.clone()).or_default() += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voices::engine;

    #[test]
    fn main_characters_always_get_distinct_gemini_voices() {
        let c = |main, gender| Character {
            name: "x".into(), gender, young: false, main, voice: String::new(),
        };
        let mut cast = Cast {
            characters: vec![
                c(true, Gender::Female), c(true, Gender::Female), c(true, Gender::Male),
                c(false, Gender::Female), c(false, Gender::Female), c(false, Gender::Male),
            ],
            lines: vec![],
            named: true,
        };
        assign_voices(&mut cast, &[], Access::Closed);
        let voices: HashSet<_> = cast.characters.iter().map(|c| c.voice.clone()).collect();
        assert_eq!(voices.len(), 6);
        assert!(cast.characters.iter().all(|c| (engine(&c.voice) == Engine::Gemini) == c.main));
        // Un personnage qui devient principal change de type de voix.
        cast.characters[3].main = true;
        assign_voices(&mut cast, &[], Access::Closed);
        assert_eq!(engine(&cast.characters[3].voice), Engine::Gemini);
        // Avec Mistral, les seconds rôles prennent d'abord ses voix.
        cast.characters[4].voice.clear();
        cast.characters[5].voice.clear();
        assign_voices(&mut cast, &[], Access::All);
        assert!(cast.characters[4..].iter().all(|c| engine(&c.voice) == Engine::Mistral));
    }
}
