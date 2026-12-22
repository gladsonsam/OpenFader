//! Ordered observations for the numbered rack. Insert mode, algorithm and
//! individual parameter revisions are independent so a knob does not revoke
//! a send gesture or an edit on another knob.
use super::*;
use openfader_core::fx::edit::{Edit, Guard, Receipt, View};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Parameters {
    revision: u64,
    values: BTreeMap<u8, Sample>,
    ready: bool,
    pairs: Vec<[String; 2]>,
    preset_fields: Vec<String>,
}

#[derive(Clone, Copy)]
struct Sample {
    at: Instant,
    revision: u64,
    value: Option<f32>,
}

pub(super) fn decode(effect: u8, par: u8, args: &[OscType]) -> Option<f32> {
    let def = fx::fx_param_def(effect, par)?;
    // The Combinator band locks have choices but use float positions.
    let indexed = def.options.is_some() && fx::fx_position_def(effect, par).is_none();
    match (indexed, args) {
        (true, [OscType::Int(_)]) | (false, [OscType::Float(_)]) => {
            fx::parse_fx_param(args, Some(&def)).ok()
        }
        _ => None,
    }
}

/// Firmware 1.20 pads its 64-position parameter container with NaN.
/// A changed layout must never be merged into the previous algorithm.
pub(super) fn image(effect: u8, args: &[OscType]) -> Option<Vec<f32>> {
    let used = usize::from(fx::fx_param_count(effect)?);
    if args.len() != fx::PARAM_COUNT
        || used > args.len()
        || !args[used..]
            .iter()
            .all(|arg| matches!(arg, OscType::Float(v) if v.is_nan()))
    {
        return None;
    }
    args[..used]
        .iter()
        .enumerate()
        .map(|(i, arg)| decode(effect, i as u8 + 1, std::slice::from_ref(arg)))
        .collect()
}

/// One-based parameters a preset of this effect stores.
pub(super) fn stored(effect: u8) -> impl Iterator<Item = u8> {
    (1..=fx::fx_param_count(effect).unwrap_or(0)).filter(move |&par| {
        fx::fx_param_def(effect, par)
            .is_some_and(|def| def.preset && !def.inferred && positions(effect, par).is_some())
    })
}

/// Steps between the ends of a control.
fn positions(effect: u8, par: u8) -> Option<u32> {
    fx::fx_position_def(effect, par)
        .map(|p| p.steps)
        .or_else(|| {
            let options = fx::fx_param_def(effect, par)?.options?;
            Some(options.len().saturating_sub(1) as u32)
        })
        .filter(|steps| *steps > 0)
}

/// The desk rounds a value between two positions, so refuse it.
pub(super) fn check_position(effect: u8, par: u8, value: f32) -> anyhow::Result<()> {
    let value = fx::check_value(value)?;
    let steps = positions(effect, par)
        .ok_or_else(|| anyhow::anyhow!("FX positions unavailable."))? as f32;
    anyhow::ensure!(
        (value * steps).round() / steps == value,
        "Invalid FX position."
    );
    Ok(())
}

impl Parameters {
    pub(super) fn reset(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.values.clear();
        self.pairs.clear();
        self.preset_fields.clear();
        self.ready = false;
    }

    // A desk type change arrives before the new leaves and again after
    // the last one. Never project a partial bank into an open editor.
    pub(super) fn finish(&mut self, effect: u8) -> bool {
        if self.ready {
            return false;
        }
        self.ready = fx::fx_param_count(effect).is_some_and(|count| {
            self.values.len() == usize::from(count)
                && self.values.values().all(|sample| sample.value.is_some())
        });
        if self.ready {
            self.preset_fields = stored(effect).map(|par| format!("par{par:02}")).collect();
            self.pairs = fx::fx_link_offset(effect)
                .into_iter()
                .flat_map(|n| {
                    (1..=n).map(move |a| [format!("par{a:02}"), format!("par{:02}", a + n)])
                })
                .collect();
        }
        self.ready
    }

    pub(super) fn observe(
        &mut self,
        effect: u8,
        leaf: &str,
        args: &[OscType],
        at: Instant,
    ) -> bool {
        let mut changed = false;
        let visible = self.ready;
        let mut update = |par, value: Option<f32>| {
            if fx::fx_param_def(effect, par).is_none() {
                return;
            }
            let old = self.values.get(&par);
            if old.is_some_and(|p| p.at > at) {
                return;
            }
            if value.is_none() {
                self.ready = false;
            }
            let different = old.is_none_or(|p| p.value != value);
            let revision = old
                .map_or(0, |p| p.revision)
                .wrapping_add(u64::from(different));
            self.values.insert(
                par,
                Sample {
                    at,
                    revision,
                    value,
                },
            );
            changed |= different;
        };
        if leaf == "par" {
            let Some(values) = image(effect, args) else {
                if !self.values.is_empty() {
                    self.reset();
                }
                return visible;
            };
            for (i, value) in values.into_iter().enumerate() {
                update(i as u8 + 1, Some(value));
            }
        } else if let Some(par) = leaf.strip_prefix("par/").and_then(|n| n.parse::<u8>().ok()) {
            update(par, decode(effect, par, args));
        }
        changed && visible
    }
}

impl XAirDriver {
    /// Recover on the existing numbered-rack poll or connection fill. A
    /// separate engine cache can still contain the old row after receive
    /// lag or native recall, even when the algorithm name stayed the same.
    pub async fn repair_fx_slot(&self, slot: u8) -> bool {
        let Ok(address) = fx::fx_type(slot) else {
            return false;
        };
        if !self.known_model() {
            return false;
        }
        let generation = self.connection_generation.load(Ordering::Acquire);
        {
            let cache = self.fx_insert.lock().unwrap();
            if cache.generation != generation || cache.slots[usize::from(slot - 1)].parameters.ready
            {
                return false;
            }
        }
        let Ok(_lane) = self.fx_slot_write.try_lock() else {
            return true;
        };
        let Some(session) = self.session().await.ok().and_then(|s| s.as_ref().cloned()) else {
            return true;
        };
        if generation != self.connection_generation.load(Ordering::Acquire) {
            return true;
        }
        let Ok(start) = session.query_timeout(&address, TIMEOUT).await else {
            return false;
        };
        let Ok(effect) = fx::parse_fx_type(&start.args) else {
            return false;
        };
        let Ok(row) = session
            .query_timeout(&format!("/fx/{slot}/par"), TIMEOUT)
            .await
        else {
            return false;
        };
        let Ok(end) = session.query_timeout(&address, TIMEOUT).await else {
            return false;
        };
        fx::parse_fx_type(&end.args).ok() == Some(effect) && image(effect, &row.args).is_some()
    }

    /// A rack edit affects the same possible insert owners as a mode change.
    pub fn fx_parameter_members(&self, slot: u8) -> Option<Vec<String>> {
        let target = self.fx_slot_target(slot)?;
        let mut row = self
            .fx_insert_controls()
            .into_iter()
            .find(|row| row.target == target && row.current.as_ref().is_some_and(|v| v.verified))?;
        row.members.push(target);
        Some(row.members)
    }

    /// An empty guarded view remains guarded during repair. A disconnected or
    /// incomplete slot must never fall through to the legacy raw writer.
    pub fn fx_parameter_view(&self, slot: u8, epoch: u64) -> Option<View> {
        if !self.known_model() {
            return None;
        }
        let index = usize::from(fx::check_slot(slot).ok()? - 1);
        let cache = self.fx_insert.lock().unwrap();
        let state = &cache.slots[index];
        let mut view = View {
            algorithm: "-".to_owned(),
            params: BTreeMap::new(),
            guard: Guard {
                slot: Some(slot),
                driver: self.name().into(),
                epoch,
                generation: cache.generation,
                revision: state.parameters.revision,
                scope_revision: state.revision,
                pairs: Vec::new(),
                preset_fields: Vec::new(),
                params: BTreeMap::new(),
            },
        };
        if self.connected.load(Ordering::Acquire)
            && self.connection_generation.load(Ordering::Acquire) == cache.generation
        {
            if let Some(name) = state.effect.and_then(fx::fx_effect_name) {
                view.algorithm = name.into();
                if !state.parameters.ready {
                    return Some(view);
                }
                view.guard.pairs = state.parameters.pairs.clone();
                view.guard.preset_fields = state.parameters.preset_fields.clone();
                for (par, sample) in &state.parameters.values {
                    if let Some(value) = sample.value {
                        let key = format!("par{par:02}");
                        view.params.insert(key.clone(), value);
                        view.guard.params.insert(key, sample.revision);
                    }
                }
            }
        }
        Some(view)
    }

    fn fx_sample(&self, cache: &Cache, edit: &Edit, par: u8, effect: u8) -> anyhow::Result<Sample> {
        let state = &cache.slots[usize::from(edit.slot - 1)];
        anyhow::ensure!(
            self.known_model()
                && self.connected.load(Ordering::Acquire)
                && self.connection_generation.load(Ordering::Acquire) == edit.generation
                && cache.generation == edit.generation
                && state.effect == Some(effect)
                && state.parameters.ready
                && state.parameters.revision == edit.revision,
            "FX algorithm or connection changed."
        );
        if let Some(peer) = &edit.paired {
            anyhow::ensure!(
                state.mode.is_some() && state.revision == peer.scope_revision,
                "FX mode changed."
            );
        }
        state
            .parameters
            .values
            .get(&par)
            .copied()
            .ok_or_else(|| anyhow::anyhow!("FX parameter unavailable."))
    }

    /// A type query after the parameter is an ordered receive barrier. Check
    /// both the direct replies and the matching receive-plane revisions.
    async fn confirm_fx_parameter(
        &self,
        session: &OscSession,
        edit: &Edit,
        knob: &Knob,
        effect: u8,
        value: f32,
    ) -> anyhow::Result<()> {
        let paired = edit.paired.is_some();
        let algorithm = if paired {
            format!("/fx/{}", edit.slot)
        } else {
            fx::fx_type(edit.slot)?
        };
        let same_type = |args: &[OscType]| match args {
            [OscType::Int(i)] if !paired => *i == i32::from(effect),
            [OscType::Int(i), OscType::Int(0..=1)] if paired => *i == i32::from(effect),
            _ => false,
        };
        let after = value != knob.expected;
        let received = self.fx_insert.lock().unwrap().received.clone();
        if after {
            // A query sent immediately after the write can still return the
            // pre-write value. Cross a different address first, without
            // making another write or accepting a different algorithm.
            let (_, reply) = session.query_received_timeout(&algorithm, TIMEOUT).await?;
            anyhow::ensure!(same_type(&reply.args), "FX algorithm changed.");
        }
        for round in 0..3 {
            let (at, reply) = session
                .query_received_timeout(&knob.address, TIMEOUT)
                .await?;
            let (end, kind) = session.query_received_timeout(&algorithm, TIMEOUT).await?;
            anyhow::ensure!(same_type(&kind.args), "FX algorithm changed.");
            let direct = decode(effect, knob.par, &reply.args);
            let sample = tokio::time::timeout(TIMEOUT, async {
                loop {
                    let notified = received.notified();
                    {
                        let cache = self.fx_insert.lock().unwrap();
                        let state = &cache.slots[usize::from(edit.slot - 1)];
                        if state.effect_at.is_some_and(|t| t >= end)
                            && (!paired || state.mode_at.is_some_and(|t| t >= end))
                        {
                            return self.fx_sample(&cache, edit, knob.par, effect);
                        }
                    }
                    notified.await;
                }
            })
            .await
            .map_err(|_| anyhow::anyhow!("FX readback incomplete."))??;
            let target = knob.matches(sample, value);
            if sample.at >= at && direct == Some(value) && target {
                return Ok(());
            }
            let old = knob.matches(sample, knob.expected);
            anyhow::ensure!(
                after
                    && round < 2
                    && sample.at >= at
                    && direct == Some(knob.expected)
                    && (old || target),
                "FX parameter changed."
            );
            tokio::time::sleep(Duration::from_millis(8)).await;
        }
        anyhow::bail!("FX readback incomplete.")
    }

    pub async fn edit_fx_parameter(
        &self,
        edit: &Edit,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Receipt> {
        self.edit_fx_parameter_checked(edit, check, &|| Ok(()))
            .await
    }

    pub async fn edit_fx_parameter_checked(
        &self,
        edit: &Edit,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
        before_send: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Receipt> {
        let effect = (fx::FX_TYPE_MIN..=fx::FX_TYPE_MAX)
            .find(|i| fx::fx_effect_name(*i) == Some(edit.algorithm.as_str()))
            .ok_or_else(|| anyhow::anyhow!("Unknown FX algorithm."))?;
        let value = fx::check_value(edit.value)?;
        let mut knobs = vec![Knob::new(
            edit,
            effect,
            &edit.id,
            edit.expected,
            edit.param_revision,
        )?];
        if let Some(peer) = &edit.paired {
            let half = fx::fx_link_offset(effect)
                .ok_or_else(|| anyhow::anyhow!("FX link unavailable."))?;
            let par = knobs[0].par;
            let other = if par <= half { par + half } else { par - half };
            anyhow::ensure!(
                peer.id == format!("par{other:02}") && value != edit.expected,
                "Invalid FX pair."
            );
            knobs.push(Knob::new(
                edit,
                effect,
                &peer.id,
                peer.expected,
                peer.param_revision,
            )?);
        }
        let _lane = if edit.preset.is_some() {
            self.fx_slot_write
                .try_lock()
                .map_err(|_| anyhow::anyhow!("FX slot busy."))?
        } else {
            self.fx_slot_write.lock().await
        };
        let _assignments = edit
            .preset
            .as_ref()
            .map(|_| self.output_misc_write.try_lock())
            .transpose()
            .map_err(|_| anyhow::anyhow!("Insert assignments busy."))?;
        check()?;
        let session = self.session().await?.as_ref().unwrap().clone();
        let preset = edit
            .preset
            .as_ref()
            .map(|step| preset::Proof::new(self, &session, edit, step))
            .transpose()?;
        // Check both observations atomically. Between writes only our own
        // first change is permitted, even if a peer restores the old value.
        let valid = |applied: usize| {
            check()?;
            if let Some(proof) = &preset {
                proof.check(self, applied != 0)?;
            }
            let cache = self.fx_insert.lock().unwrap();
            for (i, knob) in knobs.iter().enumerate() {
                let sample = self.fx_sample(&cache, edit, knob.par, effect)?;
                let wanted = if i < applied { value } else { knob.expected };
                anyhow::ensure!(knob.matches(sample, wanted), "FX parameter changed.");
            }
            Ok(())
        };
        valid(0)?;
        before_send()?;
        if let Some(proof) = &preset {
            proof.confirm(self, &session, effect, false).await?;
        }
        for knob in &knobs {
            self.confirm_fx_parameter(&session, edit, knob, effect, knob.expected)
                .await?;
        }
        valid(0)?;
        let mut sent = false;
        let result: anyhow::Result<()> = async {
            for (i, knob) in knobs.iter().enumerate() {
                if value != knob.expected {
                    session
                        .send_checked(&knob.address, vec![knob.arg.clone()], &|| {
                            valid(i)?;
                            // Stop can still arrive during either preflight read.
                            // Once issued, finish the independent receipt.
                            before_send()
                        })
                        .await?;
                    sent = true;
                }
                self.confirm_fx_parameter(&session, edit, knob, effect, value)
                    .await?;
                valid(i + 1)?;
            }
            if let Some(proof) = &preset {
                if sent {
                    proof.confirm(self, &session, effect, true).await?;
                    valid(1)?;
                }
            }
            if knobs.len() > 1 {
                // Verify the first side again after the second side settled.
                self.confirm_fx_parameter(&session, edit, &knobs[0], effect, value)
                    .await?;
                valid(knobs.len())?;
            }
            Ok(())
        }
        .await;
        result.map_err(|e| match (sent, edit.paired.is_some()) {
            (false, _) => e,
            (true, false) => anyhow::anyhow!("FX result uncertain. {e}"),
            (true, true) => anyhow::anyhow!("FX link incomplete. Check both banks. {e}"),
        })?;
        Ok(Receipt {
            value,
            param_revision: knobs[0].revision_for(value),
            paired_revision: knobs.get(1).map(|k| k.revision_for(value)),
        })
    }
}

struct Knob {
    par: u8,
    address: String,
    expected: f32,
    revision: u64,
    arg: OscType,
}

impl Knob {
    fn new(
        edit: &Edit,
        effect: u8,
        id: &str,
        expected: f32,
        revision: u64,
    ) -> anyhow::Result<Self> {
        let par = id
            .strip_prefix("par")
            .and_then(|n| n.parse::<u8>().ok())
            .filter(|n| *n != 0 && id == format!("par{n:02}"))
            .ok_or_else(|| anyhow::anyhow!("Invalid FX parameter."))?;
        let address = fx::fx_param(edit.slot, par - 1)?;
        let def = fx::fx_param_def(effect, par)
            .ok_or_else(|| anyhow::anyhow!("FX parameter unavailable."))?;
        let value = edit.value;
        fx::check_value(expected)?;
        check_position(effect, par, value)?;
        let arg = XAirDriver::fx_parameter_arg(effect, par, value, Some(def))?;
        Ok(Self {
            par,
            address,
            expected,
            revision,
            arg,
        })
    }

    fn revision_for(&self, value: f32) -> u64 {
        self.revision
            .wrapping_add(u64::from(value != self.expected))
    }

    fn matches(&self, sample: Sample, value: f32) -> bool {
        sample.revision == self.revision_for(value) && sample.value == Some(value)
    }
}
