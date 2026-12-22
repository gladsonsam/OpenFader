//! Functional factory values only. Source provenance is recorded beside data.
//! No native UI assets, code, UUIDs, defaults or inactive words are included.
/// Parsed and checked once; callers sample this on every meter tick.
static PRESETS: std::sync::LazyLock<Vec<openfader_core::fx::FxFactoryPreset>> =
    std::sync::LazyLock::new(load);

pub(crate) fn presets() -> Vec<openfader_core::fx::FxFactoryPreset> {
    PRESETS.clone()
}

fn load() -> Vec<openfader_core::fx::FxFactoryPreset> {
    let rows: Vec<openfader_core::fx::FxFactoryPreset> =
        serde_json::from_str(include_str!("factory.json")).unwrap_or_default();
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
