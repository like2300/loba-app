//! Android a sa propre petite fenêtre : voir `platform::keep_awake` et `platform::Event::Pip`.

use crate::app::App;
use anyhow::{Result, bail};
use slint::{Image, SharedString};

pub fn open(_: &App) -> Result<()> {
    bail!("Quittez Loba pendant la lecture : la petite fenêtre s'ouvre seule.")
}

pub fn close() {}

pub fn size() -> (u32, u32) {
    (0, 0)
}

pub fn show_frame(_: Image) {}

pub fn update(_: bool, _: f32, _: &SharedString) {}

pub fn is_minimized(_: &App) -> bool {
    false
}

pub fn bring_back(_: &App) {}
