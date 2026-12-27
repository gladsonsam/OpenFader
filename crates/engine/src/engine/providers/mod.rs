//! Provider-owned scene and selector adapters.
use std::fmt;

/// Why a scene is refused, in words for the person who recalls it. It names
/// something they can change themselves. Other errors are not shown.
#[derive(Debug)]
pub(crate) struct Unfit(pub(crate) String);

impl fmt::Display for Unfit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unfit {}

pub(in crate::engine) mod native_processors;
mod scene_skips;
pub(crate) mod source_scene_fit;
pub(crate) mod wing_scene_fit;
pub(crate) mod x32_scene_fit;
mod xair_input_links;
pub(crate) mod xair_returns;
pub(crate) mod xair_routes;
pub(crate) mod xair_scene_fit;
