//! Repère l'opening et l'ending.
//!
//! 1. Les chapitres de la vidéo, quand ils ont un nom clair.
//! 2. Sinon, la musique commune à deux épisodes du même animé, par empreinte sonore.

use crate::{
    library::Episode,
    media::{Media, ffmpeg, input, last_line},
};
use anyhow::{Result, bail};
use std::{collections::HashMap, fs, path::PathBuf};

pub type Span = (f64, f64);

/// Durée d'une valeur de l'empreinte Chromaprint, en secondes.
const STEP: f64 = 4096.0 / 3.0 / 11025.0;
const SHORTEST: f64 = 40.0;
const LONGEST: f64 = 200.0;

pub fn from_chapters(media: &Media) -> (Option<Span>, Option<Span>) {
    let find = |names: &[&str]| {
        media.chapters.iter().find_map(|(start, end, title)| {
            let title = title.to_lowercase();
            let word = title.split(|c: char| !c.is_alphanumeric()).any(|w| names.contains(&w));
            (word && end - start < LONGEST).then_some((*start, *end))
        })
    };
    let ending = find(&["ed", "ending", "outro", "credits", "fin"]);
    let opening = find(&["op", "opening", "intro", "générique"]).filter(|o| Some(*o) != ending);
    (opening, ending)
}

/// Empreinte de toute la bande son d'origine, gardée dans le cache.
pub fn fingerprint(media: &Media) -> Result<Vec<u32>> {
    let dir = crate::speech::cache_dir().join("empreintes");
    let file: PathBuf = dir.join(crate::project::identity(media)?);
    if let Ok(bytes) = fs::read(&file) {
        return Ok(decode(&bytes));
    }
    let Some(track) = media.original_audio() else { bail!("vidéo sans son") };
    let out = ffmpeg()
        .arg("-i")
        .arg(input(&media.path))
        .args(["-map", &format!("0:{}", track.index), "-ac", "1", "-ar", "11025"])
        .args(["-f", "chromaprint", "-fp_format", "raw", "-"])
        .output()?;
    if !out.status.success() {
        bail!("empreinte impossible : {}", last_line(&out.stderr));
    }
    fs::create_dir_all(&dir)?;
    fs::write(&file, &out.stdout)?;
    Ok(decode(&out.stdout))
}

fn decode(bytes: &[u8]) -> Vec<u32> {
    bytes.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

/// Passages communs, en secondes dans `a` et dans `b`, du plus long au plus court.
pub fn common(a: &[u32], b: &[u32]) -> Vec<(Span, Span)> {
    // Les bits de poids fort sont les plus stables d'un encodage à l'autre.
    let key = |v: u32| v >> 12;
    let mut places: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, v) in b.iter().enumerate() {
        places.entry(key(*v)).or_default().push(i);
    }
    let mut votes: HashMap<isize, u32> = HashMap::new();
    for (i, v) in a.iter().enumerate() {
        // Une valeur présente partout est un silence.
        if let Some(found) = places.get(&key(*v)).filter(|p| p.len() < 40) {
            for j in found {
                *votes.entry(i as isize - *j as isize).or_default() += 1;
            }
        }
    }
    let mut shifts: Vec<(isize, u32)> = votes.into_iter().collect();
    shifts.sort_by_key(|(_, n)| std::cmp::Reverse(*n));

    let mut runs: Vec<(Span, Span)> = Vec::new();
    for (shift, _) in shifts.into_iter().take(30) {
        let from = shift.max(0) as usize;
        let to = a.len().min((b.len() as isize + shift).max(0) as usize);
        let mut start = None;
        let mut last = 0;
        // Une valeur compte si la majorité de ses voisines (deux secondes) se ressemblent aussi.
        // Sinon, des ressemblances de hasard prolongent le passage de plusieurs secondes.
        let near: Vec<bool> =
            (from..to).map(|i| (a[i] ^ b[(i as isize - shift) as usize]).count_ones() <= 8).collect();
        let close = |i: usize| {
            let i = i - from;
            let around = &near[i.saturating_sub(8)..(i + 9).min(near.len())];
            near[i] && around.iter().filter(|n| **n).count() * 10 >= around.len() * 6
        };
        for i in from..=to {
            let good = i < to && close(i);
            if good {
                start.get_or_insert(i);
                last = i;
            } else if let Some(s) = start
                // Trois secondes de différence coupent le passage.
                && (i == to || i - last > (3.0 / STEP) as usize)
            {
                let length = (last - s) as f64 * STEP;
                if (SHORTEST..LONGEST).contains(&length) {
                    let at = |i: usize| i as f64 * STEP;
                    let other = |i: usize| (i as isize - shift) as usize;
                    runs.push(((at(s), at(last)), (at(other(s)), at(other(last)))));
                }
                start = None;
            }
        }
    }
    runs.sort_by(|x, y| (y.0.1 - y.0.0).total_cmp(&(x.0.1 - x.0.0)));
    // Deux décalages voisins trouvent le même passage.
    let mut out: Vec<(Span, Span)> = Vec::new();
    for r in runs {
        if out.iter().all(|o| r.0.0 >= o.0.1 || r.0.1 <= o.0.0) {
            out.push(r);
        }
    }
    out
}

/// Opening et ending de cet épisode, et des autres épisodes comparés avec lui.
pub fn search(episode: &Episode, others: &[Episode]) -> Vec<(String, Option<Span>, Option<Span>)> {
    let open = |e: &Episode| Media::open(&e.original).or_else(|_| Media::open(&e.video));
    let Ok(media) = open(episode) else { return Vec::new() };
    let (mut opening, mut ending) = from_chapters(&media);
    let mut found = Vec::new();
    if (opening.is_none() || ending.is_none())
        && !others.is_empty()
        && let Ok(here) = fingerprint(&media)
    {
        // L'opening change parfois en cours de saison : on essaie plusieurs épisodes.
        for other in others.iter().rev().take(4) {
            let Ok(second) = open(other) else { continue };
            let Ok(there) = fingerprint(&second) else { continue };
            let shared = common(&here, &there);
            let mine = sort(shared.iter().map(|s| s.0), media.duration);
            let (o, e) = sort(shared.iter().map(|s| s.1), second.duration);
            opening = opening.or(mine.0);
            ending = ending.or(mine.1);
            found.push((other.id.clone(), o, e));
            if opening.is_some() && ending.is_some() {
                break;
            }
        }
    }
    found.push((episode.id.clone(), opening, ending));
    found
}

/// L'opening est dans la première moitié, l'ending dans la seconde.
pub fn sort(spans: impl Iterator<Item = Span>, duration: f64) -> (Option<Span>, Option<Span>) {
    let (mut opening, mut ending) = (None, None);
    for s in spans {
        let slot = if (s.0 + s.1) / 2.0 < duration / 2.0 { &mut opening } else { &mut ending };
        slot.get_or_insert(s);
    }
    (opening, ending)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(n: usize, mut seed: u32) -> Vec<u32> {
        (0..n)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed
            })
            .collect()
    }

    #[test]
    fn finds_the_shared_opening_and_ending() {
        let (op, ed) = (noise(720, 7), noise(710, 9));
        let mut a = [noise(300, 1), op.clone(), noise(5000, 2), ed.clone(), noise(100, 3)].concat();
        let b = [noise(900, 4), op, noise(4800, 5), ed, noise(250, 6)].concat();
        // Un autre encodage change quelques bits.
        a.iter_mut().step_by(3).for_each(|v| *v ^= 0b1011);
        let duration = a.len() as f64 * STEP;
        let (o, e) = sort(common(&a, &b).into_iter().map(|r| r.0), duration);
        let (o, e) = (o.unwrap(), e.unwrap());
        assert!((o.0 - 300.0 * STEP).abs() < 1.0 && (o.1 - 1020.0 * STEP).abs() < 1.0, "{o:?}");
        assert!((e.0 - 6020.0 * STEP).abs() < 1.0 && (e.1 - 6730.0 * STEP).abs() < 1.0, "{e:?}");
        assert!(common(&noise(6000, 11), &noise(6000, 12)).is_empty());
    }
}

/// Mesure sur de vraies vidéos : LOBA_A=a.mkv LOBA_B=b.mkv cargo test --release mesure -- --ignored --nocapture
#[test]
#[ignore]
fn mesure() {
    let f = |v: &str| fingerprint(&Media::open(std::env::var(v).unwrap().as_ref()).unwrap()).unwrap();
    println!("{:.1?}", common(&f("LOBA_A"), &f("LOBA_B")));
}
