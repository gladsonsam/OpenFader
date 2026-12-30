//! Erased driver registry: every desk provider behind one object-safe
//! trait, so the session holds a `HashMap<String, RegisteredDriver>` and
//! never names a concrete driver type.
//!
//! [`MixerDriver`] itself is not dyn-compatible (async methods in traits
//! desugar to per-method `impl Future`, which is not object-safe), so this
//! module mirrors its full surface on [`DynDriver`] with
//! [`async_trait`](async_trait::async_trait) erasure and adds the
//! engine-only extensions that used to be concrete-type branches in
//! `engine.rs` (FX design rack, patch plane, meter taps, GR, hardware
//! flags). The `impl_dyn_driver` macro forwards the whole
//! [`MixerDriver`] surface; each provider then overrides only the
//! extensions it supports (defaults are honestly unsupported).
//!
//! A new provider: implement [`DynDriver`] here (mirror macro +
//! extension overrides) and append one [`RegisteredDriver`] row in
//! [`registered_drivers`]. `engine.rs` needs zero edits.

mod descriptors;
mod dl32s;
mod dlive;
mod dyn_driver;
mod input_groups;
mod offline;
mod prepared;
mod registry;
pub mod routing;
mod send_destinations;
mod send_mix;
mod qu;
mod sim;
mod soundcraft_ui;
mod studiolive;
mod sq;
mod wing;
mod x32;
mod xair;
mod yamaha;

pub use descriptors::*;
pub use dyn_driver::DynDriver;
use dyn_driver::impl_dyn_driver;
pub use offline::*;
pub use prepared::*;
pub use registry::*;

use std::{
    collections::{BTreeMap, HashMap},
    net::{IpAddr, SocketAddr},
    sync::Arc,
};

use openfader_core::{
    fx::parse_par_id,
    params::{ParamDef, ParamRegistry},
    MeterFrame, MixerDriver, MixerInfo, MixerSnapshot, ParamUpdate, ParamValue, StripFamily,
    StripId, StripKind,
};
