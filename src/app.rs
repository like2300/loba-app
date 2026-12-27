//! Lien entre l'interface Slint et le moteur.

use crate::{
    cast::assign_voices,
    config::Config,
    ai::{Ai, Checked},
    covers,
    library::{self, Library, Series},
    media::Media,
    mini, mix,
    platform,
    ocr::Area,
    player::{self, Player},
    project::{self, Project, Source},
    subs::{self, Cue},
    task::Task,
    themes,
    update::{self, Release},
    speech::{self, Backup},
    providers::Kind,
    quota, report, text,
    voices::{self, Access, Engine, engine},
};
use anyhow::Result;
use slint::{
    CloseRequestResponse, ComponentHandle, Image, Model, ModelRc, SharedString, Timer, TimerMode, VecModel, Weak,
};
#[cfg(not(target_os = "android"))]
use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

slint::include_modules!();

/// Une vidéo en cours de traduction.
struct Bench {
    media: Media,
    /// Animé qui recevra la vidéo.
    series: Option<String>,
    subs_file: Option<PathBuf>,
    /// Répliques affichées sur l'aperçu.
    cues: Vec<Cue>,
    project: Option<Project>,
    output: Option<PathBuf>,
    /// Vidéo créée, rangée dans l'animé.
    episode: Option<String>,
}

/// La vidéo ouverte dans le lecteur.
struct Watching {
    series: String,
    episode: String,
    media: Media,
    cues: Vec<Cue>,
    /// Pistes de sous-titres, dans l'ordre du menu.
    tracks: Vec<crate::media::Track>,
}

struct Back {
    series: Page,
    watch: Page,
    work: Page,
}

impl Default for Back {
    fn default() -> Self {
        Self { series: Page::Library, watch: Page::Series, work: Page::Home }
    }
}

#[derive(Default)]
struct State {
    config: Config,
    /// Un seul lecteur : l'aperçu de la traduction, ou la vidéo regardée.
    player: Option<Player>,
    /// Vidéo regardée. Vide pendant l'aperçu.
    watching: Option<Watching>,
    /// Traduction ouverte. Elle reste ici quand on change de page.
    bench: Option<Bench>,
    task: Option<Task>,

    library: Library,
    /// Le mot de passe a été donné depuis le démarrage ou le dernier verrouillage.
    unlocked: bool,
    /// Animé affiché.
    series: Option<String>,
    /// Page où revenir depuis l'animé, le lecteur et la traduction.
    back: Back,
    /// La petite fenêtre est ouverte. Vrai si elle s'est ouverte seule, quand Loba a été réduit.
    mini: Option<bool>,
    /// La fenêtre principale est fermée : seule la petite fenêtre reste.
    hidden: bool,
    /// L'utilisateur a déjà été prévenu qu'une traduction est en cours.
    warned: bool,
    ticks: u32,
    quota: u32,
    /// Action à faire quand le mot de passe est donné.
    pending: Option<Box<dyn FnOnce(&App)>>,
    /// Une cover attend l'enregistrement de l'animé.
    new_cover: bool,
    /// Taille de la vidéo à l'écran, et depuis combien de contrôles elle ne bouge plus.
    view: ((u32, u32), u32),
    saved_at: f64,
    /// Covers trouvées pour la fiche ouverte.
    covers: Vec<covers::Found>,
    /// L'utilisateur a choisi la cover : la recherche automatique ne la change pas.
    own_cover: bool,
    /// Compte les frappes : une réponse en retard est ignorée.
    typed: u64,
    awake: Option<platform::Awake>,
    /// Nouvelle version trouvée sur GitHub.
    release: Option<Release>,
}

impl State {
    fn series(&self) -> Option<&Series> {
        self.library.get(self.series.as_deref()?)
    }

    fn series_mut(&mut self) -> Option<&mut Series> {
        self.library.get_mut(self.series.as_deref()?)
    }

    fn watched(&self) -> Option<&library::Episode> {
        let w = self.watching.as_ref()?;
        self.library.get(&w.series)?.episode(&w.episode)
    }

    fn watched_mut(&mut self) -> Option<&mut library::Episode> {
        let w = self.watching.as_ref()?;
        self.library.get_mut(&w.series)?.episode_mut(&w.episode)
    }

    /// Animé de la traduction ouverte.
    fn bench_series(&self) -> Option<&Series> {
        self.library.get(self.bench.as_ref()?.series.as_deref()?)
    }

    fn stop_player(&mut self) {
        self.player = None;
        self.watching = None;
        self.awake = None;
    }
}

type Shared = Rc<RefCell<State>>;

thread_local! {
    /// L'état vit sur le fil de l'interface ; les fils de travail y reviennent par la boucle.
    static STATE: Shared = Rc::default();
}

fn state() -> Shared {
    STATE.with(Rc::clone)
}

fn list(items: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from_iter(items.into_iter().map(SharedString::from)))
}

fn file_name(path: &Path) -> SharedString {
    path.file_name().unwrap_or_default().to_string_lossy().as_ref().into()
}

pub fn run(video: Option<PathBuf>) -> Result<()> {
    // Le rendu logiciel marche sur tous les processeurs. SLINT_BACKEND permet d'en changer.
    #[cfg(not(target_os = "android"))]
    if std::env::var_os("SLINT_BACKEND").is_none() {
        slint::BackendSelector::new()
            .backend_name("winit".into())
            .renderer_name("software".into())
            .select()?;
    }
    let app = App::new()?;
    app.set_providers(list(Kind::ALL.iter().map(|k| k.label().to_string())));
    app.set_provider_roles(list(Kind::ALL.iter().map(|k| k.roles().to_string())));
    app.set_version(env!("CARGO_PKG_VERSION").into());
    // Essaie sur un ordinateur le comportement d'un écran tactile.
    app.global::<Layout>().set_touch(cfg!(target_os = "android") || std::env::var_os("LOBA_TACTILE").is_some());
    let page = |source: &str| {
        let lines = text::paragraphs(source).into_iter();
        ModelRc::new(VecModel::from_iter(lines.map(|(text, heading)| Paragraph { text: text.into(), heading })))
    };
    app.set_about_text(page(&if update::PLAY { text::ABOUT.replace(text::ABOUT_UPDATE, "") } else { text::ABOUT.to_string() }));
    app.set_terms_text(page(text::TERMS));

    match Config::load() {
        Ok(config) => state().borrow_mut().config = config,
        Err(e) => app.set_error(format!("{e:#}").into()),
    }
    match Library::load() {
        Ok(library) => state().borrow_mut().library = library,
        Err(e) => {
            // Ne jamais écraser une bibliothèque illisible.
            let _ = std::fs::copy(library::file(), library::file().with_extension("abimee"));
            app.set_error(format!("{e:#}").into());
        }
    }
    {
        let state = state();
        let config = &state.borrow().config;
        app.set_volume(config.volume);
        app.set_ambience(config.ambience);
    }
    refresh_keys(&app);
    show_voices(&app);
    refresh_library(&app);
    find_mistral_voices(&app);
    renew_thumbs(&app);
    look_for_update(&app);
    connect(&app);
    #[cfg(not(target_os = "android"))]
    accept_drops(&app);
    follow_system(&app);
    watch_closing(&app);
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(100), {
        let app = app.as_weak();
        move || tick(&app)
    });
    if let Some(video) = video {
        open(&app, &video);
    }
    app.run()?;
    keep_position();
    // Arrête les fils de lecture et le travail en cours avant de quitter.
    let state = state();
    let mut s = state.borrow_mut();
    s.player = None;
    s.awake = None;
    if let Some(task) = s.task.take() {
        task.cancel();
    }
    Ok(())
}

#[cfg(not(target_os = "android"))]
fn accept_drops(app: &App) {
    let weak = app.as_weak();
    let window = app.as_weak();
    // La fenêtre système n'existe qu'après le démarrage de la boucle.
    let _ = slint::spawn_local(async move {
        let Some(app) = window.upgrade() else { return };
        let Ok(system) = app.window().winit_window().await else { return };
        // La barre de titre de Windows suit les couleurs de Loba, même si Windows est en clair.
        if cfg!(windows) {
            system.set_theme(Some(slint::winit_030::winit::window::Theme::Dark));
        }
        app.window().on_winit_window_event(move |_, event| {
            let Some(app) = weak.upgrade() else { return EventResult::Propagate };
            match event {
                WindowEvent::HoveredFile(_) => app.set_hovering(true),
                WindowEvent::HoveredFileCancelled => app.set_hovering(false),
                WindowEvent::DroppedFile(path) => {
                    app.set_hovering(false);
                    open(&app, path);
                }
                _ => return EventResult::Propagate,
            }
            EventResult::Propagate
        });
    });
}

/// Suit la petite fenêtre et la mise en arrière-plan sur Android.
fn follow_system(app: &App) {
    let weak = app.as_weak();
    platform::on_event(move |event| {
        let _ = weak.upgrade_in_event_loop(move |app| {
            if let platform::Event::Pip(on) = event {
                return app.global::<Layout>().set_pip(on);
            }
            let state = state();
            let mut s = state.borrow_mut();
            let Some(player) = &mut s.player else { return };
            match event {
                platform::Event::Hidden => player.pause(),
                platform::Event::Toggle => player.toggle(),
                platform::Event::Pip(_) => unreachable!("traité au-dessus"),
            }
            drop(s);
            keep_position();
        });
    });
    let weak = app.as_weak();
    platform::on_open(move |path| {
        let _ = weak.upgrade_in_event_loop(move |app| {
            if !app.get_working() {
                open(&app, &path);
            }
        });
    });
}

fn is_subtitle(path: &Path) -> bool {
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    matches!(ext.as_str(), "srt" | "ass" | "ssa" | "vtt")
}

fn is_image(path: &Path) -> bool {
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    IMAGES.contains(&ext.as_str())
}

const IMAGES: [&str; 6] = ["jpg", "jpeg", "png", "webp", "bmp", "avif"];

/// Reçoit un fichier déposé ou choisi : vidéo, sous-titres ou cover.
fn open(app: &App, path: &Path) {
    app.set_error("".into());
    if is_image(path) {
        return open_cover(app, path);
    }
    if is_subtitle(path) {
        if app.get_page() == Page::Work && !app.get_working() {
            use_subs(app, path);
        } else {
            app.set_error("Déposez d'abord la vidéo, puis les sous-titres.".into());
        }
        return;
    }
    let media = match Media::open(path) {
        Ok(media) => media,
        Err(e) => return app.set_error(format!("{e:#}").into()),
    };
    let dubbed = media.audio.iter().any(|t| t.title == mix::DUBBED);
    if !dubbed && busy(app) {
        return;
    }
    if app.get_page() == Page::Watch {
        leave_watch(app);
    }
    app.set_dialog(Dialog::None);
    let name = library::anime_name(&media);
    let (series, locked) = {
        let state = state();
        let s = state.borrow();
        // Sur la page d'un animé, la vidéo va dans cet animé.
        let series = if app.get_page() == Page::Series { s.series() } else { s.library.find(path, &name) };
        let locked = series.is_some_and(|s| {
            s.locked || s.episodes.iter().any(|e| e.locked && (e.original == path || e.video == path))
        });
        (series.map(|s| s.id.clone()), locked)
    };
    gate(app, locked, move |app| {
        if dubbed {
            // La vidéo a déjà sa voix française : elle entre dans la liste et se lance.
            let (series, id) = add_episode(app, series, &name, &media.path, &media.path, media.duration, &[]);
            watch(app, &series, &id);
        } else {
            app.set_ask_anime(series.is_none());
            app.set_anime_name(name.into());
            prepare(app, media, series);
        }
    });
}

/// Une seule traduction à la fois. Dit pourquoi quand une autre est en cours.
fn busy(app: &App) -> bool {
    let working = app.get_working();
    if working {
        app.set_error("Une traduction est déjà en cours. Attendez la fin, ou annulez-la.".into());
    }
    working
}

/// Montre la vidéo et propose les sources de sous-titres.
fn prepare(app: &App, media: Media, series: Option<String>) {
    let path = media.path.clone();
    let embedded = media.best_subs().cloned();
    app.set_has_sound(!media.audio.is_empty());
    app.set_has_embedded(embedded.is_some());
    // Une piste de panneaux seulement ne remplace pas les dialogues.
    let found = embedded.as_ref().is_some_and(|t| !t.is_partial());
    app.set_subs_found(found);
    if let Some(track) = &embedded {
        let lang = match track.lang.as_str() {
            _ if track.is_french() => "français".into(),
            "" | "und" => "langue non indiquée".into(),
            code => language(code).to_lowercase(),
        };
        let cost = match (track.is_text(), track.is_french()) {
            (true, true) => "Rien à générer.",
            (true, false) => "Loba les traduit s'ils ne sont pas en français.",
            (false, _) => "Ils sont en images : l'IA les lit.",
        };
        let partial = if track.is_partial() { " Attention : panneaux seulement." } else { "" };
        app.set_embedded_label(format!("Trouvés dans la vidéo ({lang}). {cost}{partial}").into());
    }
    app.set_burned_found(false);
    app.set_sub_source(if found { SubSource::Embedded } else { SubSource::File });
    app.set_sub_file("".into());
    app.set_step(Step::Subtitles);
    app.set_paused(false);
    app.set_work_error("".into());
    {
        let state = state();
        let mut s = state.borrow_mut();
        s.bench = Some(Bench {
            media,
            series,
            subs_file: None,
            cues: Vec::new(),
            project: None,
            output: None,
            episode: None,
        });
        if matches!(app.get_page(), Page::Home | Page::Library | Page::Series) {
            s.back.work = app.get_page();
        }
    }
    show_work(app);
    // Un fichier du même nom à côté de la vidéo est presque toujours le bon.
    let neighbour = ["ass", "srt", "fr.srt", "fr.ass", "vtt", "ssa"]
        .iter()
        .map(|ext| path.with_extension(ext))
        .find(|p| p.exists());
    if let Some(subs) = neighbour {
        use_subs(app, &subs);
    } else if !found {
        look_for_burned(app, path);
    }
}

/// Cherche en arrière-plan un texte incrusté, sans IA, et propose sa zone.
fn look_for_burned(app: &App, path: PathBuf) {
    let Some(media) = state().borrow().bench.as_ref().map(|b| b.media.clone()) else { return };
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let Some(area) = crate::ocr::spot(&media) else { return };
        let _ = weak.upgrade_in_event_loop(move |app| {
            let same = state().borrow().bench.as_ref().is_some_and(|b| b.media.path == path);
            // Ne pas changer un choix déjà fait.
            let waiting = app.get_step() == Step::Subtitles
                && app.get_sub_source() == SubSource::File
                && app.get_sub_file().is_empty()
                && !app.get_working();
            if !same || !waiting {
                return;
            }
            app.set_area_x(area.x as f32);
            app.set_area_y(area.y as f32);
            app.set_area_w(area.w as f32);
            app.set_area_h(area.h as f32);
            app.set_burned_found(true);
            app.set_sub_source(SubSource::Burned);
        });
    });
}

fn play_file(app: &App, media: Media) {
    app.set_duration(media.duration as f32);
    app.set_position(0.0);
    app.set_caption("".into());
    let weak = app.as_weak();
    // Une seule image en attente : un vieux processeur ne prend pas de retard.
    let pending = Arc::new(AtomicBool::new(false));
    let volume = state().borrow().config.volume;
    let player = Player::new(media, volume, move |frame, light| {
        if pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let pending = pending.clone();
        let _ = weak.upgrade_in_event_loop(move |app| {
            pending.store(false, Ordering::Release);
            let frame = Image::from_rgb8(frame);
            mini::show_frame(frame.clone());
            app.set_frame(frame);
            if let Some(light) = light {
                app.set_glow(Image::from_rgb8(light));
            }
        });
    });
    let state = state();
    let mut s = state.borrow_mut();
    s.view = Default::default();
    s.player = Some(player);
}

fn use_subs(app: &App, path: &Path) {
    match subs::load(path) {
        Ok(cues) => {
            app.set_sub_file(format!("{} ({} répliques)", file_name(path), cues.len()).into());
            app.set_sub_source(SubSource::File);
            app.set_work_error("".into());
            app.set_step(Step::Subtitles);
            let state = state();
            if let Some(b) = &mut state.borrow_mut().bench {
                b.cues = cues;
                b.subs_file = Some(path.to_path_buf());
            }
        }
        Err(e) => app.set_error(format!("{e:#}").into()),
    }
}

fn tick(app: &Weak<App>) {
    let Some(app) = app.upgrade() else { return };
    watch_window(&app);
    let version = quota::version();
    if state().borrow().quota != version {
        state().borrow_mut().quota = version;
        refresh_keys(&app);
    }
    let mut ended = false;
    let mut save = false;
    {
        let state = state();
        let mut guard = state.borrow_mut();
        let s = &mut *guard;
        let watching = s.watching.is_some();
        let Some(player) = &mut s.player else { return };

        // Une fois la fenêtre stable, FFmpeg décode à la taille exacte de l'écran.
        let scale = app.window().scale_factor();
        let size = match s.mini {
            Some(_) => mini::size(),
            None => (
                (app.get_view_width() * scale).round() as u32,
                (app.get_view_height() * scale).round() as u32,
            ),
        };
        if s.view.0 != size {
            s.view = (size, 0);
        } else {
            s.view.1 += 1;
            if s.view.1 == 3 && size.0 > 0 && size.1 > 0 {
                player.fit(size);
            }
        }

        let position = player.position();
        let playing = player.is_playing();
        if watching && player.is_ended() {
            ended = true;
            player.pause();
        }
        app.set_playing(playing);
        app.set_position(position as f32);
        let cues = match (&s.watching, &s.bench) {
            (Some(w), _) => &w.cues[..],
            (None, Some(b)) => &b.cues[..],
            _ => &[],
        };
        let caption = cues
            .iter()
            .filter(|c| c.start <= position && position < c.end)
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if app.get_caption() != caption.as_str() {
            app.set_caption(caption.into());
        }
        if s.mini.is_some() {
            mini::update(playing, position as f32 / app.get_duration().max(1.0), &app.get_caption());
        }
        if watching {
            if playing && s.awake.is_none() {
                s.awake = platform::keep_awake(player.shape());
            } else if !playing {
                s.awake = None;
            }
            let label = match s.watched().and_then(|e| theme_at(e, position)) {
                Some((label, _)) => label,
                None => "",
            };
            if app.get_skip_label() != label {
                app.set_skip_label(label.into());
            }
            save = (position - s.saved_at).abs() > 10.0;
        }
    }
    if save || ended {
        keep_position();
    }
    if ended && app.get_has_next() {
        next_episode(&app);
    }
}

/// Opening ou ending en cours, avec sa fin.
fn theme_at(e: &library::Episode, position: f64) -> Option<(&'static str, f64)> {
    [("Passer l'opening", e.opening), ("Passer l'ending", e.ending)]
        .into_iter()
        .filter_map(|(label, span)| Some((label, span?)))
        .find(|(_, (from, to))| (*from..to - 2.0).contains(&position))
        .map(|(label, (_, to))| (label, to))
}

/// Note où reprendre la vidéo regardée.
fn keep_position() {
    let state = state();
    let mut s = state.borrow_mut();
    let Some(position) = s.player.as_ref().map(Player::position) else { return };
    if let Some(e) = s.watched_mut() {
        e.position = position;
        e.watched_at = library::now();
        s.saved_at = position;
        if let Err(e) = s.library.save() {
            eprintln!("{e:#}");
        }
    }
}

/// Lance l'action, après le mot de passe si le contenu est verrouillé.
fn gate(app: &App, locked: bool, action: impl FnOnce(&App) + 'static) {
    if !locked || state().borrow().unlocked {
        return action(app);
    }
    // Sans mot de passe enregistré, le contenu verrouillé attend un nouveau mot de passe.
    let known = state().borrow().library.password.is_some();
    ask_password(app, if known { Dialog::Unlock } else { Dialog::NewPassword }, action);
}

fn ask_password(app: &App, dialog: Dialog, action: impl FnOnce(&App) + 'static) {
    state().borrow_mut().pending = Some(Box::new(action));
    app.set_dialog_error("".into());
    app.set_dialog(dialog);
}

fn password_entered(app: &App, first: &str, second: &str) {
    let state = state();
    let mut s = state.borrow_mut();
    if app.get_dialog() == Dialog::Unlock {
        if !s.library.check_password(first) {
            return app.set_dialog_error("Ce mot de passe est faux.".into());
        }
    } else {
        if first != second {
            return app.set_dialog_error("Les deux mots de passe sont différents.".into());
        }
        if let Err(e) = s.library.set_password(first).and_then(|()| s.library.save()) {
            return app.set_dialog_error(format!("{e:#}").into());
        }
    }
    s.unlocked = true;
    let action = s.pending.take();
    drop(s);
    app.set_dialog(Dialog::None);
    refresh_library(app);
    if let Some(action) = action {
        action(app);
    }
}

/// Change un verrou. Le premier verrou demande de choisir le mot de passe.
fn change_lock(app: &App, locked_now: bool, change: impl FnOnce(&mut State) + 'static) {
    let apply = move |app: &App| {
        change(&mut state().borrow_mut());
        save_library(app);
        refresh_library(app);
    };
    if state().borrow().library.password.is_none() {
        ask_password(app, Dialog::NewPassword, apply);
    } else {
        gate(app, locked_now, apply);
    }
}

fn save_library(app: &App) {
    if let Err(e) = state().borrow().library.save() {
        app.set_error(format!("{e:#}").into());
    }
}

/// Voix proposées. Un personnage principal n'a jamais une voix locale.
fn voices_for(main: bool, mistral: Access) -> Vec<voices::Voice> {
    let mut all: Vec<_> = voices::all(mistral).into_iter().filter(|v| voices::allowed(&v.id, main)).collect();
    if !main {
        all.sort_by_key(|v| match engine(&v.id) {
            Engine::Local => 0,
            Engine::Mistral => 1,
            Engine::Gemini => 2,
        });
    }
    all
}

fn voice_index(main: bool, voice: &str, mistral: Access) -> i32 {
    voices_for(main, mistral).iter().position(|v| v.id == voice).map_or(-1, |p| p as i32)
}

/// `mistral` vient de l'appelant : il tient déjà l'état en écriture.
fn voice_at(main: bool, index: i32, mistral: Access) -> Option<String> {
    voices_for(main, mistral).into_iter().nth(index as usize).map(|v| v.id)
}

/// Un compte Mistral peut changer d'abonnement : on vérifie ses voix à chaque lancement.
fn find_mistral_voices(app: &App) {
    let config = state().borrow().config.clone();
    let keys: Vec<_> = config.keys.iter().filter(|k| k.provider == Kind::Mistral).cloned().collect();
    if keys.is_empty() {
        return;
    }
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let ai = Ai::new(&config);
        let found: Vec<_> = keys.into_iter().filter_map(|k| Some((ai.mistral_voices(&k).ok()?, k.key))).collect();
        let _ = weak.upgrade_in_event_loop(move |app| {
            for (voices, key) in found {
                keep_voices(&app, &key, voices);
            }
        });
    });
}

fn keep_voices(app: &App, key: &str, voices: Access) {
    set_config(app, |c| {
        for k in c.keys.iter_mut().filter(|k| k.key == key) {
            k.voices = Some(voices);
        }
    });
    show_voices(app);
}

/// Met à jour les listes de voix. Elles dépendent du compte Mistral.
fn show_voices(app: &App) {
    let mistral = state().borrow().config.mistral_access();
    let labels = |main| voices_for(main, mistral).into_iter().map(|v| SharedString::from(v.label)).collect::<Vec<_>>();
    let (gemini, local) = (labels(true), labels(false));
    if app.get_local_voices().iter().eq(local.iter().cloned()) {
        return;
    }
    app.set_gemini_voices(ModelRc::new(VecModel::from(gemini)));
    app.set_local_voices(ModelRc::new(VecModel::from(local)));
    // Une liste changée perd sa position : on recrée les lignes.
    app.set_cast(Default::default());
    refresh_cast(app);
    refresh_library(app);
}

/// Cover d'un animé. Sans cover, la première vidéo visible donne l'image.
fn series_image(series: &Series, unlocked: bool) -> Option<library::Pixels> {
    if series.locked && !unlocked {
        return None;
    }
    library::load_pixels(&library::cover_file(&series.id), library::COVER).or_else(|| {
        let first = series.episodes.iter().find(|e| unlocked || !e.locked)?;
        library::load_pixels(&library::thumb_file(&first.id), library::THUMB)
    })
}

fn card(series: &Series, unlocked: bool) -> SeriesCard {
    let hidden = series.locked && !unlocked;
    let cover = series_image(series, unlocked).map(Image::from_rgb8);
    SeriesCard {
        id: series.id.as_str().into(),
        name: series.name.as_str().into(),
        has_cover: cover.is_some(),
        cover: cover.unwrap_or_default(),
        letter: series.name.chars().next().unwrap_or(' ').to_uppercase().to_string().into(),
        locked: series.locked,
        hidden,
        count: series.episodes.len() as i32,
    }
}

fn refresh_library(app: &App) {
    let state = state();
    let s = state.borrow();
    app.set_has_password(s.library.password.is_some());
    app.set_unlocked(s.unlocked);
    let cards: Vec<_> = s.library.series.iter().map(|x| card(x, s.unlocked)).collect();
    app.set_library(ModelRc::new(VecModel::from(cards)));
    show_filtered(app);
    show_board(app, &s);
    let Some(series) = s.series() else { return };
    app.set_series(card(series, s.unlocked));
    let glow = series_image(series, s.unlocked).map(|p| Image::from_rgb8(player::ambient(&p)));
    app.set_series_glow(glow.unwrap_or_default());
    let episodes = series.episodes.iter().map(|e| {
        let hidden = e.locked && !s.unlocked;
        let missing = !e.video.exists();
        let thumb = (!hidden)
            .then(|| library::load_small_thumb(&e.id))
            .flatten();
        let minutes = (e.duration / 60.0).round().max(1.0);
        EpisodeCard {
            id: e.id.as_str().into(),
            title: if hidden { "Vidéo verrouillée".into() } else { e.title.as_str().into() },
            detail: if missing {
                "Fichier introuvable".into()
            } else if e.temporary.is_empty() || hidden {
                format!("{minutes} min").into()
            } else {
                format!("{minutes} min · voix provisoire : {}", e.temporary.join(", ")).into()
            },
            temporary: !e.temporary.is_empty() && e.source.is_some(),
            has_thumb: thumb.is_some(),
            thumb: thumb.unwrap_or_default(),
            progress: (e.position / e.duration.max(1.0)) as f32,
            missing,
            locked: e.locked,
            hidden,
        }
    });
    app.set_episodes(ModelRc::new(VecModel::from_iter(episodes)));
    let voices = series.voices.iter().map(|c| VoiceRow {
        name: c.name.as_str().into(),
        main: c.main,
        voice: voice_index(c.main, &c.voice, s.config.mistral_access()),
    });
    app.set_voices(ModelRc::new(VecModel::from_iter(voices)));
}

/// Animés dont le nom contient le texte cherché.
fn show_filtered(app: &App) {
    let wanted = library::normal(&app.get_filter());
    if wanted.is_empty() {
        return app.set_shown_library(app.get_library());
    }
    let found = app.get_library().iter().filter(|c| library::normal(&c.name).contains(&wanted)).collect::<Vec<_>>();
    app.set_shown_library(ModelRc::new(VecModel::from(found)));
}

/// Remplit l'accueil : la vidéo à reprendre, les autres en cours, les derniers ajouts.
fn show_board(app: &App, s: &State) {
    let board = library::board(&s.library, s.unlocked);
    let row = |(series, e): &(&Series, &library::Episode), large: bool| {
        let left = |t: f64| (t / 60.0).round().max(1.0);
        let pixels = library::load_pixels(&library::thumb_file(&e.id), library::THUMB);
        RecentCard {
            id: e.id.as_str().into(),
            series: series.id.as_str().into(),
            name: series.name.as_str().into(),
            title: e.title.as_str().into(),
            detail: if e.is_started() {
                format!("Reste {} min", left(e.duration - e.position)).into()
            } else {
                format!("{} min", left(e.duration)).into()
            },
            progress: if e.is_started() { (e.position / e.duration.max(1.0)) as f32 } else { 0.0 },
            has_thumb: pixels.is_some(),
            glow: match &pixels {
                Some(p) if large => Image::from_rgb8(player::ambient(p)),
                _ => Image::default(),
            },
            thumb: pixels.map(Image::from_rgb8).unwrap_or_default(),
        }
    };
    app.set_has_hero(board.first.is_some());
    if let Some(first) = &board.first {
        app.set_hero_upcoming(!first.1.is_started());
        app.set_hero(row(first, true));
    }
    let rows = |list: &[_]| ModelRc::new(VecModel::from_iter(list.iter().map(|e| row(e, false))));
    app.set_resume(rows(&board.resume));
    app.set_latest(rows(&board.latest));
}

/// Refait en arrière-plan les vignettes absentes ou trop petites.
fn renew_thumbs(app: &App) {
    let state = state();
    let s = state.borrow();
    let old: Vec<_> = s
        .library
        .series
        .iter()
        .flat_map(|x| &x.episodes)
        .filter(|e| e.video.exists() && library::needs_thumb(&e.id))
        .map(|e| (e.id.clone(), e.video.clone()))
        .collect();
    if old.is_empty() {
        return;
    }
    let weak = app.as_weak();
    std::thread::spawn(move || {
        for (id, video) in old {
            if let Err(e) = Media::open(&video).and_then(|m| library::make_thumb(&id, &m)) {
                eprintln!("Vignette impossible : {e:#}");
            }
        }
        let _ = weak.upgrade_in_event_loop(|app| refresh_library(&app));
    });
}

/// Change de page. L'aperçu s'arrête quand on quitte la traduction ; le travail continue.
fn go(app: &App, page: Page) {
    if app.get_page() == Page::Work && page != Page::Work {
        let state = state();
        let mut s = state.borrow_mut();
        if s.watching.is_none() {
            s.stop_player();
            app.set_frame(Image::default());
            app.set_caption("".into());
        }
    }
    app.set_error("".into());
    let page = if page == Page::Series && state().borrow().series().is_none() { Page::Library } else { page };
    app.set_page(page);
    show_job(app);
    if matches!(page, Page::Home | Page::Library | Page::Series) {
        refresh_library(app);
    }
}

/// Résume la traduction ouverte pour la carte visible sur les autres pages.
fn show_job(app: &App) {
    let state = state();
    let s = state.borrow();
    let Some(bench) = &s.bench else { return app.set_has_job(false) };
    let hidden = !s.unlocked && s.bench_series().is_some_and(|x| x.locked);
    app.set_job_title(if hidden { "Vidéo verrouillée".into() } else { file_name(&bench.media.path) });
    app.set_job_text(if app.get_working() {
        app.get_work_text().lines().next().unwrap_or_default().into()
    } else if app.get_paused() {
        "En pause : le quota est fini".into()
    } else if !app.get_work_error().is_empty() {
        "Arrêtée. Ouvrez pour voir pourquoi.".into()
    } else {
        match app.get_step() {
            Step::Subtitles => "À continuer",
            Step::Characters => "Voix à vérifier",
            Step::Done => "La version française est prête",
        }
        .into()
    });
    app.set_has_job(true);
}

/// Ouvre la page de traduction, avec l'aperçu de la vidéo.
fn show_work(app: &App) {
    let Some(media) = state().borrow().bench.as_ref().map(|b| b.media.clone()) else { return };
    close_mini();
    state().borrow_mut().stop_player();
    app.set_error("".into());
    app.set_notice("".into());
    app.set_page(Page::Work);
    play_file(app, media);
    show_job(app);
}

fn open_job(app: &App) {
    let locked = state().borrow().bench_series().is_some_and(|x| x.locked);
    gate(app, locked, show_work);
}

fn close_job(app: &App) {
    if !app.get_working() {
        state().borrow_mut().bench = None;
    }
    show_job(app);
}

fn show_series(app: &App) {
    go(app, Page::Series);
}

fn go_back(app: &App) {
    match app.get_page() {
        Page::Watch => leave_watch(app),
        Page::Work => {
            let back = {
                let state = state();
                let mut s = state.borrow_mut();
                // Une traduction pas encore commencée, ou finie, n'a rien à garder.
                let idle = !app.get_working() && app.get_step() != Step::Characters;
                if s.back.work == Page::Series {
                    s.series = s.bench.as_ref().and_then(|b| b.series.clone());
                }
                if idle {
                    s.bench = None;
                }
                s.back.work
            };
            go(app, back);
        }
        Page::Series => {
            let back = std::mem::take(&mut state().borrow_mut().back).series;
            go(app, back);
        }
        Page::About | Page::Terms => go(app, Page::Settings),
        Page::Home | Page::Library | Page::Settings => go(app, Page::Home),
    }
}

fn leave_watch(app: &App) {
    stop_watching(app);
    let back = state().borrow().back.watch;
    go(app, back);
}

fn stop_watching(app: &App) {
    keep_position();
    if app.get_is_fullscreen() {
        set_fullscreen(app, false);
    }
    state().borrow_mut().stop_player();
    app.set_frame(Image::default());
    app.set_glow(Image::default());
    app.set_caption("".into());
    app.set_skip_label("".into());
}

/// Fait passer la vidéo dans la petite fenêtre. `alone` : l'utilisateur a quitté la fenêtre de Loba.
fn enter_mini(app: &App, alone: bool) {
    if app.get_is_fullscreen() {
        set_fullscreen(app, false);
    }
    if let Err(e) = mini::open(app) {
        return app.set_error(format!("La petite fenêtre ne s'ouvre pas. {e:#}").into());
    }
    state().borrow_mut().mini = Some(alone);
    if !alone {
        let back = state().borrow().back.watch;
        go(app, back);
    }
}

fn close_mini() {
    if state().borrow_mut().mini.take().is_some() {
        mini::close();
    }
}

/// `back` : la vidéo revient dans Loba. Sinon, elle s'arrête.
pub fn leave_mini(app: &App, back: bool) {
    let hidden = std::mem::take(&mut state().borrow_mut().hidden);
    if back {
        mini::bring_back(app);
        app.set_dialog(Dialog::None);
        app.set_page(Page::Watch);
        return close_mini();
    }
    let page = if app.get_page() == Page::Watch { state().borrow().back.watch } else { app.get_page() };
    stop_watching(app);
    // Une traduction en cours garde Loba ouvert.
    if hidden && app.get_working() {
        mini::bring_back(app);
    }
    go(app, page);
    close_mini();
}

/// Ouvre la petite fenêtre quand Loba est réduit pendant la lecture, et la referme au retour.
fn watch_window(app: &App) {
    let (mini, playing) = {
        let state = state();
        let mut s = state.borrow_mut();
        s.ticks += 1;
        if s.ticks % 3 != 0 || s.hidden {
            return;
        }
        (s.mini, s.watching.is_some() && s.player.as_ref().is_some_and(Player::is_playing))
    };
    match mini {
        None if playing && app.get_page() == Page::Watch && mini::is_minimized(app) => enter_mini(app, true),
        Some(true) if !mini::is_minimized(app) => leave_mini(app, true),
        _ => {}
    }
}

/// Fermer Loba pendant la lecture laisse la vidéo dans la petite fenêtre.
fn watch_closing(app: &App) {
    let weak = app.as_weak();
    app.window().on_close_requested(move || {
        let Some(app) = weak.upgrade() else { return CloseRequestResponse::HideWindow };
        let (mini, playing, warned) = {
            let state = state();
            let mut s = state.borrow_mut();
            let playing = s.watching.is_some() && s.player.as_ref().is_some_and(Player::is_playing);
            (s.mini.is_some(), playing, std::mem::replace(&mut s.warned, true))
        };
        if mini || (playing && app.get_page() == Page::Watch) {
            if !mini {
                enter_mini(&app, true);
            }
            let state = state();
            let mut s = state.borrow_mut();
            s.hidden = s.mini.is_some();
        } else if app.get_working() && !warned {
            app.set_error("Une traduction est en cours. Fermez Loba encore une fois pour l'arrêter.".into());
            return CloseRequestResponse::KeepWindowShown;
        }
        CloseRequestResponse::HideWindow
    });
}

fn set_fullscreen(app: &App, on: bool) {
    platform::set_fullscreen(app.window(), on);
    app.set_is_fullscreen(on);
}

/// Reçoit une cover, pour l'animé ouvert ou pour la fiche affichée.
fn open_cover(app: &App, path: &Path) {
    let in_dialog = matches!(app.get_dialog(), Dialog::Create | Dialog::Edit);
    if in_dialog {
        match library::set_cover(NEW_COVER, path) {
            Ok(()) => {
                {
                    let state = state();
                    let mut s = state.borrow_mut();
                    s.new_cover = true;
                    s.own_cover = true;
                }
                let image = library::load_image(&library::cover_file(NEW_COVER), library::COVER);
                app.set_dialog_has_cover(image.is_some());
                app.set_dialog_cover(image.unwrap_or_default());
                app.set_dialog_error("".into());
            }
            Err(e) => app.set_dialog_error(format!("{e:#}").into()),
        }
    } else if app.get_page() == Page::Series {
        let id = state().borrow().series.clone().unwrap_or_default();
        match library::set_cover(&id, path) {
            Ok(()) => refresh_library(app),
            Err(e) => app.set_error(format!("{e:#}").into()),
        }
    } else {
        app.set_error("Ouvrez d'abord un animé, puis déposez sa cover.".into());
    }
}

const NEW_COVER: &str = "nouvelle";

fn show_series_dialog(app: &App, dialog: Dialog) {
    {
        let state = state();
        let mut s = state.borrow_mut();
        s.new_cover = false;
        s.own_cover = dialog == Dialog::Edit && app.get_series().has_cover;
        s.typed += 1;
    }
    app.set_covers(Default::default());
    app.set_searching(false);
    let series = app.get_series();
    let edit = dialog == Dialog::Edit;
    app.set_dialog_name(if edit { series.name } else { "".into() });
    app.set_dialog_has_cover(edit && series.has_cover);
    app.set_dialog_cover(if edit { series.cover } else { Image::default() });
    app.set_dialog_error("".into());
    app.set_dialog(dialog);
}

fn save_series(app: &App, name: &str) {
    if name.trim().is_empty() {
        return app.set_dialog_error("Donnez un nom à l'animé.".into());
    }
    {
        let state = state();
        let mut s = state.borrow_mut();
        if app.get_dialog() == Dialog::Create {
            s.series = Some(s.library.create(name));
        } else if let Some(id) = s.series.clone() {
            s.library.rename(&id, name);
        }
        if std::mem::take(&mut s.new_cover)
            && let Some(id) = &s.series
        {
            let _ = std::fs::rename(library::cover_file(NEW_COVER), library::cover_file(id));
        }
    }
    app.set_dialog(Dialog::None);
    save_library(app);
    show_series(app);
    let id = state().borrow().series.clone();
    fetch_cover(app, id.as_deref().unwrap_or_default());
}

/// Range une vidéo traduite dans l'animé donné, sinon dans l'animé qui porte ce nom.
fn add_episode(
    app: &App,
    series: Option<String>,
    name: &str,
    original: &Path,
    video: &Path,
    duration: f64,
    cast: &[crate::cast::Character],
) -> (String, String) {
    let (series, id) = {
        let state = state();
        let mut s = state.borrow_mut();
        let known = series.filter(|id| s.library.get(id).is_some());
        let id = known
            .or_else(|| s.library.find(original, name).map(|x| x.id.clone()))
            .unwrap_or_else(|| s.library.create(name));
        let series = s.library.get_mut(&id).expect("l'animé vient d'être trouvé");
        for c in cast {
            series.remember(c);
        }
        // Un fichier déjà connu garde sa place et sa position de lecture.
        let episode = match series.episodes.iter().find(|e| original == video && e.video == video) {
            Some(e) => e.id.clone(),
            None => series.add(original, video, duration),
        };
        (id, episode)
    };
    save_library(app);
    study(app, &series, &id);
    fetch_cover(app, &series);
    (series, id)
}

/// En arrière-plan : la vignette, puis l'opening et l'ending.
fn study(app: &App, series: &str, id: &str) {
    let state = state();
    let s = state.borrow();
    let Some(series) = s.library.get(series) else { return };
    let Some(episode) = series.episode(id).cloned() else { return };
    let others: Vec<_> = series.episodes.iter().filter(|e| e.id != id).cloned().collect();
    let series = series.id.clone();
    let weak = app.as_weak();
    std::thread::spawn(move || {
        if let Ok(media) = Media::open(&episode.video) {
            if let Err(e) = library::make_thumb(&episode.id, &media) {
                eprintln!("Vignette impossible : {e:#}");
            }
            let _ = weak.upgrade_in_event_loop(|app| {
                if matches!(app.get_page(), Page::Home | Page::Library | Page::Series) {
                    refresh_library(&app);
                }
            });
        }
        let found = themes::search(&episode, &others);
        if found.is_empty() {
            return;
        }
        let _ = weak.upgrade_in_event_loop(move |app| {
            {
                let state = crate::app::state();
                let mut s = state.borrow_mut();
                let Some(series) = s.library.get_mut(&series) else { return };
                for (id, opening, ending) in found {
                    if let Some(e) = series.episode_mut(&id) {
                        e.opening = e.opening.or(opening);
                        e.ending = e.ending.or(ending);
                    }
                }
            }
            save_library(&app);
        });
    });
}

fn play_episode(app: &App, id: &str) {
    let series = state().borrow().series.clone();
    if let Some(series) = series {
        play_recent(app, &series, id);
    }
}

fn play_recent(app: &App, series: &str, id: &str) {
    let locked = state().borrow().library.get(series).and_then(|s| s.episode(id)).is_some_and(|e| e.locked);
    let (series, id) = (series.to_string(), id.to_string());
    gate(app, locked, move |app| watch(app, &series, &id));
}

fn language(code: &str) -> &str {
    match code {
        "fre" | "fra" | "fr" => "Français",
        "jpn" | "ja" => "Japonais",
        "eng" | "en" => "Anglais",
        "spa" | "es" => "Espagnol",
        "ger" | "deu" | "de" => "Allemand",
        "ita" | "it" => "Italien",
        "por" | "pt" => "Portugais",
        "ara" | "ar" => "Arabe",
        other => other,
    }
}

/// Ouvre une vidéo dans le lecteur de Loba.
fn watch(app: &App, series: &str, id: &str) {
    if app.get_page() != Page::Watch {
        state().borrow_mut().back.watch = match app.get_page() {
            Page::Work => Page::Series,
            page => page,
        };
    }
    if app.get_page() == Page::Work {
        // Depuis la traduction finie, le retour montre l'animé et la vidéo créée.
        state().borrow_mut().series = Some(series.into());
        close_job(app);
    }
    if load_video(app, series, id) {
        close_mini();
        app.set_page(Page::Watch);
    }
}

/// Ouvre une vidéo dans le lecteur et reprend où elle s'était arrêtée.
fn load_video(app: &App, series: &str, id: &str) -> bool {
    app.set_error("".into());
    let (episode, next) = {
        let state = state();
        let s = state.borrow();
        let Some(series) = s.library.get(series) else { return false };
        let Some(episode) = series.episode(id).cloned() else { return false };
        (episode, series.next(id, s.unlocked).is_some())
    };
    let media = match Media::open(&episode.video) {
        Ok(media) => media,
        Err(e) => {
            app.set_error(format!("{e:#}").into());
            return false;
        }
    };
    let label = |t: &crate::media::Track, n: usize| match (t.title.as_str(), t.lang.as_str()) {
        ("", "") => format!("Piste {}", n + 1),
        ("", lang) => language(lang).to_string(),
        (title, _) => title.to_string(),
    };
    app.set_audio_tracks(list(media.audio.iter().enumerate().map(|(n, t)| label(t, n))));
    let tracks: Vec<_> = media.subs.iter().filter(|t| t.is_text()).cloned().collect();
    app.set_subtitle_tracks(list(
        std::iter::once("Aucun".to_string()).chain(tracks.iter().enumerate().map(|(n, t)| label(t, n))),
    ));
    let french = media.text_subs().and_then(|t| tracks.iter().position(|x| x.index == t.index));
    app.set_file_name(episode.title.as_str().into());
    app.set_has_next(next);
    app.set_skip_label("".into());
    let shown = {
        let state = state();
        let mut s = state.borrow_mut();
        s.stop_player();
        s.watching = Some(Watching {
            series: series.into(),
            episode: episode.id.clone(),
            media: media.clone(),
            cues: Vec::new(),
            tracks,
        });
        s.config.subtitles
    };
    play_file(app, media);
    {
        let state = state();
        let mut s = state.borrow_mut();
        let resume = if episode.position < episode.duration * 0.95 { episode.position } else { 0.0 };
        s.saved_at = resume;
        if let Some(p) = &mut s.player {
            app.set_audio_index(p.track() as i32);
            if resume > 0.0 {
                p.seek(resume);
            }
            p.toggle();
        }
    }
    load_subtitles(app, french.filter(|_| shown).map_or(0, |i| i as i32 + 1));
    true
}

/// Affiche une piste de sous-titres. Zéro les cache.
fn load_subtitles(app: &App, index: i32) {
    app.set_subtitle_index(index);
    let state = state();
    let mut s = state.borrow_mut();
    let Some(w) = &mut s.watching else { return };
    w.cues.clear();
    let Some(track) = (index as usize).checked_sub(1).and_then(|i| w.tracks.get(i)).cloned() else {
        return;
    };
    let (media, episode) = (w.media.clone(), w.episode.clone());
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let cues = media.extract_subs(&track);
        let _ = weak.upgrade_in_event_loop(move |app| {
            let state = crate::app::state();
            let mut s = state.borrow_mut();
            // L'utilisateur a pu changer de piste ou de vidéo entre-temps.
            let same = s.watching.as_mut().filter(|w| w.episode == episode && app.get_subtitle_index() == index);
            match (same, cues) {
                (Some(w), Ok(cues)) => w.cues = cues,
                (Some(_), Err(e)) => eprintln!("Sous-titres illisibles : {e:#}"),
                (None, _) => {}
            }
        });
    });
}

fn next_episode(app: &App) {
    keep_position();
    let next = {
        let state = state();
        let s = state.borrow();
        s.watching.as_ref().and_then(|w| {
            let next = s.library.get(&w.series)?.next(&w.episode, s.unlocked)?;
            Some((w.series.clone(), next.id.clone()))
        })
    };
    if let Some((series, id)) = next {
        load_video(app, &series, &id);
    }
}

fn skip_theme(app: &App) {
    let state = state();
    let mut s = state.borrow_mut();
    let Some(position) = s.player.as_ref().map(Player::position) else { return };
    let Some((_, end)) = s.watched().and_then(|e| theme_at(e, position)) else { return };
    let last = s.watching.as_ref().is_some_and(|w| w.media.duration - end < 5.0);
    if last && app.get_has_next() {
        drop(s);
        next_episode(app);
    } else if let Some(p) = &mut s.player {
        p.seek(end);
    }
}

fn redo_episode(app: &App, id: &str) {
    if busy(app) {
        return;
    }
    let (series, original) = {
        let state = state();
        let s = state.borrow();
        (s.series.clone(), s.series().and_then(|x| x.episode(id)).map(|e| e.original.clone()))
    };
    match original.map(|o| Media::open(&o)) {
        Some(Ok(media)) => prepare(app, media, series),
        Some(Err(e)) => app.set_error(format!("La vidéo d'origine manque. {e:#}").into()),
        None => {}
    }
}

/// Enregistre un réglage du lecteur.
fn set_config(app: &App, change: impl FnOnce(&mut Config)) {
    let state = state();
    let mut s = state.borrow_mut();
    change(&mut s.config);
    if let Err(e) = s.config.save() {
        app.set_error(format!("{e:#}").into());
    }
}

/// Lance un travail long hors du fil de l'interface.
fn work<T: Send + 'static>(
    app: &App,
    job: impl FnOnce(&Task) -> Result<T> + Send + 'static,
    done: impl FnOnce(&App, T) + Send + 'static,
) {
    let weak = app.as_weak();
    let task = Task::new(move |text, fraction| {
        let text = SharedString::from(text);
        let _ = weak.upgrade_in_event_loop(move |app| {
            app.set_work_text(text);
            app.set_work_progress(fraction);
            show_job(&app);
        });
    });
    app.set_error("".into());
    app.set_work_error("".into());
    app.set_paused(false);
    app.set_work_text("Préparation".into());
    app.set_work_progress(0.0);
    app.set_working(true);
    {
        let state = state();
        let mut s = state.borrow_mut();
        s.task = Some(task.clone());
        s.warned = false;
        if let Some(player) = &mut s.player {
            player.pause();
        }
    }
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(&task)))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("Loba a rencontré une erreur interne.")));
        let _ = weak.upgrade_in_event_loop(move |app| {
            app.set_working(false);
            state().borrow_mut().task = None;
            match result {
                Ok(value) => done(&app, value),
                Err(_) if task.is_cancelled() => {}
                Err(e) => {
                    app.set_paused(e.is::<speech::Paused>());
                    app.set_work_error(format!("{e:#}").into());
                }
            }
            show_job(&app);
        });
    });
}

/// Prévient quand un travail finit pendant que l'utilisateur est ailleurs.
fn tell(app: &App, text: &str) {
    if app.get_page() != Page::Work {
        app.set_notice(text.into());
    }
}

/// Cherche une nouvelle version. Sans Internet, Loba ne dit rien : il réessaie au prochain démarrage.
fn look_for_update(app: &App) {
    if update::PLAY || !state().borrow().config.check_updates {
        return;
    }
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let Ok(Some(release)) = update::check() else { return };
        let step = if release.can_install() { UpdateStep::Available } else { UpdateStep::Manual };
        let _ = weak.upgrade_in_event_loop(move |app| {
            app.set_update_version(release.version().into());
            app.set_update_step(step);
            state().borrow_mut().release = Some(release);
        });
    });
}

/// Installe sans bloquer la bibliothèque : l'ancienne version marche jusqu'à la relance.
fn install_update(app: &App) {
    let Some(release) = state().borrow().release.clone() else { return };
    if app.get_update_step() == UpdateStep::Manual {
        return system_open(&release.html_url);
    }
    app.set_update_message("Téléchargement".into());
    app.set_update_progress(0.0);
    app.set_update_step(UpdateStep::Installing);
    let weak = app.as_weak();
    let task = Task::new({
        let weak = weak.clone();
        move |text, fraction| {
            let text = SharedString::from(text);
            let _ = weak.upgrade_in_event_loop(move |app| {
                app.set_update_message(text);
                app.set_update_progress(fraction);
            });
        }
    });
    std::thread::spawn(move || {
        let result = release.install(&task);
        let _ = weak.upgrade_in_event_loop(move |app| match result {
            Ok(()) => {
                app.set_update_message("".into());
                app.set_update_step(UpdateStep::Ready);
            }
            Err(e) => {
                app.set_update_message(format!("{e:#}").into());
                app.set_update_step(UpdateStep::Available);
            }
        });
    });
}

/// Une clé est obligatoire. Sans clé, on ouvre directement l'écran des clés.
fn need_key(app: &App) -> bool {
    let missing = state().borrow().config.keys.is_empty();
    if missing {
        app.set_key_ok(false);
        app.set_key_status("Ajoutez une clé pour continuer.".into());
        go(app, Page::Settings);
        app.set_dialog(Dialog::Key);
    }
    missing
}

fn analyse(app: &App) {
    if need_key(app) {
        return;
    }
    // Le nom corrigé peut désigner un animé déjà créé : ses voix sont alors reprises.
    let known = {
        let state = state();
        let s = state.borrow();
        let bench = s.bench.as_ref().filter(|b| b.series.is_none());
        let series = bench.and_then(|b| s.library.find(&b.media.path, &app.get_anime_name()));
        series.map(|x| (x.id.clone(), x.locked))
    };
    if let Some((id, locked)) = known {
        return gate(app, locked, move |app| {
            if let Some(b) = &mut state().borrow_mut().bench {
                b.series = Some(id);
            }
            app.set_ask_anime(false);
            analyse(app);
        });
    }
    let (media, source, known, config) = {
        let state = state();
        let s = state.borrow();
        let Some(bench) = &s.bench else { return };
        let source = match app.get_sub_source() {
            SubSource::Embedded => Source::Embedded,
            SubSource::Burned => Source::Burned(Area {
                x: app.get_area_x() as f64,
                y: app.get_area_y() as f64,
                w: app.get_area_w() as f64,
                h: app.get_area_h() as f64,
            }),
            SubSource::Listen => Source::Listen,
            SubSource::File => match &bench.subs_file {
                Some(file) => Source::File(file.clone()),
                None => return,
            },
        };
        let known = s.bench_series().map(|x| x.voices.clone()).unwrap_or_default();
        (bench.media.clone(), source, known, s.config.clone())
    };
    work(app, move |task| project::analyse(media, source, &known, &config, task), |app, mut project| {
        let created = match (app.get_sub_source(), &project.source) {
            (SubSource::Listen, Source::File(file)) => file_name(file),
            _ => "".into(),
        };
        app.set_created_file(created);
        {
            let state = state();
            let mut s = state.borrow_mut();
            if let Some(series) = s.bench_series() {
                series.apply_voices(&mut project.cast, s.config.mistral_access());
                if let Err(e) = project.save_cast() {
                    app.set_error(format!("{e:#}").into());
                }
            }
            if let Some(b) = &mut s.bench {
                b.cues = project.cues.clone();
                b.project = Some(project);
            }
        }
        app.set_step(Step::Characters);
        tell(app, "Les personnages sont prêts. Vérifiez leurs voix.");
        refresh_cast(app);
    });
}

fn refresh_cast(app: &App) {
    let state = state();
    let s = state.borrow();
    let Some(project) = s.bench.as_ref().and_then(|b| b.project.as_ref()) else { return };
    app.set_cast_named(project.cast.named);
    app.set_line_count(project.cues.len() as i32);
    let rows = project.cast.characters.iter().enumerate().map(|(i, c)| CastRow {
        name: c.name.as_str().into(),
        count: project.cast.count(i) as i32,
        main: c.main,
        voice: voice_index(c.main, &c.voice, s.config.mistral_access()),
    });
    let rows: Vec<CastRow> = rows.collect();
    // Garder le même modèle conserve la position de défilement.
    let model = app.get_cast();
    if model.row_count() == rows.len() {
        for (i, row) in rows.into_iter().enumerate() {
            if model.row_data(i).as_ref() != Some(&row) {
                model.set_row_data(i, row);
            }
        }
    } else {
        app.set_cast(ModelRc::new(VecModel::from(rows)));
    }
}

/// Modifie un personnage. L'animé retient aussitôt sa nouvelle voix.
fn edit_cast(app: &App, index: i32, edit: impl FnOnce(&mut crate::cast::Character, Access)) {
    let saved = {
        let state = state();
        let mut guard = state.borrow_mut();
        let s = &mut *guard;
        let Some(bench) = &mut s.bench else { return };
        let Some(project) = &mut bench.project else { return };
        let Some(character) = project.cast.characters.get_mut(index as usize) else { return };
        let mistral = s.config.mistral_access();
        edit(character, mistral);
        assign_voices(&mut project.cast, &[], mistral);
        let character = project.cast.characters[index as usize].clone();
        let saved = project.save_cast();
        if let Some(series) = bench.series.as_deref().and_then(|id| s.library.get_mut(id)) {
            series.remember(&character);
        }
        saved
    };
    if let Err(e) = saved {
        app.set_error(format!("{e:#}").into());
    }
    save_library(app);
    refresh_cast(app);
}

fn render(app: &App, local: bool) {
    if need_key(app) {
        return;
    }
    let (project, config) = {
        let state = state();
        let s = state.borrow();
        let Some(project) = s.bench.as_ref().and_then(|b| b.project.clone()) else { return };
        (project, s.config.clone())
    };
    let backup = match (local, config.wait_for_voice) {
        (true, _) => Backup::Local,
        (false, true) => Backup::None,
        (false, false) => Backup::Online,
    };
    work(app, move |task| project.render(&config, None, backup, task), |app, (video, temporary)| {
        finish_render(app, video, temporary);
    });
}

fn finish_render(app: &App, output: PathBuf, temporary: Vec<String>) {
    app.set_output_name(file_name(&output));
    app.set_temporary(temporary.join(", ").into());
    let Some((media, source, series, cast)) = state().borrow().bench.as_ref().map(|b| {
        let source = b.project.as_ref().map(|p| p.source.clone());
        let cast = b.project.as_ref().map(|p| p.cast.characters.clone()).unwrap_or_default();
        (b.media.clone(), source, b.series.clone(), cast)
    }) else {
        return;
    };
    let name = app.get_anime_name();
    let (series, id) = add_episode(app, series, &name, &media.path, &output, media.duration, &cast);
    {
        let state = state();
        let mut s = state.borrow_mut();
        if let Some(e) = s.library.get_mut(&series).and_then(|x| x.episode_mut(&id)) {
            e.temporary = temporary;
            e.source = source;
        }
        if let Some(b) = &mut s.bench {
            b.series = Some(series);
            b.episode = Some(id);
            b.output = Some(output);
        }
    }
    save_library(app);
    app.set_ask_anime(false);
    app.set_step(Step::Done);
    if matches!(app.get_page(), Page::Home | Page::Library | Page::Series) {
        refresh_library(app);
    }
    tell(app, "La version française est prête.");
}

/// Refait une vidéo avec les vraies voix. Elle remplace la version à voix provisoires.
fn restore_voices(app: &App, id: &str) {
    if busy(app) || need_key(app) {
        return;
    }
    let (episode, series, config) = {
        let state = state();
        let s = state.borrow();
        let Some(series) = s.series().cloned() else { return };
        let Some(episode) = series.episode(id).cloned() else { return };
        (episode, series, s.config.clone())
    };
    let Some(source) = episode.source else { return };
    let media = match Media::open(&episode.original) {
        Ok(media) => media,
        Err(e) => return app.set_error(format!("La vidéo d'origine manque. {e:#}").into()),
    };
    prepare(app, media.clone(), Some(series.id.clone()));
    let video = episode.video;
    let remake = move |task: &Task| {
        let mut project = project::analyse(media, source, &series.voices, &config, task)?;
        series.apply_voices(&mut project.cast, config.mistral_access());
        let (video, temporary) = project.render(&config, Some(video), Backup::None, task)?;
        anyhow::Ok((project, video, temporary))
    };
    work(
        app,
        move |task| Ok((remake(task), task.is_cancelled())),
        |app, (result, cancelled)| match result {
            Ok((project, video, temporary)) => {
                if let Some(b) = &mut state().borrow_mut().bench {
                    b.project = Some(project);
                }
                finish_render(app, video, temporary);
            }
            // La vidéo à voix provisoires n'a pas changé : on revient à la liste.
            Err(e) => {
                if app.get_page() == Page::Work {
                    go_back(app);
                }
                close_job(app);
                if !cancelled {
                    app.set_error(format!("{e:#}").into());
                }
            }
        },
    );
}

fn refresh_keys(app: &App) {
    let state = state();
    let config = &state.borrow().config;
    let rows: Vec<KeyRow> = config
        .keys
        .iter()
        .enumerate()
        .map(|(i, k)| KeyRow {
            name: k.name.as_str().into(),
            masked: match &k.model {
                Some(model) => format!("{} · {model}", k.masked()).into(),
                None => k.masked().into(),
            },
            provider: k.provider.label().into(),
            roles: k.provider.roles().into(),
            site: Kind::ALL.iter().position(|p| *p == k.provider).unwrap_or(0) as i32,
            first: i == 0,
            health: match quota::describe(&k.key).0 {
                quota::Health::Unknown => Health::Unknown,
                quota::Health::Good => Health::Good,
                quota::Health::Limited => Health::Limited,
                quota::Health::Bad => Health::Bad,
            },
            note: quota::describe(&k.key).1.into(),
        })
        .collect();
    app.set_keys(ModelRc::new(VecModel::from(rows)));
    app.set_wait_for_voice(config.wait_for_voice);
}

/// Enregistre un changement de clé. `edit` renvoie la place d'une nouvelle clé à vérifier.
fn edit_keys(app: &App, edit: impl FnOnce(&mut Config) -> Option<usize>) {
    let (config, added) = {
        let state = state();
        let mut s = state.borrow_mut();
        let added = edit(&mut s.config);
        (s.config.clone(), added)
    };
    refresh_keys(app);
    show_voices(app);
    app.set_key_status("".into());
    if let Err(e) = config.save() {
        app.set_key_ok(false);
        app.set_key_status(format!("{e:#}").into());
        return;
    }
    let Some(key) = added.and_then(|i| config.keys.get(i)).cloned() else { return };
    app.set_key_checking(true);
    app.set_key_status("Vérification de la clé…".into());
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let result = Ai::check_key(&config, &key);
        let _ = weak.upgrade_in_event_loop(move |app| {
            app.set_key_checking(false);
            if let Ok(Checked { voices: Some(voices), .. }) = &result {
                keep_voices(&app, &key.key, *voices);
            }
            app.set_key_ok(result.is_ok());
            app.set_key_status(match &result {
                Ok(Checked { note: Some(note), .. }) => {
                    format!("La clé {} fonctionne.\n{note}", key.provider.label()).into()
                }
                Ok(_) => format!("La clé {} fonctionne.", key.provider.label()).into(),
                Err(e) => format!("Clé enregistrée, mais : {e:#}").into(),
            });
            if let Ok(Checked { base: Some(base), .. }) = result {
                set_config(&app, |c| {
                    for k in c.keys.iter_mut().filter(|k| k.key == key.key) {
                        k.base = Some(base.clone());
                    }
                });
            }
        });
    });
}

/// Après une pause dans la frappe, cherche la cover du nom écrit.
fn name_typed(app: &App) {
    let turn = {
        let state = state();
        let mut s = state.borrow_mut();
        s.typed += 1;
        s.typed
    };
    let weak = app.as_weak();
    app.set_searching(false);
    slint::Timer::single_shot(Duration::from_millis(900), move || {
        let Some(app) = weak.upgrade() else { return };
        let name = app.get_dialog_name();
        if in_series_dialog(&app) && state().borrow().typed == turn && name.trim().chars().count() > 1 {
            search_covers(&app, &name, true);
        }
    });
}

fn in_series_dialog(app: &App) -> bool {
    matches!(app.get_dialog(), Dialog::Create | Dialog::Edit)
}

/// Cherche les covers du nom écrit dans la fiche. `quiet` : l'utilisateur est en train d'écrire.
fn search_covers(app: &App, name: &str, quiet: bool) {
    let name = name.trim().to_string();
    if name.is_empty() {
        return app.set_dialog_error("Donnez d'abord un nom à l'animé.".into());
    }
    app.set_dialog_error("".into());
    app.set_searching(true);
    let turn = state().borrow().typed;
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let result = covers::search(&name).map(|found| {
            let dir = speech::cache_dir().join("covers");
            let small = found.iter().enumerate().map(|(i, f)| {
                let path = dir.join(format!("{turn}-{i}.image"));
                let pixels = f.save_small(&path).and_then(|()| library::store_small(&path)).ok();
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::remove_file(path.with_extension("brut"));
                pixels
            });
            let small: Vec<_> = small.collect();
            (found, small)
        });
        let _ = weak.upgrade_in_event_loop(move |app| {
            if !in_series_dialog(&app) || state().borrow().typed != turn {
                return;
            }
            app.set_searching(false);
            match result {
                Ok((found, small)) => {
                    let rows = found.iter().zip(small).map(|(f, pixels)| CoverRow {
                        title: f.title.as_str().into(),
                        picture: pixels.map(Image::from_rgb8).unwrap_or_default(),
                    });
                    app.set_covers(ModelRc::new(VecModel::from_iter(rows)));
                    let best = covers::best(&found, &name);
                    let own = {
                        let state = state();
                        let mut s = state.borrow_mut();
                        s.covers = found;
                        s.own_cover
                    };
                    if let Some(i) = best.filter(|_| !own) {
                        pick_cover(&app, i, false);
                    }
                }
                Err(_) if quiet => app.set_covers(Default::default()),
                Err(e) => app.set_dialog_error(format!("{e:#}").into()),
            }
        });
    });
}

/// Pose une cover trouvée. `own` : l'utilisateur l'a choisie lui-même.
fn pick_cover(app: &App, index: usize, own: bool) {
    let (found, turn) = {
        let state = state();
        let mut s = state.borrow_mut();
        let Some(found) = s.covers.get(index).cloned() else { return };
        if own {
            s.own_cover = true;
            s.typed += 1;
        }
        (found, s.typed)
    };
    app.set_searching(true);
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let path = speech::cache_dir().join(format!("covers/choix-{turn}.image"));
        let result = found.save_large(&path);
        let _ = weak.upgrade_in_event_loop(move |app| {
            if in_series_dialog(&app) && state().borrow().typed == turn {
                app.set_searching(false);
                match result {
                    Ok(()) => {
                        open_cover(&app, &path);
                        state().borrow_mut().own_cover = own;
                    }
                    Err(e) => app.set_dialog_error(format!("{e:#}").into()),
                }
            }
            let _ = std::fs::remove_file(path);
        });
    });
}

/// Donne une cover à l'animé ouvert s'il n'en a pas. Un nom inconnu d'AniList n'en reçoit pas.
fn fetch_cover(app: &App, series: &str) {
    let Some((id, name)) = state().borrow().library.get(series).map(|s| (s.id.clone(), s.name.clone())) else { return };
    if library::cover_file(&id).exists() {
        return;
    }
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let Ok(found) = covers::search(&name) else { return };
        let Some(best) = covers::best(&found, &name) else { return };
        let path = speech::cache_dir().join(format!("covers/{id}.image"));
        let saved = found[best].save_large(&path);
        let _ = weak.upgrade_in_event_loop(move |app| {
            // L'animé peut être supprimé, ou avoir reçu une autre cover entre-temps.
            let wanted = state().borrow().library.get(&id).is_some() && !library::cover_file(&id).exists();
            if saved.is_ok() && wanted && library::set_cover(&id, &path).is_ok() {
                refresh_library(&app);
            }
            let _ = std::fs::remove_file(path);
        });
    });
}

fn system_open(target: impl AsRef<std::ffi::OsStr>) {
    platform::open(target);
}

fn pick(app: &App, title: &str, kind: &str, extensions: &[&str]) {
    let weak = app.as_weak();
    platform::pick(title, kind, extensions, move |result| {
        let _ = weak.upgrade_in_event_loop(move |app| match result {
            Ok(Some(path)) => open(&app, &path),
            Ok(None) => {} // Sélection annulée.
            Err(e) => app.set_error(format!("{e:#}").into()),
        });
    });
}

fn is_locked(episode: &str) -> bool {
    state().borrow().series().and_then(|s| s.episode(episode)).is_some_and(|e| e.locked)
}

fn connect(app: &App) {
    macro_rules! on {
        ($method:ident, |$app:ident $(, $arg:ident)*| $body:expr) => {{
            let weak = app.as_weak();
            app.$method(move |$($arg),*| {
                if let Some($app) = weak.upgrade() {
                    $body;
                }
            });
        }};
    }
    on!(on_open_file, |app| pick(
        &app,
        "Choisir une vidéo",
        "Vidéos",
        &["mkv", "mp4", "avi", "mov", "webm", "m4v", "ts"]
    ));
    on!(on_choose_subs, |app| pick(
        &app,
        "Choisir les sous-titres",
        "Sous-titres",
        &["srt", "ass", "ssa", "vtt"]
    ));
    on!(on_toggle_play, |_app| if let Some(p) = &mut state().borrow_mut().player {
        p.toggle();
    });
    on!(on_seek, |_app, position| if let Some(p) = &mut state().borrow_mut().player {
        p.seek(position as f64);
    });
    on!(on_analyse, |app| analyse(&app));
    on!(on_render, |app| render(&app, false));
    on!(on_render_local, |app| render(&app, true));
    on!(on_restore_voices, |app, id| {
        let locked = is_locked(&id);
        gate(&app, locked, move |app| restore_voices(app, &id));
    });
    on!(on_search_covers, |app, name| search_covers(&app, &name, false));
    on!(on_name_typed, |app| name_typed(&app));
    on!(on_pick_cover, |app, i| pick_cover(&app, i as usize, true));
    on!(on_cancel, |app| if let Some(task) = &state().borrow().task {
        task.cancel();
        app.set_work_text("Arrêt en cours".into());
    });
    on!(on_set_main, |app, i, main| edit_cast(&app, i, |c, _| {
        c.main = main;
        if !main {
            // Un second rôle laisse le quota aux personnages principaux.
            c.voice.clear();
        }
    }));
    on!(on_set_voice, |app, i, voice| edit_cast(&app, i, |c, mistral| {
        if let Some(v) = voice_at(c.main, voice, mistral) {
            c.voice = v;
        }
    }));
    on!(on_watch_result, |app| {
        let made = state().borrow().bench.as_ref().and_then(|b| b.series.clone().zip(b.episode.clone()));
        if let Some((series, id)) = made {
            watch(&app, &series, &id);
        }
    });

    on!(on_go_back, |app| go_back(&app));
    app.on_open_licences(platform::open_licences);
    app.on_open_privacy(|| platform::open(text::PRIVACY));
    on!(on_navigate, |app, page| go(&app, page));
    on!(on_filter_edited, |app| show_filtered(&app));
    on!(on_play_recent, |app, series, id| play_recent(&app, &series, &id));
    on!(on_open_job, |app| open_job(&app));
    on!(on_close_job, |app| close_job(&app));
    on!(on_shrink, |app| if !platform::shrink() {
        enter_mini(&app, false);
    });
    on!(on_install_update, |app| install_update(&app));
    on!(on_restart, |app| match update::restart() {
        Ok(()) => { let _ = slint::quit_event_loop(); }
        Err(e) => app.set_update_message(format!("{e:#}").into()),
    });
    on!(on_open_series, |app, id| {
        let locked = state().borrow().library.get(&id).is_some_and(|s| s.locked);
        gate(&app, locked, move |app| {
            {
                let state = state();
                let mut s = state.borrow_mut();
                s.series = Some(id.into());
                s.back.series = if app.get_page() == Page::Home { Page::Home } else { Page::Library };
            }
            show_series(app);
        });
    });
    on!(on_new_series, |app| show_series_dialog(&app, Dialog::Create));
    on!(on_edit_series, |app| show_series_dialog(&app, Dialog::Edit));
    on!(on_save_series, |app, name| save_series(&app, &name));
    on!(on_remove_series, |app| {
        {
            let state = state();
            let mut s = state.borrow_mut();
            if let Some(id) = s.series.take() {
                s.library.remove(&id);
            }
        }
        app.set_dialog(Dialog::None);
        save_library(&app);
        show_series(&app);
    });
    on!(on_toggle_series_lock, |app| {
        let locked = app.get_series().locked;
        change_lock(&app, locked, move |s| if let Some(x) = s.series_mut() {
            x.locked = !locked;
        });
    });
    on!(on_choose_cover, |app| pick(&app, "Choisir une cover", "Images", &IMAGES));
    on!(on_password_entered, |app, a, b| password_entered(&app, &a, &b));
    on!(on_change_password, |app| ask_password(&app, Dialog::Unlock, |app| {
        ask_password(app, Dialog::NewPassword, |_| {});
    }));
    on!(on_lock_now, |app| {
        {
            let state = state();
            let mut s = state.borrow_mut();
            s.unlocked = false;
            s.series = None;
        }
        // La petite fenêtre peut montrer un contenu verrouillé.
        if state().borrow().mini.is_some() {
            leave_mini(&app, false);
        }
        go(&app, if app.get_page() == Page::Series { Page::Library } else { app.get_page() });
    });
    on!(on_play_episode, |app, id| play_episode(&app, &id));
    on!(on_episode_folder, |app, id| {
        let found = state().borrow().series().and_then(|s| s.episode(&id)).cloned();
        if let Some(e) = found {
            gate(&app, e.locked, move |_| if let Some(dir) = e.video.parent() {
                system_open(dir);
            });
        }
    });
    on!(on_redo_episode, |app, id| {
        let locked = is_locked(&id);
        gate(&app, locked, move |app| redo_episode(app, &id));
    });
    on!(on_forget_episode, |app, id| {
        let locked = is_locked(&id);
        gate(&app, locked, move |app| {
            if let Some(s) = state().borrow_mut().series_mut() {
                s.forget(&id);
            }
            save_library(app);
            refresh_library(app);
        });
    });
    on!(on_lock_episode, |app, id| {
        let locked = is_locked(&id);
        change_lock(&app, locked, move |s| {
            if let Some(e) = s.series_mut().and_then(|x| x.episode_mut(&id)) {
                e.locked = !locked;
            }
        });
    });
    on!(on_set_known_voice, |app, i, voice| {
        {
            let state = state();
            let mut s = state.borrow_mut();
            let mistral = s.config.mistral_access();
            if let Some(c) = s.series_mut().and_then(|x| x.voices.get_mut(i as usize))
                && let Some(v) = voice_at(c.main, voice, mistral)
            {
                c.voice = v;
            }
        }
        save_library(&app);
    });
    on!(on_forget_known_voice, |app, i| {
        if let Some(s) = state().borrow_mut().series_mut()
            && (i as usize) < s.voices.len()
        {
            s.voices.remove(i as usize);
        }
        save_library(&app);
        refresh_library(&app);
    });

    on!(on_jump, |_app, seconds| if let Some(p) = &mut state().borrow_mut().player {
        p.seek(p.position() + seconds as f64);
    });
    on!(on_select_audio, |app, i| if let Some(p) = &mut state().borrow_mut().player {
        p.set_track(i as usize);
        app.set_audio_index(p.track() as i32);
    });
    on!(on_select_subtitles, |app, i| {
        load_subtitles(&app, i);
        set_config(&app, |c| c.subtitles = i > 0);
    });
    on!(on_skip, |app| skip_theme(&app));
    on!(on_next_episode, |app| next_episode(&app));
    on!(on_set_volume, |app, volume| {
        let volume = volume.clamp(0.0, 1.0);
        app.set_volume(volume);
        if let Some(p) = &state().borrow().player {
            p.set_volume(volume);
        }
        set_config(&app, |c| c.volume = volume);
    });
    on!(on_toggle_fullscreen, |app| set_fullscreen(&app, !app.get_is_fullscreen()));
    on!(on_toggle_ambience, |app| {
        app.set_ambience(!app.get_ambience());
        set_config(&app, |c| c.ambience = app.get_ambience());
    });

    on!(on_open_folder, |_app| {
        if let Some(dir) = state().borrow().bench.as_ref().and_then(|b| b.output.as_deref()).and_then(Path::parent) {
            system_open(dir);
        }
    });
    on!(on_send_report, |app, reason, message| {
        app.set_dialog_error("".into());
        app.set_reporting(true);
        let weak = app.as_weak();
        std::thread::spawn(move || {
            let result = report::send(&reason, &message);
            let _ = weak.upgrade_in_event_loop(move |app| {
                app.set_reporting(false);
                // L'utilisateur a pu fermer la fenêtre pendant l'envoi.
                let open = app.get_dialog() == Dialog::Report;
                match result {
                    Ok(()) => {
                        if open {
                            app.set_dialog(Dialog::None);
                        }
                        app.set_notice("Merci. L'auteur de Loba a reçu votre signalement.".into());
                    }
                    Err(e) if open => app.set_dialog_error(format!("{e}").into()),
                    Err(e) => app.set_error(format!("{e}").into()),
                }
            });
        });
    });
    on!(on_add_key, |app, provider, name, key, model| edit_keys(&app, |c| {
        let kind = Kind::ALL.get(provider as usize).copied().unwrap_or_default();
        Some(c.add_key(kind, &name, &key, &model))
    }));
    on!(on_raise_key, |app, i| edit_keys(&app, |c| {
        c.raise_key(i as usize);
        None
    }));
    on!(on_remove_key, |app, i| edit_keys(&app, |c| {
        c.remove_key(i as usize);
        None
    }));
    on!(on_set_wait_for_voice, |app, wait| {
        app.set_wait_for_voice(wait);
        set_config(&app, |c| c.wait_for_voice = wait);
    });
    on!(on_open_key_site, |_app, provider| {
        if let Some(kind) = Kind::ALL.get(provider as usize) {
            system_open(kind.site());
        }
    });
}
