//! DL32S global wire type 2 controls, desk-verified.
//! This is a static table, not new hardware proof. PARAM is wire type 5;
//! the transport's historical MUTE_GROUP constant also names the global bank.
use crate::Dl32sDriver;
use openfader_core::destinations::{DestinationControl, DestinationValue};
use openfader_core::shared_controls::{log_law, MonitorPage, Part};
use openfader_transport::mackie::{MackieSession, REQUEST_TIMEOUT, VALUE_TYPE_MUTE_GROUP};
use std::{
    collections::BTreeMap,
    sync::{atomic::Ordering, OnceLock},
};

/// How the travel of a slider on the page maps to a level. The mixer gets the
/// level itself.
const LEVEL: &[(f32, f32)] = &[
    (0., -120.),
    (0.0625, -60.),
    (0.25, -30.),
    (0.5, -10.),
    (1., 10.),
];
const SIGNAL_LEVEL: &[(f32, f32)] = &[(0., -120.), (0.0625, -60.), (0.5, -20.), (1., 0.)];

/// Which settings belong to the monitor, the talkback and the oscillator. Solo
/// stays with the settings of the mixer, as solo in place changes the main mix.
pub fn monitor_page() -> MonitorPage {
    let frequency = log_law(20., 20000.);
    MonitorPage {
        monitor: vec![Part::new("monitor", &[("level", LEVEL)])],
        talkback: vec![Part {
            latch: true,
            ..Part::new("talkback", &[("level", LEVEL)])
        }],
        oscillator: vec![Part::new(
            "oscillator",
            &[
                ("level", SIGNAL_LEVEL),
                ("frequency", frequency.as_slice()),
            ],
        )],
        ..Default::default()
    }
}

fn specs() -> &'static [(u32, DestinationControl)] {
    static SPECS: OnceLock<Vec<(u32, DestinationControl)>> = OnceLock::new();
    SPECS.get_or_init(|| {
        let mut rows: Vec<_> = openfader_core::global_controls::reference_controls()
            .into_iter()
            .map(|row| {
                let address = match (row.target.as_str(), row.id.as_str()) {
                    ("solo", "mode") => 1,
                    ("solo", "location") => 2,
                    ("solo", "in_place") => 3,
                    ("solo", "level") => 85,
                    ("oscillator", "enable") => 17,
                    ("oscillator", "level") => 18,
                    ("oscillator", "waveform") => 19,
                    ("oscillator", "frequency") => 20,
                    ("talkback", "source") => 86,
                    ("talkback", "enable") => 87,
                    ("talkback", "level") => 88,
                    ("talkback", "assign_lr") => 89,
                    ("talkback", id) if id.starts_with("assign_aux_") => {
                        89 + id[11..].parse::<u32>().expect("reference Aux")
                    }
                    ("talkback", id) if id.starts_with("assign_subgroup_") => {
                        97 + id[16..].parse::<u32>().expect("reference subgroup")
                    }
                    ("monitor", "lr_defeat") => 104,
                    ("monitor", "level") => 105,
                    ("monitor", "delay_enable") => 106,
                    ("monitor", "distance") => 107,
                    _ => unreachable!("reference global descriptor without DL32S mapping"),
                };
                (address, row)
            })
            .collect();
        // The RTA switch is type-2 enable 21 and selects
        // the viewed source at 22. Internal rows supply guarded lease writes;
        // the public EQ follows its channel instead of exposing a source picker.
        for (address, id, label, choices) in [
            (
                21,
                "enable",
                "Analyzer",
                vec![(0.0, "Off".to_string()), (1.0, "On".to_string())],
            ),
            (
                22,
                "source",
                "Source",
                (0..crate::addrs::INPUT_COUNT)
                    .map(|index| (4000.0 + index as f32, format!("CH{}", index + 1)))
                    .chain(std::iter::once((5000.0, "Return 1–2".to_string())))
                    .collect(),
            ),
        ] {
            rows.push((address, DestinationControl {
                active_when: None,
                read_only: false,
                members: Vec::new(), revision: Some(0), generation: Some(0), preset: false,
                target: "rta".into(), target_label: "Shared analyzer".into(), target_name: None,
                send_slot: None, surface: "output_rta".into(), id: id.into(), label: label.into(),
                gesture: None, tap_tempo: false, switch: None,
                description: "Shared analyzer. Changes also affect other connected controllers. Unknown source families remain unavailable.".into(),
                choices: choices.into_iter().map(|(value, label)| openfader_core::destinations::DestinationChoice { value, label }).collect(),
                range: None, current: None,
            }));
        }
        rows
    })
}
fn raw(row: &DestinationControl, value: f32) -> u32 {
    if row.range.is_some() {
        value.to_bits()
    } else {
        value as u32
    }
}
fn decode(row: &DestinationControl, word: u32) -> Option<DestinationValue> {
    let value = if row.range.is_some() {
        f32::from_bits(word)
    } else {
        word as f32
    };
    row.allows_value(value).then_some(DestinationValue {
        value,
        verified: true,
    })
}
#[derive(Debug, Default)]
struct Entry {
    current: Option<DestinationValue>,
    revision: u64,
}
#[derive(Debug, Default)]
pub(crate) struct GlobalControls {
    entries: BTreeMap<u32, Entry>,
}
impl GlobalControls {
    pub(crate) fn seed(&mut self, session: &MackieSession) {
        self.entries = specs()
            .iter()
            .map(|(address, row)| {
                (
                    *address,
                    Entry {
                        current: session
                            .cached_type2_verified(*address)
                            .and_then(|word| decode(row, word)),
                        revision: 0,
                    },
                )
            })
            .collect();
    }
    pub(crate) fn ingest(&mut self, start: u32, words: &[u32]) {
        for (address, row) in specs() {
            if let Some(word) = crate::native::pushed_word(start, words, *address) {
                let entry = self.entries.entry(*address).or_default();
                let current = decode(row, word);
                if entry.current != current {
                    entry.revision = entry.revision.wrapping_add(1);
                    entry.current = current;
                }
            }
        }
    }
    pub(crate) fn controls(&self, generation: u64) -> Vec<DestinationControl> {
        specs()
            .iter()
            .map(|(address, spec)| {
                let mut row = spec.clone();
                row.generation = Some(generation);
                row.revision = self.entries.get(address).map(|entry| entry.revision);
                row.current = self
                    .entries
                    .get(address)
                    .and_then(|entry| entry.current.clone());
                row
            })
            .collect()
    }
}
impl Dl32sDriver {
    pub(crate) async fn write_global_control(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: Option<&[DestinationControl]>,
    ) -> anyhow::Result<Option<DestinationControl>> {
        let Some((address, spec)) = specs()
            .iter()
            .find(|(_, row)| row.target == target && row.id == control)
        else {
            return Ok(None);
        };
        anyhow::ensure!(
            spec.allows_value(value) && spec.allows_value(expected),
            "Global value outside advertised domain"
        );
        let generation = self.generation.load(Ordering::Acquire);
        let _write = self.output_write.lock().await;
        let guard = self.session().await?;
        let session = &*guard;
        anyhow::ensure!(
            session.is_alive() && self.generation.load(Ordering::Acquire) == generation,
            "Global connection changed"
        );
        let revision = {
            let mut native = self.native_at(
                generation,
                "Global cache unavailable",
                "Global connection changed",
            )?;
            let rows = native.globals.controls(generation);
            if let Some(snapshot) = snapshot {
                let block: Vec<_> = rows.iter().filter(|row| row.target == target).collect();
                anyhow::ensure!(
                    snapshot.len() == block.len()
                        && snapshot.iter().all(|row| block.contains(&row)),
                    "Global configuration changed; reopen the control"
                );
            }
            let entry = native
                .globals
                .entries
                .get_mut(address)
                .ok_or_else(|| anyhow::anyhow!("Global value unavailable"))?;
            anyhow::ensure!(
                entry
                    .current
                    .as_ref()
                    .is_some_and(|v| v.verified && v.value == expected)
                    && session.cached_type2_verified(*address) == Some(raw(spec, expected)),
                "Global value changed or unconfirmed; reopen the control"
            );
            entry.current = None;
            entry.revision = entry.revision.wrapping_add(1);
            entry.revision
        };
        let unconfirmed = self.unconfirmed(VALUE_TYPE_MUTE_GROUP, vec![*address]);
        session
            .write_int(*address, raw(spec, value), VALUE_TYPE_MUTE_GROUP)
            .await?;
        let readback_revision = {
            let mut native = self.native_at(
                generation,
                "Global cache unavailable",
                "Global connection changed; result uncertain",
            )?;
            anyhow::ensure!(
                self.generation.load(Ordering::Acquire) == generation,
                "Global connection changed; result uncertain"
            );
            let entry = native
                .globals
                .entries
                .get_mut(address)
                .expect("seeded entry");
            if entry.revision == revision {
                entry.current = Some(DestinationValue {
                    value,
                    verified: false,
                });
                entry.revision = entry.revision.wrapping_add(1);
            }
            if entry.current.as_ref().is_some_and(|v| v.verified) {
                entry.revision
            } else {
                entry.revision.wrapping_add(1)
            }
        };
        session
            .request_global_value(*address)
            .await
            .map_err(|error| {
                anyhow::anyhow!(
                    "Global write accepted; readback request failed: {error}. Result uncertain"
                )
            })?;
        drop(guard);
        let deadline = tokio::time::Instant::now() + REQUEST_TIMEOUT;
        loop {
            anyhow::ensure!(
                self.generation.load(Ordering::Acquire) == generation,
                "Global connection changed; result uncertain"
            );
            {
                let native = self.native_at(
                    generation,
                    "Global cache unavailable; result uncertain",
                    "Global connection changed; result uncertain",
                )?;
                let rows = native.globals.controls(generation);
                if let Some(snapshot) = snapshot {
                    anyhow::ensure!(
                        snapshot
                            .iter()
                            .filter(|row| row.id != control)
                            .all(|row| rows.contains(row)),
                        "Global configuration changed during readback; result uncertain"
                    );
                }
                let entry = native.globals.entries.get(address).expect("seeded entry");
                if let Some(current) = entry.current.as_ref().filter(|v| v.verified) {
                    anyhow::ensure!(
                        entry.revision == readback_revision && current.value == value,
                        "Global mixer readback differs or changed again; result uncertain"
                    );
                    // Capture while the native lock and write lane are held;
                    // later cache collection must not attribute a peer edit to us.
                    unconfirmed.confirmed();
                    return Ok(rows
                        .into_iter()
                        .find(|row| row.target == target && row.id == control));
                }
            }
            anyhow::ensure!(
                tokio::time::Instant::now() < deadline,
                "Global write accepted without independent mixer readback; result uncertain"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }
}
