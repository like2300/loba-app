//! Avancement et annulation des travaux longs.

use crate::platform::Work;
use anyhow::{Result, bail};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

type Report = dyn Fn(&str, f32) + Send + Sync;

#[derive(Clone)]
pub struct Task {
    cancelled: Arc<AtomicBool>,
    report: Arc<Report>,
    /// Tenu jusqu'à la fin du travail : Android ne l'arrête pas en arrière-plan.
    work: Arc<Work>,
    last: Arc<Mutex<(String, f32)>>,
}

impl Task {
    pub fn new(report: impl Fn(&str, f32) + Send + Sync + 'static) -> Self {
        Self { cancelled: Arc::default(), report: Arc::new(report), work: Arc::new(Work::start()), last: Arc::default() }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            bail!("Travail annulé.");
        }
        Ok(())
    }

    /// `fraction` va de 0 à 1.
    pub fn progress(&self, message: &str, fraction: f32) {
        let fraction = fraction.clamp(0.0, 1.0);
        *self.last.lock().unwrap() = (message.into(), fraction);
        self.work.progress(message, fraction);
        (self.report)(message, fraction);
    }

    /// Attend et le dit, sans perdre l'étape en cours.
    pub fn wait(&self, duration: Duration, why: &str) -> Result<()> {
        let (message, fraction) = self.last.lock().unwrap().clone();
        (self.report)(&format!("{message}\n{why} Attente de {} s.", duration.as_secs().max(1)), fraction);
        self.sleep(duration)?;
        (self.report)(&message, fraction);
        Ok(())
    }

    pub fn sleep(&self, duration: Duration) -> Result<()> {
        let end = Instant::now() + duration;
        while Instant::now() < end {
            self.check()?;
            std::thread::sleep(Duration::from_millis(100).min(end - Instant::now().min(end)));
        }
        self.check()
    }
}
