//! Algorithm metadata and parameter lookup.
use super::*;
/// Split a single-block base table into A/B halves: pars `1..=len` bank
/// `"A"`, `len+1..=2*len` bank `"B"`. Anything else is padding (`None`).
fn dual(base: &'static [FxParamDef], par: u8) -> Option<FxParamDef> {
    let half = base.len() as u8;
    if half == 0 || par == 0 {
        return None;
    }
    let (idx, bank) = if par <= half {
        (par - 1, "A")
    } else if par <= half * 2 {
        (par - 1 - half, "B")
    } else {
        return None;
    };
    base.get(idx as usize).map(|d| FxParamDef {
        par,
        bank: Some(bank),
        ..*d
    })
}

/// Graphic-EQ def (GEQ/TEQ): band centres `1..=31`, master `Lvl` at 32.
fn geq_def(par: u8, bank: Option<&'static str>) -> Option<FxParamDef> {
    if (1..=31).contains(&par) {
        Some(FxParamDef {
            par,
            label: GEQ_BANDS[(par - 1) as usize],
            unit: "dB",
            min: "-15",
            max: "+15",
            options: None,
            inferred: false,
            preset: true,
            bank,
        })
    } else if par == 32 {
        Some(FxParamDef {
            par,
            label: "Lvl",
            unit: "dB",
            min: "-15",
            max: "+15",
            options: None,
            inferred: false,
            preset: true,
            bank,
        })
    } else {
        None
    }
}

/// Dual graphic-EQ def (GEQ2/TEQ2): A block `1..=32`, B block `33..=64`.
fn geq2_def(par: u8) -> Option<FxParamDef> {
    if (1..=32).contains(&par) {
        geq_def(par, Some("A"))
    } else if (33..=64).contains(&par) {
        geq_def(par - 32, Some("B")).map(|d| FxParamDef { par, ..d })
    } else {
        None
    }
}

/// Short display name for an effect-type index (`None` = undocumented
/// index outside the supported wire order).
/// This is the desk code (`HALL`, `DLY`, …): stable wire key, used as the
/// `caps.fx` type `id`. Human-facing UI shows [`fx_effect_full_name`].
///
/// ```
/// # use openfader_proto_xair::fx::fx_effect_name;
/// assert_eq!(fx_effect_name(0), Some("HALL"));
/// assert_eq!(fx_effect_name(60), Some("PIT"));
/// assert_eq!(fx_effect_name(15), Some("PHAS"));
/// assert_eq!(fx_effect_name(61), None);
/// ```
pub fn fx_effect_name(index: u8) -> Option<&'static str> {
    let (name, _, _) = fx_effect_meta(index)?;
    Some(name)
}

/// Full display name for an effect-type index (`None` = undocumented
/// index, same bounds as [`fx_effect_name`]).
///
/// On the XR18 FW 1.20 the type-26 MODD parameter signature matches
/// this name.
///
/// ```
/// # use openfader_proto_xair::fx::fx_effect_full_name;
/// assert_eq!(fx_effect_full_name(0), Some("Hall Reverb"));
/// assert_eq!(fx_effect_full_name(10), Some("Stereo Delay"));
/// assert_eq!(fx_effect_full_name(60), Some("Stereo Pitch Shifter"));
/// assert_eq!(fx_effect_full_name(15), Some("Stereo Phaser"));
/// ```
pub fn fx_effect_full_name(index: u8) -> Option<&'static str> {
    let (_, full, _) = fx_effect_meta(index)?;
    Some(full)
}

/// ```
/// # use openfader_proto_xair::fx::fx_param_count;
/// assert_eq!(fx_param_count(0), Some(12));
/// assert_eq!(fx_param_count(27), Some(64));
/// assert_eq!(fx_param_count(15), Some(12));
/// ```
pub fn fx_param_count(index: u8) -> Option<u8> {
    let (_, _, used) = fx_effect_meta(index)?;
    Some(used)
}

fn fx_effect_meta(index: u8) -> Option<(&'static str, &'static str, u8)> {
    match index {
        0 => Some(("HALL", "Hall Reverb", 12)),
        1 => Some(("AMBI", "Ambience", 10)),
        2 => Some(("RPLT", "Rich Plate Reverb", 16)),
        3 => Some(("ROOM", "Room Reverb", 16)),
        4 => Some(("CHAM", "Chamber Reverb", 16)),
        5 => Some(("PLAT", "Plate Reverb", 12)),
        6 => Some(("VREV", "Vintage Reverb", 10)),
        7 => Some(("VRM", "Vintage Room", 13)),
        8 => Some(("GATE", "Gated Reverb", 10)),
        9 => Some(("RVRS", "Reverse Reverb", 9)),
        10 => Some(("DLY", "Stereo Delay", 12)),
        11 => Some(("3TAP", "3-Tap Delay", 15)),
        12 => Some(("4TAP", "Rhythm Delay", 15)),
        13 => Some(("CRS", "Stereo Chorus", 11)),
        14 => Some(("FLNG", "Stereo Flanger", 12)),
        15 => Some(("PHAS", "Stereo Phaser", 12)),
        16 => Some(("DIMC", "Dimensional Chorus", 7)),
        17 => Some(("FILT", "Mood Filter", 14)),
        18 => Some(("ROTA", "Rotary Speaker", 8)),
        19 => Some(("PAN", "Tremolo / Panner", 9)),
        20 => Some(("SUB", "Suboctaver", 10)),
        21 => Some(("D/RV", "Delay + Chamber", 12)),
        22 => Some(("CR/R", "Chorus + Chamber", 12)),
        23 => Some(("FL/R", "Flanger + Chamber", 12)),
        24 => Some(("D/CR", "Delay + Chorus", 12)),
        25 => Some(("D/FL", "Delay + Flanger", 12)),
        26 => Some(("MODD", "Modulation Delay", 13)),
        27 => Some(("GEQ2", "Dual Graphic EQ", 64)),
        28 => Some(("GEQ", "Stereo Graphic EQ", 32)),
        29 => Some(("TEQ2", "Dual TruEQ", 64)),
        30 => Some(("TEQ", "Stereo TruEQ", 32)),
        31 => Some(("DES2", "Dual DeEsser", 6)),
        32 => Some(("DES", "Stereo DeEsser", 6)),
        33 => Some(("P1A", "Stereo Xtec EQ1", 11)),
        34 => Some(("P1A2", "Dual Xtec EQ1", 22)),
        35 => Some(("PQ5", "Stereo Xtec EQ5", 9)),
        36 => Some(("PQ5S", "Dual Xtec EQ5", 18)),
        37 => Some(("WAVD", "Wave Designer", 6)),
        38 => Some(("LIM", "Precision Limiter", 8)),
        39 => Some(("CMB", "Stereo Combinator", 29)),
        40 => Some(("CMB2", "Dual Combinator", 58)),
        41 => Some(("FAC", "Stereo Fair Compressor", 7)),
        42 => Some(("FAC1M", "M/S Fair Compressor", 13)),
        43 => Some(("FAC2", "Dual Fair Compressor", 14)),
        44 => Some(("LEC", "Stereo Leisure Compressor", 5)),
        45 => Some(("LEC2", "Dual Leisure Compressor", 10)),
        46 => Some(("ULC", "Stereo Ultimo Compressor", 6)),
        47 => Some(("ULC2", "Dual Ultimo Compressor", 12)),
        48 => Some(("ENH2", "Dual Enhancer", 16)),
        49 => Some(("ENH", "Stereo Enhancer", 9)),
        50 => Some(("EXC2", "Dual Exciter", 14)),
        51 => Some(("EXC", "Stereo Exciter", 7)),
        52 => Some(("IMG", "Stereo Imager", 7)),
        53 => Some(("EDI", "Edison EX1", 8)),
        54 => Some(("SON", "Sound Maxer", 8)),
        55 => Some(("AMP2", "Dual Guitar Amp", 18)),
        56 => Some(("AMP", "Stereo Guitar Amp", 9)),
        57 => Some(("DRV2", "Dual Tube Stage", 20)),
        58 => Some(("DRV", "Stereo Tube Stage", 10)),
        59 => Some(("PIT2", "Dual Pitch Shifter", 12)),
        60 => Some(("PIT", "Stereo Pitch Shifter", 6)),
        _ => None,
    }
}

/// Labeled def for 1-based `par` of effect-type `index` (`None` = padding
/// par or unknown effect — the UI hides padding and falls back to generic
/// numbered sliders for unknown types).
///
/// ```
/// # use openfader_proto_xair::fx::fx_param_def;
/// let d = fx_param_def(0, 1).unwrap();
/// assert_eq!((d.label, d.unit), ("PreDelay", "ms"));
/// assert!(fx_param_def(0, 13).is_none()); // HALL padding
/// assert!(fx_param_def(99, 1).is_none()); // unknown effect
/// ```
pub fn fx_param_def(index: u8, par: u8) -> Option<FxParamDef> {
    if par == 0 || par > PARAM_COUNT as u8 {
        return None;
    }
    // Indices follow wire order. The editor stores display records separately.
    match index {
        0 => HALL.get((par - 1) as usize).copied(),
        1 => AMBI.get((par - 1) as usize).copied(),
        2 => RPLT.get((par - 1) as usize).copied(),
        3 => ROOM.get((par - 1) as usize).copied(),
        4 => CHAM.get((par - 1) as usize).copied(),
        5 => PLAT.get((par - 1) as usize).copied(),
        6 => VREV.get((par - 1) as usize).copied(),
        7 => VRM.get((par - 1) as usize).copied(),
        8 => GATE.get((par - 1) as usize).copied(),
        9 => RVRS.get((par - 1) as usize).copied(),
        10 => DLY.get((par - 1) as usize).copied(),
        11 => TAP3.get((par - 1) as usize).copied(),
        12 => TAP4.get((par - 1) as usize).copied(),
        13 => CRS.get((par - 1) as usize).copied(),
        14 => FLNG.get((par - 1) as usize).copied(),
        15 => PHAS.get((par - 1) as usize).copied(),
        16 => DIMC.get((par - 1) as usize).copied(),
        17 => FILT.get((par - 1) as usize).copied(),
        18 => ROTA.get((par - 1) as usize).copied(),
        19 => PAN.get((par - 1) as usize).copied(),
        20 => dual(SUB5, par),
        21 => DRV_COMBO.get((par - 1) as usize).copied(),
        22 => CRR.get((par - 1) as usize).copied(),
        23 => FLR.get((par - 1) as usize).copied(),
        24 => DCR.get((par - 1) as usize).copied(),
        25 => DFL.get((par - 1) as usize).copied(),
        26 => MODD.get((par - 1) as usize).copied(),
        27 => geq2_def(par),
        28 => geq_def(par, None),
        29 => geq2_def(par),
        30 => geq_def(par, None),
        31 => DES2.get((par - 1) as usize).copied(),
        32 => DES.get((par - 1) as usize).copied(),
        33 => P1A.get((par - 1) as usize).copied(),
        34 => dual(P1A, par),
        35 => PQ5.get((par - 1) as usize).copied(),
        36 => dual(PQ5, par),
        37 => WAVD.get((par - 1) as usize).copied(),
        38 => LIM.get((par - 1) as usize).copied(),
        39 => CMB.get((par - 1) as usize).copied(),
        40 => dual(CMB, par),
        41 => FAC.get((par - 1) as usize).copied(),
        42 => FAC1M.get((par - 1) as usize).copied(),
        // Only the dual variant explicitly labels input gain in dB.
        43 => dual(FAC, par).map(|mut def| {
            if matches!(par, 2 | 9) {
                def.unit = "dB";
            }
            def
        }),
        44 => LEC.get((par - 1) as usize).copied(),
        45 => dual(LEC, par),
        46 => ULC.get((par - 1) as usize).copied(),
        47 => dual(ULC, par),
        48 => dual(ENH2, par),
        49 => ENH.get((par - 1) as usize).copied(),
        50 => dual(EXC, par),
        51 => EXC.get((par - 1) as usize).copied(),
        52 => IMG.get((par - 1) as usize).copied(),
        53 => EDI.get((par - 1) as usize).copied(),
        54 => dual(SON4, par),
        55 => dual(AMP, par),
        56 => AMP.get((par - 1) as usize).copied(),
        57 => dual(DRV, par),
        58 => DRV.get((par - 1) as usize).copied(),
        59 => PIT2.get((par - 1) as usize).copied(),
        60 => PIT.get((par - 1) as usize).copied(),
        _ => None,
    }
}

/// The parameters that turn the whole effect on and off, one per side where
/// each side has its own.
pub fn fx_switches(index: u8) -> Vec<u8> {
    let is_switch = |par: &u8| fx_param_def(index, *par).is_some_and(|def| def.label == "On");
    (1..=PARAM_COUNT as u8).filter(is_switch).collect()
}

/// Editor banks follow the registered control names. Membership describes
/// display grouping only, never propagation or hardware insert ownership.
/// A common switch (FAC1M) or the shared Mix and HiCut (PIT2) stays visible.
pub fn fx_editor_bank(index: u8, par: u8) -> Option<&'static str> {
    let def = fx_param_def(index, par)?;
    match (index, par) {
        (31, 1 | 2 | 5) | (37, 1..=3) => Some("A"),
        (31, 3 | 4 | 6) | (37, 4..=6) => Some("B"),
        (42, 2..=7) => Some("Mid"),
        (42, 8..=13) => Some("Side"),
        (59, 1..=5) => Some("1"),
        (59, 7..=11) => Some("2"),
        _ => def.bank,
    }
}

/// Distance between the two halves of a dual effect's parameters.
/// A split view alone is insufficient. DES2, FAC1M and PIT2 are not dual.
pub(crate) fn fx_link_offset(index: u8) -> Option<u8> {
    if !matches!(
        index,
        20 | 27 | 29 | 34 | 36 | 37 | 40 | 43 | 45 | 47 | 48 | 50 | 54 | 55 | 57
    ) {
        return None;
    }
    let count = fx_param_count(index)?;
    let half = count / 2;
    if half == 0 || count != half * 2 {
        return None;
    }
    for a in 1..=half {
        let b = a + half;
        let left = fx_param_def(index, a)?;
        let right = fx_param_def(index, b)?;
        if fx_editor_bank(index, a)? != "A"
            || fx_editor_bank(index, b)? != "B"
            || left.options != right.options
        {
            return None;
        }
        match (fx_position_def(index, a), fx_position_def(index, b)) {
            (Some(x), Some(y))
                if x.min == y.min
                    && x.max == y.max
                    && x.steps == y.steps
                    && x.logarithmic == y.logarithmic
                    && x.unit.unwrap_or(left.unit) == y.unit.unwrap_or(right.unit)
                    && x.precision == y.precision
                    && x.format == y.format =>
            {
                let l = x.registered_label.unwrap_or(left.label);
                let r = y.registered_label.unwrap_or(right.label);
                if l != r && l.strip_suffix('A')? != r.strip_suffix('B')? {
                    return None;
                }
            }
            (None, None) if left.options.is_some() && left.label == right.label => {}
            _ => return None,
        }
    }
    Some(half)
}

/// Effect index of a short code or a full name.
pub fn fx_effect_index(name: &str) -> Option<u8> {
    (0..=super::FX_TYPE_MAX)
        .find(|&i| fx_effect_name(i) == Some(name) || fx_effect_full_name(i) == Some(name))
}
