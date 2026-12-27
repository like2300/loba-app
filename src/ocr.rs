//! Lecture des sous-titres incrustés dans l'image.
//!
//! 1. FFmpeg extrait la zone choisie, 5 images par seconde.
//! 2. Loba repère localement les changements de texte. Rien ne part sur Internet ici.
//! 3. Une image par texte différent va à Gemini, regroupée en planches numérotées.

use crate::{
    ai::{Ai, inline},
    media::{Killed, Media, Track, ffmpeg, input, last_line},
    subs::Cue,
    task::Task,
};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{io::Read, process::{Command, Stdio}};

/// Zone des sous-titres, en fractions de l'image (0 à 1).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

const FPS: f64 = 5.0;
const PER_SHEET: usize = 8;
const SHEETS_PER_CALL: usize = 6;

pub struct Segment {
    start: f64,
    end: f64,
    image: Vec<u8>,
    ink: usize,
}

/// Lit le texte incrusté dans une zone de l'image.
pub fn read(media: &Media, area: Area, ai: &Ai, task: &Task) -> Result<Vec<Cue>> {
    let (segments, w, h) = find_segments(media, area, task)?;
    recognise_all(segments, w, h, ai, task)
}

/// Lit une piste de sous-titres en images. La vidéo n'est pas décodée : c'est rapide.
pub fn read_track(media: &Media, track: &Track, ai: &Ai, task: &Task) -> Result<Vec<Cue>> {
    let w = 960;
    let h = (w as f64 * media.height as f64 / media.width.max(1) as f64 / 2.0).round() as usize * 2;
    let mut cmd = ffmpeg();
    cmd.arg("-i").arg(input(&media.path)).arg("-filter_complex").arg(format!(
        "color=black:s={}x{}:r={FPS}:d={:.2}[fond];[fond][0:{}]overlay,scale={w}:{h}:flags=area,format=gray[v]",
        media.width, media.height, media.duration, track.index
    ));
    cmd.args(["-map", "[v]"]);
    let mut segments = segments(cmd, w, h, media.duration, task, bright)?;
    let h = tighten(&mut segments, w, h);
    recognise_all(segments, w, h, ai, task)
}

/// Garde seulement les lignes écrites, à la même hauteur pour tous les extraits.
fn tighten(segments: &mut [Segment], w: usize, h: usize) -> usize {
    let rows = |s: &Segment| {
        let ink = |y: &usize| s.image[y * w..(y + 1) * w].iter().any(|v| *v > 90);
        let first = (0..h).find(ink).unwrap_or(0);
        (first, (0..h).rev().find(ink).unwrap_or(first) + 1)
    };
    let height = segments.iter().map(|s| rows(s)).map(|(a, b)| b - a).max().unwrap_or(h);
    let height = (height + 12).min(h) / 2 * 2;
    for s in segments {
        let (first, last) = rows(s);
        let top = first.saturating_sub((height - (last - first)) / 2).min(h - height);
        s.image = s.image[top * w..(top + height) * w].to_vec();
    }
    height
}

/// Sur un fond noir, tout ce qui est clair est du texte.
fn bright(gray: &[u8], _: usize, _: usize) -> Vec<bool> {
    gray.iter().map(|g| *g > 90).collect()
}

/// Cherche sans IA si la vidéo a du texte incrusté en bas, sur des images réparties.
/// Le résultat est une proposition : un décor peut ressembler à du texte.
pub fn spot(media: &Media) -> Option<Area> {
    const SHOTS: usize = 36;
    const W: usize = 640;
    let h = (W as f64 * media.height as f64 * 0.3 / media.width.max(1) as f64 / 2.0).round() as usize * 2;
    let (mut top, mut bottom, mut hits) = (h, 0, 0);
    for i in 0..SHOTS {
        let at = media.duration * (i as f64 + 0.5) / SHOTS as f64;
        let out = ffmpeg()
            .args(["-ss", &format!("{at:.2}"), "-i"])
            .arg(input(&media.path))
            .args(["-map", "0:V:0", "-frames:v", "1", "-vf"])
            .arg(format!("crop=iw:ih*0.3:0:ih*0.7,scale={W}:{h}:flags=area,format=gray"))
            .args(["-f", "rawvideo", "-"])
            .output()
            .ok()?;
        if out.stdout.len() == W * h
            && let Some((a, b)) = text_band(&text_mask(&out.stdout, W, h), W, h)
        {
            hits += 1;
            top = top.min(a);
            bottom = bottom.max(b);
        }
    }
    if hits * 5 < SHOTS {
        return None;
    }
    let row = |y: usize| 0.7 + 0.3 * y as f64 / h as f64;
    // Une marge laisse la place à une deuxième ligne de texte.
    let (y, end) = ((row(top) - 0.05).max(0.6), (row(bottom) + 0.02).min(1.0));
    Some(Area { x: 0.05, y, w: 0.9, h: end - y })
}

/// Une ligne de texte : beaucoup de traits fins, sur une bande basse et centrée.
fn text_band(mask: &[bool], w: usize, h: usize) -> Option<(usize, usize)> {
    let strokes = |y: usize| mask[y * w..(y + 1) * w].windows(2).filter(|p| p[0] != p[1]).count();
    let busy: Vec<bool> = (0..h).map(|y| strokes(y) >= 16).collect();
    let mut best = (0, 0);
    let mut from = None;
    for y in 0..=h {
        match (y < h && busy[y], from) {
            (true, None) => from = Some(y),
            (false, Some(a)) => {
                if y - a > best.1 - best.0 {
                    best = (a, y);
                }
                from = None;
            }
            _ => {}
        }
    }
    let (a, b) = best;
    let columns: Vec<usize> =
        (0..w).filter(|x| (a..b).any(|y| mask[y * w + x])).collect();
    let (left, right) = (*columns.first()?, *columns.last()?);
    let centred = left.abs_diff(w - 1 - right) < w / 10;
    let height = b - a;
    ((h / 14..h / 2).contains(&height) && centred && left > w / 40).then_some((a, b))
}

fn recognise_all(segments: Vec<Segment>, w: usize, h: usize, ai: &Ai, task: &Task) -> Result<Vec<Cue>> {
    if segments.is_empty() {
        bail!("Aucun texte trouvé dans l'image. Placez le rectangle sur les sous-titres.");
    }
    let mut texts = vec![String::new(); segments.len()];
    let batches = segments.len().div_ceil(PER_SHEET * SHEETS_PER_CALL);
    for (b, batch) in segments.chunks(PER_SHEET * SHEETS_PER_CALL).enumerate() {
        task.progress(
            &format!("Lecture du texte ({}/{batches})", b + 1),
            0.6 + 0.4 * b as f32 / batches as f32,
        );
        let first = b * PER_SHEET * SHEETS_PER_CALL;
        for (n, text) in recognise(batch, first, w, h, ai, task)? {
            if let Some(slot) = texts.get_mut(n) {
                *slot = text;
            }
        }
    }
    let cues = merge(segments.iter().zip(texts).map(|(s, text)| (s.start, s.end, text)));
    if cues.is_empty() {
        bail!("L'IA n'a lu aucun sous-titre. Déplacez le rectangle et réessayez.");
    }
    Ok(cues)
}

pub fn find_segments(media: &Media, area: Area, task: &Task) -> Result<(Vec<Segment>, usize, usize)> {
    let even = |v: f64, max: u32| ((v * max as f64 / 2.0).round() as u32 * 2).min(max / 2 * 2);
    let (cw, ch) = (even(area.w, media.width).max(16), even(area.h, media.height).max(16));
    let (cx, cy) = (
        even(area.x, media.width).min(media.width.saturating_sub(cw)),
        even(area.y, media.height).min(media.height.saturating_sub(ch)),
    );
    // Assez large pour lire le texte, assez petit pour un vieux processeur.
    let w = cw.min(960) as usize / 2 * 2;
    let h = ((w as f64 * ch as f64 / cw as f64 / 2.0).round() as usize * 2).max(2);

    let mut cmd = ffmpeg();
    // Sauter les images non référencées accélère beaucoup le décodage.
    cmd.args(["-skip_frame", "noref", "-i"])
        .arg(input(&media.path))
        .args(["-map", "0:v:0", "-an", "-sn", "-vf"])
        .arg(format!("crop={cw}:{ch}:{cx}:{cy},fps={FPS},scale={w}:{h}:flags=area,format=gray"));
    Ok((segments(cmd, w, h, media.duration, task, text_mask)?, w, h))
}

/// Suit le texte image par image et garde un extrait par texte différent.
fn segments(
    mut cmd: Command,
    w: usize,
    h: usize,
    duration: f64,
    task: &Task,
    find_text: fn(&[u8], usize, usize) -> Vec<bool>,
) -> Result<Vec<Segment>> {
    let mut child = Killed(
        cmd.args(["-f", "rawvideo", "-"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("FFmpeg est introuvable")?,
    );
    let mut stdout = child.0.stdout.take().context("stdout absent")?;
    let mut stderr = child.0.stderr.take().context("stderr absent")?;
    let errors = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        buf
    });

    let mut segments: Vec<Segment> = Vec::new();
    let mut current: Option<(Segment, Vec<bool>)> = None;
    let mut frame = vec![0u8; w * h];
    let mut n = 0usize;
    while read_frame(&mut stdout, &mut frame)? {
        let time = n as f64 / FPS;
        if n % 50 == 0 {
            task.check()?;
            task.progress("Recherche des sous-titres dans l'image", (time / duration) as f32 * 0.6);
        }
        n += 1;
        let mask = find_text(&frame, w, h);
        let ink = mask.iter().filter(|m| **m).count();
        // Dans une image entière, une réplique courte occupe très peu de place.
        let has_text = ink * 400 > w * h || (ink > 120 && h * 3 > w);
        if let Some((segment, reference)) = &mut current {
            if has_text && similar(reference, &mask) {
                segment.end = time + 1.0 / FPS;
                // On garde l'image la plus nette : un fondu commence avec peu d'encre.
                if ink > segment.ink {
                    segment.ink = ink;
                    segment.image.copy_from_slice(&frame);
                    *reference = mask;
                }
                continue;
            }
            segments.extend(current.take().map(|c| c.0));
        }
        if has_text {
            let segment = Segment { start: time, end: time + 1.0 / FPS, image: frame.clone(), ink };
            current = Some((segment, mask));
        }
    }
    segments.extend(current.map(|c| c.0));
    if !child.0.wait()?.success() {
        bail!("FFmpeg a échoué : {}", last_line(&errors.join().unwrap_or_default()));
    }
    // Une seule image isolée est un éclair ou une transition, pas un sous-titre.
    segments.retain(|s| s.end - s.start > 1.5 / FPS);
    Ok(segments)
}

fn read_frame(r: &mut impl Read, buf: &mut [u8]) -> Result<bool> {
    let mut at = 0;
    while at < buf.len() {
        match r.read(&mut buf[at..])? {
            0 => return Ok(false),
            n => at += n,
        }
    }
    Ok(true)
}

/// Pixels clairs très proches d'un contour sombre : l'aspect habituel d'un sous-titre.
fn text_mask(gray: &[u8], w: usize, h: usize) -> Vec<bool> {
    const REACH: usize = 3;
    // Distance à un pixel sombre, sur la ligne puis sur la colonne.
    let mut near = vec![false; w * h];
    for y in 0..h {
        let row = &gray[y * w..(y + 1) * w];
        let mut since = REACH + 1;
        for x in 0..w {
            since = if row[x] < 70 { 0 } else { since + 1 };
            near[y * w + x] = since <= REACH;
        }
        since = REACH + 1;
        for x in (0..w).rev() {
            since = if row[x] < 70 { 0 } else { since + 1 };
            near[y * w + x] |= since <= REACH;
        }
    }
    gray.iter().zip(near).map(|(g, n)| *g > 165 && n).collect()
}

fn similar(a: &[bool], b: &[bool]) -> bool {
    let (mut both, mut any) = (0usize, 0usize);
    for (a, b) in a.iter().zip(b) {
        both += (*a && *b) as usize;
        any += (*a || *b) as usize;
    }
    both * 2 > any
}

fn recognise(
    batch: &[Segment],
    first: usize,
    w: usize,
    h: usize,
    ai: &Ai,
    task: &Task,
) -> Result<Vec<(usize, String)>> {
    let mut parts = Vec::new();
    for (s, sheet) in batch.chunks(PER_SHEET).enumerate() {
        let numbered: Vec<(usize, &[u8])> = sheet
            .iter()
            .enumerate()
            .map(|(i, seg)| (first + s * PER_SHEET + i, seg.image.as_slice()))
            .collect();
        parts.push(inline("image/jpeg", &draw_sheet(&numbered, w, h)?));
    }
    parts.push(json!({ "text":
        "Chaque planche contient des extraits d'une vidéo, l'un sous l'autre. Le numéro de \
         l'extrait est écrit à gauche, dans la marge blanche. Pour chaque numéro, recopie \
         exactement le sous-titre, dans sa langue, sur une seule ligne, avec sa ponctuation et \
         ses accents. Ne traduis pas et n'invente rien. Si l'extrait ne contient pas de \
         sous-titre, donne un texte vide." }));
    let schema = json!({
        "type": "ARRAY",
        "items": {
            "type": "OBJECT",
            "properties": { "n": { "type": "INTEGER" }, "text": { "type": "STRING" } },
            "required": ["n", "text"]
        }
    });
    let reply = ai.json(parts, schema, task)?;
    let list = reply.as_array().context("L'IA a donné une réponse inattendue.")?;
    Ok(list
        .iter()
        .filter_map(|v| {
            let text = v["text"].as_str()?.split_whitespace().collect::<Vec<_>>().join(" ");
            Some((v["n"].as_u64()? as usize, text))
        })
        .collect())
}

const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7], [2, 6, 2, 2, 7], [7, 1, 7, 4, 7], [7, 1, 7, 1, 7], [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7], [7, 4, 7, 5, 7], [7, 1, 1, 1, 1], [7, 5, 7, 5, 7], [7, 5, 7, 1, 7],
];

/// Empile les extraits, avec leur numéro dans une marge blanche.
fn draw_sheet(crops: &[(usize, &[u8])], w: usize, h: usize) -> Result<Vec<u8>> {
    const MARGIN: usize = 100;
    const SCALE: usize = 6;
    const GAP: usize = 8;
    let width = MARGIN + w;
    let row = h.max(5 * SCALE + 4) + GAP;
    let mut sheet = vec![255u8; width * row * crops.len()];
    for (i, (number, image)) in crops.iter().enumerate() {
        let top = i * row;
        for y in 0..h {
            let at = (top + y) * width + MARGIN;
            sheet[at..at + w].copy_from_slice(&image[y * w..(y + 1) * w]);
        }
        for (d, digit) in number.to_string().bytes().enumerate() {
            let glyph = DIGITS[(digit - b'0') as usize];
            for y in 0..5 * SCALE {
                for x in 0..3 * SCALE {
                    if glyph[y / SCALE] >> (2 - x / SCALE) & 1 == 1 {
                        sheet[(top + 2 + y) * width + 4 + d * 4 * SCALE + x] = 0;
                    }
                }
            }
        }
    }
    let mut jpeg = Vec::new();
    jpeg_encoder::Encoder::new(&mut jpeg, 85).encode(
        &sheet,
        width as u16,
        (row * crops.len()) as u16,
        jpeg_encoder::ColorType::Luma,
    )?;
    Ok(jpeg)
}

/// Réunit les extraits voisins qui portent le même texte.
fn merge(items: impl Iterator<Item = (f64, f64, String)>) -> Vec<Cue> {
    let mut cues: Vec<Cue> = Vec::new();
    for (start, end, text) in items {
        if !text.chars().any(char::is_alphanumeric) {
            continue;
        }
        match cues.last_mut() {
            Some(last) if start - last.end < 0.5 && same_text(&last.text, &text) => last.end = end,
            _ => cues.push(Cue { start, end, text, speaker: None }),
        }
    }
    cues
}

fn same_text(a: &str, b: &str) -> bool {
    let clean = |s: &str| -> Vec<char> {
        s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
    };
    let (a, b) = (clean(a), clean(b));
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (diagonal + (ca != cb) as usize).min(row[j] + 1).min(row[j + 1] + 1);
            diagonal = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()] * 10 <= a.len().max(b.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_repeats_only() {
        let c = merge(
            [
                (0.0, 1.0, "Attends-moi, Aiko !"), (1.0, 2.0, "Attends moi, Aiko!"),
                (2.0, 3.0, ""), (3.0, 4.0, "Oui."), (4.0, 5.0, "Non."),
            ]
            .map(|(a, b, t)| (a, b, t.to_string()))
            .into_iter(),
        );
        assert_eq!(c.len(), 3);
        assert_eq!((c[0].start, c[0].end), (0.0, 2.0));
    }
}
