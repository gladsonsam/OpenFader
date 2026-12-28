//! Preamp, polarity, delay and source of the inputs.
use crate::models::{ModelFacts, UI12, UI16, UI24};
use crate::params::{self, row, Codec, ParamDef, Row};
use crate::stereo::{self, Reach};
use crate::strips::{self, Family};
use crate::wire::Value;
use crate::SoundcraftUiDriver;
use anyhow::{bail, ensure};
use openfader_core::params::{ParamDefault, ParamKind, ParamScope, SCOPES_INPUT};
use openfader_core::{ParamValue, StripId};
use std::collections::HashMap;

const INPUTS: &[Family] = &[Family::Ch, Family::Line];
const PREAMPS: &[Family] = &[Family::Ch];
pub(crate) const HI_Z: &str = "soundcraft-ui:hiz";
/// Sockets that take an instrument, from the first.
const INSTRUMENT_SOCKETS: u16 = 2;
/// Prefix of the sockets that have a preamp, where inputs can be patched.
const SOCKET: &str = "hw.";

const fn gain(min: f32, max: f32) -> Row {
    row("gain", "gain", Codec::LinearRange { min, max }, PREAMPS)
        .range(min, max)
        .at_socket()
        .reach(Reach::Own)
}

/// The names of the sockets as a person counts them.
const SOURCE: Codec = Codec::Funcs {
    decode: |value| match value {
        Value::Text(source) => {
            let socket = source
                .strip_prefix(SOCKET)
                .and_then(|n| n.parse::<u16>().ok());
            Ok(ParamValue::Text(match (socket, source.as_str()) {
                (Some(index), _) => format!("Input {}", index + 1),
                (_, other) => source_name(other).unwrap_or_else(|| other.to_string()),
            }))
        }
        Value::Number(_) => bail!("soundcraft-ui: expected text"),
    },
    encode: |_| bail!("soundcraft-ui: the source of an input is read only"),
};

/// Every other place an input can play from.
fn source_name(source: &str) -> Option<String> {
    if matches!(source, "" | "none") {
        return Some("None".into());
    }
    let (kind, number) = source.split_once('.')?;
    let number: u16 = number.parse().ok()?;
    let side = |name: &str| format!("{name} {}", if number == 0 { "L" } else { "R" });
    let count = |name: &str| format!("{name} {}", number + 1);
    Some(match kind {
        "li" if number < 2 => side("Line"),
        "li" => count("Line"),
        "pl" => side("Player"),
        "m" => side("Main"),
        "hp" => {
            let side = if number.is_multiple_of(2) { "L" } else { "R" };
            format!("Phones {} {side}", number / 2 + 1)
        }
        "a" => count("Aux"),
        "cs" => count("Cascade"),
        "ua" => count("USB"),
        "ub" => count("DAW"),
        _ => return None,
    })
}

pub static ROWS: &[Row] = &[
    row("polarity", "invert", Codec::Switch, INPUTS).reach(Reach::Own),
    row("delay_ms", "delay", Codec::Delay { max: 250.0 }, INPUTS)
        .range(0.0, 250.0)
        .models(UI24)
        .reach(Reach::Own),
    row("source", "src", SOURCE, INPUTS)
        .models(UI24)
        .reach(Reach::Own),
    gain(-6.0, 57.0).models(UI24),
    gain(-40.0, 50.0).models(UI12 | UI16),
    row("phantom", "phantom", Codec::Switch, PREAMPS)
        .at_socket()
        .reach(Reach::Own),
    row(HI_Z, "hiz", Codec::Switch, PREAMPS)
        .at_socket()
        .def(ParamDef {
            id: HI_Z,
            label: "Hi-Z",
            kind: ParamKind::Bool,
            scope: ParamScope::Channel,
            scopes: SCOPES_INPUT,
            min: 0.0,
            max: 1.0,
            unit: "",
            default: ParamDefault::Bool(false),
        }),
];

type State = HashMap<String, Value>;

/// Root and number of the preamp that an input plays.
pub(crate) fn socket(
    strip: StripId,
    facts: &ModelFacts,
    state: &State,
) -> anyhow::Result<(String, u16)> {
    if !facts.patched {
        let root = strips::root_key(strip, facts);
        return match root {
            Some(root) => Ok((root, strip.0)),
            None => bail!("soundcraft-ui: strip {} does not exist", strip.0),
        };
    }
    let source = strips::key(strip, "src", facts).and_then(|key| state.get(&key));
    let number = match source {
        Some(Value::Text(source)) => source.strip_prefix(SOCKET).and_then(|n| n.parse().ok()),
        _ => None,
    };
    match number {
        Some(number) => Ok((format!("{SOCKET}{number}"), number)),
        None => bail!("This input plays nothing that has a preamp"),
    }
}

pub(crate) fn has_socket(id: &str, strip: StripId, facts: &ModelFacts, state: &State) -> bool {
    socket(strip, facts, state).is_ok_and(|(_, number)| id != HI_Z || number < INSTRUMENT_SOCKETS)
}

/// Inputs that play this socket, for a key such as `hw.3.gain`.
pub(crate) fn players(key: &str, facts: &ModelFacts, state: &State) -> Vec<StripId> {
    let root = key.rsplit_once('.').map(|(root, _)| root);
    let plays = |strip: &StripId| {
        socket(*strip, facts, state).is_ok_and(|(own, _)| Some(own.as_str()) == root)
    };
    (0..facts.inputs).map(StripId).filter(plays).collect()
}

/// What the mixer's own page does not allow either.
pub(crate) fn check_preamp(id: &str, root: &str, on: bool, state: &State) -> anyhow::Result<()> {
    let is_on = |field: &str| {
        let value = state.get(&format!("{root}.{field}"));
        matches!(value, Some(Value::Number(number)) if *number != 0.0)
    };
    ensure!(
        !is_on("disablegain"),
        "The preamp of this input is switched off on the mixer"
    );
    ensure!(
        id != "phantom" || !on || !is_on("hiz"),
        "Switch Hi-Z off before phantom power"
    );
    ensure!(
        id != HI_Z || !on || !is_on("phantom"),
        "Switch phantom power off before Hi-Z"
    );
    Ok(())
}

impl SoundcraftUiDriver {
    /// Every strip that a change of this setting reaches.
    pub fn affected(&self, strip: StripId, param: &str) -> Vec<StripId> {
        let guard = self.link.read().unwrap();
        let Some(live) = guard.as_ref() else {
            return vec![strip];
        };
        let state = live.state();
        let mut reached = vec![strip];
        match params::lookup(param, strip, live.facts, &state) {
            Ok((row, _)) => {
                for (strip, row) in stereo::targets(row, strip, live.facts, &state) {
                    reached.push(strip);
                    let key = params::wire_key(row, row.suffix, strip, live.facts, &state);
                    if let Some(key) = key.ok().filter(|_| row.at_socket) {
                        reached.extend(players(&key, live.facts, &state));
                    }
                }
            }
            Err(_) if matches!(param, "solo" | "assign") || crate::outputs::is_paired(param) => {
                reached.extend(stereo::partner(strip, live.facts, &state));
            }
            Err(_) => {}
        }
        reached.sort_by_key(|strip| strip.0);
        reached.dedup();
        reached
    }
}
