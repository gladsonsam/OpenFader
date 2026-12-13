//! DL32S-only requested list geometry. Sample k maps to requested address k;
//! pushed `start == 1` is the list ID, never an absolute meter address.
//!
//! Source: hardware decoding report 2026-10-27 (DL32S).
//! Observed getters give
//! Return IN 258+4r, FX SEND 266+f, FX return PREFADER L/R 270+2f/271+2f,
//! Subgroup OUT 278+4s, LR OUT 302/303, Aux OUT 310+4a. The accompanying
//! 73 passive explicit-116-word frames corroborate list ordering and raw
//! f32 decoding, not physical output calibration or post-fader tap timing.
//! This 62-word grouping is our product list, not a vendor canonical list.

pub const INPUT_COUNT: usize = 32;
pub const RETURN_OFFSET: usize = INPUT_COUNT;
pub const RETURN_COUNT: usize = 2;
pub const FX_SEND_OFFSET: usize = RETURN_OFFSET + RETURN_COUNT;
pub const FX_COUNT: usize = 4;
pub const AUX_OFFSET: usize = FX_SEND_OFFSET + FX_COUNT;
pub const AUX_COUNT: usize = 8;
pub const FX_RETURN_OFFSET: usize = AUX_OFFSET + AUX_COUNT;
pub const STEREO_WIDTH: usize = 2;
pub const SUBGROUP_OFFSET: usize = FX_RETURN_OFFSET + FX_COUNT * STEREO_WIDTH;
pub const SUBGROUP_COUNT: usize = 6;
pub const MAIN_OFFSET: usize = SUBGROUP_OFFSET + SUBGROUP_COUNT;
pub const STRIP_COUNT: usize = MAIN_OFFSET + STEREO_WIDTH;
pub const RTA_OFFSET: usize = STRIP_COUNT;
pub const RTA_BIN_COUNT: usize = 31;
pub const RTA_FRAME_LEN: usize = RTA_OFFSET + RTA_BIN_COUNT;
pub const DYNAMICS_OFFSET: usize = RTA_FRAME_LEN;
pub const DYNAMICS_WIDTH: usize = 6;
pub const DYNAMICS_FRAME_LEN: usize = DYNAMICS_OFFSET + INPUT_COUNT * DYNAMICS_WIDTH;
pub const OUTPUT_GR_OFFSET: usize = DYNAMICS_FRAME_LEN;
pub const SUBGROUP_GR_OFFSET: usize = OUTPUT_GR_OFFSET + AUX_COUNT;
pub const MAIN_GR_OFFSET: usize = SUBGROUP_GR_OFFSET + SUBGROUP_COUNT;
pub const OUTPUT_GR_COUNT: usize = AUX_COUNT + SUBGROUP_COUNT + STEREO_WIDTH;
pub const OUTPUT_GR_FRAME_LEN: usize = OUTPUT_GR_OFFSET + OUTPUT_GR_COUNT;
pub const OUTPUT_GR_ADDRESSES: [i32; OUTPUT_GR_COUNT] = output_gr_addresses();
/// Return compressor IN/positive GR/OUT appended after the unchanged output GR prefix.
/// Native parameter-dependent evidence identifies both Return1/2 triplets;
/// it does not calibrate their acoustic level or imply FX-return processors.
pub const RETURN_COMP_OFFSET: usize = OUTPUT_GR_FRAME_LEN;
pub const RETURN_COMP_WIDTH: usize = 3;
pub const RETURN_COMP_FRAME_LEN: usize = RETURN_COMP_OFFSET + RETURN_COUNT * RETURN_COMP_WIDTH;
pub const RETURN_COMP_ADDRESSES: [i32; RETURN_COUNT * RETURN_COMP_WIDTH] =
    [259, 260, 261, 263, 264, 265];
pub const LEGACY_FRAME_LEN: usize = 60;

/// Exact shapes produced by our explicit lists; legacy only supports input IN.
pub fn is_explicit_shape(len: usize) -> bool {
    matches!(
        len,
        STRIP_COUNT
            | RTA_FRAME_LEN
            | DYNAMICS_FRAME_LEN
            | OUTPUT_GR_FRAME_LEN
            | RETURN_COMP_FRAME_LEN
    )
}

pub const STRIP_ADDRESSES: [i32; STRIP_COUNT] = strip_addresses();

/// Write `count` addresses `base + stride * k` starting at `a[offset]`.
const fn fill<const N: usize>(
    mut a: [i32; N],
    offset: usize,
    count: usize,
    base: i32,
    stride: i32,
) -> [i32; N] {
    let mut k = 0;
    while k < count {
        a[offset + k] = base + stride * k as i32;
        k += 1;
    }
    a
}

const fn strip_addresses() -> [i32; STRIP_COUNT] {
    let a = fill([0; STRIP_COUNT], 0, INPUT_COUNT, 34, 7);
    let a = fill(a, RETURN_OFFSET, RETURN_COUNT, 258, 4);
    let a = fill(a, FX_SEND_OFFSET, FX_COUNT, 266, 1);
    let a = fill(a, AUX_OFFSET, AUX_COUNT, 310, 4);
    let a = fill(a, FX_RETURN_OFFSET, FX_COUNT * STEREO_WIDTH, 270, 1);
    let a = fill(a, SUBGROUP_OFFSET, SUBGROUP_COUNT, 278, 4);
    fill(a, MAIN_OFFSET, STEREO_WIDTH, 302, 1)
}

// Native COMP_GR getters, in provider order: Aux, Subgroup, Main L/R.
const fn output_gr_addresses() -> [i32; OUTPUT_GR_COUNT] {
    let a = fill([0; OUTPUT_GR_COUNT], 0, AUX_COUNT, 312, 4);
    let a = fill(a, AUX_COUNT, SUBGROUP_COUNT, 280, 4);
    fill(a, AUX_COUNT + SUBGROUP_COUNT, STEREO_WIDTH, 306, 1)
}
