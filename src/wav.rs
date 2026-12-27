//! Petits outils audio : WAV mono 16 bits, silences et découpe.

use anyhow::{Context, Result, bail};
use std::{io::Write, path::Path};

/// Fréquence de travail de toutes les voix.
pub const RATE: u32 = 24_000;

#[derive(Clone, Debug)]
pub struct Clip {
    pub rate: u32,
    pub samples: Vec<f32>,
}

impl Clip {
    pub fn seconds(&self) -> f64 {
        self.samples.len() as f64 / self.rate as f64
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
            bail!("Le son reçu n'est pas un fichier WAV.");
        }
        let (mut at, mut format) = (12, None);
        while at + 8 <= bytes.len() {
            let id = &bytes[at..at + 4];
            let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into()?) as usize;
            // Un WAV diffusé en continu annonce parfois une taille fausse.
            let body = &bytes[at + 8..(at + 8).saturating_add(size).min(bytes.len())];
            if id == b"fmt " && body.len() >= 16 {
                let u16_at = |i: usize| u16::from_le_bytes([body[i], body[i + 1]]);
                if u16_at(14) != 16 {
                    bail!("Format WAV non pris en charge.");
                }
                format = Some((u16_at(2).max(1) as usize, u32::from_le_bytes(body[4..8].try_into()?)));
            } else if id == b"data" {
                let (channels, rate) = format.context("WAV sans format")?;
                return Ok(Self { rate, samples: pcm(body, channels) });
            }
            at = (at + 8).saturating_add(size).saturating_add(size & 1);
        }
        bail!("WAV sans données.")
    }

    pub fn load(path: &Path) -> Result<Self> {
        Self::parse(&std::fs::read(path)?)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let tmp = path.with_extension("part");
        let mut f = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
        let size = self.samples.len() as u32 * 2;
        f.write_all(b"RIFF")?;
        f.write_all(&(36 + size).to_le_bytes())?;
        f.write_all(b"WAVEfmt ")?;
        f.write_all(&16u32.to_le_bytes())?;
        f.write_all(&[1, 0, 1, 0])?;
        f.write_all(&self.rate.to_le_bytes())?;
        f.write_all(&(self.rate * 2).to_le_bytes())?;
        f.write_all(&[2, 0, 16, 0])?;
        f.write_all(b"data")?;
        f.write_all(&size.to_le_bytes())?;
        for s in &self.samples {
            f.write_all(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())?;
        }
        f.into_inner()?.sync_all()?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    /// Rééchantillonne à `RATE`. `pitch` > 1 rend la voix plus aiguë et plus courte.
    pub fn to_working_rate(&self, pitch: f64) -> Self {
        let step = self.rate as f64 * pitch / RATE as f64;
        if (step - 1.0).abs() < 1e-9 || self.samples.is_empty() {
            return Self { rate: RATE, samples: self.samples.clone() };
        }
        let len = (self.samples.len() as f64 / step) as usize;
        let last = self.samples.len() - 1;
        let samples = (0..len)
            .map(|i| {
                let x = i as f64 * step;
                let a = (x as usize).min(last);
                let t = (x - a as f64) as f32;
                self.samples[a] * (1.0 - t) + self.samples[(a + 1).min(last)] * t
            })
            .collect();
        Self { rate: RATE, samples }
    }

    /// Énergie par tranche de 10 ms.
    fn energy(&self) -> Vec<f32> {
        self.samples
            .chunks((self.rate / 100) as usize)
            .map(|c| (c.iter().map(|s| s * s).sum::<f32>() / c.len() as f32).sqrt())
            .collect()
    }

    fn voiced(&self) -> Vec<bool> {
        let energy = self.energy();
        let peak = energy.iter().copied().fold(0.0, f32::max);
        let threshold = (peak * 0.03).max(0.002);
        energy.iter().map(|e| *e > threshold).collect()
    }

    fn slice(&self, from: usize, to: usize) -> Self {
        let frame = (self.rate / 100) as usize;
        let margin = 3;
        let a = (from.saturating_sub(margin) * frame).min(self.samples.len());
        let b = ((to + margin) * frame).min(self.samples.len());
        Self { rate: self.rate, samples: self.samples[a..b].to_vec() }
    }

    /// Retire le silence au début et à la fin.
    pub fn trimmed(&self) -> Self {
        let voiced = self.voiced();
        match (voiced.iter().position(|v| *v), voiced.iter().rposition(|v| *v)) {
            (Some(a), Some(b)) => self.slice(a, b + 1),
            _ => Self { rate: self.rate, samples: Vec::new() },
        }
    }

    /// Coupe un enregistrement en `weights.len()` répliques séparées par des pauses.
    ///
    /// `weights` donne la longueur du texte de chaque réplique. On choisit les pauses qui
    /// donnent des durées proportionnelles aux textes, en préférant les pauses longues.
    /// Renvoie `None` si le découpage n'est pas crédible.
    pub fn split(&self, weights: &[f64]) -> Option<Vec<Self>> {
        let n = weights.len();
        let voiced = self.voiced();
        let first = voiced.iter().position(|v| *v)?;
        let last = voiced.iter().rposition(|v| *v)? + 1;
        if n <= 1 {
            return Some(vec![self.slice(first, last)]);
        }
        // Pauses internes d'au moins 200 ms : (début, fin), en tranches de 10 ms.
        let mut gaps = Vec::new();
        let mut i = first;
        while i < last {
            if voiced[i] {
                i += 1;
                continue;
            }
            let from = i;
            while i < last && !voiced[i] {
                i += 1;
            }
            if i - from >= 20 {
                gaps.push((from, i));
            }
        }
        if gaps.len() < n - 1 {
            return None;
        }
        let pauses: usize = {
            let mut lengths: Vec<usize> = gaps.iter().map(|(a, b)| b - a).collect();
            lengths.sort_unstable_by(|a, b| b.cmp(a));
            lengths[..n - 1].iter().sum()
        };
        let speech = (last - first).saturating_sub(pauses).max(n) as f64;
        let total: f64 = weights.iter().map(|w| w + 3.0).sum();
        let expected: Vec<f64> = weights.iter().map(|w| (w + 3.0) / total * speech).collect();
        let segment_cost = |k: usize, from: usize, to: usize| {
            let real = (to.saturating_sub(from) as f64).max(1.0);
            // 20 tranches de marge : les répliques très courtes varient beaucoup.
            ((real + 20.0) / (expected[k] + 20.0)).ln().powi(2) * 4.0
        };
        let gap_cost = |g: usize| -((gaps[g].1 - gaps[g].0) as f64 / 40.0).ln();

        // cost[g] : meilleur coût quand la réplique k se termine à la pause g.
        let m = gaps.len();
        let mut cost: Vec<f64> =
            (0..m).map(|g| segment_cost(0, first, gaps[g].0) + gap_cost(g)).collect();
        let mut back = vec![vec![0usize; m]; n];
        for k in 1..n - 1 {
            let mut next = vec![f64::INFINITY; m];
            for g in k..m {
                for p in k - 1..g {
                    let c = cost[p] + segment_cost(k, gaps[p].1, gaps[g].0) + gap_cost(g);
                    if c < next[g] {
                        next[g] = c;
                        back[k][g] = p;
                    }
                }
            }
            cost = next;
        }
        let mut g = (n - 2..m).min_by(|&a, &b| {
            let end = |g: usize| cost[g] + segment_cost(n - 1, gaps[g].1, last);
            end(a).total_cmp(&end(b))
        })?;
        let mut cuts = vec![g];
        for k in (1..n - 1).rev() {
            g = back[k][g];
            cuts.push(g);
        }
        cuts.reverse();

        let mut parts = Vec::with_capacity(n);
        let mut from = first;
        for k in 0..n {
            let to = if k < n - 1 { gaps[cuts[k]].0 } else { last };
            let real = to.saturating_sub(from) as f64;
            let ratio = (real + 20.0) / (expected[k] + 20.0);
            if !(0.4..=2.5).contains(&ratio) {
                return None;
            }
            parts.push(self.slice(from, to));
            if k < n - 1 {
                from = gaps[cuts[k]].1;
            }
        }
        Some(parts)
    }
}

pub fn pcm(bytes: &[u8], channels: usize) -> Vec<f32> {
    bytes
        .chunks_exact(2 * channels)
        .map(|frame| {
            let sum: f32 = frame
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
                .sum();
            sum / channels as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(parts: &[(f64, bool)]) -> Clip {
        let mut samples = Vec::new();
        for &(seconds, voice) in parts {
            for i in 0..(seconds * RATE as f64) as usize {
                samples.push(if voice { (i as f32 * 0.1).sin() * 0.5 } else { 0.0 });
            }
        }
        Clip { rate: RATE, samples }
    }

    #[test]
    fn wav_round_trip() {
        let path = std::env::temp_dir().join(format!("loba-test-{}.wav", std::process::id()));
        let clip = build(&[(0.1, true)]);
        clip.save(&path).unwrap();
        let back = Clip::load(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!((back.rate, back.samples.len()), (RATE, clip.samples.len()));
    }

    #[test]
    fn split_ignores_pauses_inside_a_line() {
        // La réplique 2 contient une pause de 0,3 s ; les vraies coupures durent 0,8 s.
        let clip = build(&[
            (0.2, false), (1.0, true), (0.8, false), (1.0, true), (0.3, false), (1.0, true),
            (0.8, false), (0.5, true), (0.2, false),
        ]);
        let parts = clip.split(&[15.0, 32.0, 6.0]).unwrap();
        let d: Vec<f64> = parts.iter().map(Clip::seconds).collect();
        assert!((d[0] - 1.06).abs() < 0.05 && (d[1] - 2.36).abs() < 0.05 && (d[2] - 0.56).abs() < 0.05, "{d:?}");
    }

    #[test]
    fn split_refuses_missing_lines() {
        assert!(build(&[(1.0, true)]).split(&[5.0, 5.0]).is_none());
        // Une phrase manque : les durées ne correspondent plus.
        assert!(build(&[(0.3, true), (0.8, false), (6.0, true)]).split(&[80.0, 10.0]).is_none());
    }

    #[test]
    fn trim_removes_edges() {
        let t = build(&[(1.0, false), (0.5, true), (1.0, false)]).trimmed();
        assert!((t.seconds() - 0.56).abs() < 0.03);
    }
}
