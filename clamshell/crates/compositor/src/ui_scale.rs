//! The UI scale told to clients (`docs/picture.md`, "UI scale"): each Wayland window's surfaces, its
//! subsurfaces and popups with it, are told its scale (`State::window_ui_scale`) as their preferred
//! fractional scale (wp_fractional_scale_v1) and, for a client without fractional scaling, the whole scale
//! above it as their preferred buffer scale (wl_surface version 6), which the window is drawn down from.
//! The window is configured in its own, logical, size and shown at the scale (see `geometry`). A surface
//! made before its window is known is told its client's entry's scale on the top screen
//! (`State::process_ui_scale`). Xwayland's surfaces are told nothing: X11 windows stay at 1.

use smithay::{
    reexports::wayland_server::{Client, Resource, protocol::wl_surface::WlSurface},
    utils::Transform,
    wayland::{
        compositor::{SurfaceData, send_surface_state, with_states},
        fractional_scale::with_fractional_scale,
    },
};

use crate::clients::ClientState;
use crate::server::Server;

/// Tells `surface` to draw at `scale`: as its preferred fractional scale, and as the whole scale above it
/// for a client without fractional scaling (2 for 1.5). Each is sent only when it changes.
pub(crate) fn prefer(surface: &WlSurface, states: &SurfaceData, scale: f64) {
    with_fractional_scale(states, |fractional| fractional.set_preferred_scale(scale));
    send_surface_state(surface, states, whole(scale), Transform::Normal);
}

/// The whole buffer scale for `scale`: the next whole number up, so that a client without fractional
/// scaling draws at least as many pixels as are shown.
fn whole(scale: f64) -> i32 {
    (scale.ceil() as i32).max(1)
}

impl Server {
    /// Tells every Wayland window's surfaces their window's UI scale, where it changed: as their windows
    /// are configured, so a window is told its scale before its first configure and again whenever it
    /// changes (the setting, or the window moved to the other screen), and a surface added to it is told
    /// at its first commit.
    pub(crate) fn prefer_scales(&self) {
        for client in &self.windows {
            if client.window.toplevel().is_some() {
                let scale = client.shown.ui_scale;
                client.window.with_surfaces(|surface, states| prefer(surface, states, scale));
            }
        }
    }

    /// The UI scale for a new surface: its window's, if it is part of one already, else its client's entry's
    /// on the top screen. None for Xwayland's.
    pub(crate) fn new_surface_scale(&self, surface: &WlSurface) -> Option<f64> {
        if let Some(window) = self.window_of(surface) {
            return window.window.toplevel().is_some().then_some(window.shown.ui_scale);
        }
        let client = surface.client()?;
        self.client_scale(&client)
    }

    /// The UI scale of `client`'s entry on the top screen (see `State::process_ui_scale`); none for
    /// Xwayland.
    fn client_scale(&self, client: &Client) -> Option<f64> {
        let data = client.get_data::<ClientState>()?;
        if data.xwayland {
            return None;
        }
        let process = data.process.as_ref();
        Some(self.core.state().process_ui_scale(process.and_then(|p| p.unit.as_deref()), process.and_then(|p| p.game.as_deref())))
    }

    /// Tells a surface just made, or just given a fractional scale object, its UI scale.
    pub(crate) fn prefer_new_surface_scale(&self, surface: &WlSurface) {
        if let Some(scale) = self.new_surface_scale(surface) {
            with_states(surface, |states| prefer(surface, states, scale));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_without_fractional_scaling_draws_at_the_whole_scale_above() {
        assert_eq!([1.0, 1.25, 1.5, 1.75, 2.0].map(whole), [1, 2, 2, 2, 2]);
        assert_eq!(whole(0.0), 1);
    }
}
