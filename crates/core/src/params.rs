//! Canonical parameter catalogue (v2) for the param plane.
//!
//! Every driver-backed control the UI may show has one entry here: id, value
//! kind, strip scopes, engineering-unit range, unit label, default and
//! display label. Capabilities ([`MixerDriver::capabilities`](crate::MixerDriver::capabilities))
//! are subsets of these ids; the relay `caps` frame renders this table
//! filtered by the active driver, and `params` frames carry values in these
//! engineering units (dB, Hz, ratio-as-number), never wire floats.
//!
//! ## Scopes (v2)
//!
//! Each entry carries `scopes: &[StripKind]` (which strip families it applies
//! to). The poller/snapshot iterate topology families and only query
//! (strip, id) pairs where the id's scopes contain the strip's kind, so e.g.
//! DCA strips (fader/mute/name/color only) never get EQ queries. The legacy
//! single `scope` field is kept for back-compat in the JSON `caps` frame: it
//! is `main` for monitoring globals and `channel` for every other row, so
//! read `scopes` for applicability.
//!
//! ## Send naming migration
//!
//! The v1 `aux1..8_level/mute` + `fx1..4_level/mute` ids are kept verbatim so
//! the v3 UI keeps working. The v2 generic `send1..16_level/tap/pan/on` ids
//! are the forward path (over the topology bus+fxsnd families). On the X-Air
//! `send1..6` alias the six bus-send wire slots (same as `aux1..6`) and
//! `send7..10` alias the four FX-send slots (same as `fx1..4`); `send11..16`
//! have no X-Air wire slot and are sim-only. Sim stores both id sets
//! independently (both read/write); drivers document the alias.
//!
//! Ranges follow the real hardware (X-Air).

use crate::{ParamValue, StripKind};

/// Native coupling of an individual control on a linked input. Shared
/// controls accept one write and require authorization of both members.
#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum LinkedControl {
    Independent,
    Shared,
    Policy {
        target: &'static str,
        control: &'static str,
        shared: f32,
        independent: f32,
    },
}

/// A provider-labelled value. Values retain their native engineering units.
#[derive(Clone, Copy, Debug)]
pub struct ParamChoice {
    pub value: f32,
    pub label: &'static str,
}

/// A device palette entry. None has no RGB and uses the consumer's neutral
/// theme surface. Values belong to the provider, not a shared color index.
#[derive(Clone, Copy, Debug)]
pub struct ParamSwatch {
    pub value: f32,
    pub label: &'static str,
    pub rgb: Option<u32>,
}

/// Provider-owned numeric identity and a semantic symbol key. Consumers use
/// their own artwork for the key, never assume another mixer's icon IDs.
#[derive(Clone, Copy, Debug)]
pub struct ParamSymbol {
    pub value: f32,
    pub label: &'static str,
    pub symbol: &'static str,
}

/// Text boundaries owned by the provider, not inferred from its name by UI.
#[derive(Clone, Copy, Debug)]
pub struct ParamTextRules {
    pub max_utf8_bytes: Option<usize>,
    pub allow_empty: bool,
    pub allow_edge_whitespace: bool,
}

/// Equal increments between two values, while a condition holds.
#[derive(Clone, Copy, Debug)]
pub struct ParamSteps {
    pub when: ParamCondition,
    pub min: f32,
    pub max: f32,
    pub step: f32,
}

/// Provider-owned conditions over parameters on the current strip.
/// Compound conditions keep routing-dependent controls independent of driver names.
#[derive(Clone, Copy, Debug)]
pub enum ParamCondition {
    Equals {
        id: &'static str,
        value: f32,
    },
    Range {
        id: &'static str,
        min: f32,
        max: f32,
    },
    All {
        all: &'static [ParamCondition],
    },
    Any {
        any: &'static [ParamCondition],
    },
}

impl ParamCondition {
    /// The controls whose values decide this.
    pub fn collect_ids(&self, found: &mut std::collections::HashSet<&'static str>) {
        match self {
            Self::Equals { id, .. } | Self::Range { id, .. } => {
                found.insert(id);
            }
            Self::All { all: parts } | Self::Any { any: parts } => {
                parts.iter().for_each(|part| part.collect_ids(found));
            }
        }
    }
}

/// Provider-owned engineering range for one strip kind. Unlisted kinds use
/// the parameter's global range.
#[derive(Clone, Copy, Debug)]
pub struct ParamKindRange {
    pub id: &'static str,
    pub kind: crate::StripKind,
    pub min: f32,
    pub max: f32,
}

/// Optional presentation for a parameter, selected by another parameter's
/// value on the same strip. Providers own model names and model-specific
/// controls; consumers must not infer them from a provider name.
#[derive(Clone, Copy, Debug)]
pub struct ParamPresentation {
    pub id: &'static str,
    pub when: Option<ParamCondition>,
    pub choices: &'static [ParamChoice],
    /// Labels for special numeric values without restricting continuous edits.
    pub value_labels: &'static [ParamChoice],
    /// Native finite ratio value that means limiting (zero output slope).
    pub limiter_value: Option<f32>,
    pub hidden: bool,
    /// Optional verified transfer-curve model for this processor mode.
    /// `gate_attenuation` means input minus Range below Threshold.
    /// `duck_attenuation` applies Range above Threshold instead.
    /// `expansion_2_1`, `expansion_3_1` and `expansion_4_1` describe
    /// downward expansion below Threshold, capped at Range.
    /// `hard_knee` means an abrupt compressor threshold (zero knee width).
    /// `fixed_shelf` means EQ shelves retain but do not use bell Q.
    pub curve: Option<&'static str>,
}

/// Value kind of one catalogue entry, as rendered in the relay `caps` frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamKind {
    Float,
    Bool,
    Enum,
    Text,
}

impl ParamKind {
    /// Wire name used in the `caps` frame (`float|bool|enum|text`).
    pub const fn as_str(self) -> &'static str {
        match self {
            ParamKind::Float => "float",
            ParamKind::Bool => "bool",
            ParamKind::Enum => "enum",
            ParamKind::Text => "text",
        }
    }
}

/// Legacy single-scope tag, kept for back-compat in the JSON `caps` frame
/// (`channel|bus|main`). New code uses [`ParamDef::scopes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamScope {
    Channel,
    Bus,
    Main,
}

impl ParamScope {
    /// Wire name used in the `caps` frame (`channel|bus|main`).
    pub const fn as_str(self) -> &'static str {
        match self {
            ParamScope::Channel => "channel",
            ParamScope::Bus => "bus",
            ParamScope::Main => "main",
        }
    }
}

/// Scope sets shared by catalogue rows.
pub const SCOPES_ALL: &[StripKind] = &[
    StripKind::In,
    StripKind::Ret,
    StripKind::Bus,
    StripKind::FxSnd,
    StripKind::Mtx,
    StripKind::Main,
    StripKind::Dca,
];
/// Input-channel-only ids (preamp, routing, sends source side).
pub const SCOPES_INPUT: &[StripKind] = &[StripKind::In];
/// Gate ids: the desk carries a gate block on channel strips only
/// (firmware availability column: `gate/` ch-only; buses/LR run dyn+EQ).
pub const SCOPES_GATE: &[StripKind] = &[StripKind::In];
/// Dynamics ids: channel strips, buses and main LR
/// (firmware availability: `dyn/` ch/bus/lr).
pub const SCOPES_DYN: &[StripKind] = &[StripKind::In, StripKind::Bus, StripKind::Main];
/// EQ ids: channels + aux returns carry 4 bands, buses + main LR 6
/// (firmware `1..n: 4 4 6 6` under ch/rtn/bus/lr). The band count is
/// enforced per kind by the X-Air driver, not by scopes.
pub const SCOPES_EQ: &[StripKind] = &[
    StripKind::In,
    StripKind::Ret,
    StripKind::Bus,
    StripKind::Main,
];
/// EQ/dynamics ids: every mixable kind except DCA (DCA is fader/mute/name/color
/// only) and FX-send masters (fader/mute/name/color only on the desk).
/// Kept for ids whose firmware availability is the full mixable set
/// (`eq/on`, strip look); gate/comp/EQ bands use the narrower sets above.
pub const SCOPES_EQDYN: &[StripKind] = &[
    StripKind::In,
    StripKind::Ret,
    StripKind::Bus,
    StripKind::Mtx,
    StripKind::Main,
];
/// Bus/main-only EQ bands 5..6 (channels + aux returns stop at 4).
pub const SCOPES_EQ56: &[StripKind] = &[StripKind::Bus, StripKind::Main];
/// Pan: everywhere a pan control exists (no DCA, no main).
pub const SCOPES_PAN: &[StripKind] = &[
    StripKind::In,
    StripKind::Ret,
    StripKind::Bus,
    StripKind::Mtx,
];
/// Generic sends originate from input channels (sim seeds them there).
pub const SCOPES_SEND: &[StripKind] = &[StripKind::In];
/// LR assignment: strips with a `{root}/mix/lr` leaf (channels, FX returns
/// and buses, main LR carries no `lr` field and masters have none).
pub const SCOPES_LRASSIGN: &[StripKind] = &[StripKind::In, StripKind::Ret, StripKind::Bus];
/// DCA assignment: strips with a `{root}/grp/dca` bitmask leaf (channels,
/// FX returns and buses, rig-verified XR18 FW 1.20; main LR, DCA masters
/// and FX-send masters are silent there).
pub const SCOPES_DCAASSIGN: &[StripKind] = &[StripKind::In, StripKind::Ret, StripKind::Bus];
/// Channel insert: strips with a `{root}/insert` leaf (channels, buses and
/// main LR, live-verified XR18 FW 1.20: `/ch/NN`, `/bus/N`, `/lr` answer
/// `insert/on` + `insert/sel`; `/rtn/*`, `/rtn/aux`, `/fxsend/*` and
/// `/dca/*` are silent, so returns/sends/masters stay out).
pub const SCOPES_INSERT: &[StripKind] = &[StripKind::In, StripKind::Bus, StripKind::Main];
/// Monitoring globals: nominally main-scoped, driven via driver methods
/// (not strip params) and out of strip caps, so never polled.
pub const SCOPES_MAIN: &[StripKind] = &[StripKind::Main];

/// Reset/unknown-look value of one catalogue entry. Const-friendly
/// (unlike [`ParamValue`], whose `Text` owns a `String`); convert with
/// [`ParamDefault::as_param_value`] when a live value is needed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParamDefault {
    Float(f32),
    Bool(bool),
    Text(&'static str),
}

impl ParamDefault {
    /// Materialize the default as a live [`ParamValue`].
    pub fn as_param_value(self) -> ParamValue {
        match self {
            ParamDefault::Float(v) => ParamValue::Float(v),
            ParamDefault::Bool(v) => ParamValue::Bool(v),
            ParamDefault::Text(v) => ParamValue::Text(v.to_string()),
        }
    }
}

/// One row of the canonical catalogue.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParamDef {
    /// Stable id (`gain`, `eq2_freq`, `aux1_level`, `send3_tap`, …).
    pub id: &'static str,
    pub kind: ParamKind,
    /// Legacy single scope, kept for back-compat JSON (`scope` in `caps`).
    pub scope: ParamScope,
    /// Which strip kinds this id applies to (v2; the poller filters on this).
    pub scopes: &'static [StripKind],
    /// Engineering-unit range (inclusive). `0..=0` for bool/text.
    pub min: f32,
    /// Engineering-unit range (inclusive). `0..=0` for bool/text.
    pub max: f32,
    /// Display unit (`dB`, `Hz`, …; `""` when unitless).
    pub unit: &'static str,
    /// Reset/unknown-look value. Enum defaults are whole-number floats.
    pub default: ParamDefault,
    /// Short display label.
    pub label: &'static str,
}

/// Whether catalogue entry `def` applies to strips of `kind`.
pub fn supports_kind(def: &ParamDef, kind: StripKind) -> bool {
    def.scopes.contains(&kind)
}

/// Float row. Catalogue rows default to the legacy `channel` scope.
const fn f(
    id: &'static str,
    min: f32,
    max: f32,
    unit: &'static str,
    default: f32,
    label: &'static str,
    scopes: &'static [StripKind],
) -> ParamDef {
    ParamDef {
        id,
        kind: ParamKind::Float,
        scope: ParamScope::Channel,
        scopes,
        min,
        max,
        unit,
        default: ParamDefault::Float(default),
        label,
    }
}

const fn b(
    id: &'static str,
    label: &'static str,
    scopes: &'static [StripKind],
    default: bool,
) -> ParamDef {
    ParamDef {
        kind: ParamKind::Bool,
        default: ParamDefault::Bool(default),
        ..f(id, 0.0, 0.0, "", 0.0, label, scopes)
    }
}

const fn e(
    id: &'static str,
    min: f32,
    max: f32,
    default: f32,
    label: &'static str,
    scopes: &'static [StripKind],
) -> ParamDef {
    ParamDef {
        kind: ParamKind::Enum,
        ..f(id, min, max, "", default, label, scopes)
    }
}

const fn t(id: &'static str, label: &'static str, scopes: &'static [StripKind]) -> ParamDef {
    ParamDef {
        kind: ParamKind::Text,
        default: ParamDefault::Text(""),
        ..f(id, 0.0, 0.0, "", 0.0, label, scopes)
    }
}

/// Legacy `main` scope for monitoring globals.
const fn main(def: ParamDef) -> ParamDef {
    ParamDef {
        scope: ParamScope::Main,
        ..def
    }
}

const fn send_level(id: &'static str, label: &'static str) -> ParamDef {
    f(id, -90.0, 10.0, "dB", -90.0, label, SCOPES_SEND)
}

const fn send_tap(id: &'static str, label: &'static str) -> ParamDef {
    e(id, 0.0, 5.0, 1.0, label, SCOPES_SEND)
}

const fn send_pan(id: &'static str, label: &'static str) -> ParamDef {
    f(id, -100.0, 100.0, "L/R", 0.0, label, SCOPES_SEND)
}

const fn eq_gain(id: &'static str, label: &'static str, scopes: &'static [StripKind]) -> ParamDef {
    f(id, -15.0, 15.0, "dB", 0.0, label, scopes)
}

const fn eq_freq(
    id: &'static str,
    default: f32,
    label: &'static str,
    scopes: &'static [StripKind],
) -> ParamDef {
    f(id, 20.0, 20000.0, "Hz", default, label, scopes)
}

const fn eq_q(id: &'static str, label: &'static str, scopes: &'static [StripKind]) -> ParamDef {
    f(id, 0.3, 10.0, "", 1.0, label, scopes)
}

const fn eq_type(id: &'static str, label: &'static str, scopes: &'static [StripKind]) -> ParamDef {
    e(id, 0.0, 5.0, 0.0, label, scopes)
}

/// The canonical catalogue v2: fader/mute/name plus the full param plane
/// (input, HPF, gate, comp, 5-band EQ, legacy aux/fx sends, generic
/// `send1..16_*`, strip look, delay). Drivers advertise subsets via
/// [`crate::MixerDriver::capabilities`]; the relay `caps` frame renders this
/// table filtered by the active driver.
pub const CATALOGUE: &[ParamDef] = &[
    // ---- strip basics (all families) ----
    f("fader", 0.0, 1.0, "", 0.75, "fader", SCOPES_ALL),
    b("mute", "mute", SCOPES_ALL, false),
    t("name", "name", SCOPES_ALL),
    e("color", 0.0, 15.0, 2.0, "color", SCOPES_ALL),
    // ---- strip look / routing (no DCA) ----
    e("icon", 0.0, 31.0, 0.0, "icon", SCOPES_EQDYN),
    b("link", "link", SCOPES_INPUT, false),
    t("source", "source", SCOPES_INPUT),
    // ---- input / preamp ----
    f("gain", -12.0, 60.0, "dB", 0.0, "gain", SCOPES_INPUT),
    b("phantom", "+48V", SCOPES_INPUT, false),
    e("usbreturn", 0.0, 17.0, 0.0, "usb return", SCOPES_INPUT),
    f("trim", -18.0, 18.0, "dB", 0.0, "trim", SCOPES_INPUT),
    b("polarity", "phase", SCOPES_INPUT, false),
    b("delay_on", "delay on", SCOPES_INPUT, false),
    f("delay_ms", 0.0, 100.0, "ms", 0.0, "delay", SCOPES_INPUT),
    f("pan", -100.0, 100.0, "L/R", 0.0, "pan", SCOPES_PAN),
    b("lr_assign", "lr assign", SCOPES_LRASSIGN, true),
    b("hpf_on", "hpf on", SCOPES_INPUT, false),
    f("hpf_freq", 20.0, 400.0, "Hz", 80.0, "hpf", SCOPES_INPUT),
    e("hpf_slope", 0.0, 2.0, 0.0, "hpf slope", SCOPES_INPUT),
    f("automix_weight", 0.0, 1.0, "", 0.5, "automix", SCOPES_INPUT),
    // ---- assign plane (rig-verified XR18 FW 1.20, 2026-10-20) ----
    // Automix enable: pos0 int of the `{root}/automix` (int, float)
    // container (channel strips only, the desk is silent on
    // `{root}/automix/on`, which does not exist).
    b("automix_on", "automix on", SCOPES_INPUT, false),
    // DCA membership: bit `n - 1` of the `{root}/grp/dca` int bitmask
    // (bits 0..=3 = DCA 1..4; out-of-range bits do not stick on the desk).
    b("dca1_assign", "dca1", SCOPES_DCAASSIGN, false),
    b("dca2_assign", "dca2", SCOPES_DCAASSIGN, false),
    b("dca3_assign", "dca3", SCOPES_DCAASSIGN, false),
    b("dca4_assign", "dca4", SCOPES_DCAASSIGN, false),
    // ---- gate (channel strips only; firmware availability is ch-only) ----
    b("gate_on", "gate on", SCOPES_GATE, false),
    f("gate_thr", -80.0, 0.0, "dB", -50.0, "gate thr", SCOPES_GATE),
    f(
        "gate_range",
        3.0,
        60.0,
        "dB",
        60.0,
        "gate range",
        SCOPES_GATE,
    ),
    f("gate_att", 0.0, 120.0, "ms", 1.0, "gate att", SCOPES_GATE),
    f(
        "gate_hold",
        0.02,
        2000.0,
        "ms",
        50.0,
        "gate hold",
        SCOPES_GATE,
    ),
    f(
        "gate_rel",
        5.0,
        4000.0,
        "ms",
        100.0,
        "gate rel",
        SCOPES_GATE,
    ),
    e("gate_mode", 0.0, 4.0, 1.0, "gate mode", SCOPES_GATE),
    e("gate_key_src", 0.0, 22.0, 0.0, "gate key", SCOPES_GATE),
    b("gate_filter_on", "gate flt on", SCOPES_GATE, false),
    e(
        "gate_filter_type",
        0.0,
        8.0,
        0.0,
        "gate flt type",
        SCOPES_GATE,
    ),
    f(
        "gate_filter_freq",
        20.0,
        20000.0,
        "Hz",
        1000.0,
        "gate flt f",
        SCOPES_GATE,
    ),
    // ---- compressor (channels, buses, main LR; firmware dyn/ ch/bus/lr) ----
    b("comp_on", "comp on", SCOPES_DYN, false),
    f("comp_thr", -60.0, 0.0, "dB", -20.0, "comp thr", SCOPES_DYN),
    f("comp_ratio", 1.1, 100.0, "", 2.0, "comp ratio", SCOPES_DYN),
    f("comp_knee", 0.0, 5.0, "", 3.0, "comp knee", SCOPES_DYN),
    f(
        "comp_makeup",
        0.0,
        24.0,
        "dB",
        0.0,
        "comp makeup",
        SCOPES_DYN,
    ),
    f("comp_att", 0.0, 120.0, "ms", 10.0, "comp att", SCOPES_DYN),
    f(
        "comp_hold",
        0.02,
        2000.0,
        "ms",
        20.0,
        "comp hold",
        SCOPES_DYN,
    ),
    f("comp_rel", 5.0, 4000.0, "ms", 100.0, "comp rel", SCOPES_DYN),
    e("comp_mode", 0.0, 1.0, 0.0, "comp mode", SCOPES_DYN),
    e("comp_det", 0.0, 1.0, 0.0, "comp det", SCOPES_DYN),
    e("comp_env", 0.0, 1.0, 0.0, "comp env", SCOPES_DYN),
    f("comp_mix", 0.0, 100.0, "%", 100.0, "comp mix", SCOPES_DYN),
    b("comp_auto", "comp auto", SCOPES_DYN, false),
    e("comp_key_src", 0.0, 22.0, 0.0, "comp key", SCOPES_DYN),
    b("comp_filter_on", "comp flt on", SCOPES_DYN, false),
    e(
        "comp_filter_type",
        0.0,
        8.0,
        0.0,
        "comp flt type",
        SCOPES_DYN,
    ),
    f(
        "comp_filter_freq",
        20.0,
        20000.0,
        "Hz",
        1000.0,
        "comp flt f",
        SCOPES_DYN,
    ),
    // ---- EQ (channels + returns: 4 bands; buses + main: 6 bands) ----
    b("eq_on", "eq on", SCOPES_EQ, false),
    eq_gain("eq1_gain", "eq1 gain", SCOPES_EQ),
    eq_freq("eq1_freq", 100.0, "eq1 freq", SCOPES_EQ),
    eq_q("eq1_q", "eq1 Q", SCOPES_EQ),
    eq_type("eq1_type", "eq1 type", SCOPES_EQ),
    eq_gain("eq2_gain", "eq2 gain", SCOPES_EQ),
    eq_freq("eq2_freq", 2000.0, "eq2 freq", SCOPES_EQ),
    eq_q("eq2_q", "eq2 Q", SCOPES_EQ),
    eq_type("eq2_type", "eq2 type", SCOPES_EQ),
    eq_gain("eq3_gain", "eq3 gain", SCOPES_EQ),
    eq_freq("eq3_freq", 3000.0, "eq3 freq", SCOPES_EQ),
    eq_q("eq3_q", "eq3 Q", SCOPES_EQ),
    eq_type("eq3_type", "eq3 type", SCOPES_EQ),
    eq_gain("eq4_gain", "eq4 gain", SCOPES_EQ),
    eq_freq("eq4_freq", 12000.0, "eq4 freq", SCOPES_EQ),
    eq_q("eq4_q", "eq4 Q", SCOPES_EQ),
    eq_type("eq4_type", "eq4 type", SCOPES_EQ),
    eq_gain("eq5_gain", "eq5 gain", SCOPES_EQ56),
    eq_freq("eq5_freq", 16000.0, "eq5 freq", SCOPES_EQ56),
    eq_q("eq5_q", "eq5 Q", SCOPES_EQ56),
    eq_type("eq5_type", "eq5 type", SCOPES_EQ56),
    eq_gain("eq6_gain", "eq6 gain", SCOPES_EQ56),
    eq_freq("eq6_freq", 16000.0, "eq6 freq", SCOPES_EQ56),
    eq_q("eq6_q", "eq6 Q", SCOPES_EQ56),
    eq_type("eq6_type", "eq6 type", SCOPES_EQ56),
    // ---- legacy sends (kept for the v3 UI) ----
    send_level("aux1_level", "aux1"),
    b("aux1_mute", "m1", SCOPES_SEND, false),
    send_level("aux2_level", "aux2"),
    b("aux2_mute", "m2", SCOPES_SEND, false),
    send_level("aux3_level", "aux3"),
    b("aux3_mute", "m3", SCOPES_SEND, false),
    send_level("aux4_level", "aux4"),
    b("aux4_mute", "m4", SCOPES_SEND, false),
    send_level("aux5_level", "aux5"),
    b("aux5_mute", "m5", SCOPES_SEND, false),
    send_level("aux6_level", "aux6"),
    b("aux6_mute", "m6", SCOPES_SEND, false),
    send_level("aux7_level", "aux7"),
    b("aux7_mute", "m7", SCOPES_SEND, false),
    send_level("aux8_level", "aux8"),
    b("aux8_mute", "m8", SCOPES_SEND, false),
    send_level("fx1_level", "fx1"),
    b("fx1_mute", "m1", SCOPES_SEND, false),
    send_level("fx2_level", "fx2"),
    b("fx2_mute", "m2", SCOPES_SEND, false),
    send_level("fx3_level", "fx3"),
    b("fx3_mute", "m3", SCOPES_SEND, false),
    send_level("fx4_level", "fx4"),
    b("fx4_mute", "m4", SCOPES_SEND, false),
    // ---- generic sends 1..16 (forward path) ----
    send_level("send1_level", "send1"),
    send_tap("send1_tap", "send1 tap"),
    send_pan("send1_pan", "send1 pan"),
    b("send1_grpon", "send1 grpon", SCOPES_SEND, false),
    b("send1_on", "send1 on", SCOPES_SEND, true),
    send_level("send2_level", "send2"),
    send_tap("send2_tap", "send2 tap"),
    send_pan("send2_pan", "send2 pan"),
    b("send2_grpon", "send2 grpon", SCOPES_SEND, false),
    b("send2_on", "send2 on", SCOPES_SEND, true),
    send_level("send3_level", "send3"),
    send_tap("send3_tap", "send3 tap"),
    send_pan("send3_pan", "send3 pan"),
    b("send3_grpon", "send3 grpon", SCOPES_SEND, false),
    b("send3_on", "send3 on", SCOPES_SEND, true),
    send_level("send4_level", "send4"),
    send_tap("send4_tap", "send4 tap"),
    send_pan("send4_pan", "send4 pan"),
    b("send4_grpon", "send4 grpon", SCOPES_SEND, false),
    b("send4_on", "send4 on", SCOPES_SEND, true),
    send_level("send5_level", "send5"),
    send_tap("send5_tap", "send5 tap"),
    send_pan("send5_pan", "send5 pan"),
    b("send5_grpon", "send5 grpon", SCOPES_SEND, false),
    b("send5_on", "send5 on", SCOPES_SEND, true),
    send_level("send6_level", "send6"),
    send_tap("send6_tap", "send6 tap"),
    send_pan("send6_pan", "send6 pan"),
    b("send6_grpon", "send6 grpon", SCOPES_SEND, false),
    b("send6_on", "send6 on", SCOPES_SEND, true),
    send_level("send7_level", "send7"),
    send_tap("send7_tap", "send7 tap"),
    send_pan("send7_pan", "send7 pan"),
    b("send7_grpon", "send7 grpon", SCOPES_SEND, false),
    b("send7_on", "send7 on", SCOPES_SEND, true),
    send_level("send8_level", "send8"),
    send_tap("send8_tap", "send8 tap"),
    send_pan("send8_pan", "send8 pan"),
    b("send8_grpon", "send8 grpon", SCOPES_SEND, false),
    b("send8_on", "send8 on", SCOPES_SEND, true),
    send_level("send9_level", "send9"),
    send_tap("send9_tap", "send9 tap"),
    send_pan("send9_pan", "send9 pan"),
    b("send9_grpon", "send9 grpon", SCOPES_SEND, false),
    b("send9_on", "send9 on", SCOPES_SEND, true),
    send_level("send10_level", "send10"),
    send_tap("send10_tap", "send10 tap"),
    send_pan("send10_pan", "send10 pan"),
    b("send10_grpon", "send10 grpon", SCOPES_SEND, false),
    b("send10_on", "send10 on", SCOPES_SEND, true),
    send_level("send11_level", "send11"),
    send_tap("send11_tap", "send11 tap"),
    send_pan("send11_pan", "send11 pan"),
    b("send11_on", "send11 on", SCOPES_SEND, true),
    send_level("send12_level", "send12"),
    send_tap("send12_tap", "send12 tap"),
    send_pan("send12_pan", "send12 pan"),
    b("send12_on", "send12 on", SCOPES_SEND, true),
    send_level("send13_level", "send13"),
    send_tap("send13_tap", "send13 tap"),
    send_pan("send13_pan", "send13 pan"),
    b("send13_on", "send13 on", SCOPES_SEND, true),
    send_level("send14_level", "send14"),
    send_tap("send14_tap", "send14 tap"),
    send_pan("send14_pan", "send14 pan"),
    b("send14_on", "send14 on", SCOPES_SEND, true),
    send_level("send15_level", "send15"),
    send_tap("send15_tap", "send15 tap"),
    send_pan("send15_pan", "send15 pan"),
    b("send15_on", "send15 on", SCOPES_SEND, true),
    send_level("send16_level", "send16"),
    send_tap("send16_tap", "send16 tap"),
    send_pan("send16_pan", "send16 pan"),
    b("send16_on", "send16 on", SCOPES_SEND, true),
    // ---- monitoring globals (rig-verified `/config/solo/*`; nominally
    // main-scoped, driven via driver methods rather than strip params, and
    // out of strip caps so the poller never queries them) ----
    main(b("solo_dim", "solo dim", SCOPES_MAIN, false)),
    main(b("solo_mute", "solo mute", SCOPES_MAIN, false)),
    main(f(
        "solo_level",
        0.0,
        1.0,
        "",
        0.75,
        "solo level",
        SCOPES_MAIN,
    )),
    main(e("solo_source", 0.0, 14.0, 3.0, "solo source", SCOPES_MAIN)),
    // ---- FX slot insert (rig-verified `/fx/N/insert`; slot-addressed via
    // driver methods, not a strip send, SCOPES_SEND only satisfies the
    // send-family scope invariant below; out of strip caps, never polled) ----
    b("fx_insert", "fx insert", SCOPES_SEND, false),
    // ---- Channel insert (rig-verified `{root}/insert/on|sel` for
    // `/ch/NN`, `/bus/N`, `/lr` on XR18 FW 1.20: on = bypass switch,
    // sel = inserted slot select, raw `0..=8`, the desk accepts 0..8 and
    // ignores 9+; the values are NOT 1..4 FX slots, so no slot mapping is
    // asserted here) ----
    b("insert_on", "insert on", SCOPES_INSERT, false),
    e("insert_sel", 0.0, 8.0, 0.0, "insert select", SCOPES_INSERT),
];

/// Look up one catalogue entry by id. The engine resolves through its
/// per-driver [`ParamRegistry`] so provider contributions merge in.
pub fn find(id: &str) -> Option<&'static ParamDef> {
    CATALOGUE.iter().find(|d| d.id == id)
}

/// Merged param-definition table: the canonical [`CATALOGUE`] plus one
/// provider's contributed rows (see
/// [`MixerDriver::param_defs`](crate::MixerDriver::param_defs)).
/// The engine builds one per registered driver at boot; every caps / poll
/// / snapshot / recall path resolves through it instead of the global
/// static, so a mixer with unique DSP arrives without editing core.
///
/// Merge rule: canonical rows are stable and always win, a provider row
/// whose id collides with a canonical id is ignored. Provider rows keep
/// their table order after the canonical rows, so `caps` output is
/// byte-identical while no provider contributes extra rows.
#[derive(Clone, Debug)]
pub struct ParamRegistry {
    defs: Vec<ParamDef>,
}

impl ParamRegistry {
    /// The canonical table alone ([`CATALOGUE`], same order).
    pub fn canonical() -> Self {
        Self {
            defs: CATALOGUE.to_vec(),
        }
    }

    /// Merge one provider-owned table (no-op for `&[]`). Canonical ids
    /// win on collision; new ids (conventionally `vendor:param`) append in
    /// table order.
    pub fn register(&mut self, extra: &[ParamDef]) {
        for def in extra {
            if !self.defs.iter().any(|d| d.id == def.id) {
                self.defs.push(*def);
            }
        }
    }

    /// Narrow a provider's canonical row to its actual strip families.
    /// Other providers keep the canonical scopes.
    pub fn restrict_scopes(&mut self, id: &str, scopes: &'static [StripKind]) {
        if let Some(def) = self.defs.iter_mut().find(|d| d.id == id) {
            def.scopes = scopes;
        }
    }

    /// Override one canonical row's engineering-unit range for the provider
    /// whose desk documents different native bounds. Only call with bounds
    /// documented for that desk's own wire fields, live-verified or taken
    /// from the desk's manual (documentation-based bounds must say so at
    /// the call site; endpoint hardware tests may still be pending).
    /// Kinds, units, labels, scopes and defaults never change here.
    /// Unknown ids are ignored so a typo can never invent a control.
    pub fn override_range(&mut self, id: &str, min: f32, max: f32) {
        if let Some(def) = self.defs.iter_mut().find(|d| d.id == id) {
            def.min = min;
            def.max = max;
        }
    }

    /// Look up one entry by id (canonical + contributed).
    pub fn find(&self, id: &str) -> Option<&ParamDef> {
        self.defs.iter().find(|d| d.id == id)
    }

    /// All entries in merge order (canonical first, then provider rows).
    pub fn iter(&self) -> impl Iterator<Item = &ParamDef> {
        self.defs.iter()
    }

    /// Entry count (canonical size while no provider contributes).
    pub fn len(&self) -> usize {
        self.defs.len()
    }

    /// Whether the registry holds no entries (never true for a merged
    /// registry, the canonical table is always present).
    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    /// Validate a value against one registry entry: right kind, finite, in
    /// range (enums additionally whole-numbered). Unknown ids fail.
    pub fn validate(&self, id: &str, value: &ParamValue) -> anyhow::Result<()> {
        let def = self
            .find(id)
            .ok_or_else(|| anyhow::anyhow!("unknown param {id:?}"))?;
        validate_def(def, id, value)
    }
}

/// Merged registry: canonical [`CATALOGUE`] plus one provider's contributed
/// table. Canonical rows win on id collision.
pub fn register_catalogue(provider: &[ParamDef]) -> ParamRegistry {
    let mut reg = ParamRegistry::canonical();
    reg.register(provider);
    reg
}

/// Validate a value against one catalogue entry: right kind, finite, in
/// range (enums additionally whole-numbered). Unknown ids fail.
pub fn validate(id: &str, value: &ParamValue) -> anyhow::Result<()> {
    let def = find(id).ok_or_else(|| anyhow::anyhow!("unknown param {id:?}"))?;
    validate_def(def, id, value)
}

fn validate_def(def: &ParamDef, id: &str, value: &ParamValue) -> anyhow::Result<()> {
    match (def.kind, value) {
        (ParamKind::Bool, ParamValue::Bool(_)) | (ParamKind::Text, ParamValue::Text(_)) => Ok(()),
        (ParamKind::Float, ParamValue::Float(v)) if !v.is_finite() => {
            anyhow::bail!("{id} must be finite, got {v}")
        }
        (ParamKind::Enum, ParamValue::Float(v)) if !v.is_finite() || v.fract() != 0.0 => {
            anyhow::bail!("{id} must be a whole number, got {v}")
        }
        (ParamKind::Float | ParamKind::Enum, ParamValue::Float(v)) => {
            if !(def.min..=def.max).contains(v) {
                anyhow::bail!("{id} {v} out of range {}..={}", def.min, def.max);
            }
            Ok(())
        }
        (kind, got) => anyhow::bail!("{id} needs {kind:?}, got {got:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_unique_and_shaped() {
        let mut seen = HashSet::new();
        for d in CATALOGUE {
            assert!(!d.id.is_empty(), "empty param id");
            assert!(seen.insert(d.id), "duplicate param id {}", d.id);
            assert!(!d.label.is_empty(), "empty label for {}", d.id);
            // v2: every entry declares at least one strip kind; the legacy
            // single `scope` stays populated for back-compat JSON.
            assert!(!d.scopes.is_empty(), "empty scopes for {}", d.id);
            for k in d.scopes {
                let _ = format!("{k:?}");
            }
        }
        // Update the expected length when adding catalogue ids.
        assert_eq!(CATALOGUE.len(), 183, "catalogue grew/shrank unexpectedly");
    }

    #[test]
    fn ranges_sane_and_default_in_range() {
        for d in CATALOGUE {
            match d.kind {
                ParamKind::Float | ParamKind::Enum => {
                    assert!(d.min < d.max, "empty range for {}", d.id);
                    assert!(d.min.is_finite() && d.max.is_finite(), "range for {}", d.id);
                }
                ParamKind::Bool | ParamKind::Text => {
                    assert_eq!((d.min, d.max), (0.0, 0.0), "bool/text range for {}", d.id);
                }
            }
            validate(d.id, &d.default.as_param_value())
                .unwrap_or_else(|e| panic!("default for {} invalid: {e}", d.id));
        }
    }

    #[test]
    fn scopes_cover_the_design_families() {
        use crate::StripKind as K;
        // Strip basics reach every family (DCA included).
        for id in ["fader", "mute", "name", "color"] {
            let d = find(id).unwrap();
            for k in [K::In, K::Ret, K::Bus, K::FxSnd, K::Mtx, K::Main, K::Dca] {
                assert!(supports_kind(d, k), "{id} misses {k:?}");
            }
        }
        // DCA carries fader/mute/name/color ONLY.
        for d in CATALOGUE {
            if supports_kind(d, K::Dca) {
                assert!(
                    ["fader", "mute", "name", "color"].contains(&d.id),
                    "DCA carries unexpected {}",
                    d.id
                );
            }
        }
        // Sends originate from inputs only.
        for d in CATALOGUE {
            if d.id.starts_with("send") || d.id.starts_with("aux") || d.id.starts_with("fx") {
                assert_eq!(d.scopes, SCOPES_SEND, "send scope for {}", d.id);
            }
        }
        // Legacy v1 ids are all still present (v3 UI back-compat).
        for id in [
            "aux1_level",
            "aux8_mute",
            "fx1_level",
            "fx4_mute",
            "usbreturn",
            "eq1_type",
        ] {
            assert!(find(id).is_some(), "v1 id {id} missing");
        }
    }

    #[test]
    fn kind_strings_match_ws_contract() {
        assert_eq!(ParamKind::Float.as_str(), "float");
        assert_eq!(ParamKind::Bool.as_str(), "bool");
        assert_eq!(ParamKind::Enum.as_str(), "enum");
        assert_eq!(ParamKind::Text.as_str(), "text");
        assert_eq!(ParamScope::Channel.as_str(), "channel");
        assert_eq!(ParamScope::Bus.as_str(), "bus");
        assert_eq!(ParamScope::Main.as_str(), "main");
    }

    #[test]
    fn validate_rejects_wrong_kind_and_range() {
        assert!(validate("gain", &ParamValue::Float(0.0)).is_ok());
        assert!(validate("gain", &ParamValue::Bool(true)).is_err());
        assert!(validate("gain", &ParamValue::Float(61.0)).is_err());
        assert!(validate("gain", &ParamValue::Float(f32::NAN)).is_err());
        assert!(validate("phantom", &ParamValue::Bool(true)).is_ok());
        assert!(validate("phantom", &ParamValue::Float(1.0)).is_err());
        assert!(validate("usbreturn", &ParamValue::Float(17.0)).is_ok());
        assert!(validate("usbreturn", &ParamValue::Float(3.5)).is_err());
        assert!(validate("usbreturn", &ParamValue::Float(18.0)).is_err());
        assert!(validate("name", &ParamValue::Text("Kick".into())).is_ok());
        assert!(validate("name", &ParamValue::Float(0.0)).is_err());
        assert!(validate("color", &ParamValue::Float(15.0)).is_ok());
        assert!(validate("color", &ParamValue::Float(16.0)).is_err());
        assert!(validate("send3_tap", &ParamValue::Float(1.0)).is_ok());
        assert!(validate("send3_tap", &ParamValue::Float(5.0)).is_ok());
        assert!(validate("send3_tap", &ParamValue::Float(6.0)).is_err());
        assert!(validate("comp_ratio", &ParamValue::Float(2.0)).is_ok());
        assert!(validate("comp_ratio", &ParamValue::Float(1.0)).is_err());
        assert!(validate("nope", &ParamValue::Float(0.0)).is_err());
    }

    // Provider-contributed DSP rows for registry tests.
    const PROVIDER_TABLE: &[ParamDef] = &[
        ParamDef {
            id: "wing:stagebox_gain",
            kind: ParamKind::Float,
            scope: ParamScope::Channel,
            scopes: SCOPES_INPUT,
            min: -12.0,
            max: 60.0,
            unit: "dB",
            default: ParamDefault::Float(0.0),
            label: "stagebox gain",
        },
        // A colliding row: the merge keeps the canonical `gain`.
        ParamDef {
            id: "gain",
            kind: ParamKind::Float,
            scope: ParamScope::Channel,
            scopes: SCOPES_INPUT,
            min: 0.0,
            max: 1.0,
            unit: "",
            default: ParamDefault::Float(0.0),
            label: "shadowed",
        },
    ];

    #[test]
    fn registry_canonical_matches_static() {
        let reg = ParamRegistry::canonical();
        assert_eq!(reg.len(), CATALOGUE.len());
        for def in CATALOGUE {
            assert_eq!(reg.find(def.id).map(|d| d.id), Some(def.id));
        }
        assert_eq!(find("fader").unwrap().id, reg.find("fader").unwrap().id);
    }

    #[test]
    fn registry_merges_provider_rows_canonical_wins() {
        let reg = register_catalogue(PROVIDER_TABLE);
        assert_eq!(reg.len(), CATALOGUE.len() + 1);
        let extra = reg.find("wing:stagebox_gain").expect("provider row merges");
        assert_eq!((extra.min, extra.max), (-12.0, 60.0));
        assert!(reg
            .validate("wing:stagebox_gain", &ParamValue::Float(0.0))
            .is_ok());
        assert!(reg
            .validate("wing:stagebox_gain", &ParamValue::Float(61.0))
            .is_err());
        assert!(reg
            .validate("wing:stagebox_gain", &ParamValue::Bool(true))
            .is_err());
        let gain = reg.find("gain").unwrap();
        assert_eq!((gain.min, gain.max), (-12.0, 60.0));
        assert_eq!(gain.label, "gain");
        for id in ["fader", "mute", "name", "pan"] {
            assert_eq!(reg.find(id).map(|d| d.id), Some(id));
            assert_eq!(find(id).unwrap().id, reg.find(id).unwrap().id);
        }
        assert!(reg.validate("nope", &ParamValue::Float(0.0)).is_err());
    }

    #[test]
    fn registry_register_is_idempotent_and_ordered() {
        let mut reg = ParamRegistry::canonical();
        reg.register(PROVIDER_TABLE);
        let n = reg.len();
        reg.register(PROVIDER_TABLE);
        reg.register(CATALOGUE);
        assert_eq!(reg.len(), n);
        let ids: Vec<&str> = reg.iter().map(|d| d.id).collect();
        assert_eq!(
            &ids[..CATALOGUE.len()],
            CATALOGUE.iter().map(|d| d.id).collect::<Vec<_>>()
        );
        assert_eq!(ids[CATALOGUE.len()], "wing:stagebox_gain");
    }

    #[test]
    fn strip_kind_wire_names_stable_and_extensible() {
        use crate::StripKind as K;
        for (kind, wire) in [
            (K::In, "in"),
            (K::Ret, "ret"),
            (K::Bus, "bus"),
            (K::FxSnd, "fxsnd"),
            (K::Mtx, "mtx"),
            (K::Main, "main"),
            (K::Dca, "dca"),
        ] {
            assert_eq!(kind.as_str(), wire);
            assert_eq!(K::parse(wire), Some(kind));
            assert_eq!(K::kind_from_str(wire), kind);
        }
        assert_eq!(K::parse("grp"), None);
        let custom = K::kind_from_str("grp");
        assert_eq!(custom.as_str(), "grp");
        assert!(matches!(custom, K::Custom("grp")));
        let def = ParamDef {
            id: "wing:stagebox_gain",
            kind: ParamKind::Float,
            scope: ParamScope::Channel,
            scopes: &[K::Custom("grp")],
            min: 0.0,
            max: 1.0,
            unit: "",
            default: ParamDefault::Float(0.0),
            label: "x",
        };
        assert!(supports_kind(&def, K::kind_from_str("grp")));
        assert!(!supports_kind(&def, K::In));
    }
}
