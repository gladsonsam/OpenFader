//! Shared RTA and Monitor detector, decay and solo preferences, read from
//! the desk as one verified block per family.
use super::*;
use openfader_core::destinations::{
    DestinationChoice, DestinationControl, DestinationRange, DestinationValue,
};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_millis(350);

/// One family of desk preferences addressed by index.
pub(super) struct SettingsSpec {
    addrs: &'static [&'static str],
    ids: &'static [&'static str],
    labels: &'static [&'static str],
    /// Indices carried as normalized `0..1` floats; the rest are enums.
    numeric: fn(usize) -> bool,
    choices: fn(usize) -> &'static [&'static str],
    /// Unit shown on numeric rows.
    unit: &'static str,
    /// Names a field in capture errors.
    capture_key: fn(&SettingsSpec, usize) -> &'static str,
    noun: &'static str,
    target: &'static str,
    target_label: &'static str,
    surface: &'static str,
    description: &'static str,
    /// Poll interval while waiting for the push cache to catch up.
    capture_poll: Duration,
}

pub(super) static RTA: SettingsSpec = SettingsSpec {
    addrs: &["/-prefs/rta/det", "/-prefs/rta/decay"],
    ids: &["detector", "decay"],
    labels: &["Detector", "Decay"],
    numeric: |i| i == 1,
    choices: |i| if i == 0 { &["Peak", "RMS"] } else { &[] },
    unit: "",
    capture_key: |spec, i| spec.addrs[i],
    noun: "RTA",
    target: "rta",
    target_label: "RTA",
    surface: "output_rta",
    description: "Changes the shared mixer RTA settings.",
    capture_poll: Duration::from_millis(2),
};

pub(super) static MONITOR: SettingsSpec = SettingsSpec {
    addrs: &[
        "/config/solo/level",
        "/config/solo/source",
        "/config/solo/sourcetrim",
        "/config/solo/chmode",
        "/config/solo/busmode",
        "/config/solo/dim",
        "/config/solo/mono",
        "/config/solo/mute",
        "/config/solo/dimpfl",
        "/config/solo/dimatt",
    ],
    ids: &[
        "level",
        "source",
        "trim",
        "channel_mode",
        "bus_mode",
        "dim",
        "mono",
        "mute",
        "dim_pfl",
        "dim_gain",
    ],
    labels: &[
        "Monitor level",
        "Monitor source",
        "Source trim",
        "Channel solo",
        "Bus solo",
        "Dim",
        "Mono",
        "Mute",
        "Dim on PFL",
        "Dim gain",
    ],
    numeric: |i| matches!(i, 0 | 2 | 9),
    choices: |i| match i {
        1 => &[
            "Off",
            "LR",
            "LR PFL",
            "LR AFL",
            "Aux",
            "USB 17/18",
            "Bus 1",
            "Bus 2",
            "Bus 3",
            "Bus 4",
            "Bus 5",
            "Bus 6",
            "Bus 1/2",
            "Bus 3/4",
            "Bus 5/6",
        ],
        3 | 4 => &["PFL", "AFL"],
        5..=8 => &["Off", "On"],
        _ => &[],
    },
    unit: "normalized",
    capture_key: |spec, i| spec.ids[i],
    noun: "Monitor",
    target: "monitor",
    target_label: "Monitor",
    surface: "output_monitor",
    description: "Changes the shared mixer Monitor settings.",
    capture_poll: Duration::from_millis(10),
};

pub(super) struct Cache {
    generation: u64,
    revision: u64,
    values: Vec<Option<f32>>,
    pending: bool,
    observed: Vec<Option<Instant>>,
}
impl Cache {
    pub(super) fn new(spec: &SettingsSpec) -> Self {
        Self {
            generation: 0,
            revision: 0,
            values: vec![None; spec.addrs.len()],
            pending: false,
            observed: vec![None; spec.addrs.len()],
        }
    }
    fn forget(&mut self) {
        self.values.fill(None);
        self.observed.fill(None);
    }
}
struct Pending {
    cache: std::sync::Arc<std::sync::Mutex<Cache>>,
    generation: u64,
}
impl Drop for Pending {
    fn drop(&mut self) {
        let mut state = self.cache.lock().unwrap();
        if state.generation == self.generation && state.pending {
            state.pending = false;
            state.revision = state.revision.wrapping_add(1);
            state.forget();
        }
    }
}
fn decode(spec: &SettingsSpec, index: usize, msg: &OscMessage) -> Option<f32> {
    let numeric = (spec.numeric)(index);
    match msg.args.as_slice() {
        [OscType::Int(i)] if !numeric && *i >= 0 && (*i as usize) < (spec.choices)(index).len() => {
            Some(*i as f32)
        }
        [OscType::Float(v)] if numeric && v.is_finite() && (0.0..=1.0).contains(v) => Some(*v),
        _ => None,
    }
}
fn controls_from_cache(
    spec: &SettingsSpec,
    state: &Cache,
    generation: u64,
) -> Vec<DestinationControl> {
    (0..spec.addrs.len())
        .map(|i| DestinationControl {
            active_when: None,
            read_only: false,
            revision: Some(state.revision),
            generation: Some(generation),
            preset: false,
            members: vec![],
            target: spec.target.into(),
            target_label: spec.target_label.into(),
            target_name: None,
            send_slot: None,
            surface: spec.surface.into(),
            description: spec.description.into(),
            id: spec.ids[i].into(),
            label: spec.labels[i].into(),
            tap_tempo: false,
            gesture: None,
            choices: (spec.choices)(i)
                .iter()
                .enumerate()
                .map(|(v, label)| DestinationChoice {
                    value: v as f32,
                    label: (*label).into(),
                })
                .collect(),
            range: (spec.numeric)(i).then(|| DestinationRange {
                min: 0.,
                max: 1.,
                unit: spec.unit.into(),
                decimals: 2,
                step: None,
            }),
            current: if state.pending {
                None
            } else {
                state.values[i].map(|value| DestinationValue {
                    value,
                    verified: true,
                })
            },
        })
        .collect()
}
impl XAirDriver {
    fn settings_cache(&self, spec: &SettingsSpec) -> &std::sync::Arc<std::sync::Mutex<Cache>> {
        match spec.target {
            "rta" => &self.rta_settings,
            _ => &self.monitor_settings,
        }
    }
    fn settings_lane(&self, spec: &SettingsSpec) -> &Mutex<()> {
        match spec.target {
            "rta" => &self.rta_settings_write,
            _ => &self.monitor_settings_write,
        }
    }
    pub(super) fn start_settings(
        &self,
        spec: &'static SettingsSpec,
        session: std::sync::Arc<OscSession>,
        generation: u64,
    ) {
        let cache = self.settings_cache(spec).clone();
        *cache.lock().unwrap() = Cache {
            generation,
            ..Cache::new(spec)
        };
        let active = self.connection_generation.clone();
        let mut updates = session.subscribe_received_updates();
        let refresh = session.clone();
        let task = tokio::spawn(async move {
            for address in spec.addrs {
                let _ = refresh.query_timeout(address, TIMEOUT).await;
            }
        });
        self.tasks.lock().unwrap().push(task);
        let task = tokio::spawn(async move {
            loop {
                let (at, msg) = match updates.recv().await {
                    Ok(update) => update,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let mut state = cache.lock().unwrap();
                        if state.generation == generation {
                            state.forget();
                            state.revision = state.revision.wrapping_add(1);
                        }
                        continue;
                    }
                    Err(_) => break,
                };
                if active.load(Ordering::Acquire) != generation {
                    break;
                }
                let Some(index) = spec.addrs.iter().position(|a| *a == msg.addr) else {
                    continue;
                };
                let value = decode(spec, index, &msg);
                let mut state = cache.lock().unwrap();
                if state.generation != generation || state.pending {
                    continue;
                }
                state.observed[index] = Some(at);
                if state.values[index] != value {
                    state.revision = state.revision.wrapping_add(1);
                    state.values[index] = value;
                }
            }
        });
        self.tasks.lock().unwrap().push(task);
    }
    pub(super) fn setting_controls(&self, spec: &SettingsSpec) -> Vec<DestinationControl> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        if !self.connected.load(Ordering::Acquire) {
            return vec![];
        }
        let state = self.settings_cache(spec).lock().unwrap();
        if state.generation != generation {
            return vec![];
        }
        controls_from_cache(spec, &state, generation)
    }
    /// Two independently read passes detect changes, but OSC cannot provide an
    /// atomic snapshot when the desk is edited concurrently.
    pub(super) async fn read_settings_snapshot(
        &self,
        spec: &SettingsSpec,
    ) -> anyhow::Result<Vec<DestinationControl>> {
        let noun = spec.noun;
        let count = spec.addrs.len();
        let _lane = self.settings_lane(spec).lock().await;
        let generation = self.connection_generation.load(Ordering::Acquire);
        let check = || -> anyhow::Result<()> {
            anyhow::ensure!(
                self.connected.load(Ordering::Acquire)
                    && self.connection_generation.load(Ordering::Acquire) == generation,
                "{noun} capture session changed"
            );
            Ok(())
        };
        check()?;
        let session = self.session().await?.as_ref().unwrap().clone();
        check()?;
        let mut values = vec![0.0; count];
        let mut receipts = vec![None; count];
        for pass in 0..2 {
            for i in 0..count {
                check()?;
                let (at, message) = session
                    .query_received_timeout(spec.addrs[i], TIMEOUT)
                    .await?;
                check()?;
                let key = (spec.capture_key)(spec, i);
                let value = decode(spec, i, &message)
                    .ok_or_else(|| anyhow::anyhow!("Invalid {noun} readback: {key}"))?;
                if pass == 0 {
                    values[i] = value;
                } else {
                    anyhow::ensure!(values[i] == value, "{noun} changed during capture: {key}");
                    receipts[i] = Some(at);
                }
            }
        }
        let deadline = Instant::now() + TIMEOUT;
        loop {
            check()?;
            {
                let state = self.settings_cache(spec).lock().unwrap();
                anyhow::ensure!(
                    state.generation == generation && !state.pending,
                    "{noun} cache unavailable"
                );
                if (0..count).all(|i| {
                    state.values[i] == Some(values[i])
                        && state.observed[i]
                            .zip(receipts[i])
                            .is_some_and(|(at, receipt)| at >= receipt)
                }) {
                    check()?;
                    return Ok(controls_from_cache(spec, &state, generation));
                }
            }
            anyhow::ensure!(
                Instant::now() < deadline,
                "{noun} changed or readback incomplete during capture"
            );
            tokio::time::sleep(spec.capture_poll).await;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn set_setting(
        &self,
        spec: &SettingsSpec,
        target: &str,
        id: &str,
        value: f32,
        expected: f32,
        snapshot: &[DestinationControl],
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<DestinationControl> {
        let noun = spec.noun;
        let count = spec.addrs.len();
        let cache = self.settings_cache(spec);
        anyhow::ensure!(target == spec.target, "Unknown {noun} target");
        let index = spec
            .ids
            .iter()
            .position(|s| *s == id)
            .ok_or_else(|| anyhow::anyhow!("Unknown {noun} setting"))?;
        let numeric = (spec.numeric)(index);
        anyhow::ensure!(
            value.is_finite()
                && if numeric {
                    (0.0..=1.0).contains(&value)
                } else {
                    value.fract() == 0.0
                        && value >= 0.0
                        && (value as usize) < (spec.choices)(index).len()
                },
            "Invalid {noun} value"
        );
        let _lane = self.settings_lane(spec).lock().await;
        let generation = self.connection_generation.load(Ordering::Acquire);
        anyhow::ensure!(
            check()
                && self.setting_controls(spec) == snapshot
                && snapshot[index]
                    .current
                    .as_ref()
                    .is_some_and(|v| v.verified && v.value == expected),
            "{noun} settings changed; reopen control"
        );
        let session = self.session().await?.as_ref().unwrap().clone();
        let mut before = vec![0.; count];
        for (i, slot) in before.iter_mut().enumerate() {
            *slot = decode(
                spec,
                i,
                &session.query_timeout(spec.addrs[i], TIMEOUT).await?,
            )
            .ok_or_else(|| anyhow::anyhow!("{noun} setting readback unavailable"))?;
        }
        anyhow::ensure!(
            check()
                && self.connection_generation.load(Ordering::Acquire) == generation
                && snapshot
                    .iter()
                    .enumerate()
                    .all(|(i, r)| r.current.as_ref().is_some_and(|v| v.value == before[i])),
            "{noun} settings changed; reopen control"
        );
        {
            let mut state = cache.lock().unwrap();
            anyhow::ensure!(
                state.generation == generation
                    && !state.pending
                    && snapshot
                        .iter()
                        .enumerate()
                        .all(|(i, r)| r.revision == Some(state.revision)
                            && r.current
                                .as_ref()
                                .is_some_and(|v| Some(v.value) == state.values[i])),
                "{noun} session changed"
            );
            state.pending = true;
            state.observed.fill(None);
        }
        let _pending = Pending {
            cache: cache.clone(),
            generation,
        };
        let wire = if numeric {
            OscType::Float(value)
        } else {
            OscType::Int(value as i32)
        };
        let outcome = async {
            anyhow::ensure!(check(), "{noun} access changed");
            session
                .send_checked(spec.addrs[index], vec![wire], &|| {
                    anyhow::ensure!(
                        check() && self.connection_generation.load(Ordering::Acquire) == generation,
                        "{noun} access or session changed before dispatch"
                    );
                    Ok(())
                })
                .await?;
            for _ in 0..4 {
                tokio::time::sleep(Duration::from_millis(25)).await;
                anyhow::ensure!(
                    check() && self.connection_generation.load(Ordering::Acquire) == generation,
                    "{noun} result uncertain: session changed"
                );
                let mut now = vec![0.; count];
                for (i, slot) in now.iter_mut().enumerate() {
                    *slot = decode(
                        spec,
                        i,
                        &session.query_timeout(spec.addrs[i], TIMEOUT).await?,
                    )
                    .ok_or_else(|| {
                        anyhow::anyhow!("{noun} result uncertain: readback unavailable")
                    })?;
                }
                anyhow::ensure!(
                    (0..count).all(|i| i == index || now[i] == before[i]),
                    "{noun} result uncertain: another setting changed"
                );
                if (now[index] - value).abs() < 0.00001 {
                    return Ok(now);
                }
            }
            anyhow::bail!("{noun} result uncertain: readback did not match")
        }
        .await;
        {
            let mut state = cache.lock().unwrap();
            if state.generation == generation {
                state.pending = false;
                state.observed.fill(None);
                state.revision = state.revision.wrapping_add(1);
                state.values = match &outcome {
                    Ok(now) => now.iter().copied().map(Some).collect(),
                    Err(_) => vec![None; count],
                };
            }
        }
        outcome?;
        self.setting_controls(spec)
            .into_iter()
            .find(|r| r.id == id)
            .ok_or_else(|| anyhow::anyhow!("{noun} result uncertain"))
    }
}
