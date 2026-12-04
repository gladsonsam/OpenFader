//! Native Master Fader reset recipes; see reset-provenance.md.
//! Sparse source-domain words only. Selector None is appended by the writer.
pub(super) fn words(algorithm: u32) -> Option<Vec<(usize, u32)>> {
    match algorithm {
        2 => Some(
            [
                0.0_f32, 2.0, 5.0, 20000.0, 20000.0, 0.0, 0.0, 0.0, 0.5, 20000.0, 1.0, 20.0,
            ]
            .into_iter()
            .enumerate()
            .map(|(index, value)| (index + 2, value.to_bits()))
            .collect(),
        ),
        12 => Some(vec![
            (1, 1),
            (2, 250.0_f32.to_bits()),
            (3, 250.0_f32.to_bits()),
            (4, 20.0_f32.to_bits()),
            (5, 20000.0_f32.to_bits()),
        ]),
        _ => None,
    }
}
