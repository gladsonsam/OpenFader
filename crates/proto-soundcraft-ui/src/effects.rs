//! The effect slots `f.0` to `f.3`: type, settings, tempo and bypass.
use crate::link::Live;
use crate::models::{ModelFacts, ALL_MODELS, LARGE, SMALL};
use crate::wire::Value;
use crate::SoundcraftUiDriver;
use anyhow::{anyhow, ensure};
use openfader_core::{ParamValue, StripId};
use std::collections::{BTreeMap, HashMap};

/// Where a setting is kept and how its position 0..1 follows from that.
#[derive(Clone, Copy, PartialEq)]
enum Wire {
    Par(u8),
    /// The position is the square of what the mixer keeps.
    Squared(u8),
    /// Delay time in ms per second. The mixer keeps 0 for "follow the tempo".
    Time,
    /// Length of the delay as part of a note. The first choice is no note.
    Note,
    /// Milliseconds between two beats, kept in beats per minute.
    Tempo,
    On,
}

pub struct Setting {
    pub label: &'static str,
    /// Name on the page of the mixer, where that is another.
    pub native: Option<&'static str>,
    pub unit: &'static str,
    pub min: f32,
    pub max: f32,
    pub scale: &'static str,
    pub whole: bool,
    pub choices: &'static [&'static str],
    pub default: f32,
    wire: Wire,
    models: u8,
}

const fn number(
    label: &'static str,
    native: Option<&'static str>,
    (min, max, unit): (f32, f32, &'static str),
    scale: &'static str,
    default: f32,
    wire: Wire,
) -> Setting {
    Setting {
        label,
        native,
        unit,
        min,
        max,
        scale,
        whole: false,
        choices: &[],
        default,
        wire,
        models: ALL_MODELS,
    }
}

const fn choice(
    label: &'static str,
    native: Option<&'static str>,
    choices: &'static [&'static str],
    default: f32,
    wire: Wire,
) -> Setting {
    let setting = number(label, native, (0.0, 1.0, ""), "enum", default, wire);
    Setting { choices, ..setting }
}

const fn percent(
    label: &'static str,
    native: Option<&'static str>,
    default: f32,
    par: u8,
) -> Setting {
    let setting = number(
        label,
        native,
        (0.0, 100.0, "%"),
        "lin",
        default,
        Wire::Par(par),
    );
    Setting {
        whole: true,
        ..setting
    }
}

const ON: Setting = choice("Effect", None, &["Off", "On"], 1.0, Wire::On);
const LOW_PASS: (f32, f32, &str) = (400.0, 22050.0, "Hz");

const fn room(min: f32, max: f32) -> [Setting; 7] {
    [
        number("Time", None, (min, max, "ms"), "log", 0.5, Wire::Par(1)),
        percent("Treble", Some("HF"), 0.4, 2),
        percent("Bass", None, 0.5, 3),
        number("High cut", Some("LPF"), LOW_PASS, "log", 1.0, Wire::Par(4)),
        number(
            "Low cut",
            Some("HPF"),
            (20.0, 5000.0, "Hz"),
            "log",
            0.0,
            Wire::Par(5),
        ),
        Setting {
            models: LARGE,
            ..number(
                "Pre-delay",
                Some("PRE-DLY"),
                (0.0, 50.0, "ms"),
                "lin",
                0.0,
                Wire::Squared(6),
            )
        },
        ON,
    ]
}

const FREE: &str = "Free";
static NOTES: [&str; 12] = [
    FREE, "2/1", "1/1", "3/4", "2/3", "1/2", "1/3", "1/4", "1/6", "1/8", "1/16", "1/32",
];
/// What the mixer keeps for each note: half its length.
const NOTE_POSITIONS: [f64; 12] = [
    0.0,
    1.0,
    0.5,
    0.375,
    1.0 / 3.0,
    0.25,
    1.0 / 6.0,
    0.125,
    1.0 / 12.0,
    0.0625,
    0.03125,
    0.015625,
];
const BEAT_MS: (f64, f64) = (150.0, 3000.0);
/// Shortest delay time, and how many times longer the longest is.
const TIME_MS: (f64, f64) = (100.0, 10.0);

pub struct Effect {
    pub id: &'static str,
    pub label: &'static str,
    settings: &'static [Setting],
    /// What the mixer's own page starts a new effect with.
    start: [f64; 6],
    /// Slots that offer it, on the small models and on the Ui24R.
    slots: (&'static [u8], &'static [u8]),
}

static REVERB: [Setting; 7] = room(300.0, 8000.0);
static ROOM: [Setting; 7] = room(100.0, 1000.0);
static DELAY: [Setting; 6] = [
    number("Time", None, (0.0, 1000.0, "ms"), "lin", 0.0, Wire::Time),
    choice("Note", Some("DIV"), &NOTES, 2.0 / 11.0, Wire::Note),
    percent("Feedback", Some("FBACK"), 0.3, 3),
    number(
        "High cut",
        Some("LPF"),
        (20.0, 22050.0, "Hz"),
        "log",
        1.0,
        Wire::Par(4),
    ),
    number(
        "Beat",
        Some("BPM"),
        (150.0, 3000.0, "ms"),
        "lin",
        350.0 / 2850.0,
        Wire::Tempo,
    ),
    ON,
];
static CHORUS: [Setting; 4] = [
    number(
        "Detune",
        None,
        (-100.0, 100.0, "ct"),
        "lin",
        0.4,
        Wire::Par(1),
    ),
    percent("Density", None, 0.5, 2),
    number("High cut", Some("LPF"), LOW_PASS, "log", 1.0, Wire::Par(3)),
    ON,
];

/// In the order of the numbers that the mixer uses.
pub static EFFECTS: [Effect; 4] = [
    Effect {
        id: "reverb",
        label: "Reverb",
        settings: &REVERB,
        start: [0.5, 0.4, 0.5, 1.0, 0.0, 0.0],
        slots: (&[1], &[1, 2]),
    },
    Effect {
        id: "delay",
        label: "Delay",
        settings: &DELAY,
        start: [0.0, 0.5, 0.3, 1.0, 0.0, 0.0],
        slots: (&[2, 4], &[2, 3, 4]),
    },
    Effect {
        id: "chorus",
        label: "Chorus",
        settings: &CHORUS,
        start: [0.4, 0.5, 1.0, 0.0, 0.0, 0.0],
        slots: (&[3], &[3]),
    },
    Effect {
        id: "room",
        label: "Room",
        settings: &ROOM,
        start: [0.5, 0.4, 0.5, 1.0, 0.0, 0.0],
        slots: (&[4], &[4]),
    },
];

impl Effect {
    pub fn slots(&self, facts: &ModelFacts) -> &'static [u8] {
        if facts.model.bit() & SMALL != 0 {
            self.slots.0
        } else {
            self.slots.1
        }
    }

    pub fn settings<'a>(&'a self, facts: &'a ModelFacts) -> impl Iterator<Item = &'a Setting> {
        let bit = facts.model.bit();
        self.settings.iter().filter(move |s| s.models & bit != 0)
    }

    /// Place, from 0, of the first setting of this kind.
    fn place(&self, wire: Wire, facts: &ModelFacts) -> Option<usize> {
        self.settings(facts).position(|s| s.wire == wire)
    }

    pub fn switch(&self, facts: &ModelFacts) -> Option<usize> {
        self.place(Wire::On, facts)
    }

    pub fn tap(&self, facts: &ModelFacts) -> Option<usize> {
        self.place(Wire::Tempo, facts)
    }
}

pub fn setting_id(place: usize) -> String {
    format!("par{:02}", place + 1)
}

pub fn effect(index: u8, slot: Option<u8>, facts: &ModelFacts) -> Option<&'static Effect> {
    EFFECTS
        .get(usize::from(index))
        .filter(|effect| slot.is_none_or(|slot| effect.slots(facts).contains(&slot)))
}

pub fn index_of(name: &str) -> Option<u8> {
    let named = |e: &Effect| name.eq_ignore_ascii_case(e.id) || name.eq_ignore_ascii_case(e.label);
    EFFECTS.iter().position(named).map(|index| index as u8)
}

type State = HashMap<String, Value>;

fn stored(state: &State, root: &str, field: &str) -> anyhow::Result<f64> {
    match state.get(&format!("{root}.{field}")) {
        Some(Value::Number(number)) if number.is_finite() => Ok(*number),
        Some(_) => Err(anyhow!("soundcraft-ui: {root}.{field} is not a number")),
        None => Err(anyhow!("soundcraft-ui: {root}.{field} not reported")),
    }
}

fn loaded(state: &State, root: &str) -> anyhow::Result<u8> {
    let number = stored(state, root, "fxtype")?;
    (0..EFFECTS.len() as u8)
        .find(|index| f64::from(*index) == number)
        .ok_or_else(|| anyhow!("soundcraft-ui: no effect in {root}"))
}

fn time_ms(par: f64) -> f64 {
    if par <= 0.0 {
        0.0
    } else {
        TIME_MS.0 * TIME_MS.1.powf(1.0 - (1.0 - par) * (1.0 - par))
    }
}

/// Never 0, which means something else.
fn time_par(ms: f64) -> f64 {
    let along = (ms / TIME_MS.0).log(TIME_MS.1).clamp(0.0, 1.0);
    (1.0 - (1.0 - along).sqrt()).max(0.001)
}

fn read(state: &State, root: &str, wire: Wire) -> anyhow::Result<f32> {
    let par = |n: u8| {
        let value = stored(state, root, &format!("par{n}"))?;
        ensure!(
            (0.0..=1.0).contains(&value),
            "soundcraft-ui: {root}.par{n} out of range 0..1"
        );
        Ok(value)
    };
    let position = match wire {
        Wire::Par(n) => par(n)?,
        Wire::Squared(n) => par(n)?.powi(2),
        Wire::Time => time_ms(par(1)?) / 1000.0,
        Wire::Note if par(1)? > 0.0 => 0.0,
        Wire::Note => {
            let kept = par(2)?;
            let away = |place: &usize| (NOTE_POSITIONS[*place] - kept).abs();
            let last = NOTES.len() - 1;
            let near = (1..=last).min_by(|a, b| away(a).total_cmp(&away(b)));
            near.unwrap_or(last) as f64 / last as f64
        }
        Wire::Tempo => {
            let bpm = stored(state, root, "bpm")?;
            ensure!(bpm > 0.0, "soundcraft-ui: {root}.bpm out of range");
            ((60000.0 / bpm - BEAT_MS.0) / (BEAT_MS.1 - BEAT_MS.0)).clamp(0.0, 1.0)
        }
        Wire::On => {
            if stored(state, root, "bypass")? == 0.0 {
                1.0
            } else {
                0.0
            }
        }
    };
    Ok(position as f32)
}

/// The fields to write, in order, for a position 0..1.
fn plan(state: &State, root: &str, wire: Wire, to: f64) -> anyhow::Result<Vec<(String, f64)>> {
    let one = |field: String, value: f64| Ok(vec![(field, value)]);
    match wire {
        Wire::Par(n) => one(format!("par{n}"), to),
        Wire::Squared(n) => one(format!("par{n}"), to.sqrt()),
        Wire::Time if to == 0.0 => one("par1".into(), 0.0),
        Wire::Time => one("par1".into(), time_par(to * 1000.0)),
        Wire::Note => {
            let place = (to * (NOTES.len() - 1) as f64).round() as usize;
            if place > 0 {
                return Ok(vec![
                    ("par2".into(), NOTE_POSITIONS[place]),
                    ("par1".into(), 0.0),
                ]);
            }
            if stored(state, root, "par1")? > 0.0 {
                return Ok(Vec::new());
            }
            // Free needs a time. One beat is a sensible one.
            one(
                "par1".into(),
                time_par(60000.0 / stored(state, root, "bpm")?),
            )
        }
        Wire::Tempo => {
            let beat = BEAT_MS.0 + to * (BEAT_MS.1 - BEAT_MS.0);
            one("bpm".into(), (60000.0 / beat).round())
        }
        Wire::On => one("bypass".into(), if to >= 0.5 { 0.0 } else { 1.0 }),
    }
}

fn depends(wire: Wire, field: &str) -> bool {
    match wire {
        Wire::Par(n) | Wire::Squared(n) => field.strip_prefix("par") == Some(&n.to_string()),
        Wire::Time => field == "par1",
        Wire::Note => matches!(field, "par1" | "par2"),
        Wire::Tempo => field == "bpm",
        Wire::On => field == "bypass",
    }
}

/// What a changed `f.N.*` key means for the effects.
pub(crate) fn updates_for_key(
    key: &str,
    facts: &ModelFacts,
    state: &State,
) -> Vec<(StripId, String, ParamValue)> {
    let Some((root, field)) = key.rsplit_once('.') else {
        return Vec::new();
    };
    let slot = root.strip_prefix("f.").and_then(|n| n.parse::<u16>().ok());
    let Some(slot) = slot.filter(|slot| *slot < facts.fx) else {
        return Vec::new();
    };
    let slot = StripId(slot + 1);
    let Ok(index) = loaded(state, root) else {
        return Vec::new();
    };
    if field == "fxtype" {
        return vec![(slot, "_fx_type".into(), ParamValue::Float(index.into()))];
    }
    EFFECTS[usize::from(index)]
        .settings(facts)
        .enumerate()
        .filter(|(_, setting)| depends(setting.wire, field))
        .filter_map(|(place, setting)| {
            let value = read(state, root, setting.wire).ok()?;
            let id = format!("_fx_{}", setting_id(place));
            Some((slot, id, ParamValue::Float(value)))
        })
        .collect()
}

fn root(slot: u8, facts: &ModelFacts) -> anyhow::Result<String> {
    ensure!(
        (1..=facts.fx).contains(&slot.into()),
        "soundcraft-ui: effect slot {slot} out of range"
    );
    Ok(format!("f.{}", slot - 1))
}

impl SoundcraftUiDriver {
    fn write_effect(
        &self,
        live: &Live,
        root: &str,
        fields: &[(String, Value)],
    ) -> anyhow::Result<()> {
        for (field, value) in fields {
            live.write_value(&format!("{root}.{field}"), value)?;
        }
        for (field, _) in fields {
            self.announce(live, &format!("{root}.{field}"), None);
        }
        Ok(())
    }

    fn with_effects<T>(&self, run: impl FnOnce(&Live) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref();
        run(live.ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?)
    }

    pub fn effect_index(&self, slot: u8) -> anyhow::Result<u8> {
        self.with_effects(|live| loaded(&live.state(), &root(slot, live.facts)?))
    }

    pub fn effect_setting(&self, slot: u8, place: u8) -> anyhow::Result<f32> {
        self.with_effects(|live| {
            let root = root(slot, live.facts)?;
            let state = live.state();
            let effect = &EFFECTS[usize::from(loaded(&state, &root)?)];
            let setting = effect.settings(live.facts).nth(place.into());
            let setting =
                setting.ok_or_else(|| anyhow!("soundcraft-ui: no such effect setting"))?;
            read(&state, &root, setting.wire)
        })
    }

    pub fn set_effect_setting(&self, slot: u8, place: u8, position: f32) -> anyhow::Result<()> {
        ensure!(
            (0.0..=1.0).contains(&position),
            "soundcraft-ui: effect position {position} out of range 0..1"
        );
        self.with_effects(|live| {
            let root = root(slot, live.facts)?;
            let fields = {
                let state = live.state();
                let effect = &EFFECTS[usize::from(loaded(&state, &root)?)];
                let setting = effect.settings(live.facts).nth(place.into());
                let setting =
                    setting.ok_or_else(|| anyhow!("soundcraft-ui: no such effect setting"))?;
                plan(&state, &root, setting.wire, position.into())?
            };
            let fields: Vec<_> = fields
                .into_iter()
                .map(|(field, value)| (field, Value::Number(value)))
                .collect();
            self.write_effect(live, &root, &fields)
        })
    }

    pub fn set_effect_setting_by_id(
        &self,
        slot: u8,
        id: &str,
        position: f32,
    ) -> anyhow::Result<()> {
        let place = id.strip_prefix("par").and_then(|n| n.parse::<u8>().ok());
        let place = place.and_then(|n| n.checked_sub(1));
        let place = place.ok_or_else(|| anyhow!("soundcraft-ui: unknown effect setting {id:?}"))?;
        self.set_effect_setting(slot, place, position)
    }

    /// Load an effect with its saved settings. Settings that are not saved
    /// stay as they are.
    pub fn restore_effect(
        &self,
        slot: u8,
        name: &str,
        settings: &BTreeMap<String, f32>,
    ) -> anyhow::Result<()> {
        if index_of(name) != Some(self.effect_index(slot)?) {
            self.set_effect(slot, name)?;
        }
        for (id, position) in settings {
            self.set_effect_setting_by_id(slot, id, *position)?;
        }
        Ok(())
    }

    /// In the order of the mixer's own page: silent, no effect, the old
    /// preset cleared, the settings it starts with, the new effect, heard again.
    pub fn set_effect(&self, slot: u8, name: &str) -> anyhow::Result<()> {
        self.with_effects(|live| {
            let root = root(slot, live.facts)?;
            let found = index_of(name).and_then(|i| Some((i, effect(i, Some(slot), live.facts)?)));
            let (index, effect) = found.ok_or_else(|| {
                anyhow!("soundcraft-ui: effect {name:?} is not available in slot {slot}")
            })?;
            let (has_mode, has_name) = {
                let state = live.state();
                for field in ["bypass", "fxtype"] {
                    stored(&state, &root, field)?;
                }
                for n in 1..=effect.start.len() {
                    stored(&state, &root, &format!("par{n}"))?;
                }
                (
                    state.contains_key(&format!("{root}.prmod")),
                    state.contains_key(&format!("{root}.prname")),
                )
            };
            let mut fields = vec![
                ("bypass".to_string(), Value::Number(1.0)),
                ("fxtype".into(), Value::Number(-1.0)),
            ];
            if has_mode {
                fields.push(("prmod".into(), Value::Number(0.0)));
            }
            if has_name {
                fields.push(("prname".into(), Value::Text(String::new())));
            }
            let start = effect.start.iter().enumerate();
            fields.extend(start.map(|(n, value)| (format!("par{}", n + 1), Value::Number(*value))));
            fields.extend([
                ("fxtype".into(), Value::Number(f64::from(index))),
                ("bypass".into(), Value::Number(0.0)),
            ]);
            self.write_effect(live, &root, &fields)
        })
    }
}
