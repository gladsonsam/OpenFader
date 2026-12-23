//! X-Air FX slot addressing and effect parameter definitions.
//! Slots and parameters are 1-based on the wire and 0-based in the engine.
//! Enums use integer indices; continuous parameters use normalized floats.
//! Unknown or padding parameters stay unavailable; inferred labels are marked.

use openfader_core::fx::{FX_PARAM_COUNT, FX_SLOT_MAX, FX_SLOT_MIN};
use rosc::OscType;

mod catalogue;
mod defaults;
mod definitions;
mod delay_modulation;
mod display;
mod dynamics_equalization;
mod enhancement;
mod reverb;
mod tap;
mod wire;
mod words;

pub(crate) use catalogue::fx_link_offset;
pub use catalogue::{
    fx_editor_bank, fx_effect_full_name, fx_effect_index, fx_effect_name, fx_param_count,
    fx_param_def, fx_switches,
};
pub use defaults::fx_default_value;
use definitions::*;
pub use definitions::{FxParamDef, GEQ_BANDS};
use delay_modulation::*;
pub use display::{fx_param_label, fx_position_def, FxPositionDef};
use dynamics_equalization::*;
use enhancement::*;
use reverb::*;
pub use tap::*;
pub use wire::*;
pub use words::{fx_choice_words, fx_param_words};

#[cfg(test)]
mod tests;
