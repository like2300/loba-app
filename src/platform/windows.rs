//! Bureau Windows : dossiers AppData, sélecteur de fichiers et veille de Windows.

use super::Event;
use anyhow::Result;
use std::{
    ffi::OsStr,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
};
use windows_sys::Win32::{
    Foundation::INVALID_HANDLE_VALUE,
    System::{
        Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE},
        Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState},
        Threading::CREATE_NO_WINDOW,
    },
    UI::{
        Shell::ShellExecuteW,
        WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW, SW_SHOWNORMAL},
    },
};

pub const NO_FFMPEG: &str = "FFmpeg manque. Installez Loba de nouveau.";

/// `LOBA_DATA` permet de tester sans toucher aux vrais réglages.
fn or_here(dir: Option<PathBuf>) -> PathBuf {
    match std::env::var_os("LOBA_DATA") {
        Some(test) => test.into(),
        None => dir.unwrap_or_else(|| ".".into()).join("Loba"),
    }
}

pub fn config_dir() -> PathBuf {
    or_here(dirs::config_dir())
}

/// Dossier local : les voix sont trop grosses pour un profil qui suit l'utilisateur sur le réseau.
pub fn data_dir() -> PathBuf {
    or_here(dirs::data_local_dir())
}

pub fn cache_dir() -> PathBuf {
    data_dir().join("cache")
}

/// Dossier des vidéos créées quand celui de l'original est protégé.
pub fn video_dir() -> Option<PathBuf> {
    dirs::video_dir().or_else(dirs::home_dir)
}

/// Fichier installé à côté du programme.
pub fn beside_program(name: &str) -> Option<PathBuf> {
    std::env::current_exe().ok().map(|exe| exe.with_file_name(name)).filter(|file| file.exists())
}

/// Commande ffmpeg ou ffprobe livrée avec Loba, sinon celle de l'ordinateur.
pub fn tool(name: &str) -> Command {
    let file = format!("{name}.exe");
    let mut command = match std::env::var_os("LOBA_BIN") {
        Some(dir) => Command::new(Path::new(&dir).join(file)),
        None => Command::new(beside_program(&file).unwrap_or_else(|| file.into())),
    };
    // Sans cela, une fenêtre noire s'ouvre à chaque commande.
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

/// Ouvre un dossier ou une page avec l'application choisie dans Windows.
pub fn open(target: impl AsRef<OsStr>) {
    let (verb, target) = (wide("open".as_ref()), wide(target.as_ref()));
    // SAFETY: les textes finissent par un zéro et vivent jusqu'à la fin de l'appel.
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Montre les licences des composants, installées à côté du programme.
pub fn open_licences() {
    if let Some(dir) = beside_program("licences") {
        open(dir);
    }
}

/// Ouvre le sélecteur de fichiers sans bloquer la fenêtre. `None` : sélection annulée.
/// `done` est appelé sur un autre fil.
pub fn pick(title: &str, kind: &str, extensions: &[&str], done: impl FnOnce(Result<Option<PathBuf>>) + Send + 'static) {
    let dialog =
        rfd::FileDialog::new().set_title(title).add_filter(kind, extensions).add_filter("Tous les fichiers", &["*"]);
    std::thread::spawn(move || done(Ok(dialog.pick_file())));
}

/// Empêche la mise en veille de l'écran tant que la valeur existe.
/// Windows lie la demande au fil : il faut créer et libérer la valeur sur celui de l'interface.
pub struct Awake;

pub fn keep_awake(_: (u32, u32)) -> Option<Awake> {
    // SAFETY: appel sans pointeur.
    let before = unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED) };
    (before != 0).then_some(Awake)
}

impl Drop for Awake {
    fn drop(&mut self) {
        // SAFETY: appel sans pointeur.
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    }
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

/// Un programme à fenêtre n'a pas de console. Dans un terminal, il écrit dans celle qui l'a lancé.
pub fn join_console() {
    // SAFETY: appels sans pointeur. Une sortie déjà redirigée vers un fichier reste en place.
    unsafe {
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        if out.is_null() || out == INVALID_HANDLE_VALUE {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

/// Sans console, une erreur au démarrage serait invisible.
pub fn show_error(text: &str) {
    let (title, text) = (wide("Loba".as_ref()), wide(text.as_ref()));
    // SAFETY: les textes finissent par un zéro et vivent jusqu'à la fin de l'appel.
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR) };
}

/// Travail long. Android le montre dans une notification pour ne pas l'arrêter.
pub struct Work;

impl Work {
    pub fn start() -> Self {
        Self
    }

    pub fn progress(&self, _: &str, _: f32) {}
}
