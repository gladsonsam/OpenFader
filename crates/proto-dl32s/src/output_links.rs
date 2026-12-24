//! Native output pair relationships and serialized, source-bound link operations.
//! Link creation direction is separate from the active processing/master record.
use crate::Dl32sDriver;
use openfader_core::destinations::{DestinationChoice, DestinationControl, DestinationValue};
use openfader_core::output_relationships::{OutputRelationship, OutputRelationshipState};
use openfader_transport::mackie::{
    MackieSession, MackieValueCache, REQUEST_TIMEOUT, VALUE_TYPE_PARAM,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{atomic::Ordering, Arc, Mutex};

#[derive(Clone, Debug)]
pub(super) struct Pair {
    pub(super) members: [String; 2],
    pub(super) label: String,
    pub(super) bases: [u32; 2],
    pub(super) flags: [u32; 2],
    pub(super) names: [u32; 2],
    subgroup: bool,
}

impl Pair {
    /// Each member's use-LR mute and pan policy words (aux pairs only).
    fn policy_addresses(&self) -> [u32; 4] {
        let [left, right] = self.bases;
        [left + 1, left + 2, right + 1, right + 2]
    }

    pub(super) fn relationship_addresses(&self) -> Vec<u32> {
        let mut addresses = self.flags.to_vec();
        if !self.subgroup {
            addresses.extend(self.policy_addresses());
        }
        addresses
    }
}

pub(super) fn pairs() -> &'static [Pair] {
    static PAIRS: std::sync::OnceLock<Vec<Pair>> = std::sync::OnceLock::new();
    PAIRS.get_or_init(|| {
        [
            ("subgroup", "Subgroup", 6, 4041, 51, 6, 43),
            ("bus", "Aux", 8, 4434, 90, 7, 50),
        ]
        .into_iter()
        .flat_map(|(family, label, count, base, stride, flag, name)| {
            (0..count).step_by(2).map(move |i| Pair {
                members: [
                    format!("{family}/{:02}", i + 1),
                    format!("{family}/{:02}", i + 2),
                ],
                label: format!("{label} {}–{}", i + 1, i + 2),
                bases: [base + i * stride, base + (i + 1) * stride],
                flags: [base + i * stride + flag, base + (i + 1) * stride + flag],
                names: [name + i, name + i + 1],
                subgroup: family == "subgroup",
            })
        })
        .collect()
    })
}

/// The linked pair `target` belongs to, if any.
pub(super) fn pair_for(target: &str) -> Option<&'static Pair> {
    pairs()
        .iter()
        .find(|p| p.members.iter().any(|m| m == target))
}

#[derive(Debug, Default)]
struct Reservations {
    /// Pairs whose link is being changed. After a change without a complete
    /// answer, the last receipt before the links have to be read again.
    pending: BTreeMap<String, Option<u64>>,
    epochs: BTreeMap<String, u64>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct OutputLinks {
    values: Option<MackieValueCache>,
    reservations: Arc<Mutex<Reservations>>,
}

impl OutputLinks {
    pub(super) fn seed(&mut self, session: &MackieSession) {
        *self = Self {
            values: Some(session.value_cache()),
            reservations: Arc::default(),
        };
    }

    fn flags(&self, pair: &Pair) -> Option<Vec<(u32, u64, u64)>> {
        self.values.as_ref()?.verified_snapshot(&pair.flags)
    }

    pub(super) fn relationship(&self, pair: &Pair, generation: u64) -> OutputRelationship {
        // One snapshot, so that links and policies belong together while
        // another client changes them.
        let words = self
            .values
            .as_ref()
            .and_then(|v| v.verified_snapshot(&pair.relationship_addresses()));
        let (flags, policies) = words
            .as_deref()
            .map_or((None, None), |words| {
                let (flags, policies) = words.split_at(2);
                (Some(flags), Some(policies))
            });
        let reserved = self.reservations.lock().ok();
        let pending = reserved
            .as_ref()
            .is_none_or(|r| match r.pending.get(&pair.members[0]) {
                None => false,
                Some(None) => true,
                Some(Some(last)) => {
                    !flags.is_some_and(|flags| flags.iter().all(|flag| flag.2 > *last))
                }
            });
        let policy_ready = policies.is_some_and(|rows| rows.iter().all(|v| v.0 <= 1));
        let revision = words
            .iter()
            .flatten()
            .fold(0u64, |r, v| r.wrapping_add(v.1))
            .wrapping_add(
                reserved
                    .as_ref()
                    .and_then(|r| r.epochs.get(&pair.members[0]))
                    .copied()
                    .unwrap_or(0),
            );
        let state = if pending || !policy_ready {
            OutputRelationshipState::Unknown
        } else {
            match flags.map(|v| [v[0].0, v[1].0]) {
                Some([0, 0]) => OutputRelationshipState::Unlinked,
                Some([1, 0 | 1]) => OutputRelationshipState::Linked,
                _ => OutputRelationshipState::Unknown,
            }
        };
        let mut canonical = BTreeMap::new();
        if state == OutputRelationshipState::Linked {
            let roles: &[&str] = if pair.subgroup {
                &["master", "processing", "identity"]
            } else {
                &["master", "processing", "identity", "send", "tap"]
            };
            for role in roles {
                canonical.insert((*role).into(), pair.members[0].clone());
            }
        }
        // A linked pair uses the policy of its left member for both sends.
        let mut unavailable_sends = BTreeMap::new();
        if let Some(policies) =
            policies.filter(|_| !pair.subgroup && state != OutputRelationshipState::Unknown)
        {
            for (index, member) in pair.members.iter().enumerate() {
                let Some(slot) = member
                    .strip_prefix("bus/")
                    .and_then(|n| n.parse::<u16>().ok())
                else {
                    continue;
                };
                let owner = match state {
                    OutputRelationshipState::Linked => 0,
                    _ => index,
                };
                for (offset, leaf) in ["mute", "pan"].into_iter().enumerate() {
                    if policies[2 * owner + offset].0 != 0 {
                        unavailable_sends.insert(
                            format!("send{slot}_{leaf}"),
                            format!("This mix uses the main {leaf} of the channel."),
                        );
                    }
                }
            }
        }
        OutputRelationship {
            id: format!("output-pair/{}", pair.members[0]),
            label: pair.label.clone(),
            members: pair.members.to_vec(),
            state,
            canonical,
            unavailable_sends,
            generation,
            revision,
            unavailable_reason: (state == OutputRelationshipState::Unknown).then(|| {
                if pending {
                    "Link result is pending or uncertain; reconnect to refresh.".into()
                } else if !pair.subgroup {
                    "Linked Aux control ownership needs device verification.".into()
                } else {
                    "Waiting for verified output relationship.".into()
                }
            }),
        }
    }

    pub(super) fn relationships(&self, generation: u64) -> Vec<OutputRelationship> {
        pairs()
            .iter()
            .map(|pair| self.relationship(pair, generation))
            .collect()
    }

    pub(super) fn for_target(&self, target: &str, generation: u64) -> Option<OutputRelationship> {
        pair_for(target).map(|pair| self.relationship(pair, generation))
    }

    pub(super) fn controls(&self, generation: u64) -> Vec<DestinationControl> {
        pairs().iter().map(|pair| {
            let relationship = self.relationship(pair, generation);
            let raw = self.flags(pair);
            let current = if relationship.state == OutputRelationshipState::Unknown { None } else {
                match raw.as_deref().map(|v| [v[0].0, v[1].0]) {
                    Some([0, 0]) => Some(0.), Some([1, 0]) => Some(1.), Some([1, 1]) => Some(2.), _ => None,
                }
            };
            let mut choices = vec![DestinationChoice { value: 0., label: "Unlinked".into() }];
            if current == Some(0.) {
                for (i, member) in pair.members.iter().enumerate() {
                    let number = member.rsplit('/').next().unwrap_or_default().trim_start_matches('0');
                    let label = if pair.subgroup { "Subgroup" } else { "Aux" };
                    choices.push(DestinationChoice { value: (i + 1) as f32, label: format!("Use {label} {number}") });
                }
            } else if let Some(value) = current {
                choices.push(DestinationChoice { value, label: "Linked".into() });
            }
            DestinationControl {
                active_when: None, read_only: current.is_none(), members: pair.members.to_vec(),
                generation: Some(generation), revision: Some(relationship.revision), preset: false,
                target: pair.members[0].clone(), target_label: pair.label.clone(), target_name: None, send_slot: None,
                surface: "output_link".into(), id: "stereo_link".into(), label: "Stereo link".into(),
                gesture: None, tap_tempo: false, switch: None,
                description: relationship.unavailable_reason.unwrap_or_else(|| "Choose which output supplies the linked settings. Unlink before changing the source. Testing needed on this mixer.".into()),
                choices, range: None, current: current.map(|value| DestinationValue { value, verified: true }),
            }
        }).collect()
    }

    pub(super) fn project(&self, rows: &mut Vec<DestinationControl>, generation: u64, role: &str) {
        rows.retain_mut(|row| {
            let Some(relationship) = self.for_target(&row.target, generation) else {
                return true;
            };
            match relationship.state {
                OutputRelationshipState::Unlinked => true,
                OutputRelationshipState::Unknown => {
                    row.current = None;
                    row.revision = None;
                    row.read_only = true;
                    row.members = relationship.members;
                    row.description = relationship.unavailable_reason.unwrap_or_default();
                    true
                }
                OutputRelationshipState::Linked => {
                    let Some(canonical) = relationship.canonical_target(&row.target, role) else {
                        row.current = None;
                        row.revision = None;
                        row.read_only = true;
                        row.members = relationship.members;
                        row.description =
                            "Linked control ownership needs native device verification.".into();
                        return true;
                    };
                    if canonical != row.target {
                        return false;
                    }
                    row.members = relationship.members.clone();
                    row.target_label = relationship.label;
                    true
                }
            }
        });
    }

    fn reserve(&self, pair: &Pair) -> bool {
        let Ok(mut r) = self.reservations.lock() else {
            return false;
        };
        if matches!(r.pending.get(&pair.members[0]), Some(None)) {
            return false;
        }
        r.pending.insert(pair.members[0].clone(), None);
        let epoch = r.epochs.entry(pair.members[0].clone()).or_default();
        *epoch = epoch.wrapping_add(1);
        true
    }

    fn complete(&self, pair: &Pair) -> anyhow::Result<()> {
        let mut r = self
            .reservations
            .lock()
            .map_err(|_| anyhow::anyhow!("Output relationship unavailable"))?;
        r.pending.remove(&pair.members[0]);
        let epoch = r.epochs.entry(pair.members[0].clone()).or_default();
        *epoch = epoch.wrapping_add(1);
        Ok(())
    }

    /// The change ended without a complete answer. False when it had one, or
    /// when nothing was sent.
    fn unanswered(&self, pair: &Pair) -> bool {
        let Ok(mut r) = self.reservations.lock() else {
            return false;
        };
        let last = self.values.as_ref().map(|v| v.receipt_sequences().0);
        let (Some(pending), Some(last)) = (r.pending.get_mut(&pair.members[0]), last) else {
            return false;
        };
        if pending.is_some() {
            return false;
        }
        *pending = Some(last);
        let epoch = r.epochs.entry(pair.members[0].clone()).or_default();
        *epoch = epoch.wrapping_add(1);
        true
    }
}

/// Held while a link is changed. Without a complete answer the mixer is read
/// again, and the pair stays unknown until its links have come. Otherwise one
/// lost answer would keep it unknown until the next connect.
struct Change<'a> {
    driver: &'a Dl32sDriver,
    links: &'a OutputLinks,
    pair: &'a Pair,
}

impl Drop for Change<'_> {
    fn drop(&mut self) {
        if !self.links.unanswered(self.pair) {
            return;
        }
        if let Some(refresh) = self.driver.input_refresh.lock().unwrap().as_ref() {
            refresh.everything();
        }
    }
}

impl Dl32sDriver {
    pub(super) fn native_output_relationships(&self) -> Vec<OutputRelationship> {
        self.native_current()
            .map(|n| n.output_links.relationships(n.generation))
            .unwrap_or_default()
    }

    pub(super) async fn write_output_link(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<DestinationControl> {
        let pair = pairs()
            .iter()
            .find(|p| p.members[0] == target)
            .ok_or_else(|| anyhow::anyhow!("Output link target unavailable"))?;
        anyhow::ensure!(control == "stereo_link", "Unknown output link control");
        anyhow::ensure!(
            matches!(value, 0. | 1. | 2.) && matches!(expected, 0. | 1. | 2.),
            "Invalid output link operation"
        );
        anyhow::ensure!(
            value == 0. || expected == 0. || value == expected,
            "Unlink before changing the source"
        );
        let generation = self.generation.load(Ordering::Acquire);
        let _write = self.output_write.lock().await;
        let guard = self.session().await?;
        let session = &*guard;
        let links = self
            .native
            .lock()
            .map_err(|_| anyhow::anyhow!("Output cache unavailable"))?
            .output_links
            .clone();
        crate::native_refresh::complete(session, context).await?;
        let witness = LinkWitness::capture(&session.value_cache())?;
        let valid = || {
            if !context()
                || !session.is_alive()
                || self.generation.load(Ordering::Acquire) != generation
                || !witness.matches(&session.value_cache())
            {
                return false;
            }
            self.native_holds(generation, |n| {
                snapshot.len() == 1
                    && n.output_links.controls(generation).iter().any(|row| {
                        snapshot.contains(row)
                            && row.target == target
                            && !row.read_only
                            && row
                                .current
                                .as_ref()
                                .is_some_and(|v| v.verified && v.value == expected)
                    })
            })
        };
        anyhow::ensure!(
            valid(),
            "Output relationship, policy or complete native state changed; reopen link control"
        );
        if value == expected {
            return Ok(snapshot[0].clone());
        }
        let (address, raw) = if value == 2. {
            (pair.flags[1], 1)
        } else {
            (pair.flags[0], u32::from(value == 1.))
        };
        let _change = Change {
            driver: self,
            links: &links,
            pair,
        };
        session
            .write_int_guarded(address, raw, VALUE_TYPE_PARAM, &|| {
                valid() && links.reserve(pair)
            })
            .await?;
        let baseline = session.value_cache().receipt_sequences();
        let wanted = witness.expected_link(pair, value)?;
        crate::native_refresh::complete(session, context)
            .await
            .map_err(|e| {
                anyhow::anyhow!("Output link accepted; refresh failed: {e}; result uncertain")
            })?;
        let values = session.value_cache();
        let originating = Arc::clone(session);
        drop(guard);
        let deadline = tokio::time::Instant::now() + REQUEST_TIMEOUT;
        loop {
            anyhow::ensure!(
                context()
                    && originating.is_alive()
                    && self.generation.load(Ordering::Acquire) == generation,
                "Output link context changed; result uncertain"
            );
            let current = LinkWitness::capture(&values);
            if let Ok(current) = current {
                current.verify_expected(&wanted)?;
                if current.fresh_after(baseline) {
                    let receipt = {
                        let native = self.native_at(
                            generation,
                            "Output cache unavailable",
                            "Output link connection changed; result uncertain",
                        )?;
                        if native
                            .output_processing
                            .matches_readback(&values, &pair.members)
                        {
                            links.complete(pair)?;
                            Some(
                                native
                                    .output_links
                                    .controls(generation)
                                    .into_iter()
                                    .find(|r| r.target == target)
                                    .ok_or_else(|| {
                                        anyhow::anyhow!("Output link receipt unavailable")
                                    })?,
                            )
                        } else {
                            None
                        }
                    };
                    if let Some(receipt) = receipt {
                        anyhow::ensure!(
                            context(),
                            "Output link context changed after readback; result uncertain"
                        );
                        return Ok(receipt);
                    }
                }
            }
            anyhow::ensure!(
                tokio::time::Instant::now() < deadline,
                "Output link accepted without complete fresh readback; result uncertain"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }
}

/// Occasional link operations guard the entire native parameter/global/name
/// plane. No untouched word or dormant peer is silently recaptured after ACK.
struct LinkWitness {
    parameters: Vec<(u32, u64, u64)>,
    globals: Vec<(u32, u64, u64)>,
    names: Vec<(String, u64, u64)>,
}
impl LinkWitness {
    fn capture(values: &MackieValueCache) -> anyhow::Result<Self> {
        Ok(Self {
            parameters: values
                .verified_snapshot(&(1..=5257).collect::<Vec<_>>())
                .ok_or_else(|| anyhow::anyhow!("Waiting for complete native parameters"))?,
            globals: values
                .verified_type2_snapshot(&(1..=107).collect::<Vec<_>>())
                .ok_or_else(|| anyhow::anyhow!("Waiting for complete native global state"))?,
            names: values
                .verified_names(&(1..=75).collect::<Vec<_>>())
                .ok_or_else(|| anyhow::anyhow!("Waiting for complete native names"))?,
        })
    }
    fn matches(&self, values: &MackieValueCache) -> bool {
        Self::capture(values).is_ok_and(|now| {
            self.parameters == now.parameters
                && self.globals == now.globals
                && self.names == now.names
        })
    }
    fn expected_link(&self, pair: &Pair, value: f32) -> anyhow::Result<Self> {
        let mut parameters = self.parameters.clone();
        let mut names = self.names.clone();
        let mut set = |address: u32, raw: u32| {
            let old = self.parameters[address as usize - 1];
            parameters[address as usize - 1] =
                (raw, old.1.wrapping_add(u64::from(old.0 != raw)), old.2);
        };
        set(pair.flags[0], u32::from(value != 0.));
        set(pair.flags[1], u32::from(value == 2.));
        let before = self.parameters[pair.flags[0] as usize - 1].0;
        if value != 0. && before == 0 && pair.subgroup {
            set(pair.bases[0] + 2, 0);
        }
        let copy = if value == 2. && before == 0 {
            Some((1, 0))
        } else if value == 0. && before == 1 {
            Some((0, 1))
        } else {
            None
        };
        if let Some((source, destination)) = copy {
            let mut offsets: BTreeSet<_> =
                crate::output_processing::native_parameter_addresses(&pair.members[source])
                    .into_iter()
                    .map(|a| a - pair.bases[source])
                    .collect();
            if pair.subgroup {
                // Raw firmware-only probes establish master mute/fader,
                // balance, LR assignment, icon and color transfer.
                offsets.extend(0..=5);
            } else {
                // Aux send source, LR mute/pan policy, mute/fader, icon and
                // color copy in the native firmware. +5 is an integer icon,
                // never a floating-point master pan.
                offsets.extend(0..=6);
            }
            for offset in offsets {
                set(
                    pair.bases[destination] + offset,
                    self.parameters[(pair.bases[source] + offset) as usize - 1].0,
                );
            }
            if pair.subgroup && value == 2. {
                // Firmware centers both pans after right-to-left copying.
                set(pair.bases[0] + 2, 0);
                set(pair.bases[1] + 2, 0);
            }
            let source_name = self.names[pair.names[source] as usize - 1].0.clone();
            let old = &self.names[pair.names[destination] as usize - 1];
            names[pair.names[destination] as usize - 1] = (
                source_name.clone(),
                old.1.wrapping_add(u64::from(old.0 != source_name)),
                old.2,
            );
            if !pair.subgroup {
                for strip in 0..crate::strips::STRIP_COUNT as u16 {
                    let (table, channel) = crate::strips::resolve(openfader_core::StripId(strip))?;
                    let slots = pair.members.each_ref().map(|m| {
                        m.rsplit('/')
                            .next()
                            .expect("stable Aux key")
                            .parse::<u32>()
                            .expect("native Aux number")
                    });
                    for suffix in ["level", "mute"] {
                        let from =
                            table.address(channel, &format!("aux{}_{}", slots[source], suffix));
                        let to = table
                            .address(channel, &format!("aux{}_{}", slots[destination], suffix));
                        if let (Ok(from), Ok(to)) = (from, to) {
                            set(to, self.parameters[from as usize - 1].0);
                        }
                    }
                }
            }
        }
        if !pair.subgroup && value != 0. && before == 0 {
            let left = pair.members[0]
                .rsplit('/')
                .next()
                .expect("stable Aux key")
                .parse::<u32>()?;
            for strip in 0..crate::strips::STRIP_COUNT as u16 {
                let (table, channel) = crate::strips::resolve(openfader_core::StripId(strip))?;
                if let Ok(pan) = table.address(channel, &format!("aux{left}_pan")) {
                    set(pan, 0);
                }
            }
        }
        Ok(Self {
            parameters,
            globals: self.globals.clone(),
            names,
        })
    }
    fn verify_expected(&self, wanted: &Self) -> anyhow::Result<()> {
        // Before the fresh full push, changed fields can still show their old
        // observation. Reject extra transitions immediately; compare exact raw
        // values once each address has a newer independent receipt.
        for (now, expected) in self
            .parameters
            .iter()
            .chain(&self.globals)
            .zip(wanted.parameters.iter().chain(&wanted.globals))
        {
            anyhow::ensure!(
                now.1 <= expected.1,
                "Output link peer/ABA change; result uncertain"
            );
            if now.2 > expected.2 {
                anyhow::ensure!(
                    now.0 == expected.0 && now.1 == expected.1,
                    "Output link native side effects differ; result uncertain"
                );
            }
        }
        for (now, expected) in self.names.iter().zip(&wanted.names) {
            anyhow::ensure!(
                now.1 <= expected.1,
                "Output link name changed again; result uncertain"
            );
            if now.2 > expected.2 {
                anyhow::ensure!(
                    now.0 == expected.0 && now.1 == expected.1,
                    "Output link native name side effects differ; result uncertain"
                );
            }
        }
        Ok(())
    }
    fn fresh_after(&self, (parameters, globals, names): (u64, u64, u64)) -> bool {
        self.parameters.iter().all(|v| v.2 > parameters)
            && self.globals.iter().all(|v| v.2 > globals)
            && self.names.iter().all(|v| v.2 > names)
    }
}
