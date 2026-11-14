//! Colour management. Clients describe their surfaces' colour (`protocol`); the pipeline decodes every
//! surface into its screen's scene, linear light in the screen's own primaries with one unit at reference
//! white (its curve worked in BT.2020, see `shaders`), and encodes the scene for the screen (`render`, with its shaders in `shaders` and the passes a picture takes before it in `chain` and
//! `smaa`); nested, the host is told what we draw (`host`). [`State`] is what the server keeps: each
//! surface's description, each screen's, and the protocol objects told when they change.

pub(crate) mod chain;
pub(crate) mod histogram;
pub(crate) mod math;

#[cfg(feature = "nested")]
pub(crate) mod host;
pub(crate) mod protocol;
pub(crate) mod render;
#[cfg_attr(not(test), expect(dead_code, reason = "used by direct scanout, still to come"))]
pub(crate) mod scanout;
mod shaders;
pub(crate) mod smaa;
use clamshell_state::colour::ColourDescription;
use smithay::reexports::wayland_protocols::wp::color_management::v1::server::{
    wp_color_management_output_v1::WpColorManagementOutputV1, wp_color_management_surface_feedback_v1::WpColorManagementSurfaceFeedbackV1,
};
pub(crate) struct State {
    pub information: Vec<smithay::reexports::wayland_protocols::wp::color_management::v1::server::wp_image_description_info_v1::WpImageDescriptionInfoV1>,
    pub surfaces: std::collections::HashMap<smithay::backend::renderer::element::Id, std::sync::Arc<ColourDescription>>,
    pub revision: u64,
    pub descriptions: [ColourDescription; 2],
    pub preferred: ColourDescription,
    /// The identities clients are given for each screen's description; the top's is the preferred one's.
    /// Equal only while the descriptions are.
    pub identities: [u32; 2],
    pub next_identity: u32,
    pub outputs: Vec<WpColorManagementOutputV1>,
    pub feedback: Vec<WpColorManagementSurfaceFeedbackV1>,
    /// The top screen's headroom as it is drawn, where that isn't its description's: on the DRM host, whose
    /// top description tells clients the room the headroom mode gives while the mode may be off or ramping
    /// (`docs/picture.md`, "The headroom mode").
    pub drawn_headroom: Option<f64>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            information: Vec::new(),
            surfaces: Default::default(),
            revision: 0,
            descriptions: [ColourDescription::default(); 2],
            preferred: ColourDescription::default(),
            identities: [1, 1],
            next_identity: 2,
            outputs: Vec::new(),
            feedback: Vec::new(),
            drawn_headroom: None,
        }
    }
}

impl State {
    /// Each screen's description (the top's, the second's), which clients are told for its output. The
    /// preferred one, which surfaces are told, is the top's, where games are. Returns whether it changed.
    pub fn set_outputs(&mut self, descriptions: [ColourDescription; 2]) -> bool {
        use smithay::reexports::wayland_server::Resource;
        if self.descriptions == descriptions && self.preferred == descriptions[0] {
            return false;
        }
        self.preferred = descriptions[0];
        self.descriptions = descriptions;
        let mut next = || {
            let identity = self.next_identity;
            self.next_identity = self.next_identity.wrapping_add(1).max(1);
            identity
        };
        let top = next();
        let [first, second] = descriptions;
        self.identities = [top, if second == first { top } else { next() }];
        self.revision = self.revision.wrapping_add(1);
        self.outputs.retain(Resource::is_alive);
        self.feedback.retain(Resource::is_alive);
        for output in &self.outputs {
            output.image_description_changed();
        }
        for feedback in &self.feedback {
            feedback.preferred_changed(self.identities[0]);
        }
        true
    }

    /// Screen `down`'s description (the second's, or the top's).
    pub fn screen(&self, down: bool) -> ColourDescription {
        let [top, bottom] = self.descriptions;
        if down { bottom } else { top }
    }

    /// What screen `down` shows above its reference white as it is drawn now, which a window's curve and
    /// an HDR surface's compression work within: its description's, but the top's as drawn where that
    /// differs (see [`State::drawn_headroom`]).
    pub fn screen_headroom(&self, down: bool) -> f64 {
        match self.drawn_headroom {
            Some(headroom) if !down => headroom,
            _ => self.screen(down).headroom(),
        }
    }
}

#[cfg(test)]
mod tests;

impl crate::server::Server {
    #[cfg(feature = "nested")]
    /// The declared content volume, anchored at the PQ output's reference white. Unknown metadata
    /// conservatively uses the primary volume. Hidden windows cannot change the presented volume.
    pub fn colour_volume(&self) -> (u32, u32) {
        use smithay::backend::renderer::element::Id;
        let (mut peak, mut average) = (203, 203);
        for client in self.windows.iter().filter(|client| client.mapped && self.visible(client.id)) {
            client.window.with_surfaces(|surface, _| {
                let Some(description) = self.colour.surfaces.get(&Id::from_wayland_resource(surface)) else { return };
                let luminance = description.luminances();
                let target = description.target.unwrap_or_default();
                let maximum = target.max_cll.or(target.luminance.map(|(_, maximum)| maximum)).unwrap_or(luminance.max);
                let mean = target.max_fall.unwrap_or(maximum);
                let anchored = |value: u32| (u64::from(value) * 203).div_ceil(u64::from(luminance.reference.max(1))).min(10000) as u32;
                peak = peak.max(anchored(maximum));
                average = average.max(anchored(mean));
            });
        }
        (peak, average.min(peak))
    }
}
