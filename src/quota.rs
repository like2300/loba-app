//! Ce que Loba observe de chaque clé : demandes du jour, quota fini, clé refusée.
//!
//! Les fournisseurs ne disent pas ce qui reste. Le fichier garde une empreinte, jamais la clé.

use crate::{providers::Job, speech::hash};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

/// Après ce délai, un quota fini est peut-être revenu : on ne l'affiche plus.
const FORGET: i64 = 24 * 3600;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    /// Jour local du compteur, au format AAAAMMJJ.
    day: i32,
    count: u32,
    /// Heure de fin du quota, pour chaque travail.
    ended: BTreeMap<String, i64>,
    refused: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Health {
    Unknown,
    Good,
    Limited,
    Bad,
}

pub enum Event {
    Success,
    Ended,
    Refused,
}

static LOG: LazyLock<Mutex<BTreeMap<String, Usage>>> = LazyLock::new(|| {
    let saved = fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok());
    Mutex::new(saved.unwrap_or_default())
});
static VERSION: AtomicU32 = AtomicU32::new(0);

fn file() -> PathBuf {
    crate::platform::data_dir().join("quotas.json")
}

/// Change à chaque nouvelle observation.
pub fn version() -> u32 {
    VERSION.load(Ordering::Relaxed)
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64
}

/// Jour (AAAAMMJJ), heure et minute sur l'horloge de l'utilisateur.
fn local(time: i64) -> (i32, i32, i32) {
    let time = time as libc::time_t;
    // SAFETY: les deux pointeurs sont valides, et `tm` accepte une valeur nulle.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        #[cfg(windows)]
        libc::localtime_s(&mut tm, &time);
        #[cfg(not(windows))]
        libc::localtime_r(&time, &mut tm);
        tm
    };
    ((tm.tm_year + 1900) * 10000 + (tm.tm_mon + 1) * 100 + tm.tm_mday, tm.tm_hour, tm.tm_min)
}

fn name(job: Job) -> &'static str {
    match job {
        Job::Text => "texte",
        Job::Images => "images",
        Job::Listen => "écoute",
        Job::Voice => "voix",
    }
}

pub fn record(key: &str, job: Job, event: Event) {
    let mut log = LOG.lock().unwrap();
    log.entry(hash(&[key])).or_default().note(job, event, now());
    if let Ok(bytes) = serde_json::to_vec(&*log) {
        let path = file();
        let _ = path.parent().map(fs::create_dir_all);
        let tmp = path.with_extension("tmp");
        if fs::write(&tmp, bytes).is_ok() {
            let _ = fs::rename(tmp, path);
        }
    }
    VERSION.fetch_add(1, Ordering::Relaxed);
}

/// État d'une clé, et la phrase qui l'explique.
pub fn describe(key: &str) -> (Health, String) {
    LOG.lock().unwrap().get(&hash(&[key])).map_or((Health::Unknown, "Pas encore utilisée".into()), |u| u.describe(now()))
}

impl Usage {
    fn note(&mut self, job: Job, event: Event, now: i64) {
        let day = local(now).0;
        if self.day != day {
            self.day = day;
            self.count = 0;
        }
        match event {
            Event::Success => {
                self.count += 1;
                self.refused = false;
                self.ended.remove(name(job));
            }
            Event::Ended => {
                self.ended.insert(name(job).into(), now);
            }
            Event::Refused => self.refused = true,
        }
    }

    fn describe(&self, now: i64) -> (Health, String) {
        if self.refused {
            return (Health::Bad, "Clé refusée".into());
        }
        let count = if self.day == local(now).0 { self.count } else { 0 };
        let used = match count {
            0 => "aucune demande aujourd'hui".to_string(),
            1 => "1 demande aujourd'hui".to_string(),
            n => format!("{n} demandes aujourd'hui"),
        };
        let ended: Vec<_> = self.ended.iter().filter(|(_, at)| now - **at < FORGET).collect();
        let Some(last) = ended.iter().map(|(_, at)| **at).max() else {
            return (Health::Good, format!("Prête, {used}"));
        };
        let jobs: Vec<&str> = ended.iter().map(|(job, _)| job.as_str()).collect();
        let (_, h, m) = local(last);
        (Health::Limited, format!("Quota fini à {h:02}:{m:02} ({}), {used}", jobs.join(", ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_quota_is_shown_then_forgotten() {
        let (mut u, t) = (Usage::default(), 1_800_000_000);
        u.note(Job::Text, Event::Success, t);
        assert_eq!(u.describe(t), (Health::Good, "Prête, 1 demande aujourd'hui".into()));
        u.note(Job::Voice, Event::Ended, t);
        let (health, text) = u.describe(t + 60);
        assert_eq!(health, Health::Limited);
        assert!(text.contains("(voix)"), "{text}");
        // Le texte marche encore : la voix reste sans quota.
        u.note(Job::Text, Event::Success, t + 60);
        assert_eq!(u.describe(t + 60).0, Health::Limited);
        assert_eq!(u.describe(t + FORGET).0, Health::Good);
        u.note(Job::Voice, Event::Success, t + 120);
        assert_eq!(u.describe(t + 120).0, Health::Good);
    }

    #[test]
    fn a_refused_key_becomes_good_after_a_success() {
        let mut u = Usage::default();
        u.note(Job::Text, Event::Refused, 1_800_000_000);
        assert_eq!(u.describe(1_800_000_000).0, Health::Bad);
        u.note(Job::Text, Event::Success, 1_800_000_000);
        assert_eq!(u.describe(1_800_000_000).0, Health::Good);
    }
}
