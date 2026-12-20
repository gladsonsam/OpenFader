//! Local MIDI control. Nothing here is registered as a network command.
//!
//! A port callback only queues control changes. The owning application polls
//! with its current mixer, layer and permissions, then dispatches one offer
//! through the same guarded level control used for a touch gesture. Dropping
//! the session closes its ports. There is no automatic reconnect or replay.

use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

mod native;
pub use native::ports;

const MAX_AGE: Duration = Duration::from_millis(250);
static NEXT_OFFER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Port {
    Existing { id: String, name: String },
    Virtual,
}

#[derive(Debug, Serialize)]
pub struct Ports {
    pub inputs: Vec<Port>,
    pub outputs: Vec<Port>,
    pub virtual_ports: bool,
}

/// One-based MIDI channel and a controller number. Channel-mode messages
/// (120 through 127) can have global effects and are never mapped or sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Control {
    pub channel: u8,
    pub cc: u8,
}

impl Control {
    fn valid(self) -> bool {
        (1..=16).contains(&self.channel) && self.cc < 120
    }

    pub fn decode(bytes: &[u8]) -> Option<(Self, u8)> {
        let &[status @ 0xb0..=0xbf, cc @ 0..=119, value @ 0..=127] = bytes else {
            return None;
        };
        Some((
            Self {
                channel: 1 + (status & 15),
                cc,
            },
            value,
        ))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    pub strip: String,
    pub input: Control,
    pub feedback: Option<Control>,
}

/// Owned by the local adapter, never taken from a MIDI message. Replace the
/// session on changes to the endpoint, mapping, active mix or permissions.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub endpoint: String,
    pub writer: String,
    pub layer: String,
    pub mix: String,
    pub session: u64,
    pub sync_epoch: u64,
    pub access_epoch: u64,
}

/// A permitted, hydrated level in the application's normalized fader space.
/// The provider owns dB conversion. The revision covers the target and links.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Level {
    pub position: f32,
    pub revision: u64,
}

impl Level {
    fn valid(&self) -> bool {
        (0.0..=1.0).contains(&self.position)
    }
    fn cc(self) -> u8 {
        (self.position * 127.0).round() as u8
    }
}

/// Never replace the local access guard with a cached mapping or a new
/// administrator client. Return None when a target is locked, pending,
/// unverified, out of scope or unavailable.
pub trait Surface {
    fn scope(&self) -> Option<Scope>;
    fn verified_level(&self, strip: &str) -> Option<Level>;
    /// Revalidate the captured target before enqueue and at actual dispatch.
    /// Success means submitted. Only confirmed mixer state drives feedback.
    fn submit(&mut self, scope: &Scope, change: &Change) -> Result<()>;
}

#[derive(Debug, Clone, Serialize)]
pub struct Change {
    pub id: u64,
    pub strip: String,
    pub expected: Level,
    pub position: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Idle,
    Ignored,
    Pickup {
        control: Control,
        target: u8,
        captured: bool,
    },
    Ready {
        id: u64,
    },
}

struct Binding {
    route: Mapping,
    pickup: Option<(u8, u64)>,
    submitted: Option<(u8, u64)>,
    suspended: bool,
    accept_after: Instant,
    last_input: Option<u8>,
    last_feedback: Option<u8>,
}

impl Binding {
    /// An offer can only keep pickup if the mixer actually reaches that
    /// controller step. An unrelated edit must take pickup away even if
    /// the fader comes back to its old value before another CC arrives.
    fn observe(&mut self, surface: &impl Surface) -> Option<Level> {
        let Some(level) = surface
            .verified_level(&self.route.strip)
            .filter(Level::valid)
        else {
            self.suspended = true;
            self.pickup = None;
            self.last_input = None;
            self.last_feedback = None;
            return None;
        };
        let current = (level.cc(), level.revision);
        let expected = self.submitted.take().or(self.pickup);
        if self.suspended || expected.is_some_and(|prior| prior != current) {
            // Queued messages may cross the restored value and immediately
            // move it again. Require fresh input after a gap or mismatch.
            self.accept_after = Instant::now();
            self.suspended = false;
            self.last_input = None;
        }
        self.pickup = expected.filter(|p| *p == current);
        Some(level)
    }
}

struct Offer {
    change: Change,
    input: Control,
    received: Instant,
}

pub struct Session {
    scope: Scope,
    bindings: BTreeMap<Control, Binding>,
    pending: Option<Offer>,
    deferred: Option<([u8; 3], Instant)>,
    device: Option<native::Connection>,
    armed: bool,
}

fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 512 && key.trim() == key && !key.chars().any(char::is_control)
}

impl Scope {
    fn valid(&self) -> bool {
        [&self.endpoint, &self.writer, &self.layer, &self.mix]
            .into_iter()
            .all(|id| valid_key(id))
    }
}

/// A one-shot listener for an explicitly selected, confirmed target. This
/// type has no mapping, feedback, proposal or mixer submission path.
pub struct Learner {
    scope: Scope,
    strip: String,
    revision: u64,
    input: Port,
    reserved: BTreeSet<Control>,
    started: Instant,
    device: Option<native::Connection>,
}

impl Learner {
    /// Reserve every other input and every active feedback address, including
    /// the target's own feedback. Never open an output while learning.
    pub fn open(
        scope: Scope,
        strip: String,
        level: Level,
        input: Port,
        reserved: Vec<Control>,
    ) -> Result<Self> {
        ensure!(
            scope.valid() && valid_key(&strip) && level.valid(),
            "Select a confirmed MIDI fader"
        );
        let mut used = BTreeSet::new();
        ensure!(
            reserved.len() < 256 && reserved.into_iter().all(|cc| cc.valid() && used.insert(cc)),
            "Check duplicate MIDI addresses"
        );
        let device = native::Connection::learn(input.clone())?;
        Ok(Self {
            scope,
            strip,
            revision: level.revision,
            input,
            reserved: used,
            started: Instant::now(),
            device: Some(device),
        })
    }

    /// Only an idle poll keeps the device. A conflict, timeout or successful
    /// capture drops the port and discards the physical control's value.
    pub fn poll(
        &mut self,
        scope: &Scope,
        strip: &str,
        level: Level,
        input: &Port,
    ) -> Result<Option<Control>> {
        let device = self
            .device
            .take()
            .ok_or_else(|| anyhow::anyhow!("MIDI Learn stopped"))?;
        ensure!(
            self.started.elapsed() < Duration::from_secs(15),
            "MIDI Learn timed out"
        );
        ensure!(
            scope == &self.scope
                && input == &self.input
                && strip == self.strip
                && level.revision == self.revision
                && level.valid()
                && device.current(),
            "MIDI input or binding changed"
        );
        let Some((bytes, received)) = device.next() else {
            self.device = Some(device);
            return Ok(None);
        };
        ensure!(received.elapsed() <= MAX_AGE, "MIDI input expired");
        let (control, _) =
            Control::decode(&bytes).ok_or_else(|| anyhow::anyhow!("Invalid MIDI control"))?;
        ensure!(!self.reserved.contains(&control), "CC already in use");
        Ok(Some(control))
    }
}

impl Session {
    /// A deterministic, in-memory session. No OS devices are enumerated.
    pub fn local(scope: Scope, mappings: Vec<Mapping>) -> Result<Self> {
        ensure!(scope.valid(), "Incomplete MIDI scope");
        ensure!(
            (1..=128).contains(&mappings.len()),
            "Invalid MIDI mapping count"
        );
        let mut bindings = BTreeMap::new();
        let mut outputs = BTreeSet::new();
        let mut strips = BTreeSet::new();
        for route in mappings {
            ensure!(
                route.input.valid()
                    && valid_key(&route.strip)
                    && strips.insert(route.strip.clone())
                    && !bindings.contains_key(&route.input),
                "Invalid or duplicate MIDI mapping"
            );
            if let Some(output) = route.feedback {
                ensure!(
                    output.valid() && outputs.insert(output),
                    "Invalid or duplicate MIDI feedback"
                );
            }
            bindings.insert(
                route.input,
                Binding {
                    route,
                    pickup: None,
                    submitted: None,
                    suspended: false,
                    accept_after: Instant::now(),
                    last_input: None,
                    last_feedback: None,
                },
            );
        }
        ensure!(
            outputs.iter().all(|cc| !bindings.contains_key(cc)),
            "Feedback must use separate MIDI addresses"
        );
        Ok(Self {
            scope,
            bindings,
            pending: None,
            deferred: None,
            device: None,
            armed: true,
        })
    }

    /// Explicit native opt-in. A stale port id, name or unsupported platform
    /// rejects the operation instead of falling back to a different port.
    pub fn open(
        scope: Scope,
        mappings: Vec<Mapping>,
        input: Port,
        output: Option<Port>,
    ) -> Result<Self> {
        let mut session = Self::local(scope, mappings)?;
        ensure!(
            session
                .bindings
                .values()
                .any(|b| b.route.feedback.is_some())
                == output.is_some(),
            "Select an output only when feedback is mapped"
        );
        session.device = Some(native::Connection::open(
            input,
            output,
            session.bindings.keys().copied().collect(),
        )?);
        Ok(session)
    }

    pub fn close(&mut self) {
        self.armed = false;
        self.pending = None;
        self.deferred = None;
        self.device = None;
    }

    fn check(&mut self, surface: &impl Surface) -> Result<()> {
        ensure!(self.armed, "MIDI is disarmed");
        if self.device.as_ref().is_some_and(|port| !port.current())
            || surface.scope().as_ref() != Some(&self.scope)
            || self
                .pending
                .as_ref()
                .is_some_and(|p| p.received.elapsed() > MAX_AGE)
        {
            self.close();
            bail!("MIDI context changed or expired. Re-arm the controller.");
        }
        Ok(())
    }

    /// Observe every target once before polling a new snapshot. A pending
    /// or externally moved fader must lose pickup even without input or a
    /// mapped feedback output.
    pub fn refresh(&mut self, surface: &impl Surface) -> Result<()> {
        self.check(surface)?;
        ensure!(
            self.pending.is_none(),
            "Dispatch or discard the pending change first"
        );
        for binding in self.bindings.values_mut() {
            binding.observe(surface);
        }
        Ok(())
    }

    /// Feed a single complete MIDI 1.0 message to an in-memory session.
    pub fn receive(&mut self, surface: &impl Surface, bytes: &[u8]) -> Result<Input> {
        self.check(surface)?;
        ensure!(
            self.device.is_none(),
            "Native input must come from the selected port"
        );
        self.offer(surface, bytes, Instant::now())
    }

    /// Drain the next complete control change. Native callbacks never touch
    /// mixer state. Stale or overflowing input is discarded on disarm.
    pub fn poll(&mut self, surface: &impl Surface) -> Result<Input> {
        self.check(surface)?;
        ensure!(
            self.pending.is_none(),
            "Dispatch or discard the pending change first"
        );
        let device = self
            .device
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("No native MIDI input"))?;
        let Some((mut bytes, mut received)) = self.deferred.take().or_else(|| device.next()) else {
            return Ok(Input::Idle);
        };
        // Preserve the initial pickup gesture. Once captured, collapse a
        // fast run of the same knob to its most recent value so a slow UI
        // poll cannot replay the drag after the musician has stopped.
        if received.elapsed() <= MAX_AGE
            && Control::decode(&bytes)
                .and_then(|(cc, _)| self.bindings.get(&cc))
                .is_some_and(|binding| binding.pickup.is_some())
        {
            for _ in 1..128 {
                let Some((next, time)) = device.next() else {
                    break;
                };
                if next[..2] != bytes[..2] {
                    self.deferred = Some((next, time));
                    break;
                }
                bytes = next;
                received = time;
            }
        }
        self.offer(surface, &bytes, received)
    }

    fn offer(&mut self, surface: &impl Surface, bytes: &[u8], received: Instant) -> Result<Input> {
        ensure!(
            self.pending.is_none(),
            "Dispatch or discard the pending change first"
        );
        if received.elapsed() > MAX_AGE {
            self.close();
            bail!("MIDI input expired. Re-arm the controller.");
        }
        let Some((control, value)) = Control::decode(bytes) else {
            return Ok(Input::Ignored);
        };
        let Some(binding) = self.bindings.get_mut(&control) else {
            return Ok(Input::Ignored);
        };
        let Some(level) = binding.observe(surface) else {
            return Ok(Input::Ignored);
        };
        if received < binding.accept_after {
            return Ok(Input::Ignored);
        }
        let target = level.cc();
        let repeated = binding.last_input.replace(value) == Some(value);
        if binding.pickup.is_none() {
            // First contact only arms the control. A leap across the target
            // must not jump the mixer to the new physical knob position.
            binding.pickup = (value.abs_diff(target) <= 1).then_some((target, level.revision));
            return Ok(Input::Pickup {
                control,
                target,
                captured: binding.pickup.is_some(),
            });
        }
        if target == value || repeated {
            return Ok(Input::Ignored);
        }
        let id = NEXT_OFFER.fetch_add(1, Ordering::Relaxed);
        self.pending = Some(Offer {
            change: Change {
                id,
                strip: binding.route.strip.clone(),
                expected: level,
                position: f32::from(value) / 127.0,
            },
            input: control,
            received,
        });
        Ok(Input::Ready { id })
    }

    pub fn discard(&mut self) {
        if let Some(offer) = self.pending.take() {
            if let Some(binding) = self.bindings.get_mut(&offer.input) {
                binding.pickup = None;
            }
        }
    }

    /// The application must also enforce this remaining budget on its side
    /// of an asynchronous hand-off, including any coalesced fader writes.
    pub fn remaining(&self) -> Duration {
        self.pending
            .as_ref()
            .map(|offer| MAX_AGE.saturating_sub(offer.received.elapsed()))
            .unwrap_or_default()
    }

    /// Consume a single-use offer. A rejected edit never becomes a retry.
    pub fn dispatch(&mut self, surface: &mut impl Surface, id: u64) -> Result<()> {
        self.check(surface)?;
        let confirmed = self.pending.as_ref().is_some_and(|offer| {
            offer.change.id == id
                && surface.verified_level(&offer.change.strip) == Some(offer.change.expected)
        });
        // Recheck the ports, owner and offer age after reading the target.
        self.check(surface)?;
        let offer = self
            .pending
            .take()
            .ok_or_else(|| anyhow::anyhow!("No pending MIDI change"))?;
        let binding = self
            .bindings
            .get_mut(&offer.input)
            .expect("mapping fixed while armed");
        binding.pickup = None;
        let change = offer.change;
        ensure!(confirmed, "MIDI target or level changed");
        // Force the next confirmed value back to the controller even if an
        // unsuccessful move left the mixer on the last reported step.
        binding.last_feedback = None;
        surface.submit(&self.scope, &change)?;
        binding.submitted = Some((
            (change.position * 127.0).round() as u8,
            change.expected.revision,
        ));
        Ok(())
    }

    /// Send at most one requested CC, and only from confirmed state. In-memory
    /// sessions return the frame without opening a port. No MIDI thru.
    pub fn feedback(&mut self, surface: &impl Surface, strip: &str) -> Result<Option<[u8; 3]>> {
        self.check(surface)?;
        if self
            .pending
            .as_ref()
            .is_some_and(|offer| offer.change.strip == strip)
        {
            return Ok(None);
        }
        let Some(binding) = self.bindings.values_mut().find(|b| b.route.strip == strip) else {
            return Ok(None);
        };
        let Some(output) = binding.route.feedback else {
            return Ok(None);
        };
        let Some(level) = binding.observe(surface) else {
            return Ok(None);
        };
        let value = level.cc();
        if binding.last_feedback == Some(value) {
            return Ok(None);
        }
        let bytes = [0xb0 | (output.channel - 1), output.cc, value];
        let input = binding.route.input;
        // The bank or port can change while reading the confirmed value.
        self.check(surface)?;
        if let Some(device) = &mut self.device {
            if let Err(error) = device.send(&bytes) {
                self.close();
                return Err(error);
            }
        }
        self.bindings
            .get_mut(&input)
            .expect("mapping fixed while armed")
            .last_feedback = Some(value);
        Ok(Some(bytes))
    }
}
