//! Placement des voix dans le temps, baisse du japonais et export MKV.

use crate::{
    media::{Media, ffmpeg, input, last_line, run_with_progress},
    subs::Cue,
    task::Task,
    wav::{Clip, RATE},
};
use anyhow::{Context, Result, bail};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
};

/// Une voix accélérée plus que cela devient difficile à suivre.
const MAX_SPEED: f64 = 1.6;
const FADE_OUT: f64 = 0.12;
const FADE_IN: f64 = 0.35;

/// Durée disponible pour une réplique : jusqu'à sa fin, plus un petit débord s'il y a un vide.
fn room(cues: &[Cue], i: usize) -> f64 {
    let c = &cues[i];
    let next = cues[i + 1..]
        .iter()
        .map(|n| n.start)
        .find(|s| *s >= c.end - 0.05)
        .unwrap_or(f64::INFINITY);
    (c.end + 0.8).min(next - 0.05).max(c.end) - c.start
}

/// Change la vitesse sans changer la hauteur de la voix.
fn faster(clip: &Clip, speed: f64) -> Result<Clip> {
    let mut child = ffmpeg()
        .args(["-f", "f32le", "-ar", &RATE.to_string(), "-ac", "1", "-i", "pipe:0"])
        .args(["-af", &format!("atempo={speed:.4}"), "-f", "f32le", "pipe:1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let bytes: Vec<u8> = clip.samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut stdin = child.stdin.take().context("stdin absent")?;
    let writer = std::thread::spawn(move || stdin.write_all(&bytes));
    let mut out = Vec::new();
    child.stdout.take().context("stdout absent")?.read_to_end(&mut out)?;
    let _ = writer.join();
    let end = child.wait_with_output()?;
    if !end.status.success() {
        bail!("FFmpeg a échoué : {}", last_line(&end.stderr));
    }
    let samples =
        out.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    Ok(Clip { rate: RATE, samples })
}

/// Amène toutes les voix au même niveau, sans saturer.
fn gain(samples: &[f32]) -> f32 {
    let loud: Vec<f32> = samples.iter().copied().filter(|s| s.abs() > 0.01).collect();
    if loud.is_empty() {
        return 1.0;
    }
    let rms = (loud.iter().map(|s| s * s).sum::<f32>() / loud.len() as f32).sqrt();
    let peak = loud.iter().fold(0.0f32, |p, s| p.max(s.abs()));
    (0.14 / rms).min(0.9 / peak)
}

/// Voix françaises et courbe de volume du son d'origine, sur toute la durée de la vidéo.
fn timeline(cues: &[Cue], clips: &[PathBuf], duration: f64, duck: f32, task: &Task) -> Result<(Clip, Clip)> {
    let len = ((duration + 2.0) * RATE as f64) as usize;
    let mut voice = vec![0f32; len];
    let mut busy: Vec<(f64, f64)> = Vec::new();
    for (i, (cue, file)) in cues.iter().zip(clips).enumerate() {
        task.check()?;
        if i % 20 == 0 {
            task.progress("Placement des voix", i as f32 / cues.len() as f32 * 0.3);
        }
        let mut clip = Clip::load(file)
            .with_context(|| format!("Voix absente du cache pour : {}", cue.text))?;
        let speed = clip.seconds() / room(cues, i).max(0.3);
        if speed > 1.02 {
            clip = faster(&clip, speed.min(MAX_SPEED))?;
        }
        let g = gain(&clip.samples);
        let at = (cue.start * RATE as f64) as usize;
        for (out, s) in voice.iter_mut().skip(at).zip(&clip.samples) {
            *out += s * g;
        }
        let end = cue.start + clip.seconds();
        match busy.last_mut() {
            // Remonter le japonais entre deux répliques proches fatigue l'oreille.
            Some(last) if cue.start - last.1 < 0.7 => last.1 = last.1.max(end),
            _ => busy.push((cue.start, end)),
        }
    }
    let mut envelope = vec![1f32; len];
    for (start, end) in busy {
        let from = ((start - FADE_OUT).max(0.0) * RATE as f64) as usize;
        let to = (((end + FADE_IN) * RATE as f64) as usize).min(len);
        for (i, e) in envelope.iter_mut().enumerate().take(to).skip(from) {
            let t = i as f64 / RATE as f64;
            let down = ((start - t) / FADE_OUT).max((t - end) / FADE_IN).clamp(0.0, 1.0) as f32;
            *e = e.min(duck + (1.0 - duck) * down);
        }
    }
    Ok((Clip { rate: RATE, samples: voice }, Clip { rate: RATE, samples: envelope }))
}

/// Titre de la piste principale. Il sert aussi à reconnaître une vidéo déjà traduite.
pub const DUBBED: &str = "Français + ambiance";

pub fn output_path(video: &Path) -> PathBuf {
    beside(video, |_| false, |stem, n| match n {
        1 => format!("{stem} - VF Loba.mkv"),
        _ => format!("{stem} - VF Loba ({n}).mkv"),
    })
}

/// Premier nom libre à côté de la vidéo : on n'écrase jamais un fichier.
/// `reuse` accepte un fichier qui existe déjà.
pub fn beside(video: &Path, reuse: impl Fn(&Path) -> bool, name: impl Fn(&str, u32) -> String) -> PathBuf {
    let stem = video.file_stem().unwrap_or_default().to_string_lossy();
    // Android accepte ou refuse un fichier selon son extension : l'essai utilise la vraie.
    let first = name(&stem, 1);
    let extension = Path::new(&first).extension().unwrap_or_default().to_string_lossy();
    let writable = |dir: &Path| {
        let _ = fs::create_dir_all(dir);
        let probe = dir.join(format!(".loba-{}.{extension}", std::process::id()));
        let ok = fs::File::create(&probe).is_ok();
        let _ = fs::remove_file(probe);
        ok
    };
    let data = crate::platform::data_dir();
    let own = data.join("creations");
    // Une vidéo copiée dans l'app a un dossier que l'utilisateur ne voit pas.
    let beside = video.parent().filter(|d| !d.starts_with(&data)).map(Path::to_path_buf);
    let dir = [beside, crate::platform::video_dir()]
        .into_iter()
        .flatten()
        .find(|d| writable(d))
        .unwrap_or_else(|| {
            let _ = fs::create_dir_all(&own);
            own
        });
    (1..)
        .map(|n| dir.join(name(&stem, n)))
        .find(|p| !p.exists() || reuse(p))
        .expect("il reste toujours un nom libre")
}

/// `subs_file` : fichier de sous-titres séparé à joindre à la vidéo.
pub fn export(
    media: &Media,
    cues: &[Cue],
    clips: &[PathBuf],
    subs_file: Option<&Path>,
    duck: f32,
    output: &Path,
    task: &Task,
) -> Result<()> {
    let work = crate::speech::cache_dir().join(format!("export-{}", std::process::id()));
    fs::create_dir_all(&work)?;
    let part = output.with_extension("part.mkv");
    let result = write(media, cues, clips, subs_file, duck, &work, &part, task)
        .and_then(|()| fs::rename(&part, output).context("Impossible d'écrire la vidéo finale"));
    let _ = fs::remove_dir_all(&work);
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn write(
    media: &Media,
    cues: &[Cue],
    clips: &[PathBuf],
    subs_file: Option<&Path>,
    duck: f32,
    work: &Path,
    part: &Path,
    task: &Task,
) -> Result<()> {
    let (voice, envelope) = timeline(cues, clips, media.duration, duck, task)?;
    let (voice_file, envelope_file) = (work.join("voix.wav"), work.join("volume.wav"));
    voice.save(&voice_file)?;
    envelope.save(&envelope_file)?;
    drop((voice, envelope));

    let mut cmd = ffmpeg();
    cmd.arg("-y").arg("-i").arg(input(&media.path));
    cmd.arg("-i").arg(input(&voice_file)).arg("-i").arg(input(&envelope_file));
    if let Some(file) = subs_file {
        // Le texte est réécrit en UTF-8 : FFmpeg refuse les vieux encodages.
        let extension = file.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        let copy = work.join(format!("sous-titres.{extension}"));
        fs::write(&copy, crate::subs::decode(&fs::read(file)?))?;
        cmd.arg("-i").arg(input(&copy));
    }

    const STEREO: &str = "aresample=48000,pan=stereo|c0=c0|c1=c0";
    let original = media.original_audio();
    let filter = match original {
        Some(track) => format!(
            "[0:{}]aresample=48000:async=1:first_pts=0,aformat=sample_fmts=fltp:channel_layouts=stereo[jp];\
             [2:a]{STEREO},aformat=sample_fmts=fltp[vol];[jp][vol]amultiply[low];\
             [1:a]{STEREO},asplit=2[vf][v];\
             [low][v]amix=inputs=2:duration=first:normalize=0,alimiter=limit=0.95:level=0[mix]",
            track.index
        ),
        None => format!("[1:a]{STEREO},asplit=2[vf][mix]"),
    };
    cmd.args(["-filter_complex", &filter, "-map", "0:V:0", "-map", "[mix]", "-map", "[vf]"]);
    if let Some(track) = original {
        cmd.args(["-map", &format!("0:{}", track.index)]);
    }
    if subs_file.is_some() {
        cmd.args(["-map", "3:0"]);
    }
    cmd.args(["-map", "0:s?", "-map", "0:t?", "-c:v", "copy", "-c:a", "aac", "-b:a", "192k"]);
    if original.is_some() {
        cmd.args(["-c:a:2", "copy"]);
    }
    cmd.args(["-c:s", "copy", "-c:t", "copy"]);
    // Le format texte du MP4 n'existe pas dans un MKV.
    let shift = subs_file.is_some() as usize;
    for (i, track) in media.subs.iter().enumerate() {
        if track.codec == "mov_text" {
            cmd.args([&format!("-c:s:{}", i + shift), "srt"]);
        }
    }
    for (i, (title, lang)) in
        [(DUBBED, "fre"), ("Français seul", "fre"), ("Japonais d'origine", "jpn")]
            .iter()
            .enumerate()
            .take(if original.is_some() { 3 } else { 2 })
    {
        // Une langue connue reste celle du fichier d'origine.
        let lang = match original {
            Some(t) if i == 2 && !t.lang.is_empty() => t.lang.as_str(),
            _ => lang,
        };
        cmd.args([&format!("-metadata:s:a:{i}"), &format!("title={title}")]);
        cmd.args([&format!("-metadata:s:a:{i}"), &format!("language={lang}")]);
        cmd.arg(format!("-disposition:a:{i}")).arg(if i == 0 { "default" } else { "0" });
    }
    if subs_file.is_some() {
        cmd.args(["-metadata:s:s:0", "language=fre"]);
    }
    cmd.args(["-t", &format!("{:.3}", media.duration), "-disposition:s", "0", "-max_muxing_queue_size", "4096", "-f", "matroska"]).arg(input(part));
    run_with_progress(cmd, media.duration, task, |p| {
        task.progress("Écriture de la vidéo", 0.3 + p * 0.7);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(start: f64, end: f64) -> Cue {
        Cue { start, end, text: "a".into(), speaker: None }
    }

    #[test]
    fn room_uses_the_gap_but_never_the_next_line() {
        let cues = [cue(0.0, 1.0), cue(1.2, 2.0), cue(9.0, 10.0)];
        assert!((room(&cues, 0) - 1.15).abs() < 1e-9);
        assert!((room(&cues, 1) - 1.6).abs() < 1e-9);
        assert!((room(&cues, 2) - 1.8).abs() < 1e-9);
    }
}
