//! Petite fenêtre vidéo, au-dessus des autres, quand on quitte la fenêtre de Loba.
//!
//! Elle dépend du système de fenêtres : un téléphone utilise plutôt son mode image dans l'image.

use crate::app::{App, MiniWindow};
use anyhow::Result;
use slint::{
    ComponentHandle, Image, PhysicalPosition, SharedString, Timer,
    platform::{PointerEventButton, WindowEvent},
    winit_030::{WinitWindowAccessor, winit::window::ResizeDirection},
};
use std::{cell::RefCell, time::Duration};

thread_local! {
    static WINDOW: RefCell<Option<MiniWindow>> = const { RefCell::new(None) };
}

fn window() -> Option<MiniWindow> {
    WINDOW.with_borrow(|w| w.as_ref().map(ComponentHandle::clone_strong))
}

/// Ouvre la petite fenêtre en bas à droite de l'écran.
pub fn open(app: &App) -> Result<()> {
    let mini = match window() {
        Some(mini) => mini,
        None => {
            let mini = MiniWindow::new()?;
            connect(app, &mini);
            WINDOW.set(Some(mini.clone_strong()));
            mini
        }
    };
    mini.set_frame(app.get_frame());
    mini.show()?;
    let weak = mini.as_weak();
    // La fenêtre système existe seulement après le passage dans la boucle.
    let _ = slint::spawn_local(async move {
        let Some(mini) = weak.upgrade() else { return };
        let Ok(system) = mini.window().winit_window().await else { return };
        let Some(screen) = system.current_monitor().or_else(|| system.primary_monitor()) else { return };
        let (at, area, size) = (screen.position(), screen.size(), system.outer_size());
        let margin = (56.0 * system.scale_factor()) as i32;
        mini.window().set_position(PhysicalPosition::new(
            at.x + (area.width as i32 - size.width as i32 - margin / 2).max(0),
            at.y + (area.height as i32 - size.height as i32 - margin).max(0),
        ));
    });
    Ok(())
}

pub fn close() {
    if let Some(mini) = window() {
        let _ = mini.hide();
    }
}

/// Taille en pixels de l'écran.
pub fn size() -> (u32, u32) {
    window().map_or((0, 0), |m| {
        let size = m.window().size();
        (size.width, size.height)
    })
}

pub fn show_frame(frame: Image) {
    if let Some(mini) = window() {
        mini.set_frame(frame);
    }
}

pub fn update(playing: bool, progress: f32, caption: &SharedString) {
    if let Some(mini) = window() {
        mini.set_playing(playing);
        mini.set_progress(progress);
        mini.set_caption(caption.clone());
    }
}

/// Vrai quand la fenêtre de Loba est réduite dans la barre des tâches.
pub fn is_minimized(app: &App) -> bool {
    app.window().with_winit_window(|w| w.is_minimized()).flatten().unwrap_or(false)
}

/// Remet la fenêtre de Loba devant les autres.
pub fn bring_back(app: &App) {
    let _ = app.show();
    app.window().set_minimized(false);
    app.window().with_winit_window(|w| w.focus_window());
}

fn connect(app: &App, mini: &MiniWindow) {
    let weak = app.as_weak();
    mini.on_toggle_play(move || if let Some(app) = weak.upgrade() { app.invoke_toggle_play() });
    let weak = app.as_weak();
    mini.on_jump(move |t| if let Some(app) = weak.upgrade() { app.invoke_jump(t) });
    let weak = app.as_weak();
    mini.on_expand(move || if let Some(app) = weak.upgrade() { crate::app::leave_mini(&app, true) });
    let weak = app.as_weak();
    mini.on_quit(move || if let Some(app) = weak.upgrade() { crate::app::leave_mini(&app, false) });
    let weak = mini.as_weak();
    mini.on_drag(move || grab(&weak, |w| w.drag_window().is_ok()));
    let weak = mini.as_weak();
    mini.on_stretch(move || grab(&weak, |w| w.drag_resize_window(ResizeDirection::SouthEast).is_ok()));
    let weak = app.as_weak();
    // Alt+F4 sur la petite fenêtre.
    mini.window().on_close_requested(move || {
        if let Some(app) = weak.upgrade() {
            crate::app::leave_mini(&app, false);
        }
        slint::CloseRequestResponse::HideWindow
    });
}

/// Donne le déplacement au système. Il garde le relâchement de la souris : on le signale donc à l'interface.
fn grab(mini: &slint::Weak<MiniWindow>, act: impl FnOnce(&slint::winit_030::winit::window::Window) -> bool) {
    let Some(window) = mini.upgrade() else { return };
    window.window().with_winit_window(act);
    let mini = mini.clone();
    Timer::single_shot(Duration::ZERO, move || {
        if let Some(mini) = mini.upgrade() {
            let position = slint::LogicalPosition::new(-1.0, -1.0);
            mini.window().dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
        }
    });
}
