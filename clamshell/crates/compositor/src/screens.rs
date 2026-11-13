//! The two screens as clients see them: one output each, side by side in one scene (the top screen on
//! the left), their sizes, the refresh rate told to clients, and what the state wants of the screens'
//! power and rate for a host to carry out. A host sets the scene's size, the refresh and the panels'
//! millimetres; the server lays out the outputs, tells the UI each screen's size, and tells the state
//! each screen's colour, pixels and millimetres.

use clamshell_ui::{Config, Screen};
use smithay::{
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::wayland_server::{DisplayHandle, Weak, protocol::wl_output::WlOutput},
    utils::{Logical, Point, Rectangle, Transform},
};

use crate::{clients::ClientState, server::Server};

pub(crate) struct Screens {
    /// The top screen's output and the second's.
    pub outputs: [Output; 2],
    /// The scene's size: both screens side by side, the nested window's or the panels' together.
    pub size: (i32, i32),
    /// Where the second screen begins in the scene.
    pub top_width: i32,
    /// The screens' widths in the configuration, whose proportion splits a scene of any width.
    preview_widths: (u32, u32),
    /// The outputs' refresh in mHz: the host monitor's when nested, so clients pacing to it (mpv's
    /// display-resample) match the frame callbacks they get.
    pub refresh: i32,
    /// The second screen's refresh in mHz where it has its own (the bottom panel's, at its one rate),
    /// else none: the same as [`Self::refresh`].
    pub bottom_refresh: Option<i32>,
    /// Whether the state wants the top screen and the second on (`Compositor::Outputs`), for a host with
    /// screens.
    pub on: [bool; 2],
    /// The top screen's refresh the state wants in Hz, 0 for the rate it had at start
    /// (`Compositor::Refresh`), for a host with screens.
    pub refresh_wanted: u16,
    /// Each screen's size in millimetres as it is shown, if known (see [`shown_millimetres`]).
    pub millimetres: [Option<(u32, u32)>; 2],
    /// The top output's instances clients bound, each told its game's mode (see [`Server::tell_game_mode`]).
    pub top_bound: Vec<Weak<WlOutput>>,
    /// The screens last told to the state (see [`Server::report_screens`]).
    sent: Option<clamshell_state::presentation::Screens>,
}

impl Screens {
    /// The screens fill one rectangular scene, side by side with no gap. Keep the cursor inside it.
    pub(crate) fn clamp_point(&self, point: Point<f64, Logical>) -> Point<f64, Logical> {
        (point.x.clamp(0.0, f64::from(self.size.0.saturating_sub(1).max(0))), point.y.clamp(0.0, f64::from(self.size.1.saturating_sub(1).max(0)))).into()
    }

    /// Keeps relative motion's pointer on the top screen. The second screen is touched, not pointed at, and
    /// on the device it lies below the top one while in the scene it is to the right, so a pointer moved
    /// onto it could only come back by a move sideways, with the cursor out of sight above. A pointer on it
    /// (put there by an absolute position, the nested window's) comes back with the next relative motion.
    pub(crate) fn clamp_top(&self, point: Point<f64, Logical>) -> Point<f64, Logical> {
        (point.x.clamp(0.0, f64::from(self.top_width.saturating_sub(1).max(0))), point.y.clamp(0.0, f64::from(self.size.1.saturating_sub(1).max(0)))).into()
    }

    /// Whether a point `x` across the scene is on the second screen, which lies right of the top one.
    pub(crate) fn below(&self, x: f64) -> bool {
        x >= f64::from(self.top_width)
    }

    /// The outputs, with their globals, at the configuration's sizes.
    pub fn new(dh: &DisplayHandle, config: &Config) -> Self {
        let outputs = ["ClamShell-Top", "ClamShell-Bottom"].map(|name| {
            Output::new(
                name.into(),
                PhysicalProperties {
                    size: (0, 0).into(),
                    subpixel: Subpixel::Unknown,
                    make: "ClamShell".into(),
                    model: "Nested".into(),
                    serial_number: name.into(),
                },
            )
        });
        // A game sees only the top screen: Wine lays out every output it is shown as a monitor, and a game
        // may open on the second. A dual-screen emulator sees both (see `ClientState::top_only`).
        outputs[0].create_global::<Server>(dh);
        outputs[1].create_global_with_filter::<Server, _>(dh, |client| !ClientState::top_only(client));
        Self {
            outputs,
            size: (config.top_size.0.saturating_add(config.bottom_size.0).min(i32::MAX as u32) as i32, config.top_size.1.min(i32::MAX as u32) as i32),
            top_width: config.top_size.0.min(i32::MAX as u32) as i32,
            preview_widths: (config.top_size.0.max(1), config.bottom_size.0.max(1)),
            refresh: 60_000,
            bottom_refresh: None,
            on: [true; 2],
            refresh_wanted: 0,
            millimetres: [None; 2],
            top_bound: Vec::new(),
            sent: None,
        }
    }
}

impl Server {
    /// Sets the scene's size, splitting it between the screens in the configuration's proportion.
    pub fn resize(&mut self, (width, height): (i32, i32)) {
        self.touch_cancel();
        self.screens.size = (width.max(4), height.max(4));
        self.pointer.location = self.screens.clamp_point(self.pointer.location);
        let (top, bottom) = self.screens.preview_widths;
        self.screens.top_width =
            ((u64::from(self.screens.size.0 as u32) * u64::from(top) / (u64::from(top) + u64::from(bottom)).max(1)) as i32).clamp(2, self.screens.size.0 - 2);
        let bottom_refresh = self.screens.bottom_refresh.unwrap_or(self.screens.refresh);
        for (screen, output, x, w, refresh) in [
            (Screen::Top, &self.screens.outputs[0], 0, self.screens.top_width, self.screens.refresh),
            (Screen::Bottom, &self.screens.outputs[1], self.screens.top_width, self.screens.size.0 - self.screens.top_width, bottom_refresh),
        ] {
            let mode = Mode { size: (w, self.screens.size.1).into(), refresh };
            output.change_current_state(Some(mode), Some(Transform::Normal), None, Some((x, 0).into()));
            output.set_preferred(mode);
            // One mode, the screen's: Smithay keeps every mode an output had, and Wine would offer them.
            for old in output.modes().into_iter().filter(|old| *old != mode) {
                output.delete_mode(old);
            }
            self.core.resize(screen, (w as u32, self.screens.size.1 as u32), 1);
            self.core.record(screen, true);
        }
        // Games are told their own modes again, the screen's having been sent to everyone.
        self.screens.top_bound.retain(|output| output.upgrade().is_ok());
        for output in self.screens.top_bound.clone() {
            if let Ok(output) = output.upgrade() {
                self.tell_game_mode(&output);
            }
        }
        self.windows_changed();
    }

    /// Where windows go: the top screen, or (`down`) the second screen's part that shows windows.
    pub fn area(&self, down: bool) -> Rectangle<i32, Logical> {
        if down {
            let b = self.core.content_bounds(Screen::Bottom).unwrap_or_default();
            Rectangle::new((self.screens.top_width + b.x0, b.y0).into(), ((b.x1 - b.x0).max(1), (b.y1 - b.y0).max(1)).into())
        } else {
            Rectangle::from_size((self.screens.top_width, self.screens.size.1).into())
        }
    }

    /// Each screen's colour (the top's, the second's), described to clients (and told to the state, see
    /// [`Server::report_screens`]).
    pub fn describe_screens(&mut self, descriptions: [clamshell_state::colour::ColourDescription; 2]) {
        self.colour.set_outputs(descriptions);
    }

    /// Tells the state each screen's colour, pixels and millimetres when they change: a curve is shown
    /// within the colour, a game's resolution is a fraction of the top screen's size, and the virtual
    /// touchpad is the second screen's.
    pub(crate) fn report_screens(&mut self) {
        use clamshell_state::presentation::{Panel, Screens};
        let [top_colour, bottom_colour] = self.colour.descriptions;
        let height = self.screens.size.1.max(0) as u32;
        let [top_mm, bottom_mm] = self.screens.millimetres;
        let screens = Screens {
            top: Panel { colour: top_colour, pixels: (self.screens.top_width.max(0) as u32, height), millimetres: top_mm },
            bottom: Panel { colour: bottom_colour, pixels: ((self.screens.size.0 - self.screens.top_width).max(0) as u32, height), millimetres: bottom_mm },
        };
        if self.screens.sent != Some(screens) {
            self.screens.sent = Some(screens);
            self.core.handle(clamshell_state::Event::Reading(clamshell_state::Reading::Screens(Box::new(screens))));
        }
    }
}

/// A panel's size in millimetres as it is shown: as its connector `reported` it, else as the device
/// profile has it, turned as the screen is. A connector's 0 by 0 is taken as saying nothing.
pub(crate) fn shown_millimetres(reported: Option<(u32, u32)>, screen: &clamshell_device::Screen) -> Option<(u32, u32)> {
    let (w, h) = reported.filter(|(w, h)| *w > 0 && *h > 0).or_else(|| screen.millimetres.map(|(w, h)| (u32::from(w), u32::from(h))))?;
    Some(match screen.rotation {
        clamshell_device::Rotation::Normal => (w, h),
        clamshell_device::Rotation::Clockwise90 => (h, w),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panels_millimetres_are_its_connectors_else_the_profiles_turned_as_shown() {
        let thor = clamshell_device::DeviceProfile::thor().bottom;
        assert_eq!(shown_millimetres(Some((60, 70)), &thor), Some((70, 60)), "the connector's first");
        assert_eq!(shown_millimetres(Some((0, 0)), &thor), Some((75, 65)), "0 by 0 says nothing");
        assert_eq!(shown_millimetres(None, &thor), Some((75, 65)));
        assert_eq!(shown_millimetres(None, &clamshell_device::DeviceProfile::vm().bottom), None);
    }
}
