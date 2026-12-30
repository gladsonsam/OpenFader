//! Measured effect types and parameters of the Qu. The pad connection owns the
//! records; this table gives their names and scales.

use crate::pad::{Pad, FX_UNITS};
use crate::QuDriver;
use anyhow::ensure;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

/// The first factory preset of each effect type.
const FIRST_PRESET: [(u8, u8); 12] = [
    (0, 27), (2, 32), (3, 4), (4, 22), (5, 60), (7, 28),
    (8, 9), (9, 0), (10, 12), (12, 68), (14, 70), (16, 80),
];

/// Effect type values measured on a Qu-SB with firmware 1.97.
pub(crate) const TYPES: &[(u8, &str)] = &[
    (0, "None"),
    (2, "Reverb: Classic"),
    (3, "Reverb: Hall"),
    (4, "Reverb: EMT"),
    (5, "Reverb: Room"),
    (7, "Flanger"),
    (8, "Chorus"),
    (9, "ADT Doubler"),
    (10, "Delay"),
    (12, "Symphonic Chorus"),
    (14, "Gated Verb"),
    (16, "Phaser"),
];

#[derive(Clone, Copy)]
pub(crate) enum Scale {
    Hz,
    Time,
    Db,
    Num { per: u8, whole: bool },
    Bool,
    Enum(&'static [&'static str]),
}

pub(crate) struct ParamDef {
    pub type_id: u8,
    pub slot: u8,
    pub label: &'static str,
    pub scale: Scale,
    pub lo: u16,
    pub hi: u16,
    pub unit: &'static str,
}

fn hz(type_id: u8, slot: u8, label: &'static str, lo: u16, hi: u16) -> ParamDef {
    ParamDef { type_id, slot, label, scale: Scale::Hz, lo, hi, unit: "Hz" }
}

fn time(type_id: u8, slot: u8, label: &'static str, lo: u16, hi: u16) -> ParamDef {
    ParamDef { type_id, slot, label, scale: Scale::Time, lo, hi, unit: "ms" }
}

fn db(type_id: u8, slot: u8, label: &'static str, lo: u16, hi: u16) -> ParamDef {
    ParamDef { type_id, slot, label, scale: Scale::Db, lo, hi, unit: "dB" }
}

fn num(type_id: u8, slot: u8, label: &'static str, lo: u16, hi: u16, unit: &'static str, whole: bool) -> ParamDef {
    ParamDef { type_id, slot, label, scale: Scale::Num { per: 16, whole }, lo, hi, unit }
}

fn switch(type_id: u8, slot: u8, label: &'static str) -> ParamDef {
    ParamDef { type_id, slot, label, scale: Scale::Bool, lo: 0x8000, hi: 0x8010, unit: "" }
}

fn choice(type_id: u8, slot: u8, label: &'static str, options: &'static [&'static str]) -> ParamDef {
    choice_at(type_id, slot, label, 0x8000, options)
}

fn choice_at(type_id: u8, slot: u8, label: &'static str, lo: u16, options: &'static [&'static str]) -> ParamDef {
    let hi = lo + 16 * (options.len() as u16).saturating_sub(1);
    ParamDef { type_id, slot, label, scale: Scale::Enum(options), lo, hi, unit: "" }
}

fn reverb(type_id: u8) -> Vec<ParamDef> {
    let mut out = Vec::new();
    let db_min = 0x5800;
    let db_max = 0x8000;
    if type_id == 4 {
        out.push(num(type_id, 8, "Decay Delay", 0x8000, 0x8280, "ms", true));
    } else {
        out.push(num(type_id, 6, "Diffusion", 0x8000, 0x8140, "", true));
        out.push(num(type_id, 7, "Size", 0x8010, 0x80A0, "", true));
        if type_id == 2 {
            out.push(num(type_id, 8, "Shape", 0x8010, 0x8140, "", true));
        }
        out.push(num(type_id, 9, "Ref Detail", 0x8000, 0x8140, "", true));
    }
    out.push(num(type_id, 2, "Predelay", 0x8000, 0x8AA0, "ms", true));
    let (lo, hi) = if type_id == 4 { (0x8260, 0x9AD6) } else { (0x745E, 0xA2E9) };
    out.push(time(type_id, 3, "Decay Time", lo, hi));
    out.push(hz(type_id, 4, "HF Decay", 0xA162, 0xDD2E));
    out.push(ParamDef { type_id, slot: 5, label: "HF Slope", scale: Scale::Num { per: 16, whole: false }, lo: 0x8010, hi: 0x80A0, unit: "" });
    out.push(hz(type_id, 0, "LF Cut", 0x29AA, 0x7797));
    out.push(hz(type_id, 1, "HF Cut", 0xA162, 0xDD2E));
    out.push(num(type_id, 10, "Echo 1", 0x8140, 0x8AA0, "ms", true));
    out.push(db(type_id, 11, "Echo 1 Level", db_min, db_max));
    out.push(num(type_id, 12, "Echo 2", 0x8140, 0x8AA0, "ms", true));
    out.push(db(type_id, 13, "Echo 2 Level", db_min, db_max));
    out.push(num(type_id, 14, "Body Diffusion", 0x8000, 0x8140, "", true));
    out.push(num(type_id, 15, "Tail Diffusion", 0x8000, 0x8140, "", true));
    out.push(num(type_id, 16, "Mod Depth", 0x8010, 0x8140, "", true));
    out.push(num(type_id, 17, "Mod Speed", 0x8010, 0x8140, "", true));
    out.push(ParamDef { type_id, slot: 18, label: "LF Decay", scale: Scale::Num { per: 16, whole: false }, lo: 0x7F60, hi: 0x8050, unit: "" });
    out.push(hz(type_id, 19, "LF XOver", 0x29CB, 0x8F63));
    out.push(ParamDef { type_id, slot: 20, label: "Colour", scale: Scale::Num { per: 16, whole: false }, lo: 0x7F60, hi: 0x8050, unit: "" });
    out.push(hz(type_id, 21, "Colour Freq", 0x7D62, 0xD5B5));
    out.push(db(type_id, 22, "Ref Level", db_min, db_max));
    out.push(db(type_id, 23, "Decay Level", db_min, db_max));
    out
}

fn build() -> Vec<ParamDef> {
    let mut out = Vec::new();
    for type_id in [2_u8, 3, 4, 5] {
        out.extend(reverb(type_id));
    }
    out.extend([
        choice(7, 0, "LFO", &["Sine", "Rect", "Inv rect", "Triangle", "Manual"]),
        switch(7, 1, "Stereo Split"),
        num(7, 2, "Speed", 0x8010, 0x8140, "", true),
        ParamDef { type_id: 7, slot: 12, label: "Manual", scale: Scale::Num { per: 64, whole: false }, lo: 0, hi: 256, unit: "" },
        num(7, 3, "Depth", 0x8010, 0x8140, "", true),
        switch(7, 4, "Stereo Spread"),
        num(7, 5, "Regenerate", 0x8010, 0x8140, "", true),
        choice_at(7, 11, "Emulation", 0x8010, &["Ambient", "Vintage", "Wild"]),
        choice(8, 0, "LFO", &["Sine", "Rect"]),
        choice(8, 1, "LFO Stereo", &["Mono", "Split"]),
        num(8, 2, "Rate", 0x8010, 0x8140, "", true),
        num(8, 3, "Depth", 0x8010, 0x8140, "", true),
        choice(8, 4, "Width", &["Mono", "Wide"]),
        choice(8, 5, "Voices", &["Mono", "Multi"]),
        num(8, 8, "Pan Speed", 0x8010, 0x8140, "", true),
        db(8, 9, "Pan Depth", 0x8000, 0x9400),
        choice(9, 6, "Tracks", &["Double", "Quad"]),
        num(9, 5, "Separation", 0x8010, 0x8140, "", true),
        num(9, 3, "Thickness", 0x8010, 0x8140, "", true),
        switch(9, 4, "Wide"),
        num(9, 7, "Speed", 0x8010, 0x8140, "", true),
        db(9, 8, "Depth", 0x8000, 0x9400),
        time(10, 5, "Left", 0x5616, 0x8EBF),
        time(10, 7, "Right", 0x5616, 0x8EBF),
        switch(10, 6, "Link"),
        num(10, 8, "Feedback", 0x8010, 0x8140, "", true),
        num(10, 9, "Width", 0x8010, 0x8140, "", true),
        switch(10, 4, "Scatter"),
        hz(10, 0, "HPF In", 0x29CB, 0xC562),
        hz(10, 1, "LPF In", 0x7797, 0xDD2E),
        hz(10, 2, "FB Freq", 0x8F63, 0xDD2E),
        num(10, 3, "FB Slope", 0x8010, 0x80A0, "", true),
        num(12, 2, "Frequency", 0x8010, 0x8140, "", true),
        num(12, 3, "Depth", 0x8010, 0x8140, "", true),
        choice(14, 1, "Pattern", &["Classic", "Panner", "Powerbox"]),
        choice(14, 5, "Width", &["Mono", "Stereo", "Wide"]),
        num(14, 0, "Predelay", 0x8000, 0x8AA0, "ms", true),
        num(14, 2, "Attack", 0x8000, 0x9F40, "ms", true),
        num(14, 3, "Hold", 0x8000, 0x9F40, "ms", true),
        num(14, 4, "Release", 0x8000, 0x9F40, "ms", true),
        num(14, 6, "Diffusion", 0x8000, 0x80A0, "", true),
        hz(14, 7, "Lo Cut", 0x29AA, 0xBDE9),
        hz(14, 8, "Hi Cut", 0x7797, 0xDD2E),
        choice_at(16, 13, "Phasing Stages", 0x8010, &["2", "4", "6", "8", "10", "12"]),
        choice_at(16, 12, "Resonant Stages", 0x8010, &["2", "4", "6", "8", "10", "12"]),
        choice(16, 0, "LFO", &["Sine", "Rect", "Inv rect", "Triangle"]),
        choice(16, 1, "Stereo", &["Mono", "Split"]),
        num(16, 2, "Rate", 0x8010, 0x8140, "", true),
        num(16, 14, "Depth", 0x8000, 0xA000, "", true),
        num(16, 15, "Offset", 0x8030, 0x9680, "", true),
        num(16, 7, "Mix Resonance", 0x8010, 0x8140, "", true),
    ]);
    out
}

static DEFS: OnceLock<Vec<ParamDef>> = OnceLock::new();
static NAMES: OnceLock<Mutex<BTreeMap<u8, &'static str>>> = OnceLock::new();

pub(crate) fn defs() -> &'static [ParamDef] {
    DEFS.get_or_init(build)
}

/// Name for a measured type, or its number for another one.
pub fn name(index: u8) -> &'static str {
    if let Some((_, label)) = TYPES.iter().find(|(value, _)| *value == index) {
        return label;
    }
    let names = NAMES.get_or_init(|| Mutex::new(BTreeMap::new()));
    let mut map = names.lock().unwrap();
    if let Some(label) = map.get(&index) {
        return label;
    }
    let label: &'static str = Box::leak(format!("Type {index}").into_boxed_str());
    map.insert(index, label);
    label
}

pub fn index(name: &str) -> Option<u8> {
    let wanted = name.trim();
    if let Some((value, _)) = TYPES.iter().find(|(_, label)| label.eq_ignore_ascii_case(wanted)) {
        return Some(*value);
    }
    wanted.strip_prefix("Type ").and_then(|text| text.parse::<u8>().ok())
}

pub fn param_count(index: u8) -> usize {
    defs().iter().filter(|def| def.type_id == index).count()
}

fn def_at(type_id: u8, index: u8) -> Option<&'static ParamDef> {
    let mut found: Vec<&'static ParamDef> = defs()
        .iter()
        .filter(|def| def.type_id == type_id)
        .collect();
    found.sort_unstable_by_key(|def| def.slot);
    found.get(usize::from(index)).copied()
}

pub fn param_count_for_slot(slot: u8, index: u8) -> usize {
    if !(1..=FX_UNITS as u8).contains(&slot) { 0 } else { param_count(index) }
}

fn word_hz(word: u16) -> f32 {
    20.0 * 10_f32.powf((f32::from(word) - 10_699.0) / 15_307.7)
}

fn word_time(word: u16) -> f32 {
    10_f32.powf((f32::from(word) - 17_876.6) / 5_957.07)
}

pub struct CapsParam {
    pub id: String,
    pub label: &'static str,
    pub unit: String,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub scale: &'static str,
    pub whole: bool,
    pub choices: Vec<String>,
}

pub struct CapsType {
    pub number: u32,
    pub id: String,
    pub label: String,
    pub params: Vec<CapsParam>,
}

fn caps_param(def: &ParamDef, place: usize) -> CapsParam {
    let id = format!("par{:02}", place + 1);
    let mut param = CapsParam {
        id,
        label: def.label,
        unit: def.unit.to_string(),
        min: 0.0,
        max: 1.0,
        default: 0.0,
        scale: "lin",
        whole: false,
        choices: Vec::new(),
    };
    match def.scale {
        Scale::Hz => {
            param.min = word_hz(def.lo);
            param.max = word_hz(def.hi);
            param.unit = "Hz".to_string();
            param.scale = "log";
        }
        Scale::Time => {
            param.min = word_time(def.lo);
            param.max = word_time(def.hi);
            param.unit = "ms".to_string();
            param.scale = "log";
        }
        Scale::Db => {
            param.min = -40.0;
            param.max = -40.0 + f32::from(def.hi - def.lo) / 256.0;
            param.unit = "dB".to_string();
        }
        Scale::Num { per, whole } => {
            let per = f32::from(per);
            let lo = f32::from(def.lo);
            param.min = if def.lo >= 0x7000 { (lo - 32_768.0) / per } else { lo / per };
            param.max = param.min + f32::from(def.hi - def.lo) / per;
            param.whole = whole;
        }
        Scale::Bool => {
            param.scale = "enum";
            param.choices = vec!["Off".to_string(), "On".to_string()];
        }
        Scale::Enum(options) => {
            param.scale = "enum";
            param.choices = options.iter().map(|option| (*option).to_string()).collect();
        }
    }
    param
}

pub fn caps() -> Vec<CapsType> {
    TYPES
        .iter()
        .map(|(value, label)| {
            let mut found: Vec<&ParamDef> = defs()
                .iter()
                .filter(|def| def.type_id == *value)
                .collect();
            found.sort_unstable_by_key(|def| def.slot);
            let params = found
                .into_iter()
                .enumerate()
                .map(|(place, def)| caps_param(def, place))
                .collect();
            CapsType {
                number: u32::from(*value),
                id: (*label).to_string(),
                label: (*label).to_string(),
                params,
            }
        })
        .collect()
}

fn normalized(def: &ParamDef, word: u16) -> f32 {
    match def.scale {
        Scale::Bool => {
            if word > def.lo { 1.0 } else { 0.0 }
        }
        Scale::Enum(options) => {
            let count = options.len();
            if count <= 1 {
                return 0.0;
            }
            let offset = word.saturating_sub(def.lo);
            let step = (u32::from(offset) + 8) / 16;
            (step.min(count as u32 - 1) as f32) / (count as f32 - 1.0)
        }
        _ => {
            let span = f32::from(def.hi.saturating_sub(def.lo));
            if span <= 0.0 {
                0.0
            } else {
                ((f32::from(word) - f32::from(def.lo)) / span).clamp(0.0, 1.0)
            }
        }
    }
}

fn word_for(def: &ParamDef, value: f32) -> anyhow::Result<u16> {
    ensure!(
        value.is_finite() && (0.0..=1.0).contains(&value),
        "qu: effect value {value} out of range 0..1"
    );
    let word = match def.scale {
        Scale::Bool => if value >= 0.5 { def.hi } else { def.lo },
        Scale::Enum(options) => {
            let last = options.len().saturating_sub(1) as f32;
            let index = (value * last).round() as u16;
            def.lo + 16 * index.min(options.len().saturating_sub(1) as u16)
        }
        _ => {
            let span = f32::from(def.hi.saturating_sub(def.lo));
            let offset = (value * span).round().clamp(0.0, span) as u16;
            def.lo.saturating_add(offset)
        }
    };
    Ok(word)
}

pub(crate) fn param_index(id: &str) -> Option<u8> {
    id.strip_prefix("par")?.parse::<u8>().ok()?.checked_sub(1)
}

impl QuDriver {
    pub fn fx_available(&self) -> bool {
        self.pad().is_some_and(|pad| pad.ready())
    }

    pub fn fx_slot_count(&self) -> usize {
        if self.fx_available() { FX_UNITS } else { 0 }
    }

    pub fn fx_type_at(&self, slot: u8) -> Option<u8> {
        let pad = self.pad()?;
        let unit = usize::from(slot).checked_sub(1)?;
        pad.fx_record(unit).map(|record| record.type_id)
    }

    pub fn fx_read_param(&self, slot: u8, param: u8, effect: Option<u8>) -> anyhow::Result<f32> {
        let pad = self.pad().ok_or_else(|| anyhow::anyhow!("qu: not connected"))?;
        let unit = usize::from(slot)
            .checked_sub(1)
            .filter(|unit| *unit < FX_UNITS)
            .ok_or_else(|| anyhow::anyhow!("qu: effect {slot} out of range"))?;
        let record = pad
            .fx_record(unit)
            .ok_or_else(|| anyhow::anyhow!("qu: effect {slot} not reported"))?;
        if let Some(effect) = effect {
            ensure!(record.type_id == effect, "qu: effect {slot} changed");
        }
        let def = def_at(record.type_id, param)
            .ok_or_else(|| anyhow::anyhow!("qu: effect parameter {} was not measured", u16::from(param) + 1))?;
        let word = record
            .params
            .get(usize::from(def.slot))
            .copied()
            .ok_or_else(|| anyhow::anyhow!("qu: effect parameter {} out of range", u16::from(def.slot) + 1))?;
        Ok(normalized(def, word))
    }

    /// The mixer changes an effect by loading a preset of it.
    pub async fn fx_set_type(&self, slot: u8, name: &str) -> anyhow::Result<()> {
        let (type_id, preset) = index(name)
            .and_then(|id| FIRST_PRESET.into_iter().find(|(kind, _)| *kind == id))
            .ok_or_else(|| anyhow::anyhow!("qu: unknown effect {name:?}"))?;
        let (pad, unit) = self.fx_writable(slot)?;
        pad.recall_fx(unit, preset, type_id).await
    }

    fn fx_writable(&self, slot: u8) -> anyhow::Result<(Arc<Pad>, usize)> {
        let pad = self
            .pad()
            .filter(|pad| pad.ready())
            .ok_or_else(|| anyhow::anyhow!("qu: the extra connection is not available"))?;
        let guard = self.link.read().unwrap();
        guard.as_ref().ok_or_else(|| anyhow::anyhow!("qu: not connected"))?.admit_write()?;
        let unit = usize::from(slot)
            .checked_sub(1)
            .filter(|unit| *unit < FX_UNITS)
            .ok_or_else(|| anyhow::anyhow!("qu: effect {slot} out of range"))?;
        Ok((pad, unit))
    }

    pub async fn fx_write_param(&self, slot: u8, id: &str, value: f32) -> anyhow::Result<()> {
        let param = param_index(id).ok_or_else(|| anyhow::anyhow!("qu: unknown effect parameter {id:?}"))?;
        let (pad, unit) = self.fx_writable(slot)?;
        let record = pad
            .fx_record(unit)
            .ok_or_else(|| anyhow::anyhow!("qu: effect {slot} not reported"))?;
        let def = def_at(record.type_id, param)
            .ok_or_else(|| anyhow::anyhow!("qu: effect parameter {} was not measured and is read only", u16::from(param) + 1))?;
        let word = word_for(def, value)?;
        pad.write_fx(unit, def.slot, word)?;
        Ok(())
    }
}
