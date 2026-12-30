//! Allen & Heath dLive mixer driver, over the documented MIDI over TCP protocol.
mod driver;
mod law;
mod library;
mod link;
mod midi;
pub mod models;
pub mod params;
mod strips;

use openfader_transport::session_slot::SessionSlot;

/// MIDI port of the MixRack. The one of the surface is [`SURFACE_PORT`].
pub const PORT: u16 = 51325;
pub const SURFACE_PORT: u16 = 51328;

#[derive(Default)]
pub struct DliveDriver {
    pub session: SessionSlot<link::Live>,
}
