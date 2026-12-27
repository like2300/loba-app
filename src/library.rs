//! Bibliothèque : les animés, leur cover, leurs vidéos et la mémoire des voix.
//!
//! Tout est dans ~/.local/share/loba, ou AppData sur Windows. Retirer un élément ici n'efface jamais une vidéo.

use crate::{
    cast::{Cast, Character},
    media::{Media, ffmpeg, input, last_line},
    project::Source,
    speech::hash,
};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const COVER: (u32, u32) = (360, 540);
pub const THUMB: (u32, u32) = (480, 270);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    /// Empreinte Argon2 du mot de passe. Le mot de passe lui-même n'est jamais gardé.
    pub password: Option<String>,
    pub series: Vec<Series>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Series {
    pub id: String,
    pub name: String,
    pub locked: bool,
    /// Voix déjà données. Un personnage connu garde toujours la sienne.
    pub voices: Vec<Character>,
    pub episodes: Vec<Episode>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Episode {
    pub id: String,
    pub title: String,
    pub locked: bool,
    pub original: PathBuf,
    /// Vidéo avec la voix française.
    pub video: PathBuf,
    pub duration: f64,
    /// Où reprendre la lecture, en secondes.
    pub position: f64,
    /// Dernière lecture et ajout, en secondes depuis 1970. Zéro : inconnu.
    pub watched_at: u64,
    pub added_at: u64,
    pub opening: Option<(f64, f64)>,
    pub ending: Option<(f64, f64)>,
    /// Personnages qui ont une voix provisoire dans cette vidéo.
    pub temporary: Vec<String>,
    /// Origine des sous-titres, pour refaire la vidéo avec les vraies voix.
    pub source: Option<Source>,
}

fn dir() -> PathBuf {
    crate::platform::data_dir()
}

pub fn file() -> PathBuf {
    dir().join("bibliotheque.json")
}

fn images() -> PathBuf {
    dir().join("images")
}

/// Vidéos de l'accueil, avec leur animé.
pub struct Board<'a> {
    /// À reprendre, sinon la suite de la dernière vidéo finie, sinon la plus récente.
    pub first: Option<(&'a Series, &'a Episode)>,
    pub resume: Vec<(&'a Series, &'a Episode)>,
    pub latest: Vec<(&'a Series, &'a Episode)>,
}

const SHELF: usize = 12;

/// Un contenu verrouillé n'apparaît qu'après le mot de passe.
pub fn board<'a>(library: &'a Library, unlocked: bool) -> Board<'a> {
    let mut all: Vec<_> = library
        .series
        .iter()
        .filter(|s| unlocked || !s.locked)
        .flat_map(|s| s.episodes.iter().map(move |e| (s, e)))
        .filter(|(_, e)| (unlocked || !e.locked) && e.video.exists())
        .collect();
    all.sort_by_key(|(_, e)| std::cmp::Reverse(e.added_at));
    let mut resume: Vec<_> = all.iter().filter(|(_, e)| e.is_started()).copied().collect();
    resume.sort_by_key(|(_, e)| std::cmp::Reverse(e.watched_at));
    let last = all.iter().filter(|(_, e)| e.watched_at > 0).max_by_key(|(_, e)| e.watched_at);
    let first = match last {
        Some((s, e)) if !e.is_started() => s.next(&e.id, unlocked).map(|next| (*s, next)),
        _ => None,
    };
    let first = first.or(resume.first().copied()).or(all.first().copied());
    let id = first.map(|(_, e)| e.id.as_str());
    let others = |list: Vec<(&'a Series, &'a Episode)>| {
        list.into_iter().filter(|(_, e)| Some(e.id.as_str()) != id).take(SHELF).collect()
    };
    Board { first, resume: others(resume), latest: others(all) }
}

impl Episode {
    /// Commencée, et pas encore finie.
    pub fn is_started(&self) -> bool {
        self.position > 10.0 && self.position < self.duration * 0.95
    }
}

impl Library {
    pub fn load() -> Result<Self> {
        match fs::read(file()) {
            Ok(bytes) => {
                let mut library: Self = serde_json::from_slice(&bytes)
                    .with_context(|| format!("La bibliothèque est abîmée : {}", file().display()))?;
                for c in library.series.iter_mut().flat_map(|s| &mut s.voices) {
                    c.voice = crate::voices::current(&c.voice);
                }
                Ok(library)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).context("Impossible de lire la bibliothèque"),
        }
    }

    pub fn save(&self) -> Result<()> {
        fs::create_dir_all(dir())?;
        let tmp = file().with_extension("tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(tmp, file()).context("Impossible d'enregistrer la bibliothèque")
    }

    pub fn set_password(&mut self, password: &str) -> Result<()> {
        use argon2::password_hash::{PasswordHasher, phc::PasswordHash};
        let hash: PasswordHash = argon2::Argon2::default()
            .hash_password(password.as_bytes())
            .map_err(|e| anyhow::anyhow!("Mot de passe refusé : {e}"))?;
        self.password = Some(hash.to_string());
        Ok(())
    }

    pub fn check_password(&self, password: &str) -> bool {
        use argon2::password_hash::{PasswordVerifier, phc::PasswordHash};
        self.password.as_deref().and_then(|h| PasswordHash::new(h).ok()).is_some_and(|h| {
            argon2::Argon2::default().verify_password(password.as_bytes(), &h).is_ok()
        })
    }

    pub fn get(&self, id: &str) -> Option<&Series> {
        self.series.iter().find(|s| s.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Series> {
        self.series.iter_mut().find(|s| s.id == id)
    }

    pub fn create(&mut self, name: &str) -> String {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let id = hash(&[name, &now.to_string()]);
        let name = match name.trim() {
            "" => "Sans nom",
            n => n,
        };
        self.series.push(Series { id: id.clone(), name: name.into(), ..Default::default() });
        self.series.sort_by_key(|s| normal(&s.name));
        id
    }

    pub fn rename(&mut self, id: &str, name: &str) {
        if let Some(s) = self.get_mut(id)
            && !name.trim().is_empty()
        {
            s.name = name.trim().into();
        }
        self.series.sort_by_key(|s| normal(&s.name));
    }

    /// Animé déjà créé qui contient cette vidéo, ou qui porte ce nom.
    pub fn find(&self, video: &Path, name: &str) -> Option<&Series> {
        let name = normal(name);
        self.series
            .iter()
            .find(|s| s.episodes.iter().any(|e| e.original == video || e.video == video))
            .or_else(|| self.series.iter().find(|s| normal(&s.name) == name))
    }

    pub fn remove(&mut self, id: &str) {
        if let Some(s) = self.get(id) {
            let _ = fs::remove_file(cover_file(&s.id));
            for e in &s.episodes {
                let _ = fs::remove_file(thumb_file(&e.id));
                remove_copy(&e.original);
            }
        }
        self.series.retain(|s| s.id != id);
    }
}

/// Android copie dans « fichiers » les vidéos sans chemin lisible. Personne d'autre ne peut les effacer.
fn remove_copy(original: &Path) {
    if original.parent() == Some(dir().join("fichiers").as_path()) {
        let _ = fs::remove_file(original);
    }
}

impl Series {
    pub fn episode(&self, id: &str) -> Option<&Episode> {
        self.episodes.iter().find(|e| e.id == id)
    }

    pub fn episode_mut(&mut self, id: &str) -> Option<&mut Episode> {
        self.episodes.iter_mut().find(|e| e.id == id)
    }

    /// `unlocked` : le mot de passe a été donné, les vidéos verrouillées comptent aussi.
    pub fn next(&self, id: &str, unlocked: bool) -> Option<&Episode> {
        let at = self.episodes.iter().position(|e| e.id == id)?;
        self.episodes[at + 1..].iter().find(|e| e.video.exists() && (unlocked || !e.locked))
    }

    /// Ajoute une vidéo traduite, ou remplace la version précédente du même original.
    pub fn add(&mut self, original: &Path, video: &Path, duration: f64) -> String {
        let id = hash(&[&self.id, &original.to_string_lossy()]);
        let title = original.file_stem().unwrap_or_default().to_string_lossy();
        let old = self.episode(&id).cloned().unwrap_or_default();
        self.episodes.retain(|e| e.id != id);
        self.episodes.push(Episode {
            id: id.clone(),
            title: title.trim_end_matches(" - VF Loba").into(),
            original: original.into(),
            video: video.into(),
            duration,
            position: 0.0,
            added_at: now(),
            ..old
        });
        self.episodes.sort_by_key(|e| natural(&e.title));
        id
    }

    /// Retire une vidéo de la liste. Le fichier vidéo reste sur le disque.
    pub fn forget(&mut self, id: &str) {
        let _ = fs::remove_file(thumb_file(id));
        if let Some(e) = self.episode(id) {
            remove_copy(&e.original);
        }
        self.episodes.retain(|e| e.id != id);
    }

    /// Donne leur voix habituelle aux personnages déjà connus.
    pub fn apply_voices(&self, cast: &mut Cast, mistral: crate::voices::Access) {
        for c in &mut cast.characters {
            if let Some(known) = self.known(&c.name) {
                *c = Character { name: c.name.clone(), ..known.clone() };
            }
        }
        // Un nouveau personnage ne prend pas la voix d'un autre, même absent de cet épisode.
        let present: Vec<String> = cast.characters.iter().map(|c| normal(&c.name)).collect();
        let absent: Vec<&str> = self
            .voices
            .iter()
            .filter(|v| !present.contains(&normal(&v.name)))
            .map(|v| v.voice.as_str())
            .collect();
        for c in &mut cast.characters {
            if self.known(&c.name).is_none() && self.voices.iter().any(|v| v.voice == c.voice) {
                c.voice.clear();
            }
        }
        crate::cast::assign_voices(cast, &absent, mistral);
    }

    pub fn known(&self, name: &str) -> Option<&Character> {
        if is_generic(name) {
            return None;
        }
        self.voices.iter().find(|v| normal(&v.name) == normal(name))
    }

    pub fn remember(&mut self, c: &Character) {
        if is_generic(&c.name) || c.voice.is_empty() {
            return;
        }
        match self.voices.iter_mut().find(|v| normal(&v.name) == normal(&c.name)) {
            Some(known) => *known = Character { name: known.name.clone(), ..c.clone() },
            None => self.voices.push(c.clone()),
        }
    }
}

/// « Homme 1 » n'est pas la même personne d'un épisode à l'autre.
fn is_generic(name: &str) -> bool {
    let n = normal(name);
    n.ends_with(|c: char| c.is_ascii_digit())
        || matches!(
            n.as_str(),
            "" | "autresvoix" | "inconnu" | "inconnue" | "homme" | "femme" | "fille" | "garcon"
                | "enfant" | "foule" | "voix" | "tous"
        )
}

/// Compare les noms sans tenir compte des accents, des majuscules et de la ponctuation.
pub fn normal(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter_map(|c| match c {
            'à' | 'â' | 'ä' | 'ā' => Some('a'),
            'é' | 'è' | 'ê' | 'ë' | 'ē' => Some('e'),
            'î' | 'ï' | 'ī' => Some('i'),
            'ô' | 'ö' | 'ō' => Some('o'),
            'ù' | 'û' | 'ü' | 'ū' => Some('u'),
            'ç' => Some('c'),
            c if c.is_alphanumeric() => Some(c),
            _ => None,
        })
        .collect()
}

/// Clé de tri qui place « 2 » avant « 10 ».
fn natural(s: &str) -> String {
    let (mut out, mut number) = (String::new(), String::new());
    for c in s.to_lowercase().chars().chain(['\0']) {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        if !number.is_empty() {
            out.push_str(&format!("{:0>8}", number.trim_start_matches('0')));
            number.clear();
        }
        out.push(c);
    }
    out
}

const UNKNOWN: &str = "Mes vidéos";

/// Nom de l'animé : le nom de série écrit dans la vidéo, sinon son titre, sinon le nom du fichier.
/// Le titre seul est peu sûr : c'est souvent celui de l'épisode, ou une publicité.
pub fn anime_name(media: &Media) -> String {
    let file = media.path.file_stem().unwrap_or_default().to_string_lossy();
    name_from(&media.show, &media.title, &file)
}

fn name_from(show: &str, title: &str, file: &str) -> String {
    let junk = |s: &str| {
        let s = s.to_lowercase();
        s.is_empty() || ["www.", "http", ".com", ".net", ".org", "encod"].iter().any(|w| s.contains(w))
    };
    if !junk(show) {
        return show.into();
    }
    let title = if junk(title) { "" } else { title };
    let (from_title, sure) = split_name(title);
    if sure {
        return from_title;
    }
    let (from_file, _) = split_name(file);
    if from_file != UNKNOWN || title.is_empty() { from_file } else { title.into() }
}

/// « [Groupe] Mon Animé - 05 [1080p] » donne « Mon Animé ».
/// Le deuxième résultat est vrai quand un numéro d'épisode suit clairement le nom.
fn split_name(stem: &str) -> (String, bool) {
    let mut clean = String::new();
    let mut depth = 0;
    for c in stem.trim_end_matches(" - VF Loba").chars() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth -= 1,
            '_' if depth == 0 => clean.push(' '),
            _ if depth == 0 => clean.push(c),
            _ => {}
        }
    }
    if !clean.trim().contains(' ') {
        clean = clean.replace('.', " ");
    }
    let words: Vec<&str> = clean.split_whitespace().collect();
    let number = |w: &str| {
        let w = w.split('v').next().unwrap_or("");
        !w.is_empty() && w.len() <= 4 && w.chars().all(|c| c.is_ascii_digit())
    };
    let marker = |w: &str| {
        let w = w.to_lowercase();
        matches!(w.as_str(), "episode" | "épisode" | "ep" | "saison" | "season")
            || ["s", "e", "ep"].iter().any(|p| {
                w.strip_prefix(p).is_some_and(|r| {
                    r.starts_with(|c: char| c.is_ascii_digit())
                        && r.chars().all(|c| c.is_ascii_digit() || c == 'e')
                })
            })
    };
    // Le tiret suivi d'un numéro est le signe le plus sûr : « Mob Psycho 100 - 05 ».
    let sure = (1..words.len())
        .find(|&i| words[i] == "-" && words.get(i + 1).is_some_and(|w| number(w) || marker(w)))
        .or_else(|| (1..words.len()).find(|&i| marker(words[i])));
    let cut = sure
        .or_else(|| (1..words.len()).rev().find(|&i| number(words[i])))
        .unwrap_or(words.len());
    let name = words[..cut].join(" ").trim_matches(|c: char| c == '-' || c.is_whitespace()).to_string();
    let first = words.first().copied().unwrap_or("");
    if name.is_empty() || (cut == 1 && marker(first)) || (words.len() <= 2 && marker(first)) {
        (UNKNOWN.into(), false)
    } else {
        (name, sure.is_some())
    }
}

pub fn cover_file(series: &str) -> PathBuf {
    images().join(format!("{series}.cover"))
}

pub fn thumb_file(episode: &str) -> PathBuf {
    images().join(format!("{episode}.vignette"))
}

/// Garde une image recadrée, en RVB brut : elle s'affiche ensuite sans décodage.
pub fn store(source: &Path, at: Option<f64>, (w, h): (u32, u32), target: &Path) -> Result<()> {
    let mut cmd = ffmpeg();
    if let Some(at) = at {
        cmd.args(["-ss", &format!("{at:.2}")]);
    }
    let out = cmd
        .arg("-i")
        .arg(input(source))
        .args(["-map", "0:v:0", "-frames:v", "1", "-vf"])
        .arg(format!("scale={w}:{h}:force_original_aspect_ratio=increase:flags=area,crop={w}:{h}"))
        .args(["-pix_fmt", "rgb24", "-f", "rawvideo", "-"])
        .output()?;
    if out.stdout.len() != (w * h * 3) as usize {
        bail!("Cette image n'est pas lisible : {}", last_line(&out.stderr));
    }
    fs::create_dir_all(images())?;
    fs::write(target, out.stdout)?;
    Ok(())
}

pub fn set_cover(series: &str, image: &Path) -> Result<()> {
    store(image, None, COVER, &cover_file(series))
}

/// Petite cover, décodée hors du fil de l'interface.
pub fn store_small(image: &Path) -> Result<slint::SharedPixelBuffer<slint::Rgb8Pixel>> {
    const SIZE: (u32, u32) = (108, 162);
    let raw = image.with_extension("brut");
    store(image, None, SIZE, &raw)?;
    Ok(slint::SharedPixelBuffer::clone_from_slice(&fs::read(raw)?, SIZE.0, SIZE.1))
}

pub fn make_thumb(episode: &str, media: &Media) -> Result<()> {
    store(&media.path, Some(media.duration * 0.3), THUMB, &thumb_file(episode))
}

pub type Pixels = slint::SharedPixelBuffer<slint::Rgb8Pixel>;

pub fn load_pixels(path: &Path, (w, h): (u32, u32)) -> Option<Pixels> {
    let bytes = fs::read(path).ok().filter(|b| b.len() == (w * h * 3) as usize)?;
    Some(Pixels::clone_from_slice(&bytes, w, h))
}

pub fn load_image(path: &Path, size: (u32, u32)) -> Option<slint::Image> {
    load_pixels(path, size).map(slint::Image::from_rgb8)
}

/// Vignette réduite de moitié : une longue liste tient en mémoire.
pub fn load_small_thumb(episode: &str) -> Option<slint::Image> {
    let full = load_pixels(&thumb_file(episode), THUMB)?;
    let (w, source) = (THUMB.0 as usize, full.as_slice());
    let mut half = Pixels::new(THUMB.0 / 2, THUMB.1 / 2);
    for (i, p) in half.make_mut_slice().iter_mut().enumerate() {
        let at = i / (w / 2) * 2 * w + i % (w / 2) * 2;
        let four = [at, at + 1, at + w, at + w + 1].map(|n| source[n]);
        let mean = |c: fn(&slint::Rgb8Pixel) -> u8| (four.iter().map(|p| c(p) as u32).sum::<u32>() / 4) as u8;
        *p = slint::Rgb8Pixel { r: mean(|p| p.r), g: mean(|p| p.g), b: mean(|p| p.b) };
    }
    Some(slint::Image::from_rgb8(half))
}

/// Vrai quand la vignette manque, ou date d'une version qui les faisait plus petites.
pub fn needs_thumb(episode: &str) -> bool {
    fs::metadata(thumb_file(episode)).map_or(true, |m| m.len() != (THUMB.0 * THUMB.1 * 3) as u64)
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voices::Gender;

    fn person(name: &str, main: bool, voice: &str) -> Character {
        Character { name: name.into(), gender: Gender::Female, young: false, main, voice: voice.into() }
    }

    #[test]
    fn board_shows_what_to_watch_next() {
        let here = std::env::current_exe().unwrap();
        let mut library = Library::default();
        let id = library.create("Test");
        let series = library.get_mut(&id).unwrap();
        for n in 1..=3 {
            series.add(Path::new(&format!("Test - 0{n}.mkv")), &here, 1000.0);
        }
        let titles = |l: &Library, unlocked| {
            let b = board(l, unlocked);
            let name = |(_, e): &(&Series, &Episode)| e.title.clone();
            (b.first.as_ref().map(name), b.resume.iter().map(name).collect::<Vec<_>>(), b.latest.len())
        };
        let e = &mut library.get_mut(&id).unwrap().episodes;
        (e[0].position, e[0].watched_at) = (1000.0, 5);
        // Une vidéo finie donne la suivante.
        assert_eq!(titles(&library, false), (Some("Test - 02".into()), vec![], 2));
        let e = &mut library.get_mut(&id).unwrap().episodes;
        (e[2].position, e[2].watched_at) = (500.0, 6);
        assert_eq!(titles(&library, false).0, Some("Test - 03".into()));
        library.get_mut(&id).unwrap().locked = true;
        assert_eq!(titles(&library, false), (None, vec![], 0));
        assert_eq!(titles(&library, true).0, Some("Test - 03".into()));
    }

    #[test]
    fn names_come_from_files() {
        for (file, name) in [
            ("[Groupe] Mon Animé - 05 [1080p]", "Mon Animé"),
            ("Mob Psycho 100 - 05", "Mob Psycho 100"),
            ("One_Piece_1071_VOSTFR", "One Piece"),
            ("Frieren.S01E05.1080p", "Frieren"),
            ("86 - 03v2", "86"),
            ("Naruto épisode 12", "Naruto"),
            ("Your Name", "Your Name"),
            ("épisode 01", "Mes vidéos"),
        ] {
            assert_eq!(name_from("", "", file), name, "{file}");
        }
    }

    #[test]
    fn names_written_in_the_video_come_first() {
        for (show, title, file, name) in [
            ("Mushishi", "La mer d'écriture", "ep 05", "Mushishi"),
            ("", "Mushishi - 05 - La mer d'écriture", "video", "Mushishi"),
            ("", "Mushishi S01E05", "05", "Mushishi"),
            // Un titre d'épisode seul ne remplace pas le nom du fichier.
            ("", "La mer d'écriture", "Mushishi - 05", "Mushishi"),
            ("", "Your Name", "épisode 01", "Your Name"),
            ("", "www.exemple.com", "Mushishi - 05", "Mushishi"),
        ] {
            assert_eq!(name_from(show, title, file), name, "{show} | {title} | {file}");
        }
    }

    #[test]
    fn password_is_checked_but_not_stored() {
        let mut l = Library::default();
        assert!(!l.check_password(""));
        l.set_password("motsecret").unwrap();
        assert!(l.check_password("motsecret") && !l.check_password("Motsecret"));
        assert!(!serde_json::to_string(&l).unwrap().contains("motsecret"));
    }

    #[test]
    fn episodes_sort_like_people_do() {
        let mut s = Series::default();
        for n in ["A - 10", "A - 2", "A - 1"] {
            s.add(Path::new(&format!("/x/{n}.mkv")), Path::new("/x/v.mkv"), 1.0);
        }
        let t: Vec<_> = s.episodes.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(t, ["A - 1", "A - 2", "A - 10"]);
        s.add(Path::new("/x/A - 2.mkv"), Path::new("/x/w.mkv"), 1.0);
        assert_eq!(s.episodes.len(), 3);
    }

    #[test]
    fn known_characters_keep_their_voice() {
        let mut s = Series::default();
        s.remember(&person("Aïko", true, "gemini:Kore"));
        s.remember(&person("Mère", false, "local:siwis:"));
        s.remember(&person("Femme 1", false, "local:jessica:"));
        assert_eq!(s.voices.len(), 2);
        let mut cast = Cast {
            // Gemini change d'avis sur l'importance d'Aiko : la voix ne doit pas changer.
            characters: vec![person("AIKO", false, "local:siwis:"), person("Rin", false, "local:siwis:")],
            lines: vec![0, 1],
            named: true,
        };
        s.apply_voices(&mut cast, crate::voices::Access::Closed);
        assert_eq!(cast.characters[0].voice, "gemini:Kore");
        assert!(cast.characters[0].main);
        assert_ne!(cast.characters[1].voice, "local:siwis:");
    }
}
