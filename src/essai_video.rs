//! Vérifie toutes les commandes FFmpeg de Loba sur une vraie petite vidéo.
//!
//! `LOBA_BIN=android/build/ffmpeg/hote/bin cargo test essai_video` teste la version livrée sur Android.

use crate::{library, media::Media, mix, ocr, subs, task::Task, themes, wav::{Clip, RATE}};
use std::{path::{Path, PathBuf}, process::Command};

/// La vidéo est créée par le FFmpeg du PC : la version réduite ne sait pas écrire du H.264.
fn sample(dir: &Path, seconds: u32) -> PathBuf {
    let subs = dir.join("vf.ass");
    std::fs::write(&subs, "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
        Format: Name, Fontname, Fontsize\nStyle: Default,Arial,40\n\n[Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:01.00,0:00:02.50,Default,Aoi,0,0,0,,Bonjour, tu vas bien ?\n\
        Dialogue: 0,0:00:03.00,0:00:04.00,Default,Ren,0,0,0,,Oui, et toi ?\n").unwrap();
    let video = dir.join("Essai - 01.mkv");
    let done = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", &format!("testsrc2=s=1280x720:r=24:d={seconds}")])
        .args(["-f", "lavfi", "-i", &format!("aevalsrc='0.3*sin(2*PI*t*(300+40*t))':s=48000:d={seconds}"), "-i"])
        .arg(&subs)
        .args(["-map", "0", "-map", "1", "-map", "2", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p10le"])
        .args(["-c:a", "aac", "-metadata:s:a:0", "language=jpn", "-metadata:s:s:0", "language=fre", "-c:s", "ass"])
        .arg(&video)
        .status()
        .unwrap();
    assert!(done.success());
    video
}

#[test]
fn every_command_works() {
    let dir = std::env::temp_dir().join(format!("loba-video-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let task = Task::new(|_, _| {});
    let video = sample(&dir, 12);

    let media = Media::open(&video).unwrap();
    assert_eq!((media.width, media.height, media.audio.len(), media.subs.len()), (1280, 720, 1, 1));
    let cues = media.extract_subs(media.best_subs().unwrap()).unwrap();
    assert_eq!(cues[0].speaker.as_deref(), Some("Aoi"));
    let mp3 = media.sound(2.0, 4.0, "48k").unwrap();
    assert!(mp3.len() > 20_000, "{}", mp3.len());
    assert!(!themes::fingerprint(&media).unwrap().is_empty());
    ocr::spot(&media);
    let area = ocr::Area { x: 0.1, y: 0.7, w: 0.8, h: 0.25 };
    ocr::find_segments(&media, area, &task).unwrap();
    library::store(&video, Some(3.0), library::THUMB, &dir.join("vignette")).unwrap();

    // La deuxième voix est trop longue : elle doit être accélérée.
    let clips: Vec<PathBuf> = [1.2, 2.5]
        .iter()
        .enumerate()
        .map(|(i, seconds)| {
            let file = dir.join(format!("{i}.wav"));
            let n = (seconds * RATE as f64) as usize;
            let samples = (0..n).map(|i| (i as f32 * 0.05).sin() * 0.4).collect();
            Clip { rate: RATE, samples }.save(&file).unwrap();
            file
        })
        .collect();
    let old = dir.join("vieux.srt");
    std::fs::write(&old, b"1\n00:00:01,000 --> 00:00:02,000\n\xc9t\xe9\n").unwrap();
    assert_eq!(subs::load(&old).unwrap()[0].text, "Été");
    let output = mix::output_path(&video);
    mix::export(&media, &cues, &clips, Some(&old), 0.25, &output, &task).unwrap();
    let made = Media::open(&output).unwrap();
    assert_eq!(made.audio.len(), 3);
    assert_eq!(made.audio[0].title, mix::DUBBED);
    assert_eq!(made.subs.len(), 2);
    assert!((made.duration - media.duration).abs() < 0.2, "{} {}", made.duration, media.duration);

    // Une vidéo MP4 a des sous-titres « mov_text » qu'il faut convertir.
    let mp4 = dir.join("b.mp4");
    let done = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-i"])
        .arg(&video)
        .args(["-map", "0", "-c", "copy", "-c:s", "mov_text"])
        .arg(&mp4)
        .status()
        .unwrap();
    assert!(done.success());
    let media = Media::open(&mp4).unwrap();
    let output = mix::output_path(&mp4);
    mix::export(&media, &cues, &clips, None, 0.25, &output, &task).unwrap();
    assert_eq!(Media::open(&output).unwrap().subs[0].codec, "subrip");

    // Covers dans les formats courants.
    for format in ["png", "jpg", "webp"] {
        let image = dir.join(format!("cover.{format}"));
        let done = Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=400x600:d=1", "-frames:v", "1"])
            .arg(&image)
            .status()
            .unwrap();
        assert!(done.success(), "{format}");
        library::store(&image, None, library::COVER, &dir.join("cover")).unwrap_or_else(|e| panic!("{format} : {e:#}"));
    }

    // Le FFmpeg 4.4 de Linux Mint 21 ne lit pas l'AVIF : Loba doit alors le dire.
    let avif = dir.join("cover.avif");
    std::fs::write(&avif, include_bytes!("../tests/images/cover.avif")).unwrap();
    let list = Command::new("ffmpeg").args(["-v", "error", "-muxers"]).output().unwrap();
    let recent = String::from_utf8_lossy(&list.stdout).contains(" avif ");
    match library::store(&avif, None, library::COVER, &dir.join("cover")) {
        Ok(()) => {}
        Err(e) => {
            assert!(!recent && std::env::var_os("LOBA_BIN").is_none(), "avif : {e:#}");
            assert!(e.to_string().contains("n'est pas lisible"), "{e:#}");
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}
