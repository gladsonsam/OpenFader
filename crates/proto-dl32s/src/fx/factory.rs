//! Functional factory values only. Source provenance is recorded beside data.
//! No native UI assets, code, UUIDs, defaults or inactive words are included.
pub(crate) fn presets() -> Vec<openfader_core::fx::FxFactoryPreset> {
    let rows: Vec<openfader_core::fx::FxFactoryPreset> =
        serde_json::from_str(include_str!("factory.json")).expect("embedded FX catalogue");
    rows.into_iter()
        .filter(|row| {
            openfader_core::fx::dl32s::algorithm(row.values.algorithm).is_some_and(|schema| {
                row.values.parameters.len() == schema.fields.len()
                    && schema.fields.iter().all(|f| {
                        row.values
                            .parameters
                            .get(f.id)
                            .is_some_and(|v| f.encode(*v).is_some())
                    })
            })
        })
        .collect()
}
