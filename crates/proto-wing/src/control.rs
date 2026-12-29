//! Guarded command validation: source pinning, model checks and strip writes.
use crate::{
    delay,
    groups::{self, group_assignment, tag_mapping},
    mapping::{self, mapping, root, Mapping, WireKind, STRIPS},
    preamp_users::Check,
    routing::ROUTING_GROUPS,
    shared_reads::RENEW,
    source, WingDriver, QUERY_TIMEOUT,
};
use anyhow::{ensure, Context};
use openfader_core::{MixerDriver, ParamValue, StripId};
use rosc::OscType;
use std::time::Duration;
pub(crate) fn number(v: ParamValue) -> anyhow::Result<f32> {
    if let ParamValue::Float(v) = v {
        Ok(v)
    } else {
        anyhow::bail!("WING: expected number")
    }
}
pub(crate) fn boolean(v: ParamValue) -> anyhow::Result<bool> {
    if let ParamValue::Bool(v) = v {
        Ok(v)
    } else {
        anyhow::bail!("WING: expected bool")
    }
}

/// Send pan links read from the mixer, by strip and send slot.
#[derive(Default)]
pub(crate) struct SendPanLinks {
    entries: std::collections::HashMap<(StripId, u16), u8>,
    revision: u64,
}

impl SendPanLinks {
    fn set(&mut self, strip: StripId, slot: u16, link: u8) {
        let key = (strip, slot);
        let changed = if link == 0 {
            self.entries.remove(&key).is_some()
        } else {
            self.entries.insert(key, link) != Some(link)
        };
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.revision = self.revision.wrapping_add(1);
    }
}

/// The send slot whose pan parameter this is, if it has a pan link.
pub(crate) fn send_pan_slot(param: &str) -> Option<u16> {
    let rest = param.strip_prefix("send")?;
    let (slot, leaf) = rest.split_once('_')?;
    if leaf != "pan" {
        return None;
    }
    let slot: u16 = slot.parse().ok()?;
    (1..=24).contains(&slot).then_some(slot)
}

/// A bus send slot that would feed the bus itself.
fn self_send(strip: StripId, param: &str) -> anyhow::Result<bool> {
    Ok(root(strip)?.1 == openfader_core::StripKind::Bus
        && param
            .strip_prefix("send")
            .and_then(|p| p.split_once('_'))
            .and_then(|(n, _)| n.parse::<u16>().ok())
            .is_some_and(|slot| slot <= 16 && strip.0 - 48 + 1 == slot))
}

fn model_mapping(strip: StripId, block: &str) -> anyhow::Result<Mapping> {
    Ok(Mapping {
        path: format!("{}/{block}/mdl", root(strip)?.0),
        kind: WireKind::Text(32),
        model: None,
    })
}
fn ensure_model(current: &ParamValue, model: &str) -> anyhow::Result<()> {
    ensure!(
        *current == ParamValue::Text(model.into()),
        "WING: this control requires the {model} model; the loaded model has different parameters"
    );
    Ok(())
}

impl WingDriver {
    /// Read plink values from a strip node dump, without another query per send.
    pub(crate) fn learn_send_pan_links(&self, strip: StripId, text: &str) {
        let Ok((_, kind)) = root(strip) else {
            return;
        };
        if !matches!(
            kind,
            openfader_core::StripKind::In | openfader_core::StripKind::Ret
        ) {
            return;
        }
        let Some(settings) = crate::changes::known_settings(text) else {
            return;
        };
        let mut links = self.send_pan_links.lock().unwrap();
        for (key, value) in settings {
            let Some(rest) = key.strip_prefix("send/") else {
                continue;
            };
            let Some((target, leaf)) = rest.split_once('/') else {
                continue;
            };
            if leaf != "plink" {
                continue;
            }
            let Some(slot) = (match target.strip_prefix("MX") {
                Some(number) => number
                    .parse::<u16>()
                    .ok()
                    .filter(|n| (1..=8).contains(n))
                    .map(|n| 16 + n),
                None => target
                    .parse::<u16>()
                    .ok()
                    .filter(|n| (1..=16).contains(n)),
            }) else {
                continue;
            };
            let Ok(link) = value.trim().parse::<u8>() else {
                continue;
            };
            if link <= 2 {
                links.set(strip, slot, link);
            }
        }
    }

    pub(crate) fn reset_send_pan_links(&self) {
        self.send_pan_links.lock().unwrap().clear();
    }

    /// Another number whenever the set of offered send pans changes.
    pub fn catalogue_revision(&self) -> u64 {
        self.send_pan_links.lock().unwrap().revision
    }

    /// Which strips still have a usable pan for this send parameter.
    pub fn applicable_strips(&self, param: &str) -> Option<Vec<u16>> {
        let slot = send_pan_slot(param)?;
        let links = self.send_pan_links.lock().unwrap();
        Some(
            (0..48u16)
                .filter(|&index| {
                    !matches!(
                        links.entries.get(&(StripId(index), slot)),
                        Some(&1) | Some(&2)
                    )
                })
                .collect(),
        )
    }

    fn send_pan_link_reason(&self, strip: StripId, param: &str) -> Option<&'static str> {
        let slot = send_pan_slot(param)?;
        match self.send_pan_links.lock().unwrap().entries.get(&(strip, slot)) {
            Some(&1) => Some("Send pan follows the channel pan."),
            Some(&2) => Some("Send pan follows the channel pan reversed."),
            _ => None,
        }
    }

    async fn loaded_model(&self, strip: StripId, block: &str) -> anyhow::Result<ParamValue> {
        self.read(&model_mapping(strip, block)?).await
    }
    /// How long ago the same gesture found this model, if that still counts.
    pub(crate) fn model_age(
        &self,
        session: &std::sync::Arc<openfader_transport::OscSession>,
        strip: StripId,
        m: &Mapping,
    ) -> anyhow::Result<Option<Duration>> {
        let Some((block, model)) = m.model else {
            return Ok(None);
        };
        if openfader_transport::edit::made().is_none() {
            return Ok(None);
        }
        let mapping = model_mapping(strip, block)?;
        let seen = self.shared_reads.recent(session, &mapping.path);
        Ok(seen
            .filter(|(_, reply)| mapping.decode(reply).ok() == Some(ParamValue::Text(model.into())))
            .map(|(age, _)| age))
    }
    /// Whether an input strip shows the name and color of its source.
    pub(crate) async fn follows_source(&self, strip: StripId) -> anyhow::Result<bool> {
        let Ok(link) = mapping(strip, source::LINK) else {
            return Ok(false);
        };
        Ok(self.read(&link).await? == ParamValue::Bool(true)
            && !self.selected_source(strip).await?.starts_with("OFF"))
    }
    /// The route feeding the strip's selected main/alternate input.
    pub(crate) async fn selected_source(&self, strip: StripId) -> anyhow::Result<String> {
        let selector = self.read(&mapping(strip, "source_select")?).await?;
        self.routing_source(
            strip,
            if selector == ParamValue::Float(1.) {
                "alt"
            } else {
                "main"
            },
        )
        .await
    }
    pub(crate) async fn check_model(&self, strip: StripId, m: &Mapping) -> anyhow::Result<()> {
        if let Some((block, model)) = m.model {
            let current = self.loaded_model(strip, block).await?;
            ensure_model(&current, model)?;
        }
        Ok(())
    }
    /// Capture only fields that exist for the current strip and loaded model.
    /// An unreadable selector is an error, not evidence of inapplicability.
    pub async fn capture_applicable(&self, strip: StripId, param: &str) -> anyhow::Result<bool> {
        if group_assignment(param).is_some() {
            return Ok(tag_mapping(strip).is_ok());
        }
        if param == delay::VALUE {
            return Ok(self.delay_state(strip).await?.editable);
        }
        if matches!(param, "source_a" | "source_b") {
            return Ok(strip.0 < 48);
        }
        if matches!(param, "gain" | "phantom" | source::MODE) {
            let route = self.selected_source(strip).await?;
            let Some((group, index)) = route.split_once(' ') else {
                return Ok(false);
            };
            if matches!(param, "gain" | "phantom") {
                if !matches!(group, "LCL" | "A" | "B" | "C") {
                    return Ok(false);
                }
                return Ok(self.check_source(group, index.parse()?).is_ok());
            }
            if matches!(group, "BUS" | "MAIN" | "MTX") {
                return Ok(false);
            }
            return self.source_mode_writable(strip).await;
        }
        // A bus cannot feed itself; the family-wide send catalogue also
        // contains these per-strip holes, so never capture them for recall.
        if self_send(strip, param)? {
            return Ok(false);
        }
        if self.send_pan_link_reason(strip, param).is_some() {
            return Ok(false);
        }
        let m = match mapping(strip, param) {
            Ok(m) => m,
            Err(_) => return Ok(false),
        };
        // Fixed middle-band types are derived from the loaded standard EQ,
        // not writable leaves (notably band six on 8-band outputs).
        if matches!(m.kind, WireKind::Fixed(_)) {
            return Ok(false);
        }
        // A color that comes from the source is not one of the strip.
        if param == "color" && self.follows_source(strip).await? {
            return Ok(false);
        }
        if let Some(block) = crate::sidechain::filter_block(param) {
            return Ok(self.loaded_model(strip, block).await? != ParamValue::Text("CMB".into()));
        }
        if let Some((block, model)) = m.model {
            return Ok(self.loaded_model(strip, block).await? == ParamValue::Text(model.into()));
        }
        Ok(true)
    }

    pub async fn set_guarded(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        expected: &std::collections::BTreeMap<String, ParamValue>,
    ) -> anyhow::Result<()> {
        self.set_admitted(strip, param, value, expected, None).await
    }

    /// The same for a setting of a preamp. The check gets every strip that goes
    /// by it, right before the write.
    pub async fn set_preamp_checked(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        expected: &std::collections::BTreeMap<String, ParamValue>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        ensure!(
            matches!(param, "gain" | "phantom"),
            "WING: {param} is no preamp setting"
        );
        self.set_admitted(strip, param, value, expected, Some(check))
            .await
    }

    async fn set_admitted(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        expected: &std::collections::BTreeMap<String, ParamValue>,
        check: Option<Check<'_>>,
    ) -> anyhow::Result<()> {
        self.ensure_writable()?;
        if matches!(param, "source_a" | "source_b") {
            let ParamValue::Float(value) = value else {
                anyhow::bail!("WING: source requires numeric source ID")
            };
            ensure!(
                value.is_finite() && value >= 0. && value.fract() == 0.,
                "WING: invalid source ID"
            );
            let id = value as usize;
            let group = ROUTING_GROUPS
                .get(id / 1000)
                .context("WING: source group out of range")?
                .0;
            ensure!(group != "OFF" || id == 0, "WING: invalid Off source ID");
            let index = (id % 1000)
                .try_into()
                .context("WING: source index out of range")?;
            self.patch(
                strip,
                if param == "source_a" { "main" } else { "alt" },
                group,
                index,
            )
            .await?;
            return Ok(());
        }
        if param == source::MODE {
            let ParamValue::Text(tagged) = value else {
                anyhow::bail!("WING: source mode requires source-tagged text")
            };
            return self.set_source_mode(strip, &tagged).await;
        }
        if source::is_label(param) {
            let ParamValue::Text(tagged) = value else {
                anyhow::bail!("WING: source settings require source-tagged text")
            };
            return self.set_source_label(strip, param, &tagged).await;
        }
        ensure!(
            !matches!(param, source::EFFECTIVE | source::WRITABLE),
            "WING: input mode metadata is read-only"
        );
        if param == delay::VALUE {
            let ParamValue::Text(tagged) = value else {
                anyhow::bail!("WING: delay value requires unit-tagged text")
            };
            return self.set_delay_value(strip, &tagged).await;
        }
        if param == "delay_on" || param == delay::UNIT {
            return self.set_delay_switch(strip, param, value).await;
        }
        ensure!(param != delay::STATE, "WING: delay state is read-only");
        ensure!(
            crate::sidechain::listen(param).is_none(),
            "WING: use the key listen button"
        );
        if let Some(reason) = self.send_pan_link_reason(strip, param) {
            anyhow::bail!("WING: {}", reason.trim_end_matches('.'));
        }
        let session = self.session()?;
        let shared = self.writes.read().await;
        let strip_turn = self
            .strip_writes
            .get(usize::from(strip.0))
            .context("WING: strip out of range")?
            .lock()
            .await;
        self.ensure_current(&session)?;
        if let Some((kind, group)) = group_assignment(param) {
            let ParamValue::Bool(member) = value else {
                anyhow::bail!("WING: assignment requires boolean")
            };
            let m = tag_mapping(strip)?;
            let ParamValue::Text(tags) = self.read(&m).await? else {
                unreachable!()
            };
            let tags = groups::edit(&tags, kind, group, member)?;
            self.ensure_current(&session)?;
            let mut actual = ParamValue::Bool(false);
            // During a recall a lost write goes out again.
            for _ in 0..self.write_rounds(&session) {
                session
                    .send(&m.path, vec![OscType::String(tags.clone())])
                    .await?;
                actual = self.read(&m).await?;
                if matches!(&actual, ParamValue::Text(now) if groups::equivalent(&tags, now)) {
                    break;
                }
            }
            self.ensure_current(&session)?;
            let ParamValue::Text(actual) = actual else {
                anyhow::bail!("WING: invalid group tag readback")
            };
            ensure!(
                groups::equivalent(&tags, &actual),
                "WING: group tag readback did not match the requested edit"
            );
            self.scene_writes
                .param(&session, (strip, param), &m, &ParamValue::Text(tags), None);
            return Ok(());
        }
        let captured_preamp_source = expected.contains_key("source")
            || match expected.get("source_select") {
                Some(ParamValue::Float(value)) if *value == 0. => expected.contains_key("source_a"),
                Some(ParamValue::Float(value)) if *value == 1. => expected.contains_key("source_b"),
                _ => false,
            };
        if matches!(param, "gain" | "phantom") && !captured_preamp_source {
            ensure!(self.get_param(strip, source::AUTO).await? == ParamValue::Bool(false),
                "WING: automatic source switching requires a captured source context for preamp writes");
        }
        let m = if matches!(param, "gain" | "phantom") {
            self.preamp_mapping(strip, param).await?
        } else {
            mapping(strip, param)?
        };
        if param == "eq_mode" {
            let (_, kind) = root(strip)?;
            if let ParamValue::Float(index) = &value {
                let model = mapping::EQ_MODELS
                    .get(*index as usize)
                    .copied()
                    .context("WING: invalid EQ model")?;
                ensure!(
                    kind == openfader_core::StripKind::In || model != "MACH4",
                    "WING: only a channel EQ offers MACH4"
                );
                ensure!(
                    model != "PIA" || mapping::OUTPUTS.contains(&kind),
                    "WING: PIA requires an output EQ"
                );
            }
        }
        ensure!(
            !self_send(strip, param)?,
            "WING: a bus cannot send to itself"
        );
        if matches!(param, "name" | "color") && self.follows_source(strip).await? {
            // A recall restores the source and the link, which decide this.
            if self.write_rounds(&session) > 1 {
                return Ok(());
            }
            return self.stop_following(&session, strip, param, &value).await;
        }
        let arg = m.encode(value.clone())?;
        for (id, wanted) in expected {
            ensure!(
                self.get_param(strip, id).await? == *wanted,
                "Input source changed; reopen the control."
            );
        }
        if matches!(param, "gain" | "phantom") {
            ensure!(
                self.preamp_mapping(strip, param).await?.path == m.path,
                "Input source changed; reopen the control."
            );
            if let Some(check) = check {
                self.check_preamp(&session, strip, &m.path, check).await?;
            }
        }
        let rounds = self.write_rounds(&session);
        let seen = match rounds {
            1 => self.model_age(&session, strip, &m)?,
            _ => None,
        };
        if seen.is_none() {
            self.check_model(strip, &m).await?;
        }
        // The physical address was pinned before checking context. A later
        // desk-side route change cannot redirect this command to another preamp.
        self.ensure_current(&session)?;
        // The recall reads levels and mutes back itself: a fade sends many.
        let done = if rounds == 1 || matches!(param, "fader" | "mute") {
            session.send(&m.path, vec![arg]).await
        } else {
            let written = self.write_confirmed(&session, &m, &value, rounds).await;
            written.map(|taken| {
                self.scene_writes
                    .param(&session, (strip, param), &m, &value, taken);
            })
        };
        if m.path.ends_with("/mdl") {
            self.shared_reads.forget_recent();
        }
        done?;
        if let (true, Some((block, model))) = (seen.is_some_and(|age| age > RENEW), m.model) {
            // This move did not wait for the model, so it looks afterwards. The
            // next moves go by this reading and need not wait either.
            drop(strip_turn);
            drop(shared);
            if let Ok(current) = self.loaded_model(strip, block).await {
                ensure_model(&current, model)?;
            }
        }
        Ok(())
    }
    /// Send a value until a read shows that it arrived. Returns the value that
    /// the mixer has instead, if it is another one.
    async fn write_confirmed(
        &self,
        session: &openfader_transport::OscSession,
        m: &Mapping,
        value: &ParamValue,
        rounds: usize,
    ) -> anyhow::Result<Option<ParamValue>> {
        let arg = m.encode(value.clone())?;
        let before = self.read(m).await?;
        if same_step(&before, value) {
            return Ok(None);
        }
        for _ in 0..rounds {
            session.send(&m.path, vec![arg.clone()]).await?;
            // The mixer rounds to its own steps, so any other value than the
            // one before the write shows that it arrived.
            let now = self.read(m).await?;
            if now != before {
                return Ok((!same_step(&now, value)).then_some(now));
            }
        }
        anyhow::bail!("the mixer did not take this setting")
    }
    /// Give a strip that follows its source a name or color of its own. It
    /// keeps the rest of what it shows, and the source stays as it is. The
    /// link goes off last, so nothing changes until all of it has arrived.
    async fn stop_following(
        &self,
        session: &openfader_transport::OscSession,
        strip: StripId,
        param: &str,
        value: &ParamValue,
    ) -> anyhow::Result<()> {
        const ROUNDS: usize = 3;
        let other = if param == "name" { "color" } else { "name" };
        let shown = mapping::shown(strip, other).context("WING: no shown name")?;
        let icon = |leaf: &str| -> anyhow::Result<Mapping> {
            Ok(Mapping {
                path: format!("{}/{leaf}", root(strip)?.0),
                kind: WireKind::Int(0, 999),
                model: None,
            })
        };
        let shown_icon = icon("$icon")?;
        let (look, picture) = futures::join!(self.read(&shown), self.read(&shown_icon));
        self.write_confirmed(session, &mapping(strip, param)?, value, ROUNDS)
            .await?;
        // What cannot be read must not keep the strip from getting its name.
        if let Ok(look) = look {
            self.write_confirmed(session, &mapping(strip, other)?, &look, ROUNDS)
                .await?;
        }
        if let Ok(picture) = picture {
            self.write_confirmed(session, &icon("icon")?, &picture, ROUNDS)
                .await?;
        }
        let link = mapping(strip, source::LINK)?;
        self.write_confirmed(session, &link, &ParamValue::Bool(false), ROUNDS)
            .await
            .map(drop)
    }
    /// How often a write may go out. Only a recall confirms and repeats them:
    /// a hand on a control sends the next value anyway.
    pub(crate) fn write_rounds(&self, session: &openfader_transport::OscSession) -> usize {
        if session.logging_writes() {
            5
        } else {
            1
        }
    }
    /// The engine does not read stereo links of this mixer, so a recall
    /// relies on none and can start again after a network fault.
    pub fn scene_link_state(&self) -> openfader_core::link_settings::SceneLinkState {
        openfader_core::link_settings::SceneLinkState {
            settings: openfader_core::link_settings::StereoLinkSettings {
                bus_links: [false; 3],
                policies: [false; 4],
            },
            inputs: Vec::new(),
        }
    }
    pub fn log_scene_writes(&self, on: bool) -> anyhow::Result<()> {
        self.scene_writes.clear();
        self.session()?.log_writes(on);
        Ok(())
    }
    /// Reads that may be under way at the same time on this network.
    pub fn read_window(&self) -> usize {
        self.session().map_or(12, |session| session.read_window())
    }
    /// Values the load asks for at the same time. Many take several requests one
    /// after the other, and the session limits how many of those are under way.
    pub fn load_window(&self) -> usize {
        self.session()
            .map_or(12, |session| session.load_window() * 3)
    }
    /// Strips or processors that are read or set at the same time. A long round
    /// trip allows more of them, for the same number of packets per second.
    pub fn blocks_at_once(&self) -> usize {
        (self.read_window() / 4).max(8)
    }
    pub async fn clear_solos(&self) -> anyhow::Result<()> {
        self.ensure_writable()?;
        let session = self.session()?;
        let mut left = (0..STRIPS as u16)
            .map(|strip| Ok(format!("{}/$solo", root(StripId(strip))?.0)))
            .collect::<anyhow::Result<Vec<_>>>()?;
        // Only what is on now goes off. A solo that somebody presses
        // meanwhile stays.
        if let Ok(replies) = session.query_all(&left, QUERY_TIMEOUT).await {
            keep_on(&mut left, &replies);
        }
        self.ensure_current(&session)?;
        // The mixer reports nothing by itself, so a lost packet would leave a
        // solo on without a word.
        for _ in 0..3 {
            if left.is_empty() {
                return Ok(());
            }
            {
                // Not held for the answers, which other controls would wait for.
                let _guard = self.writes.write().await;
                self.ensure_current(&session)?;
                for path in &left {
                    session.send(path, vec![OscType::Int(0)]).await?;
                }
            }
            let replies = session.query_all(&left, QUERY_TIMEOUT).await?;
            self.ensure_current(&session)?;
            keep_on(&mut left, &replies);
        }
        if left.is_empty() {
            return Ok(());
        }
        anyhow::bail!("WING: {} solos are still on", left.len())
    }
}

/// Leave out the solos that the mixer shows as off.
fn keep_on(solos: &mut Vec<String>, replies: &[(std::time::Instant, rosc::OscMessage)]) {
    let mut replies = replies.iter();
    solos.retain(|_| {
        replies
            .next()
            .is_none_or(|(_, reply)| !matches!(reply.args.last(), Some(OscType::Int(0))))
    });
}

/// Whether two values can be the same step of the mixer's own scale.
pub(crate) fn same_step(now: &ParamValue, wanted: &ParamValue) -> bool {
    match (now, wanted) {
        (ParamValue::Float(now), ParamValue::Float(wanted)) => {
            (now - wanted).abs() <= (wanted.abs() * 0.004).max(0.01)
        }
        _ => now == wanted,
    }
}
