//! Lecteur : FFmpeg décode, cpal joue le son, l'horloge du son règle les images.

use crate::media::{Killed, Media, ffmpeg, input};
use cpal::{
    FromSample, SampleFormat, SizedSample, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use slint::{Rgb8Pixel, SharedPixelBuffer};
use std::{
    collections::VecDeque,
    io::Read,
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const RATE: u32 = 48_000;

pub type Frame = SharedPixelBuffer<Rgb8Pixel>;

/// Reçoit l'image, et parfois la lumière d'ambiance calculée avec elle.
pub type OnFrame = dyn Fn(Frame, Option<Frame>) + Send + Sync;

struct Shared {
    stop: AtomicBool,
    /// Images de son déjà envoyées à la carte son.
    played: AtomicU64,
    /// Vrai quand il n'y a pas de son : l'horloge murale remplace la carte son.
    silent: AtomicBool,
    /// Toutes les images ont été montrées.
    ended: AtomicBool,
    began: Mutex<Option<Instant>>,
}

struct Session {
    from: f64,
    shared: Arc<Shared>,
}

impl Session {
    fn clock(&self) -> f64 {
        self.from + elapsed(&self.shared)
    }
}

fn elapsed(shared: &Shared) -> f64 {
    if shared.silent.load(Ordering::Relaxed) {
        shared.began.lock().unwrap().map_or(0.0, |t| t.elapsed().as_secs_f64())
    } else {
        shared.played.load(Ordering::Relaxed) as f64 / RATE as f64
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

pub struct Player {
    media: Arc<Media>,
    /// Position de la piste audio dans `media.audio`.
    track: usize,
    /// Volume de 0 à 1, en bits de f32 : le fil audio le lit sans attendre.
    volume: Arc<AtomicU32>,
    size: (u32, u32),
    position: f64,
    session: Option<Session>,
    on_frame: Arc<OnFrame>,
    /// Dernière position demandée à l'arrêt, traitée par un seul fil.
    still: Arc<Mutex<Option<f64>>>,
    still_busy: Arc<AtomicBool>,
}

impl Player {
    pub fn new(media: Media, volume: f32, on_frame: impl Fn(Frame, Option<Frame>) + Send + Sync + 'static) -> Self {
        let width = media.width.clamp(2, 854) / 2 * 2;
        let height =
            (width as f64 * media.height as f64 / media.width.max(1) as f64 / 2.0).round() as u32 * 2;
        let track = media
            .audio
            .iter()
            .position(|t| t.title == crate::mix::DUBBED)
            .or_else(|| {
                let best = media.original_audio()?.index;
                media.audio.iter().position(|t| t.index == best)
            })
            .unwrap_or(0);
        let player = Self {
            media: Arc::new(media),
            track,
            volume: Arc::new(AtomicU32::new(volume.to_bits())),
            size: (width, height.max(2)),
            position: 0.0,
            session: None,
            on_frame: Arc::new(on_frame),
            still: Arc::default(),
            still_busy: Arc::default(),
        };
        player.show_still();
        player
    }

    /// Taille d'origine de l'image.
    pub fn shape(&self) -> (u32, u32) {
        (self.media.width, self.media.height)
    }

    pub fn track(&self) -> usize {
        self.track
    }

    pub fn set_track(&mut self, track: usize) {
        if track != self.track && track < self.media.audio.len() {
            let position = self.position();
            self.track = track;
            self.seek(position);
        }
    }

    pub fn set_volume(&self, volume: f32) {
        self.volume.store(volume.to_bits(), Ordering::Relaxed);
    }

    /// Décode directement à la taille affichée : l'interface n'a plus rien à redimensionner.
    pub fn fit(&mut self, (w, h): (u32, u32)) {
        let ratio = self.media.width.max(1) as f64 / self.media.height.max(1) as f64;
        let width = (w as f64).min(h as f64 * ratio).clamp(64.0, 1920.0);
        let size = ((width / 2.0) as u32 * 2, (width / ratio / 2.0).round().max(1.0) as u32 * 2);
        if size != self.size {
            self.size = size;
            let position = self.position();
            self.seek(position);
        }
    }

    pub fn position(&self) -> f64 {
        self.session.as_ref().map_or(self.position, Session::clock).min(self.media.duration)
    }

    pub fn is_playing(&self) -> bool {
        self.session.as_ref().is_some_and(|s| !s.shared.ended.load(Ordering::Relaxed))
    }

    /// La vidéo est allée jusqu'au bout sans pause.
    pub fn is_ended(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.shared.ended.load(Ordering::Relaxed))
    }

    pub fn toggle(&mut self) {
        if self.is_playing() {
            self.pause();
        } else {
            self.pause();
            if self.position > self.media.duration - 0.5 {
                self.position = 0.0;
            }
            self.play();
        }
    }

    pub fn pause(&mut self) {
        self.position = self.position();
        self.session = None;
    }

    pub fn seek(&mut self, position: f64) {
        let playing = self.is_playing();
        self.session = None;
        self.position = position.clamp(0.0, self.media.duration);
        if playing {
            self.play();
        } else {
            self.show_still();
        }
    }

    fn play(&mut self) {
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            played: AtomicU64::new(0),
            silent: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            began: Mutex::new(None),
        });
        let from = self.position;
        let (media, sound, track, volume) =
            (self.media.clone(), shared.clone(), self.track, self.volume.clone());
        std::thread::spawn(move || {
            if let Err(e) = play_sound(&media, track, from, &sound, &volume) {
                eprintln!("Son indisponible : {e:#}");
                *sound.began.lock().unwrap() = Some(Instant::now());
                sound.silent.store(true, Ordering::Relaxed);
            }
        });
        let (media, images, on_frame, size) =
            (self.media.clone(), shared.clone(), self.on_frame.clone(), self.size);
        std::thread::spawn(move || {
            if let Err(e) = play_images(&media, from, size, &images, &*on_frame) {
                eprintln!("Image indisponible : {e:#}");
            }
            images.ended.store(true, Ordering::Relaxed);
        });
        self.session = Some(Session { from, shared });
    }

    /// Affiche une seule image. Pendant un glissement, seules les dernières positions comptent.
    fn show_still(&self) {
        *self.still.lock().unwrap() = Some(self.position);
        if self.still_busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let (media, size, on_frame) = (self.media.clone(), self.size, self.on_frame.clone());
        let (still, busy) = (self.still.clone(), self.still_busy.clone());
        std::thread::spawn(move || {
            loop {
                let mut slot = still.lock().unwrap();
                let Some(at) = slot.take() else {
                    busy.store(false, Ordering::Release);
                    return;
                };
                drop(slot);
                // Tout à la fin, il n'y a plus d'image à décoder.
                let at = at.min((media.duration - 0.2).max(0.0));
                if let Ok(mut child) = decode(&media, at, size, None, true)
                    && let Some(mut out) = child.0.stdout.take()
                    && let Some(frame) = read_image(&mut out, size)
                {
                    let light = glow(&frame, None);
                    on_frame(frame, Some(light_image(&light)));
                }
            }
        });
    }
}

fn decode(media: &Media, from: f64, (w, h): (u32, u32), fps: Option<f64>, one: bool) -> anyhow::Result<Killed> {
    let mut cmd = ffmpeg();
    cmd.args(["-ss", &format!("{from:.3}"), "-i"]).arg(input(&media.path));
    let mut filter = format!("scale={w}:{h}:flags=fast_bilinear");
    if let Some(fps) = fps {
        filter = format!("fps={fps},{filter}");
    }
    cmd.args(["-map", "0:V:0", "-an", "-sn", "-vf", &filter]);
    if one {
        cmd.args(["-frames:v", "1"]);
    }
    cmd.args(["-pix_fmt", "rgb24", "-f", "rawvideo", "-"]);
    let child = Killed(cmd.stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?);
    #[cfg(unix)]
    if let Some(out) = &child.0.stdout {
        use std::os::fd::AsRawFd;
        // Un tuyau plus large évite des milliers de petites lectures par image.
        // En cas de refus, la taille par défaut convient.
        unsafe { libc::fcntl(out.as_raw_fd(), libc::F_SETPIPE_SZ, 1 << 20) };
    }
    Ok(child)
}

const LIGHT_W: usize = 32;
const LIGHT_H: usize = 18;
type Light = Vec<[f32; 3]>;

/// Couleurs moyennes de l'image, très floues et sombres, mêlées aux précédentes.
fn glow(frame: &Frame, before: Option<&[[f32; 3]]>) -> Light {
    let (w, h) = (frame.width() as usize, frame.height() as usize);
    let pixels = frame.as_slice();
    let mut light: Light = (0..LIGHT_W * LIGHT_H)
        .map(|i| {
            let (cx, cy) = (i % LIGHT_W, i / LIGHT_W);
            let mut sum = [0f32; 3];
            for sy in 0..4 {
                for sx in 0..4 {
                    let x = (cx * 4 + sx) * w / (LIGHT_W * 4);
                    let y = (cy * 4 + sy) * h / (LIGHT_H * 4);
                    let p = pixels[y * w + x];
                    sum[0] += p.r as f32;
                    sum[1] += p.g as f32;
                    sum[2] += p.b as f32;
                }
            }
            sum.map(|v| v / 16.0 * 0.5)
        })
        .collect();
    for _ in 0..3 {
        light = (0..light.len())
            .map(|i| {
                let (x, y) = ((i % LIGHT_W) as isize, (i / LIGHT_W) as isize);
                let mut sum = [0f32; 3];
                for dy in -2..=2 {
                    for dx in -2..=2 {
                        let px = (x + dx).clamp(0, LIGHT_W as isize - 1) as usize;
                        let py = (y + dy).clamp(0, LIGHT_H as isize - 1) as usize;
                        (0..3).for_each(|c| sum[c] += light[py * LIGHT_W + px][c]);
                    }
                }
                sum.map(|v| v / 25.0)
            })
            .collect();
    }
    if let Some(before) = before {
        for (new, old) in light.iter_mut().zip(before) {
            (0..3).for_each(|c| new[c] = old[c] * 0.65 + new[c] * 0.35);
        }
    }
    light
}

/// Fond coloré tiré d'une image fixe.
pub fn ambient(frame: &Frame) -> Frame {
    light_image(&glow(frame, None))
}

/// Agrandit la lumière sans créer de blocs visibles.
fn light_image(light: &[[f32; 3]]) -> Frame {
    const W: usize = 320;
    const H: usize = 180;
    let mut image = Frame::new(W as u32, H as u32);
    for (i, p) in image.make_mut_slice().iter_mut().enumerate() {
        let fx = (i % W) as f32 / (W - 1) as f32 * (LIGHT_W - 1) as f32;
        let fy = (i / W) as f32 / (H - 1) as f32 * (LIGHT_H - 1) as f32;
        let (x, y) = (fx as usize, fy as usize);
        let (tx, ty) = (fx - x as f32, fy - y as f32);
        let (x1, y1) = ((x + 1).min(LIGHT_W - 1), (y + 1).min(LIGHT_H - 1));
        let mix = |c: usize| {
            let top = light[y * LIGHT_W + x][c] * (1.0 - tx) + light[y * LIGHT_W + x1][c] * tx;
            let low = light[y1 * LIGHT_W + x][c] * (1.0 - tx) + light[y1 * LIGHT_W + x1][c] * tx;
            (top * (1.0 - ty) + low * ty) as u8
        };
        *p = Rgb8Pixel { r: mix(0), g: mix(1), b: mix(2) };
    }
    image
}

fn read_image(out: &mut impl Read, (w, h): (u32, u32)) -> Option<Frame> {
    let mut frame = Frame::new(w, h);
    out.read_exact(frame.make_mut_bytes()).ok()?;
    Some(frame)
}

fn play_images(
    media: &Media,
    from: f64,
    size: (u32, u32),
    shared: &Shared,
    on_frame: &OnFrame,
) -> anyhow::Result<()> {
    let fps = media.fps.min(30.0);
    let mut child = decode(media, from, size, Some(fps), false)?;
    let mut out = child.0.stdout.take().expect("sortie demandée");
    let mut n = 0u64;
    let mut light: Option<Light> = None;
    let every = (fps / 3.0).round().max(1.0) as u64;
    while let Some(frame) = read_image(&mut out, size) {
        let due = n as f64 / fps;
        n += 1;
        loop {
            if shared.stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            let wait = due - elapsed(shared);
            if wait <= 0.0 {
                break;
            }
            std::thread::sleep(Duration::from_secs_f64(wait.min(0.02)));
        }
        // En retard : on saute l'image pour rattraper le son.
        if elapsed(shared) - due < 0.15 || n % 8 == 0 {
            // Trois fois par seconde suffisent : la lumière change lentement.
            let image = (n % every == 1).then(|| {
                let next = glow(&frame, light.as_deref());
                let image = light_image(&next);
                light = Some(next);
                image
            });
            on_frame(frame, image);
        }
    }
    Ok(())
}

struct Buffer {
    samples: VecDeque<f32>,
    finished: bool,
}

fn play_sound(
    media: &Media,
    track: usize,
    from: f64,
    shared: &Arc<Shared>,
    volume: &Arc<AtomicU32>,
) -> anyhow::Result<()> {
    let track = media
        .audio
        .get(track)
        .ok_or_else(|| anyhow::anyhow!("cette vidéo n'a pas de son"))?;
    let device = cpal::default_host()
        .default_output_device()
        .ok_or_else(|| anyhow::anyhow!("aucune sortie audio"))?;
    let format = device.default_output_config()?.sample_format();
    let config =
        StreamConfig { channels: 2, sample_rate: RATE, buffer_size: cpal::BufferSize::Default };
    let buffer = Arc::new(Mutex::new(Buffer { samples: VecDeque::new(), finished: false }));
    let stream = match format {
        SampleFormat::I16 => open::<i16>(&device, config, &buffer, shared, volume)?,
        SampleFormat::I32 => open::<i32>(&device, config, &buffer, shared, volume)?,
        _ => open::<f32>(&device, config, &buffer, shared, volume)?,
    };

    let mut child = Killed(
        ffmpeg()
            .args(["-ss", &format!("{from:.3}"), "-i"])
            .arg(input(&media.path))
            .args(["-map", &format!("0:{}", track.index), "-vn", "-sn"])
            .args(["-af", "aresample=async=1:first_pts=0"])
            .args(["-ac", "2", "-ar", &RATE.to_string(), "-f", "s16le", "-"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let mut out = child.0.stdout.take().expect("sortie demandée");
    let mut chunk = [0u8; 9600];
    let mut started = false;
    while !shared.stop.load(Ordering::Relaxed) {
        let queued = {
            let b = buffer.lock().unwrap();
            if b.finished && b.samples.is_empty() && shared.ended.load(Ordering::Relaxed) {
                return Ok(());
            }
            if b.finished { usize::MAX } else { b.samples.len() }
        };
        // 0,2 s d'avance avant de démarrer, puis une demi-seconde de réserve.
        if !started && queued > RATE as usize / 5 * 2 {
            stream.play()?;
            started = true;
        }
        if queued > RATE as usize {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        let done = out.read_exact(&mut chunk).is_err();
        let mut b = buffer.lock().unwrap();
        b.finished = done;
        if !done {
            b.samples.extend(
                chunk.chunks_exact(2).map(|s| i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0),
            );
        }
    }
    Ok(())
}

fn open<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: StreamConfig,
    buffer: &Arc<Mutex<Buffer>>,
    shared: &Arc<Shared>,
    volume: &Arc<AtomicU32>,
) -> anyhow::Result<cpal::Stream> {
    let (buffer, shared, volume) = (buffer.clone(), shared.clone(), volume.clone());
    Ok(device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            let mut b = buffer.lock().unwrap();
            let mut count = 0u64;
            // L'oreille entend le volume de façon non linéaire.
            let gain = f32::from_bits(volume.load(Ordering::Relaxed)).powi(2);
            for frame in data.chunks_mut(2) {
                // Un manque de données arrête l'horloge ; la fin du son ne l'arrête pas.
                if b.samples.len() >= 2 || b.finished {
                    count += 1;
                }
                for out in frame {
                    *out = T::from_sample(b.samples.pop_front().unwrap_or(0.0) * gain);
                }
            }
            shared.played.fetch_add(count, Ordering::Relaxed);
        },
        |e| eprintln!("Erreur audio : {e}"),
        None,
    )?)
}
