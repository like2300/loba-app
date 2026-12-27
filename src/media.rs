//! Accès aux vidéos par les commandes ffmpeg et ffprobe.

use crate::task::Task;
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

#[derive(Clone, Debug)]
pub struct Track {
    /// Numéro global du flux dans le fichier.
    pub index: usize,
    pub codec: String,
    pub lang: String,
    pub title: String,
}

impl Track {
    pub fn is_text(&self) -> bool {
        matches!(self.codec.as_str(), "ass" | "ssa" | "subrip" | "mov_text" | "webvtt" | "text")
    }

    /// Sous-titres dessinés, comme sur les Blu-ray et les DVD.
    pub fn is_picture(&self) -> bool {
        matches!(self.codec.as_str(), "hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle" | "xsub")
    }

    pub fn is_french(&self) -> bool {
        let title = self.title.to_lowercase();
        matches!(self.lang.as_str(), "fre" | "fra" | "fr")
            || ["french", "français", "francais", "vostfr"].iter().any(|w| title.contains(w))
    }

    /// Une piste « forcée » ou « panneaux » ne contient pas les dialogues.
    pub fn is_partial(&self) -> bool {
        let title = self.title.to_lowercase();
        ["forced", "forcé", "force", "sign", "panneau"].iter().any(|w| title.contains(w))
    }
}

#[derive(Clone, Debug)]
pub struct Media {
    pub path: PathBuf,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub audio: Vec<Track>,
    pub subs: Vec<Track>,
    /// Début, fin et titre.
    pub chapters: Vec<(f64, f64, String)>,
    /// Nom de la série et titre, écrits dans le fichier. Souvent vides.
    pub show: String,
    pub title: String,
}

impl Media {
    pub fn open(path: &Path) -> Result<Self> {
        let out = crate::platform::tool("ffprobe")
            .args(["-v", "error", "-of", "json", "-show_format", "-show_streams", "-show_chapters"])
            .arg(input(path))
            .output()
            .context("FFmpeg n'est pas installé. Lancez : sudo apt install ffmpeg")?;
        if !out.status.success() {
            bail!("Ce fichier n'est pas une vidéo lisible.");
        }
        let info: Value = serde_json::from_slice(&out.stdout)?;
        let empty = Vec::new();
        let streams = info["streams"].as_array().unwrap_or(&empty);
        let tracks = |kind: &str| -> Vec<Track> {
            streams
                .iter()
                .filter(|s| s["codec_type"] == kind)
                .map(|s| Track {
                    index: s["index"].as_u64().unwrap_or(0) as usize,
                    codec: s["codec_name"].as_str().unwrap_or("").into(),
                    lang: s["tags"]["language"].as_str().unwrap_or("").to_lowercase(),
                    title: s["tags"]["title"].as_str().unwrap_or("").into(),
                })
                .collect()
        };
        let video = streams
            .iter()
            .find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1)
            .context("Ce fichier ne contient pas d'image.")?;
        let duration = info["format"]["duration"]
            .as_str()
            .and_then(|d| d.parse::<f64>().ok())
            .filter(|d| *d > 0.0)
            .context("Impossible de lire la durée de cette vidéo.")?;
        let fps = video["avg_frame_rate"]
            .as_str()
            .and_then(|r| r.split_once('/'))
            .and_then(|(a, b)| Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?))
            .filter(|f| f.is_finite() && *f > 0.0)
            .unwrap_or(24.0);
        let tag = |names: &[&str]| -> String {
            let tags = info["format"]["tags"].as_object();
            tags.into_iter()
                .flatten()
                .find(|(k, _)| names.contains(&k.to_lowercase().as_str()))
                .and_then(|(_, v)| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string()
        };
        Ok(Self {
            show: tag(&["show", "series", "tvshow", "series_title"]),
            title: tag(&["title"]),
            path: path.to_path_buf(),
            duration,
            width: video["width"].as_u64().unwrap_or(0) as u32,
            height: video["height"].as_u64().unwrap_or(0) as u32,
            fps,
            audio: tracks("audio"),
            subs: tracks("subtitle"),
            chapters: info["chapters"]
                .as_array()
                .unwrap_or(&empty)
                .iter()
                .filter_map(|c| {
                    let time = |k: &str| c[k].as_str()?.parse::<f64>().ok();
                    let title = c["tags"]["title"].as_str().unwrap_or("");
                    Some((time("start_time")?, time("end_time")?, title.to_string()))
                })
                .collect(),
        })
    }

    /// Piste japonaise si elle est indiquée, sinon la première.
    pub fn original_audio(&self) -> Option<&Track> {
        self.audio
            .iter()
            .find(|t| matches!(t.lang.as_str(), "jpn" | "ja" | "jp"))
            .or(self.audio.first())
    }

    /// Extrait du son d'origine en MP3 léger, pour l'envoyer à l'IA.
    pub fn sound(&self, from: f64, length: f64, bitrate: &str) -> Result<Vec<u8>> {
        let track = self.original_audio().context("Cette vidéo n'a pas de son.")?;
        let out = ffmpeg()
            .args(["-ss", &format!("{from:.3}"), "-t", &format!("{length:.3}"), "-i"])
            .arg(input(&self.path))
            .args(["-map", &format!("0:{}", track.index), "-af", "aresample=async=1:first_pts=0"])
            .args(["-ac", "1", "-ar", "16000", "-c:a", "libmp3lame", "-b:a", bitrate, "-f", "mp3", "-"])
            .output()?;
        if !out.status.success() {
            bail!("Impossible de lire le son : {}", last_line(&out.stderr));
        }
        Ok(out.stdout)
    }

    /// Meilleure piste de sous-titres : dialogues complets, puis français, puis texte.
    /// Une piste en images ou dans une autre langue demande un travail à l'IA.
    pub fn best_subs(&self) -> Option<&Track> {
        let usable = self.subs.iter().filter(|t| t.is_text() || t.is_picture());
        usable.min_by_key(|t| {
            let other = !matches!(t.lang.as_str(), "" | "und");
            (t.is_partial(), !t.is_french(), t.is_picture(), other && !t.is_french())
        })
    }

    /// Piste de texte à afficher dans le lecteur.
    pub fn text_subs(&self) -> Option<&Track> {
        self.subs.iter().filter(|t| t.is_text()).min_by_key(|t| (t.is_partial(), !t.is_french()))
    }

    /// Extrait une piste interne au format ASS, qui garde les noms des personnages.
    pub fn extract_subs(&self, track: &Track) -> Result<Vec<crate::subs::Cue>> {
        let out = ffmpeg()
            .arg("-i")
            .arg(input(&self.path))
            .args(["-map", &format!("0:{}", track.index), "-f", "ass", "-"])
            .output()?;
        if !out.status.success() {
            bail!("Impossible d'extraire les sous-titres : {}", last_line(&out.stderr));
        }
        let cues = crate::subs::parse(&crate::subs::decode(&out.stdout));
        if cues.is_empty() {
            bail!("La piste de sous-titres ne contient aucune réplique.");
        }
        Ok(cues)
    }
}

/// Un nom de fichier ne doit jamais être lu comme une option ou un protocole.
pub fn input(path: &Path) -> std::ffi::OsString {
    let mut s = std::ffi::OsString::from("file:");
    s.push(path);
    s
}

pub fn ffmpeg() -> Command {
    let mut c = crate::platform::tool("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-v", "error"]).stdin(Stdio::null());
    c
}

pub fn last_line(stderr: &[u8]) -> String {
    String::from_utf8_lossy(stderr).trim().lines().last().unwrap_or("erreur inconnue").to_string()
}

/// Processus arrêté dès que la valeur est libérée.
pub struct Killed(pub Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Lance ffmpeg, suit l'avancement et accepte l'annulation.
pub fn run_with_progress(
    mut cmd: Command,
    duration: f64,
    task: &Task,
    on_progress: impl Fn(f32),
) -> Result<()> {
    cmd.args(["-progress", "pipe:1", "-nostats"]);
    let mut child =
        Killed(cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().context("FFmpeg est introuvable")?);
    let mut stderr = child.0.stderr.take().context("stderr absent")?;
    let errors = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        buf
    });
    let stdout = child.0.stdout.take().context("stdout absent")?;
    for line in BufReader::new(stdout).lines() {
        task.check()?;
        if let Some(us) = line?.strip_prefix("out_time_us=").and_then(|v| v.parse::<f64>().ok()) {
            on_progress((us / 1e6 / duration) as f32);
        }
    }
    let status = child.0.wait()?;
    if !status.success() {
        bail!("FFmpeg a échoué : {}", last_line(&errors.join().unwrap_or_default()));
    }
    Ok(())
}
