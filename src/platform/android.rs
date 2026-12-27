//! Android : la classe Java `MainActivity` fait le lien avec le système.
//!
//! Un seul message va vers Java (`demander`) et un seul en revient (`annoncer`).

use super::Event;
use anyhow::{Result, anyhow};
use jni::{
    EnvUnowned, JavaVM,
    errors::LogErrorAndDefault,
    jni_sig, jni_str,
    objects::{JClass, JObject, JString},
};
use slint::android::AndroidApp;
use std::{
    ffi::OsStr,
    path::PathBuf,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};

pub const NO_FFMPEG: &str = "FFmpeg manque. Installez Loba de nouveau.";

type Done = Box<dyn FnOnce(Result<Option<PathBuf>>) + Send>;
type Listener = Box<dyn Fn(Event) + Send + Sync>;

static APP: OnceLock<AndroidApp> = OnceLock::new();
static LISTENER: Mutex<Option<Listener>> = Mutex::new(None);
static OPENED: Mutex<Option<Box<dyn Fn(PathBuf) + Send>>> = Mutex::new(None);
/// Vidéo envoyée avant que l'interface soit prête.
static WAITING: Mutex<Option<PathBuf>> = Mutex::new(None);
static PICKED: Mutex<Option<Done>> = Mutex::new(None);
static WORKS: AtomicUsize = AtomicUsize::new(0);

pub fn start(app: AndroidApp) {
    let _ = APP.set(app);
}

/// Envoie une demande à Java. Java la traite sur son propre fil.
fn ask(what: &str, detail: &str) {
    let Some(app) = APP.get() else { return };
    // SAFETY: android-activity garde ces pointeurs valides pendant toute la vie de l'app.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let sent = vm.attach_current_thread(|env| {
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let (what, detail) = (env.new_string(what)?, env.new_string(detail)?);
        let result = env.call_method(
            &activity,
            jni_str!("demander"),
            jni_sig!("(Ljava/lang/String;Ljava/lang/String;)V"),
            &[(&what).into(), (&detail).into()],
        );
        // La référence appartient à android-activity : ne pas la libérer.
        let _ = activity.into_raw();
        result.map(|_| ())
    });
    if let Err(e) = sent {
        let e: jni::errors::Error = e;
        eprintln!("Android n'a pas reçu « {what} » : {e}");
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_loba_MainActivity_annoncer<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    what: JString<'a>,
    detail: JString<'a>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        hear(&what.try_to_string(env)?, detail.try_to_string(env)?);
        Ok(())
    })
    .resolve::<LogErrorAndDefault>()
}

fn hear(what: &str, detail: String) {
    let picked = |result| {
        let done = PICKED.lock().unwrap().take();
        if let Some(done) = done {
            done(result);
        }
    };
    let event = match what {
        "fichier" => return picked(Ok(Some(detail.into()))),
        "ouvre" => {
            let listener = OPENED.lock().unwrap();
            match &*listener {
                Some(open) => open(detail.into()),
                None => *WAITING.lock().unwrap() = Some(detail.into()),
            }
            return;
        }
        "annule" => return picked(Ok(None)),
        "erreur" => return picked(Err(anyhow!(detail))),
        "cache" => Event::Hidden,
        "petit" => Event::Pip(true),
        "grand" => Event::Pip(false),
        "bascule" => Event::Toggle,
        _ => return,
    };
    if let Some(listener) = &*LISTENER.lock().unwrap() {
        listener(event);
    }
}

/// Dossiers donnés par `MainActivity` avant le démarrage.
fn dir(name: &str) -> PathBuf {
    std::env::var_os(name).unwrap_or_else(|| ".".into()).into()
}

pub fn config_dir() -> PathBuf {
    dir("LOBA_DATA").join("reglages")
}

pub fn data_dir() -> PathBuf {
    dir("LOBA_DATA")
}

/// Pas dans le cache d'Android : le système l'efface, et les voix en ligne coûtent du quota.
pub fn cache_dir() -> PathBuf {
    dir("LOBA_DATA").join("cache")
}

pub fn video_dir() -> Option<PathBuf> {
    Some(dir("LOBA_VIDEOS"))
}

pub fn open(target: impl AsRef<OsStr>) {
    ask("ouvrir", &target.as_ref().to_string_lossy());
}

/// Montre les licences des composants, livrées dans l'APK.
pub fn open_licences() {
    ask("licences", "");
}

pub fn pick(_: &str, _: &str, extensions: &[&str], done: impl FnOnce(Result<Option<PathBuf>>) + Send + 'static) {
    *PICKED.lock().unwrap() = Some(Box::new(done));
    ask("choisir", &extensions.join(" "));
}

/// Une vidéo se lit : l'écran reste allumé, et quitter l'app ouvre la petite fenêtre.
pub struct Awake;

pub fn keep_awake((w, h): (u32, u32)) -> Option<Awake> {
    ask("lecture", &format!("{w} {h}"));
    Some(Awake)
}

impl Drop for Awake {
    fn drop(&mut self) {
        ask("lecture", "");
    }
}

pub fn set_fullscreen(_: &slint::Window, on: bool) {
    ask("plein-ecran", if on { "oui" } else { "non" });
}

pub fn shrink() -> bool {
    ask("reduire", "");
    true
}

pub fn on_event(listener: impl Fn(Event) + Send + Sync + 'static) {
    *LISTENER.lock().unwrap() = Some(Box::new(listener));
}

/// Reçoit les vidéos ouvertes depuis une autre app.
pub fn on_open(open: impl Fn(PathBuf) + Send + 'static) {
    let mut listener = OPENED.lock().unwrap();
    if let Some(path) = WAITING.lock().unwrap().take() {
        open(path);
    }
    *listener = Some(Box::new(open));
}

pub struct Work;

impl Work {
    pub fn start() -> Self {
        if WORKS.fetch_add(1, Ordering::AcqRel) == 0 {
            ask("travail", "0 Préparation");
        }
        Self
    }

    pub fn progress(&self, text: &str, fraction: f32) {
        ask("travail", &format!("{} {}", (fraction * 100.0) as u32, text.lines().next().unwrap_or("")));
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        if WORKS.fetch_sub(1, Ordering::AcqRel) == 1 {
            ask("travail", "");
        }
    }
}
