//! Bureau Linux : dossiers XDG, zenity, xdg-open.

use super::Event;
use crate::media::Killed;
use anyhow::{Context, Result};
use std::{
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub const NO_FFMPEG: &str = "FFmpeg n'est pas installé. Lancez : sudo apt install ffmpeg";

fn or_here(dir: Option<PathBuf>) -> PathBuf {
    dir.unwrap_or_else(|| ".".into()).join("loba")
}

pub fn config_dir() -> PathBuf {
    or_here(dirs::config_dir())
}

pub fn data_dir() -> PathBuf {
    or_here(dirs::data_dir())
}

pub fn cache_dir() -> PathBuf {
    or_here(dirs::cache_dir())
}

/// Dossier des vidéos créées quand celui de l'original est protégé.
pub fn video_dir() -> Option<PathBuf> {
    dirs::video_dir().or_else(dirs::home_dir)
}

/// Ouvre un dossier ou une page avec l'application du bureau.
pub fn open(target: impl AsRef<OsStr>) {
    if let Ok(mut child) = Command::new("xdg-open").arg(target).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

/// Montre les licences des composants, installées par le paquet.
pub fn open_licences() {
    open("/usr/share/doc/loba/licences");
}

/// Ouvre le sélecteur de fichiers sans bloquer la fenêtre. `None` : sélection annulée.
/// `done` est appelé sur un autre fil.
pub fn pick(title: &str, kind: &str, extensions: &[&str], done: impl FnOnce(Result<Option<PathBuf>>) + Send + 'static) {
    let patterns: Vec<String> =
        extensions.iter().flat_map(|e| [format!("*.{e}"), format!("*.{}", e.to_uppercase())]).collect();
    let mut dialog = Command::new("zenity");
    dialog
        .args(["--file-selection", "--title", title])
        .arg(format!("--file-filter={kind} | {}", patterns.join(" ")))
        .arg("--file-filter=Tous les fichiers | *");
    std::thread::spawn(move || {
        let result = dialog.output().context("Le sélecteur de fichiers manque. Lancez : sudo apt install zenity");
        done(result.map(|out| {
            let path = out.stdout.strip_suffix(b"\n").unwrap_or(&out.stdout);
            out.status.success().then(|| Path::new(OsStr::from_bytes(path)).to_path_buf())
        }));
    });
}

/// Empêche la mise en veille de l'écran tant que la valeur existe.
pub struct Awake(#[allow(dead_code)] Killed);

pub fn keep_awake(_: (u32, u32)) -> Option<Awake> {
    ["cinnamon-session-inhibit", "mate-session-inhibit", "gnome-session-inhibit"].iter().find_map(|tool| {
        Command::new(tool)
            .args(["--inhibit", "idle", "--reason", "Lecture d'une vidéo", "--inhibit-only"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
            .map(|child| Awake(Killed(child)))
    })
}

pub fn set_fullscreen(window: &slint::Window, on: bool) {
    window.set_fullscreen(on);
}

/// Demande la petite fenêtre du système. Faux : il n'en a pas, Loba ouvre la sienne.
pub fn shrink() -> bool {
    false
}

pub fn on_event(_: impl Fn(Event) + Send + Sync + 'static) {}

pub fn on_open(_: impl Fn(PathBuf) + Send + 'static) {}

/// Travail long. Android le montre dans une notification pour ne pas l'arrêter.
pub struct Work;

impl Work {
    pub fn start() -> Self {
        Self
    }

    pub fn progress(&self, _: &str, _: f32) {}
}
