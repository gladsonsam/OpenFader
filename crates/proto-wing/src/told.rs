//! Which settings a message from the mixer tells.
use crate::mapping::{self, mapping, root, Mapping, STRIPS};
use openfader_core::StripId;
use std::{collections::HashMap, sync::OnceLock};

pub(crate) type Told = HashMap<String, Vec<(StripId, &'static str, Mapping)>>;

/// The settings that a message to each address tells. The foreground query
/// path performs model checks. Only unambiguous, model-independent events
/// enter the push plane. Built once, because every reply is looked up here.
pub(crate) fn told_by_address(firmware: &str) -> &'static Told {
    static TABLES: [OnceLock<Told>; 2] = [OnceLock::new(), OnceLock::new()];
    let legacy = crate::catalogue::has_legacy_dynamics_selectors(firmware);
    TABLES[usize::from(legacy)].get_or_init(|| {
        let mut told = Told::new();
        for strip in (0..STRIPS as u16).map(StripId) {
            let Ok((r, _)) = root(strip) else {
                continue;
            };
            let own = format!("{r}/");
            for &id in crate::catalogue::capabilities_for(firmware) {
                let Some(m) = mapping::shown(strip, id).or_else(|| mapping(strip, id).ok()) else {
                    continue;
                };
                if m.model.is_none() && m.path.starts_with(&own) {
                    told.entry(m.path.clone()).or_default().push((strip, id, m));
                }
            }
        }
        told
    })
}
