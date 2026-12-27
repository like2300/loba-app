//! Ce qui change d'un système à l'autre : dossiers, commandes, fichiers choisis, écran.
//!
//! Le reste de Loba ne parle jamais au système directement.

#[cfg(target_os = "android")]
mod android;
#[cfg(not(any(target_os = "android", windows)))]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "android")]
pub use android::*;
#[cfg(not(any(target_os = "android", windows)))]
pub use linux::*;
#[cfg(windows)]
pub use windows::*;

#[cfg(not(windows))]
use std::{ffi::OsStr, path::Path, process::Command};

/// Commande ffmpeg ou ffprobe. `LOBA_BIN` donne le dossier d'une version livrée avec l'app.
#[cfg(not(windows))]
pub fn tool(name: &str) -> Command {
    match std::env::var_os("LOBA_BIN") {
        // Android n'autorise que les programmes nommés comme des bibliothèques.
        Some(dir) if cfg!(target_os = "android") => Command::new(Path::new(&dir).join(format!("lib{name}.so"))),
        Some(dir) => Command::new(Path::new(&dir).join(name)),
        None => Command::new(OsStr::new(name)),
    }
}

/// Ce que le système annonce pendant la lecture. Linux et Windows n'annoncent rien.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// L'app n'est plus visible du tout.
    Hidden,
    /// La vidéo entre dans la petite fenêtre du système, ou en sort.
    Pip(bool),
    /// Bouton lecture ou pause de la petite fenêtre.
    Toggle,
}
