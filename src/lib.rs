mod ai;
mod app;
mod cast;
mod config;
mod covers;
#[cfg(test)]
mod essai_video;
mod gemini;
mod library;
mod listen;
mod media;
#[cfg_attr(target_os = "android", path = "mini_android.rs")]
mod mini;
mod mix;
mod ocr;
mod platform;
mod player;
mod project;
mod providers;
mod quota;
mod report;
mod speech;
mod subs;
mod task;
mod text;
mod themes;
mod update;
mod voices;
mod wav;

use anyhow::{Context, Result, bail};
use std::path::PathBuf;

const HELP: &str = "Loba : voix française pour les vidéos sous-titrées

  loba                      ouvre l'application
  loba VIDEO                ouvre l'application avec cette vidéo
  loba --creer VIDEO        crée la version française sans fenêtre
       --subs FICHIER       sous-titres dans un fichier séparé
       --zone X,Y,L,H       sous-titres incrustés, zone en fractions de l'image
       --ecouter            sans sous-titres : l'IA écoute et crée le fichier
       --sortie FICHIER     nom de la vidéo créée";

/// Point d'entrée sur un ordinateur.
pub fn main() -> Result<()> {
    #[cfg(windows)]
    platform::join_console();
    let result = start();
    #[cfg(windows)]
    if let Err(e) = &result
        && !std::env::args().any(|a| a == "--creer")
    {
        platform::show_error(&format!("Loba s'arrête : {e:#}"));
    }
    result
}

fn start() -> Result<()> {
    use_ring();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--help" | "-h" | "--aide") => println!("{HELP}"),
        Some("--creer") => create(&args[1..])?,
        first => app::run(first.map(PathBuf::from))?,
    }
    Ok(())
}

/// Point d'entrée sur Android.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(android: slint::android::AndroidApp) {
    use_ring();
    platform::start(android.clone());
    if let Err(e) = slint::android::init(android).map_err(Into::into).and_then(|()| app::run(None)) {
        eprintln!("Loba s'arrête : {e:#}");
    }
}

fn use_ring() {
    // « ring » est signalé comme ancien, mais « aws-lc » demande une glibc absente de Linux Mint 21.
    #[allow(deprecated)]
    rustls::crypto::ring::default_provider().install_default().ok();
}

fn create(args: &[String]) -> Result<()> {
    let video = args.first().context(HELP)?;
    let mut source = project::Source::Embedded;
    let mut output = None;
    let mut rest = args[1..].iter();
    while let Some(option) = rest.next() {
        if option == "--ecouter" {
            source = project::Source::Listen;
            continue;
        }
        let value = rest.next().context(HELP)?;
        match option.as_str() {
            "--subs" => source = project::Source::File(value.into()),
            "--sortie" => output = Some(PathBuf::from(value)),
            "--zone" => {
                let v: Vec<f64> = value.split(',').filter_map(|v| v.parse().ok()).collect();
                let [x, y, w, h] = v[..] else { bail!("--zone attend quatre nombres : X,Y,L,H") };
                source = project::Source::Burned(ocr::Area { x, y, w, h });
            }
            _ => bail!("{HELP}"),
        }
    }
    let config = config::Config::load()?;
    let task = task::Task::new(|text, p| eprintln!("{:3.0} % {text}", p * 100.0));
    let media = media::Media::open(video.as_ref())?;
    let project = project::analyse(media, source, &[], &config, &task)?;
    for (i, c) in project.cast.characters.iter().enumerate() {
        let role = if c.main { "principal" } else { "secondaire" };
        println!("{} : {} répliques, {role}, {}", c.name, project.cast.count(i), c.voice);
    }
    let backup = if config.wait_for_voice { speech::Backup::None } else { speech::Backup::Online };
    let (video, temporary) = project.render(&config, output, backup, &task)?;
    if !temporary.is_empty() {
        println!("Voix provisoires : {}", temporary.join(", "));
    }
    println!("{}", video.display());
    Ok(())
}
