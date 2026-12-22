//! XR18 `/-prefs/*` device settings: verified int and boolean-row caches,
//! push recording, and the two-choice Safe Levels / USB interface /
//! clock-rate rows.
use super::*;
use openfader_core::destinations::{DestinationChoice, DestinationControl, DestinationValue};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub(super) const TIMEOUT: Duration = Duration::from_millis(350);
const FRESH: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct PrefCache {
    pub generation: u64,
    pub(super) revision: u64,
    pub(super) value: Option<i32>,
    pub(super) observed: Option<Instant>,
    pub(super) not_before: Option<Instant>,
    pub(super) pending: bool,
}
impl PrefCache {
    pub(super) fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.value = None;
        self.observed = None;
        self.not_before = Some(Instant::now());
    }
    /// Idle, fresh and still at `expected` under the snapshot `revision`.
    pub(super) fn admits(&self, generation: u64, revision: Option<u64>, expected: i32) -> bool {
        self.generation == generation
            && !self.pending
            && Some(self.revision) == revision
            && self.value == Some(expected)
            && self.observed.is_some_and(|at| at.elapsed() <= FRESH)
    }
    /// Store a write confirmed by independent readback.
    pub(super) fn confirm(&mut self, value: i32, at: Instant) {
        self.revision = self.revision.wrapping_add(1);
        self.value = Some(value);
        self.observed = Some(at);
        self.not_before = Some(at);
    }
}

/// The int carried by `address`, if it lies in `0..=max`.
pub(super) fn parse(msg: &OscMessage, address: &str, max: i32) -> Option<i32> {
    if msg.addr != address {
        return None;
    }
    match msg.args.as_slice() {
        [OscType::Int(v)] if (0..=max).contains(v) => Some(*v),
        _ => None,
    }
}
pub(super) fn record(
    cache: &std::sync::Mutex<PrefCache>,
    msg: &OscMessage,
    at: Instant,
    generation: u64,
    address: &str,
    max: i32,
) {
    if msg.addr != address {
        return;
    }
    let mut c = cache.lock().unwrap();
    if c.generation != generation
        || c.pending
        || c.not_before.is_some_and(|floor| at < floor)
        || c.observed.is_some_and(|prior| at < prior)
    {
        return;
    }
    if let Some(value) = parse(msg, address, max) {
        if c.value != Some(value) {
            c.revision = c.revision.wrapping_add(1);
        }
        c.value = Some(value);
        c.observed = Some(at);
    } else {
        c.invalidate();
    }
}
pub(super) fn invalidate(cache: &std::sync::Mutex<PrefCache>, generation: u64) {
    let mut c = cache.lock().unwrap();
    if c.generation == generation {
        c.invalidate();
    }
}

/// Clears `pending` when a write ends; an unconfirmed write invalidates.
pub(super) struct Pending<'a> {
    pub(super) cache: &'a std::sync::Mutex<PrefCache>,
    pub(super) generation: u64,
    pub(super) confirmed: bool,
}
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        let mut c = self.cache.lock().unwrap();
        if c.generation == self.generation {
            if !self.confirmed {
                c.invalidate();
            }
            c.pending = false;
        }
    }
}

/// One verified boolean preference row.
#[derive(Clone, Copy, Default)]
pub(super) struct BoolRow {
    pub(super) revision: u64,
    pub(super) value: Option<bool>,
    pub(super) observed: Option<Instant>,
    pub(super) floor: Option<Instant>,
    pub(super) pending: bool,
}
impl BoolRow {
    /// The verified value while fresh and no write is pending.
    pub(super) fn current(&self) -> Option<bool> {
        self.value
            .filter(|_| !self.pending && self.observed.is_some_and(|at| at.elapsed() <= FRESH))
    }
    pub(super) fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.value = None;
        self.observed = None;
        self.floor = Some(Instant::now());
    }
    /// Record a pushed observation unless it is stale or a write is pending.
    pub(super) fn observe(&mut self, at: Instant, decoded: impl FnOnce() -> anyhow::Result<bool>) {
        if self.pending
            || self.floor.is_some_and(|floor| at < floor)
            || self.observed.is_some_and(|prior| at < prior)
        {
            return;
        }
        match decoded() {
            Ok(v) => {
                if self.value != Some(v) {
                    self.revision = self.revision.wrapping_add(1);
                }
                self.value = Some(v);
                self.observed = Some(at);
            }
            Err(_) => self.invalidate(),
        }
    }
}
pub(super) struct BoolRows<const N: usize> {
    pub generation: u64,
    pub(super) rows: [BoolRow; N],
}
impl<const N: usize> Default for BoolRows<N> {
    fn default() -> Self {
        Self {
            generation: 0,
            rows: [BoolRow::default(); N],
        }
    }
}
pub(super) fn invalidate_rows<const N: usize>(
    cache: &std::sync::Mutex<BoolRows<N>>,
    generation: u64,
) {
    let mut c = cache.lock().unwrap();
    if c.generation == generation {
        for row in &mut c.rows {
            row.invalidate();
        }
    }
}
/// Clears one row's `pending` when a write ends; unconfirmed invalidates.
pub(super) struct RowPending<'a, const N: usize> {
    pub(super) cache: &'a std::sync::Mutex<BoolRows<N>>,
    pub(super) generation: u64,
    pub(super) index: usize,
    pub(super) confirmed: bool,
}
impl<const N: usize> Drop for RowPending<'_, N> {
    fn drop(&mut self) {
        let mut c = self.cache.lock().unwrap();
        if c.generation == self.generation {
            let row = &mut c.rows[self.index];
            if !self.confirmed {
                row.invalidate();
            }
            row.pending = false;
        }
    }
}

/// One two-choice device-setup preference.
pub(super) struct Toggle {
    pub(super) address: &'static str,
    surface: &'static str,
    description: &'static str,
    id: &'static str,
    label: &'static str,
    choices: [&'static str; 2],
    /// Subject of error messages.
    pub(super) noun: &'static str,
    /// Dispatch even when the requested value is already live.
    send_unchanged: bool,
    read_only: bool,
}
pub(super) const SAFE_LEVELS: Toggle = Toggle {
    address: "/-prefs/ponmute",
    surface: "safe_levels",
    description: "Mutes outputs when the mixer powers on.",
    id: "ponmute",
    label: "Mute outputs at power cycle",
    choices: ["Off", "On"],
    noun: "Safe Levels",
    send_unchanged: false,
    read_only: false,
};
/// Shown only. The mixer keeps its own settings while this is on.
pub(super) const AUTOSAVE: Toggle = Toggle {
    address: "/-stat/autosave",
    surface: "autosave",
    description: "The mixer saves its settings every two minutes.",
    id: "autosave",
    label: "Autosave",
    choices: ["Off", "On"],
    noun: "Autosave",
    send_unchanged: false,
    read_only: true,
};
pub(super) const USB_INTERFACE: Toggle = Toggle {
    address: "/-prefs/usbifcmode",
    surface: "usb_interface",
    description: "USB interface channel configuration.",
    id: "usbifcmode",
    label: "USB Interface Mode",
    choices: ["18 × 18", "2 × 2"],
    noun: "USB interface",
    send_unchanged: true,
    read_only: false,
};
pub(super) const CLOCK_RATE: Toggle = Toggle {
    address: "/-prefs/clockrate",
    surface: "clock_rate",
    description: "Device clock rate.",
    id: "clockrate",
    label: "Clock Rate",
    choices: ["48 kHz", "44.1 kHz"],
    noun: "Clock rate",
    send_unchanged: true,
    read_only: false,
};

const USB_FULL: i32 = 0;
const USB_FULL_REASON: &str = "USB 18 × 18 required";

/// A return selector does not establish the available USB channels.
/// The stereo interface mapping has no verified compensation profile.
pub(super) async fn require_full_usb(session: &OscSession) -> anyhow::Result<OscMessage> {
    let address = USB_INTERFACE.address;
    let reply = session
        .query_timeout(address, TIMEOUT)
        .await
        .map_err(|_| anyhow::anyhow!("Check USB interface mode"))?;
    let mode =
        parse(&reply, address, 1).ok_or_else(|| anyhow::anyhow!("Check USB interface mode"))?;
    anyhow::ensure!(mode == USB_FULL, USB_FULL_REASON);
    Ok(reply)
}

/// One device-setup row; `value` maps the cached int to the row value.
#[allow(clippy::too_many_arguments)]
pub(super) fn pref_row(
    c: &PrefCache,
    generation: u64,
    members: Vec<String>,
    target: &str,
    target_label: &str,
    surface: &str,
    description: &str,
    id: &str,
    label: &str,
    choices: &[&str; 2],
    value: impl FnOnce(i32) -> f32,
) -> DestinationControl {
    DestinationControl {
        active_when: None,
        read_only: false,
        revision: Some(c.revision),
        generation: Some(generation),
        preset: false,
        members,
        target: target.into(),
        target_label: target_label.into(),
        target_name: None,
        send_slot: None,
        surface: surface.into(),
        description: description.into(),
        id: id.into(),
        label: label.into(),
        tap_tempo: false,
        switch: None,
        gesture: None,
        choices: vec![
            DestinationChoice {
                value: 0.0,
                label: choices[0].into(),
            },
            DestinationChoice {
                value: 1.0,
                label: choices[1].into(),
            },
        ],
        range: None,
        current: c
            .value
            .filter(|_| !c.pending && c.observed.is_some_and(|at| at.elapsed() <= FRESH))
            .map(|v| DestinationValue {
                value: value(v),
                verified: true,
            }),
    }
}

impl XAirDriver {
    /// `None` where the mixer has no USB interface mode to check.
    pub fn gain_compensation_control(
        &self,
    ) -> Option<openfader_core::gain_compensation::SourceControl> {
        self.usb_audio()
            .then_some(openfader_core::gain_compensation::SourceControl {
                target: "device_setup",
                surface: USB_INTERFACE.surface,
                id: USB_INTERFACE.id,
                value: USB_FULL as f32,
                reason: USB_FULL_REASON,
            })
    }

    pub(super) fn refresh_pref(&self, session: std::sync::Arc<OscSession>, address: &'static str) {
        if !self.known_model() {
            return;
        }
        let task = tokio::spawn(async move {
            let _ = session.query_timeout(address, TIMEOUT).await;
        });
        self.tasks.lock().unwrap().push(task);
    }

    /// The locked cache, live generation and strip members for
    /// device-setup rows; `None` while no row may be served.
    pub(super) fn pref_rows<'a>(
        &self,
        cache: &'a std::sync::Mutex<PrefCache>,
    ) -> Option<(u64, std::sync::MutexGuard<'a, PrefCache>, Vec<String>)> {
        if !self.known_model() || !self.connected.load(Ordering::Acquire) {
            return None;
        }
        let generation = self.connection_generation.load(Ordering::Acquire);
        let c = cache.lock().unwrap();
        if c.generation != generation {
            return None;
        }
        let topology = self.topology();
        let members = (0..self.strip_count())
            .map(|i| openfader_core::strip_key_for_index(&topology, i))
            .collect::<Option<Vec<_>>>()?;
        Some((generation, c, members))
    }

    pub(super) fn toggle_controls(
        &self,
        spec: &Toggle,
        cache: &std::sync::Mutex<PrefCache>,
    ) -> Vec<DestinationControl> {
        let Some((generation, c, members)) = self.pref_rows(cache) else {
            return vec![];
        };
        let mut row = pref_row(
            &c,
            generation,
            members,
            "device_setup",
            "Device setup",
            spec.surface,
            spec.description,
            spec.id,
            spec.label,
            &spec.choices,
            |v| v as f32,
        );
        row.read_only = spec.read_only;
        vec![row]
    }

    /// Single toggle row from the current cache, if it verifies `value`.
    pub(super) fn toggle_result(
        &self,
        spec: &Toggle,
        cache: &std::sync::Mutex<PrefCache>,
        value: f32,
    ) -> anyhow::Result<DestinationControl> {
        let noun = spec.noun;
        self.toggle_controls(spec, cache)
            .into_iter()
            .next()
            .filter(|r| {
                r.current
                    .as_ref()
                    .is_some_and(|v| v.verified && v.value == value)
            })
            .ok_or_else(|| anyhow::anyhow!("{noun} result unavailable"))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn set_toggle_checked(
        &self,
        spec: &Toggle,
        cache: &std::sync::Mutex<PrefCache>,
        lane: &Mutex<()>,
        id: &str,
        value: f32,
        expected: f32,
        snapshot: &[DestinationControl],
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<DestinationControl> {
        let noun = spec.noun;
        let address = spec.address;
        anyhow::ensure!(
            id == spec.id && (value == 0.0 || value == 1.0),
            "Invalid {noun} control or value"
        );
        let generation = self.connection_generation.load(Ordering::Acquire);
        let _lane = lane.lock().await;
        let _dispatch = self.bus_dispatch.write().await;
        let _preamp = self.preamp_write.lock().await;
        let valid = || {
            self.connected.load(Ordering::Acquire)
                && self.connection_generation.load(Ordering::Acquire) == generation
                && check()
        };
        anyhow::ensure!(
            valid()
                && snapshot.len() == 1
                && self.toggle_controls(spec, cache) == snapshot
                && snapshot[0]
                    .current
                    .as_ref()
                    .is_some_and(|v| v.verified && v.value == expected),
            "{noun} state or access changed"
        );
        let session = self.session().await?.as_ref().unwrap().clone();
        anyhow::ensure!(valid(), "{noun} session changed");
        let reply = session.query_timeout(address, TIMEOUT).await?;
        anyhow::ensure!(
            valid()
                && parse(&reply, address, 1).is_some_and(|v| v as f32 == expected)
                && self.toggle_controls(spec, cache) == snapshot,
            "{noun} state or access changed"
        );
        {
            let mut c = cache.lock().unwrap();
            anyhow::ensure!(
                c.admits(generation, snapshot[0].revision, expected as i32),
                "{noun} state changed"
            );
            c.pending = true;
            c.invalidate();
        }
        let mut pending = Pending {
            cache,
            generation,
            confirmed: false,
        };
        let guard = self.session().await?;
        anyhow::ensure!(
            valid()
                && guard
                    .as_ref()
                    .is_some_and(|s| std::sync::Arc::ptr_eq(s, &session)),
            "{noun} session changed"
        );
        if spec.send_unchanged || value != expected {
            session
                .send_checked(address, vec![OscType::Int(value as i32)], &|| {
                    anyhow::ensure!(valid(), "{noun} access or session changed");
                    Ok(())
                })
                .await?;
        }
        drop(guard);
        let (received_at, reply) = session.query_received_timeout(address, TIMEOUT).await?;
        anyhow::ensure!(
            valid() && parse(&reply, address, 1) == Some(value as i32),
            "{noun} result uncertain"
        );
        confirm(cache, generation, value as i32, received_at, noun)?;
        pending.confirmed = true;
        if !valid() {
            pending.confirmed = false;
            anyhow::bail!("{noun} result uncertain");
        }
        drop(pending);
        self.toggle_result(spec, cache, value)
    }
}

/// Record an independently read confirmation for a pending write.
pub(super) fn confirm(
    cache: &std::sync::Mutex<PrefCache>,
    generation: u64,
    value: i32,
    received_at: Instant,
    noun: &str,
) -> anyhow::Result<()> {
    let mut c = cache.lock().unwrap();
    anyhow::ensure!(
        c.generation == generation
            && c.pending
            && c.not_before.is_none_or(|floor| received_at >= floor),
        "{noun} confirmation invalidated"
    );
    c.confirm(value, received_at);
    Ok(())
}
