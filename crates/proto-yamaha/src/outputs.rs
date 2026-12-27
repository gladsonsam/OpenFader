//! Processing of the DM3 mixes and matrices.

use crate::models::{self, ModelFacts};
use crate::params::{row, Address, Codec, Row, YPositions};

const BANDS: YPositions = YPositions::Range(0, 3);

pub static ROWS: &[Row] = &[
    row(
        "_mix_eq_on",
        Address::Fixed("MIXER:Current/Mix/PEQ/On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM3)
    .internal()
    .later(),
    row(
        "_mix_hpf_on",
        Address::Fixed("MIXER:Current/Mix/HPF/On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM3)
    .internal()
    .later(),
    row(
        "_mix_lpf_on",
        Address::Fixed("MIXER:Current/Mix/LPF/On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM3)
    .internal()
    .later(),
    row(
        "_mix_eq_freq",
        Address::Fixed("MIXER:Current/Mix/PEQ/Band/Freq"),
        Codec::Freq,
        &[],
    )
    .models(models::DM3)
    .internal()
    .y(BANDS)
    .later(),
    row(
        "_mix_eq_gain",
        Address::Fixed("MIXER:Current/Mix/PEQ/Band/Gain"),
        Codec::EqGain,
        &[],
    )
    .models(models::DM3)
    .internal()
    .y(BANDS)
    .later(),
    row(
        "_mix_eq_q",
        Address::Fixed("MIXER:Current/Mix/PEQ/Band/Q"),
        Codec::EqQ,
        &[],
    )
    .models(models::DM3)
    .internal()
    .y(BANDS)
    .later(),
    row(
        "_mix_eq_type",
        Address::Fixed("MIXER:Current/Mix/PEQ/Band/Type"),
        Codec::EqType,
        &[],
    )
    .models(models::DM3)
    .internal()
    .y(BANDS)
    .later(),
    row(
        "_mtx_eq_on",
        Address::Fixed("MIXER:Current/Mtrx/PEQ/On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM3)
    .internal()
    .later(),
    row(
        "_mtx_hpf_on",
        Address::Fixed("MIXER:Current/Mtrx/HPF/On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM3)
    .internal()
    .later(),
    row(
        "_mtx_lpf_on",
        Address::Fixed("MIXER:Current/Mtrx/LPF/On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM3)
    .internal()
    .later(),
    row(
        "_mtx_eq_freq",
        Address::Fixed("MIXER:Current/Mtrx/PEQ/Band/Freq"),
        Codec::Freq,
        &[],
    )
    .models(models::DM3)
    .internal()
    .y(BANDS)
    .later(),
    row(
        "_mtx_eq_gain",
        Address::Fixed("MIXER:Current/Mtrx/PEQ/Band/Gain"),
        Codec::EqGain,
        &[],
    )
    .models(models::DM3)
    .internal()
    .y(BANDS)
    .later(),
    row(
        "_mtx_eq_q",
        Address::Fixed("MIXER:Current/Mtrx/PEQ/Band/Q"),
        Codec::EqQ,
        &[],
    )
    .models(models::DM3)
    .internal()
    .y(BANDS)
    .later(),
    row(
        "_mtx_eq_type",
        Address::Fixed("MIXER:Current/Mtrx/PEQ/Band/Type"),
        Codec::EqType,
        &[],
    )
    .models(models::DM3)
    .internal()
    .y(BANDS)
    .later(),
];

fn x_count(facts: &ModelFacts, row: &Row) -> Option<u16> {
    let Address::Fixed(address) = row.address else {
        return None;
    };
    if address.starts_with("MIXER:Current/Mix/") {
        Some(facts.mono_mixes + facts.stereo_mixes)
    } else if address.starts_with("MIXER:Current/Mtrx/") {
        Some(facts.matrices)
    } else {
        None
    }
}

pub(crate) fn positions(facts: &ModelFacts, row: &Row) -> Option<Vec<u16>> {
    x_count(facts, row).map(|count| (0..count).collect())
}

pub(crate) fn valid_position(facts: &ModelFacts, row: &Row, x: u16, y: u16) -> bool {
    row.y.contains(y) && x_count(facts, row).is_some_and(|count| x < count)
}
