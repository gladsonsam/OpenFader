//! Input source, preamp, trims, insert and delay.

use crate::link::{Live, WriteKey};
use crate::models::ModelFacts;
use crate::params::{self, row, Codec, Key, ParamDef, Row, State, Update, Vx, Wire};
use crate::strips::{self, Family};
use crate::QuDriver;
use anyhow::{anyhow, bail, ensure};
use openfader_core::params::{ParamDefault, ParamKind, ParamScope, SCOPES_INPUT};
use openfader_core::{ParamValue, StripId};
use std::hash::{DefaultHasher, Hash, Hasher};
use tokio::sync::broadcast;

const INPUTS: &[Family] = &[Family::Ch];
const STEREO: &[Family] = &[Family::St];
const ALL_INPUTS: &[Family] = &[Family::Ch, Family::St, Family::FxRet];
const GROUPS: &[Family] = &[Family::Grp];
const INSERTS: &[Family] = &[Family::Ch, Family::St, Family::Grp];
const DELAYS: &[Family] = &[Family::Ch, Family::St, Family::FxRet, Family::Grp];

pub const PAD: &str = "qu:pad";
const USB_TRIM: u8 = 0x52;

const LOCAL_GAIN_POINTS: &[(f32, f32)] = &[
    (0.0, -5.0),
    (10.0, 0.0),
    (19.0, 5.0),
    (29.0, 10.0),
    (48.0, 20.0),
    (68.0, 30.0),
    (87.0, 40.0),
    (107.0, 50.0),
    (127.0, 60.0),
];
const REMOTE_GAIN_POINTS: &[(f32, f32)] = &[
    (0.0, 5.0),
    (11.0, 10.0),
    (34.0, 20.0),
    (46.0, 25.0),
    (57.0, 30.0),
    (69.0, 35.0),
    (80.0, 40.0),
    (103.0, 50.0),
    (127.0, 60.0),
];
const TRIM_POINTS: &[(f32, f32)] = &[(0.0, -24.0), (64.0, 0.0), (127.0, 24.0)];
const TRIM: Codec = Codec::Points(TRIM_POINTS);
const DELAY_POINTS: &[(f32, f32)] = &[(0.0, 0.0), (64.0, 85.0)];
pub(crate) const OUTPUT_DELAY_POINTS: &[(f32, f32)] = &[(0.0, 0.0), (127.0, 170.0)];

pub static ROWS: &[Row] = &[
    row("source", Wire::Source, Codec::Text, INPUTS),
    row(
        "gain",
        Wire::Preamp {
            local: Some(0x19),
            remote: Some(0x58),
        },
        Codec::Points(LOCAL_GAIN_POINTS),
        INPUTS,
    )
    .range(-5.0, 60.0),
    row(
        "phantom",
        Wire::Preamp {
            local: Some(0x69),
            remote: Some(0x5A),
        },
        Codec::Switch,
        INPUTS,
    ),
    row(
        PAD,
        Wire::Preamp {
            local: None,
            remote: Some(0x59),
        },
        Codec::Switch,
        INPUTS,
    )
    .def(ParamDef {
        id: PAD,
        kind: ParamKind::Bool,
        scope: ParamScope::Channel,
        scopes: SCOPES_INPUT,
        min: 0.0,
        max: 0.0,
        unit: "",
        default: ParamDefault::Bool(false),
        label: "pad",
    }),
    row(
        "trim",
        Wire::Nrpn {
            id: USB_TRIM,
            vx: Vx::Fixed(0x07),
        },
        TRIM,
        INPUTS,
    )
    .range(-24.0, 24.0),
    row(
        "trim",
        Wire::Nrpn {
            id: 0x54,
            vx: Vx::Fixed(0x07),
        },
        TRIM,
        STEREO,
    )
    .range(-24.0, 24.0),
    row(
        "insert_on",
        Wire::Nrpn {
            id: 0x6B,
            vx: Vx::Fixed(0x07),
        },
        Codec::Switch,
        INSERTS,
    ),
    row(
        "delay_on",
        Wire::Nrpn {
            id: 0x6D,
            vx: Vx::Fixed(0x00),
        },
        Codec::Switch,
        DELAYS,
    ),
    row(
        "delay_ms",
        Wire::Nrpn {
            id: 0x6C,
            vx: Vx::Fixed(0x07),
        },
        Codec::Points(DELAY_POINTS),
        ALL_INPUTS,
    )
    .range(0.0, 85.0),
    row(
        "delay_ms",
        Wire::Nrpn {
            id: 0x6C,
            vx: Vx::Fixed(0x07),
        },
        Codec::Points(OUTPUT_DELAY_POINTS),
        GROUPS,
    )
    .range(0.0, 170.0),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Usb,
    Local,
    Remote(u8),
}

fn raw_value(state: &State, ch: u8, id: u8, vx: u8) -> Option<u8> {
    state.values.get(&Key { ch, id, vx }).copied()
}

/// Where an input can take its signal from.
pub const SOURCES: [&str; 3] = ["Local", "dSNAKE", "USB"];

fn input_ch(strip: StripId, facts: &ModelFacts) -> anyhow::Result<u8> {
    match strips::resolve(strip, facts) {
        Some((Family::Ch, index)) => strips::ch_of_family(Family::Ch, index),
        _ => None,
    }
    .ok_or_else(|| anyhow!("qu: only inputs have a source"))
}

fn route(state: &State, ch: u8) -> anyhow::Result<Route> {
    let usb = raw_value(state, ch, 0x12, 0)
        .ok_or_else(|| anyhow!("qu: source of channel {ch:02X} not reported"))?;
    match usb {
        0 => {}
        1 => return Ok(Route::Usb),
        other => bail!("qu: USB source {other} of channel {ch:02X} out of range 0..1"),
    }
    let remote = raw_value(state, ch, 0x57, 0)
        .ok_or_else(|| anyhow!("qu: preamp source of channel {ch:02X} not reported"))?;
    match remote {
        0 => Ok(Route::Local),
        1 => {
            let socket = raw_value(state, ch, 0x5D, 0)
                .ok_or_else(|| anyhow!("qu: dSNAKE patch of channel {ch:02X} not reported"))?;
            ensure!(
                socket <= 0x27,
                "qu: dSNAKE socket {socket} out of range 0..27"
            );
            Ok(Route::Remote(socket))
        }
        other => bail!("qu: preamp source {other} of channel {ch:02X} out of range 0..1"),
    }
}

pub(crate) fn read_source(ch: u8, state: &State) -> anyhow::Result<ParamValue> {
    let index = ch
        .checked_sub(0x20)
        .ok_or_else(|| anyhow!("qu: channel {ch:02X} is not an input"))?;
    let text = match route(state, ch)? {
        Route::Usb => format!("USB {}", u16::from(index) + 1),
        Route::Local => format!("Input {}", u16::from(index) + 1),
        Route::Remote(socket) => format!("dSNAKE {}", u16::from(socket) + 1),
    };
    Ok(ParamValue::Text(text))
}

fn setting_codec(id: &str, remote: bool) -> anyhow::Result<Codec> {
    match id {
        "gain" => Ok(Codec::Points(if remote {
            REMOTE_GAIN_POINTS
        } else {
            LOCAL_GAIN_POINTS
        })),
        "phantom" => Ok(Codec::Switch),
        "qu:pad" => Ok(Codec::Switch),
        _ => bail!("qu: {id} is not a preamp setting"),
    }
}

pub(crate) fn read_preamp(row: &Row, ch: u8, state: &State) -> anyhow::Result<ParamValue> {
    let Wire::Preamp { local, remote } = row.wire else {
        bail!("qu: {} is not a preamp setting", row.id);
    };
    let (id, is_remote, key_vx) = match route(state, ch)? {
        Route::Usb => bail!("qu: this input plays USB and has no preamp"),
        Route::Local => {
            let id = local.ok_or_else(|| anyhow!("qu: the local preamp has no {}", row.id))?;
            (id, false, 0)
        }
        Route::Remote(socket) => {
            let id = remote.ok_or_else(|| anyhow!("qu: the dSNAKE preamp has no {}", row.id))?;
            (id, true, socket)
        }
    };
    let raw = raw_value(state, ch, id, key_vx)
        .ok_or_else(|| anyhow!("qu: {} of channel {ch:02X} not reported", row.id))?;
    setting_codec(row.id, is_remote)?.decode(raw)
}

pub(crate) fn write_preamp(
    row: &Row,
    ch: u8,
    value: &ParamValue,
    live: &Live,
    updates: &broadcast::Sender<openfader_core::ParamUpdate>,
    written: Option<(StripId, &'static str)>,
) -> anyhow::Result<()> {
    let Wire::Preamp { local, remote } = row.wire else {
        bail!("qu: {} is not a preamp setting", row.id);
    };
    let mut state = live.state();
    let (id, wire_vx, key_vx, is_remote) = match route(&state, ch)? {
        Route::Usb => bail!("qu: this input plays USB and has no preamp"),
        Route::Local => {
            let id = local.ok_or_else(|| anyhow!("qu: the local preamp has no {}", row.id))?;
            (id, 0x07, 0, false)
        }
        Route::Remote(socket) => {
            let id = remote.ok_or_else(|| anyhow!("qu: the dSNAKE preamp has no {}", row.id))?;
            (id, socket, socket, true)
        }
    };
    let mut sent = value.clone();
    if let (true, "gain", ParamValue::Float(gain)) = (is_remote, row.id, &mut sent) {
        // The range on screen is the one of a local preamp, which goes lower.
        *gain = gain.max(REMOTE_GAIN_POINTS[0].1);
    }
    let raw = setting_codec(row.id, is_remote)?.encode(&sent)?;
    live.admit_write()?;
    let key = Key { ch, id, vx: key_vx };
    let bytes = crate::midi::nrpn(live.channel(), ch, id, raw, wire_vx);
    live.queue_write(WriteKey::State(key), bytes)?;
    state.values.insert(key, raw);
    let found = params::updates_for_nrpn_key(&state, live.facts, key);
    drop(state);
    // A gain that was raised is news to the one who wrote it.
    let written = written.filter(|_| sent == *value);
    params::announce(updates, found, written);
    Ok(())
}

pub(crate) fn row_applies(
    row: &Row,
    strip: StripId,
    facts: &ModelFacts,
    state: Option<&State>,
) -> bool {
    // Only the stereo mixes have a balance.
    if row.id == "pan"
        && matches!(
            strips::resolve(strip, facts),
            Some((Family::Bus, index)) if index < usize::from(facts.mono_mixes)
        )
    {
        return false;
    }
    let Some(state) = state else {
        return true;
    };
    let Some(ch) = strips::ch_of(strip, facts) else {
        return false;
    };
    if let Some(key) = row.key(ch) {
        // The digital trim of an input is for USB only.
        let heard = (key.id != USB_TRIM || matches!(route(state, ch), Ok(Route::Usb)))
            && crate::sends::group_of(row, key).is_none_or(|group| crate::sends::is_mix(state, group));
        return heard && state.values.contains_key(&key);
    }
    if !matches!(row.wire, Wire::Preamp { .. }) {
        return true;
    }
    read_preamp(row, ch, state).is_ok()
}

fn push_setting(
    out: &mut Vec<Update>,
    id: &'static str,
    strip: StripId,
    ch: u8,
    facts: &ModelFacts,
    state: &State,
) {
    let Some(row) = params::row_by_id(id) else {
        return;
    };
    if !row_applies(row, strip, facts, Some(state)) {
        return;
    }
    if let Ok(value) = read_preamp(row, ch, state) {
        out.push((strip, row.id, value));
    }
}

pub(crate) fn extra_updates(state: &State, facts: &ModelFacts, key: Key) -> Vec<Update> {
    let Some(strip) = strips::strip_of_ch(key.ch, facts) else {
        return Vec::new();
    };
    let Some((Family::Ch, _)) = strips::resolve(strip, facts) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    match key.id {
        0x12 | 0x57 | 0x5D if key.vx == 0 => {
            if let Ok(value) = read_source(key.ch, state) {
                out.push((strip, "source", value));
            }
            for id in ["gain", "phantom", PAD] {
                push_setting(&mut out, id, strip, key.ch, facts, state);
            }
            let trim = Key {
                id: USB_TRIM,
                ..key
            };
            if let Some(Ok(trim)) = state.values.get(&trim).map(|raw| TRIM.decode(*raw)) {
                out.push((strip, "trim", trim));
            }
        }
        0x19 | 0x69 if key.vx == 0 => {
            if matches!(route(state, key.ch), Ok(Route::Local)) {
                let id = if key.id == 0x19 { "gain" } else { "phantom" };
                push_setting(&mut out, id, strip, key.ch, facts, state);
            }
        }
        0x58..=0x5A => {
            if matches!(route(state, key.ch), Ok(Route::Remote(socket)) if socket == key.vx) {
                let id = match key.id {
                    0x58 => "gain",
                    0x59 => PAD,
                    _ => "phantom",
                };
                push_setting(&mut out, id, strip, key.ch, facts, state);
            }
        }
        _ => {}
    }
    out
}

/// Reset values that are clear from the protocol itself.
pub fn numeric_default(param: &str) -> Option<f32> {
    match param {
        "gain" | "trim" | "comp_makeup" | "delay_ms" | "eq1_gain" | "eq2_gain" | "eq3_gain"
        | "eq4_gain" => Some(0.0),
        "eq1_type" | "eq4_type" => Some(2.0),
        _ => None,
    }
}

impl QuDriver {
    /// What an input plays: its place in [`SOURCES`], counted from 1.
    pub fn input_source(&self, strip: StripId) -> anyhow::Result<usize> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref().ok_or_else(|| anyhow!("qu: not connected"))?;
        let ch = input_ch(strip, live.facts)?;
        let route = route(&live.state(), ch)?;
        Ok(match route {
            Route::Local => 1,
            Route::Remote(_) => 2,
            Route::Usb => 3,
        })
    }

    pub fn set_input_source(&self, strip: StripId, source: usize) -> anyhow::Result<()> {
        ensure!((1..=SOURCES.len()).contains(&source), "qu: unknown source {source}");
        let guard = self.link.read().unwrap();
        let live = guard.as_ref().ok_or_else(|| anyhow!("qu: not connected"))?;
        let ch = input_ch(strip, live.facts)?;
        for (id, on) in [(0x57, source == 2), (0x12, source == 3)] {
            // The preamp behind a USB source stays as it is.
            if id == 0x57 && source == 3 {
                continue;
            }
            params::write_nrpn(live, &self.updates, Key { ch, id, vx: 0 }, (u8::from(on), u8::from(on), 0), None)?;
        }
        Ok(())
    }

    /// Another number when an input plays something else, or when the mixer
    /// reports a setting for the first time.
    pub fn patch_revision(&self) -> u64 {
        let guard = self.link.read().unwrap();
        let Some(live) = guard.as_ref() else {
            return 0;
        };
        let state = live.state();
        let mut hasher = DefaultHasher::new();
        if let Some(pad) = &live.pad {
            pad.ready_revision().hash(&mut hasher);
        }
        state.values.len().hash(&mut hasher);
        for group in 0..4 {
            crate::sends::is_mix(&state, group).hash(&mut hasher);
        }
        for index in 0..usize::from(live.facts.inputs) {
            if let Ok(offset) = u8::try_from(index) {
                let ch = 0x20 + offset;
                for id in [0x12_u8, 0x57, 0x5D] {
                    raw_value(&state, ch, id, 0).hash(&mut hasher);
                }
            }
        }
        hasher.finish()
    }
}
