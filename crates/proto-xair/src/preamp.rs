//! Active physical preamp resolution. The OSC protocol has no compare-and-swap;
//! guarded writes pin the physical address and re-read the route before send.
use super::*;
use crate::models::ModelFacts;
use std::collections::BTreeMap;
use std::time::Instant;

pub(crate) mod observations;
pub(crate) mod scope;
pub(crate) mod signal;
pub(crate) mod stage;

/// The mixer still has the old value, so the write never arrived.
#[derive(Debug)]
struct WriteLost;

impl std::fmt::Display for WriteLost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "xair: preamp sent but not confirmed. Check the mixer. gain or phantom did not settle",
        )
    }
}

impl std::error::Error for WriteLost {}

/// The preamp is shared in another way than at the first look. Nothing was sent.
#[derive(Debug)]
struct ScopeMoved;

impl std::fmt::Display for ScopeMoved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("xair: preamp scope changed; reopen the control")
    }
}

impl std::error::Error for ScopeMoved {}

/// Times one scene setting is reviewed and sent when the network loses it.
const SCENE_SENDS: usize = 4;

const GAIN_SYNC: &str = "xair:gain_sync";
const NO_AUX_PHANTOM: &str = "Aux inputs have no 48V";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ActiveSource {
    pub(super) mode: i32,
    pub(super) index: i32,
}

#[derive(Clone, Copy)]
struct PreampTarget {
    headamp: u16,
    max_db: f32,
    phantom: bool,
}

/// The aux jacks are one stereo input. Headamp 17 sets the gain of both sides
/// and headamp 18 answers but has no function.
fn gain_source(analog: i32) -> i32 {
    if analog == 17 {
        16
    } else {
        analog
    }
}

impl ActiveSource {
    fn label(&self, model: Option<&ModelFacts>) -> String {
        input::source_label(model, self.mode, self.index)
    }
    /// Why gain and 48 V are missing on a source without a preamp we control.
    fn missing(&self, model: Option<&ModelFacts>) -> (String, String) {
        let both = |reason: &str| (reason.to_owned(), reason.to_owned());
        let Some(m) = model else {
            return both("Unknown mixer model");
        };
        match (self.mode, self.index) {
            (1, _) if m.usb_audio() => both("USB inputs have no preamp"),
            (1, _) => both("No USB audio on this mixer"),
            (_, 18) => both("No input selected"),
            (_, 16 | 17) => both("USB player has no preamp"),
            (_, n) if n < i32::from(m.inputs) => (
                "Line gain not supported".into(),
                "Line inputs have no 48V".into(),
            ),
            (_, n) => both(&format!("No connector for input {}", n + 1)),
        }
    }
    /// Line inputs on the smaller models have a gain control, but no source
    /// agrees on its address. The aux gain exists only beside the aux input.
    fn preamp(&self, model: Option<&ModelFacts>) -> anyhow::Result<PreampTarget> {
        let exists = model.is_some_and(|m| match self.index {
            n @ 0..=15 => m.has_mic_preamp(n),
            16 | 17 => m.aux_input(),
            _ => false,
        });
        anyhow::ensure!(
            self.mode == 0 && exists,
            "xair: active source has no controllable physical preamp"
        );
        Ok(PreampTarget {
            headamp: gain_source(self.index) as u16 + 1,
            max_db: if self.index < 16 { 60.0 } else { 20.0 },
            phantom: self.index < 16,
        })
    }
    /// The preamp of a source this model has, or `None` for a line input or
    /// the USB player. Edits that do not touch a preamp work on those too.
    fn optional_preamp(&self, model: Option<&ModelFacts>) -> anyhow::Result<Option<PreampTarget>> {
        let present = model.is_some_and(|m| match self.index {
            0..=15 => (self.index as u16) < m.inputs,
            16 | 17 => true,
            _ => false,
        });
        anyhow::ensure!(self.mode == 0 && present, "xair: no such analog input");
        Ok(self.preamp(model).ok())
    }
}

impl XAirDriver {
    pub(super) async fn active_source(&self, strip: StripId) -> anyhow::Result<ActiveSource> {
        let ch = self.check_channel(strip.0)?;
        let session = self.session().await?.as_ref().unwrap().clone();
        let mode_addr = format!("/ch/{ch:02}/preamp/rtnsw");
        let mode = input::source_selector(&session.query(&mode_addr).await?, 1)?;
        let addr = if mode == 0 {
            format!("/ch/{ch:02}/config/insrc")
        } else {
            input::config_rtnsrc(ch)
        };
        let index = input::source_selector(
            &session.query(&addr).await?,
            if mode == 0 { 18 } else { 17 },
        )?;
        anyhow::ensure!(
            input::source_selector(&session.query(&mode_addr).await?, 1)? == mode,
            "xair: input source mode changed while reading"
        );
        Ok(ActiveSource { mode, index })
    }

    /// Whether the channel still listens to this source. The bank and its
    /// selector are read together, as it is known what they have to be.
    async fn source_is(&self, strip: StripId, source: &ActiveSource) -> anyhow::Result<bool> {
        let ch = self.check_channel(strip.0)?;
        let session = self.session().await?.as_ref().unwrap().clone();
        let (addr, last) = if source.mode == 0 {
            (format!("/ch/{ch:02}/config/insrc"), 18)
        } else {
            (input::config_rtnsrc(ch), 17)
        };
        let mode_addr = format!("/ch/{ch:02}/preamp/rtnsw");
        let (mode, index) = tokio::try_join!(session.query(&mode_addr), session.query(&addr))?;
        Ok(input::source_selector(&mode, 1)? == source.mode
            && input::source_selector(&index, last)? == source.index)
    }

    pub(super) async fn active_source_label(&self, strip: StripId) -> anyhow::Result<String> {
        Ok(self.active_source(strip).await?.label(self.model_facts()))
    }

    pub(super) async fn active_preamp_state(&self, strip: StripId) -> anyhow::Result<String> {
        let source = self.active_source(strip).await?;
        self.preamp_state_of(strip, &source).await
    }

    /// State of a source the caller has just read.
    async fn preamp_state_of(
        &self,
        strip: StripId,
        source: &ActiveSource,
    ) -> anyhow::Result<String> {
        let target = source.preamp(self.model_facts()).ok();
        if self.known_model() && target.is_some() {
            let scope = match self.display_preamp_scope(strip, source).await {
                Ok(scope) => scope,
                Err(error) => match error.downcast_ref::<scope::Unanswered>() {
                    Some(gap) if gap.again => {
                        let reason = format!("Channel {} does not answer", gap.channel);
                        return Ok(serde_json::json!({
                            "gain_reason": reason,
                            "phantom_reason": reason,
                            "source": source.label(self.model_facts()),
                            "gain_available": false,
                            "phantom_available": false,
                        })
                        .to_string());
                    }
                    _ => return Err(error),
                },
            };
            let mut values = Vec::new();
            if scope.gain && scope.heads.len() > 1 {
                let session = self.session().await?.as_ref().unwrap().clone();
                values = scope.values(&session, "gain", None).await?;
                anyhow::ensure!(scope.current(self), "xair: preamp routing changed");
            }
            return scope.descriptor(self, &values);
        }
        let (gain, phantom) = match target {
            Some(t) => (None, (!t.phantom).then(|| NO_AUX_PHANTOM.to_owned())),
            None => {
                let (gain, phantom) = source.missing(self.model_facts());
                (Some(gain), Some(phantom))
            }
        };
        Ok(serde_json::json!({
            "gain_reason": gain,
            "phantom_reason": phantom,
            "source": source.label(self.model_facts()),
            "gain_available": target.is_some(),
            "gain_min": target.map(|_| -12.0),
            "gain_max": target.map(|t| t.max_db),
            "phantom_available": target.is_some_and(|t| t.phantom),
        })
        .to_string())
    }

    pub(super) async fn read_active_preamp(
        &self,
        strip: StripId,
        param: &str,
    ) -> anyhow::Result<ParamValue> {
        let source = self.active_source(strip).await?;
        let target = source.preamp(self.model_facts())?;
        anyhow::ensure!(
            param != "phantom" || target.phantom,
            "xair: active source has no phantom power"
        );
        let session = self.session().await?.as_ref().unwrap().clone();
        let reply = match param {
            "gain" => {
                session
                    .query(&headamp::headamp_gain(target.headamp))
                    .await?
            }
            "phantom" => {
                session
                    .query(&headamp::headamp_phantom(target.headamp))
                    .await?
            }
            _ => anyhow::bail!("xair: invalid preamp parameter"),
        };
        anyhow::ensure!(
            self.active_source(strip).await? == source,
            "xair: input source changed during preamp read"
        );
        if self.known_model() {
            return target.native_value(param, &reply);
        }
        match param {
            "gain" => {
                let wire = osc::fader_value(&reply)?;
                anyhow::ensure!(
                    wire.is_finite() && (0.0..=1.0).contains(&wire),
                    "xair: invalid headamp gain"
                );
                Ok(ParamValue::Float(-12.0 + (target.max_db + 12.0) * wire))
            }
            _ => osc::is_on(&reply).map(ParamValue::Bool),
        }
    }

    /// A synchronization approval cannot accompany a different control,
    /// a scene-only source, or an edit without its original gain and review.
    pub fn validate_gain_sync(
        &self,
        param: &str,
        expected: &BTreeMap<String, ParamValue>,
    ) -> anyhow::Result<()> {
        if let Some(flag) = expected.get(GAIN_SYNC) {
            anyhow::ensure!(
                param == "gain"
                    && self.known_model()
                    && flag == &ParamValue::Bool(true)
                    && matches!(expected.get("gain"), Some(ParamValue::Float(_)))
                    && matches!(expected.get("source"), Some(ParamValue::Text(_)))
                    && matches!(expected.get("xair:preamp_state"), Some(ParamValue::Text(_))),
                "xair: expected a reviewed gain match"
            );
        }
        Ok(())
    }

    pub async fn write_active_preamp_guarded(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        expected: &BTreeMap<String, ParamValue>,
    ) -> anyhow::Result<()> {
        self.write_active_preamp_guarded_checked(strip, param, value, expected, &|_| Ok(()))
            .await
    }

    pub async fn write_active_preamp_guarded_checked(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        expected: &BTreeMap<String, ParamValue>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        self.validate_gain_sync(param, expected)?;
        let expected_source = expected
            .get("source")
            .ok_or_else(|| anyhow::anyhow!("xair: preamp write requires captured active source"))?;
        let _lane = self.preamp_write.lock().await;
        let generation = self
            .connection_generation
            .load(std::sync::atomic::Ordering::Acquire);
        if self.known_model() {
            return self
                .write_verified_preamp(strip, param, value, expected, check, false)
                .await
                .map(drop);
        }
        let source = self.active_source(strip).await?;
        let target = source.preamp(self.model_facts())?;
        let members = self.preamp_control_members(strip).await?;
        check(&members)?;
        anyhow::ensure!(
            *expected_source == ParamValue::Text(source.label(self.model_facts())),
            "xair: input source changed; reopen the control"
        );
        for (id, value) in expected {
            if id != "source" {
                anyhow::ensure!(
                    self.get_param(strip, id).await? == *value,
                    "xair: input source changed; reopen the control"
                );
            }
        }
        let (address, args) = match (param, value) {
            ("gain", ParamValue::Float(db)) => {
                anyhow::ensure!(
                    db.is_finite() && (-12.0..=target.max_db).contains(&db),
                    "xair: gain outside active preamp range"
                );
                (
                    headamp::headamp_gain(target.headamp),
                    vec![OscType::Float((db + 12.0) / (target.max_db + 12.0))],
                )
            }
            ("phantom", ParamValue::Bool(on)) if target.phantom => (
                headamp::headamp_phantom(target.headamp),
                vec![codec::bool_arg(on)],
            ),
            _ => anyhow::bail!("xair: invalid preamp value"),
        };
        anyhow::ensure!(
            self.active_source(strip).await? == source
                && self
                    .connection_generation
                    .load(std::sync::atomic::Ordering::Acquire)
                    == generation,
            "xair: input source or connection changed; reopen the control"
        );
        anyhow::ensure!(
            self.preamp_control_members(strip).await? == members,
            "xair: shared preamp members changed; reopen the control"
        );
        check(&members)?;
        let session = self.session().await?.as_ref().unwrap().clone();
        anyhow::ensure!(
            self.connection_generation
                .load(std::sync::atomic::Ordering::Acquire)
                == generation,
            "xair: connection changed; reopen the control"
        );
        session.send(&address, args).await
    }

    /// The same for a move of the gain, as far as the last one told.
    pub(super) async fn recent_gain_members(&self, strip: StripId) -> Option<Vec<StripId>> {
        let scope = self.recent_preamp_scope(strip).await?;
        Some(scope.members)
    }

    /// Every strip that the preamp of this one reaches.
    pub(super) async fn preamp_control_members(
        &self,
        strip: StripId,
    ) -> anyhow::Result<Vec<StripId>> {
        if self.known_model() {
            return Ok(self.fresh_preamp_scope(strip).await?.members);
        }
        let source = self.active_source(strip).await?;
        let target = source.preamp(self.model_facts())?;
        let mut members = self.stereo_control_members(strip, "gain")?;
        for i in 0..16_u16 {
            let candidate = self.active_source(StripId(i)).await?;
            if candidate == source && !members.contains(&StripId(i)) {
                members.push(StripId(i));
            }
        }
        // The stereo aux return can also consume either physical aux side;
        // protect it even if its currently selected source is unknown.
        if !target.phantom && !members.contains(&StripId(35)) {
            members.push(StripId(35));
        }
        anyhow::ensure!(
            self.active_source(strip).await? == source,
            "xair: source changed during access check"
        );
        Ok(members)
    }

    pub async fn preamp_capture_applicable(
        &self,
        strip: StripId,
        param: &str,
    ) -> anyhow::Result<bool> {
        let source = self.active_source(strip).await?;
        Ok(source
            .preamp(self.model_facts())
            .is_ok_and(|target| param != "phantom" || target.phantom))
    }
}

pub(crate) fn mic_gain_db(wire: f32) -> anyhow::Result<f32> {
    native_gain_db(wire, headamp::GAIN_MAX_DB)
}

fn native_gain_db(wire: f32, max: f32) -> anyhow::Result<f32> {
    anyhow::ensure!((0.0..=1.0).contains(&wire), "xair: invalid gain position");
    let db = headamp::GAIN_MIN_DB + (max - headamp::GAIN_MIN_DB) * wire;
    let native = (db / headamp::GAIN_STEP_DB).round() * headamp::GAIN_STEP_DB;
    anyhow::ensure!((db - native).abs() < 0.0001, "xair: invalid gain position");
    Ok(native)
}

impl PreampTarget {
    fn native_value(self, param: &str, msg: &OscMessage) -> anyhow::Result<ParamValue> {
        match (param, msg.args.as_slice()) {
            ("gain", [OscType::Float(wire)]) => {
                let db = if self.max_db == headamp::GAIN_MAX_DB {
                    mic_gain_db(*wire)?
                } else {
                    native_gain_db(*wire, self.max_db)?
                };
                Ok(ParamValue::Float(db))
            }
            ("phantom", [OscType::Int(on @ 0..=1)]) if self.phantom => {
                Ok(ParamValue::Bool(*on == 1))
            }
            _ => anyhow::bail!("xair: invalid physical preamp readback"),
        }
    }
}

impl scope::Scope {
    /// Read distinct physical addresses even when several strips select
    /// the same headamp. Only like-for-like mic gains can form a component.
    async fn values(
        &self,
        session: &OscSession,
        param: &str,
        publishing_gain: Option<&ParamValue>,
    ) -> anyhow::Result<Vec<ParamValue>> {
        let target = self.source.preamp(self.model)?;
        let mut values = Vec::with_capacity(self.heads.len());
        for &head in &self.heads {
            let path = match param {
                "gain" if self.gain => headamp::headamp_gain(head),
                "phantom" if self.phantom && self.heads.len() == 1 => {
                    headamp::headamp_phantom(head)
                }
                _ => anyhow::bail!("xair: preamp control unavailable for this source or link"),
            };
            let reply = if let Some(desired) = publishing_gain {
                let desired = desired.clone();
                session
                    .query_write_readback(&path, move |msg| {
                        target.native_value("gain", msg).is_ok_and(|v| v == desired)
                    })
                    .await?
            } else {
                session.query(&path).await?
            };
            values.push(target.native_value(param, &reply)?);
        }
        Ok(values)
    }

    fn gain_revisions(&self, driver: &XAirDriver) -> Vec<u64> {
        self.heads
            .iter()
            .map(|&head| {
                driver.preamp_scope.gain_revisions[usize::from(head - 1)]
                    .load(std::sync::atomic::Ordering::Acquire)
            })
            .collect()
    }

    // The raw descriptor is the reviewed preimage. Equal gain changes
    // keep the normal guard stable, while a mismatch names every endpoint.
    fn descriptor(&self, driver: &XAirDriver, values: &[ParamValue]) -> anyhow::Result<String> {
        let mut state = self.state.clone();
        if values.windows(2).any(|v| v[0] != v[1]) {
            let mut gains = Vec::new();
            for (&head, value) in self.heads.iter().zip(values) {
                let ParamValue::Float(db) = value else {
                    anyhow::bail!("xair: invalid linked gain readback");
                };
                gains.push(serde_json::json!({
                    "source": input::source_label(self.model, 0, i32::from(head - 1)),
                    "gain_db": db,
                }));
            }
            state["gain_sync"] = serde_json::Value::Array(gains);
            state["gain_revisions"] = serde_json::json!(self.gain_revisions(driver));
        }
        Ok(state.to_string())
    }
}

// A cancelled confirmation still invalidates every affected review. A
// successful gain match must refresh the initiating descriptor as well.
struct RefreshAfterWrite<'a> {
    driver: &'a XAirDriver,
    scope: &'a scope::Scope,
    skip: Option<StripId>,
}

impl Drop for RefreshAfterWrite<'_> {
    fn drop(&mut self) {
        for &strip in &self.scope.members {
            if !self.scope.current(self.driver) || self.skip == Some(strip) {
                continue;
            }
            let _ = self.driver.update_tx.send(openfader_core::ParamUpdate {
                received_at: std::time::Instant::now(),
                strip,
                param: "_preamp_dirty".into(),
                value: ParamValue::Bool(true),
            });
        }
    }
}

impl XAirDriver {
    /// Keep an independent gain receipt tied to the physical head that
    /// was reviewed. A subsequent channel read might select another head.
    pub async fn write_live_gain(
        &self,
        strip: StripId,
        value: ParamValue,
        expected: &BTreeMap<String, ParamValue>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Option<(Instant, ParamValue)>> {
        self.validate_gain_sync("gain", expected)?;
        let _lane = self.preamp_write.lock().await;
        anyhow::ensure!(
            self.known_model()
                && expected.contains_key("xair:preamp_state")
                && expected.contains_key("gain"),
            "xair: reopen the gain control"
        );
        self.write_verified_preamp(strip, "gain", value, expected, check, true)
            .await
    }

    /// Set the gain or phantom power a scene asks for. Only a recall may send
    /// a lost write again. On a live edit the person at the control decides.
    pub async fn write_scene_preamp(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        expected: &BTreeMap<String, ParamValue>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let mut send = 1;
        let mut looked = 1;
        loop {
            let result = self
                .write_active_preamp_guarded_checked(strip, param, value.clone(), expected, check)
                .await;
            match result {
                Err(e) if send < SCENE_SENDS && e.is::<WriteLost>() => send += 1,
                // The look that found this out serves the next one.
                Err(e) if looked == 1 && e.is::<ScopeMoved>() => looked += 1,
                result => return result,
            }
        }
    }

    /// Caller holds the same lane as patch, link and preamp-policy writes.
    async fn write_verified_preamp(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        expected: &BTreeMap<String, ParamValue>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
        publish_gain: bool,
    ) -> anyhow::Result<Option<(Instant, ParamValue)>> {
        // A gain that was reviewed only goes out if the sweep below agrees.
        let recent = if !expected.contains_key("xair:preamp_state") {
            // A refusal has to come from a new sweep.
            let label = |scope: &scope::Scope| scope.source.label(self.model_facts());
            self.recalled_preamp_scope(strip).await.filter(|scope| {
                expected.get("source") == Some(&ParamValue::Text(label(scope)))
                    && check(&scope.members).is_ok()
                    && match param {
                        "gain" => scope.gain,
                        _ => scope.phantom,
                    }
            })
        } else if param == "gain" {
            self.recent_preamp_scope(strip).await
        } else {
            None
        };
        let scope = match recent {
            Some(scope) => scope,
            None => self.fresh_preamp_scope(strip).await?,
        };
        let target = scope.source.preamp(self.model_facts())?;
        let authorize = || {
            anyhow::ensure!(
                scope.current(self),
                "xair: preamp scope or connection changed"
            );
            check(&scope.members)
        };
        authorize()?;
        anyhow::ensure!(
            expected.get("source")
                == Some(&ParamValue::Text(scope.source.label(self.model_facts()))),
            "xair: input source changed; reopen the control"
        );
        let prior = expected.get(param);
        let approval = expected.get(GAIN_SYNC);
        if expected.len() > 1 {
            anyhow::ensure!(
                prior.is_some() && expected.contains_key("xair:preamp_state"),
                "xair: preamp review incomplete"
            );
            for (id, before) in expected {
                if id != "source" && id != "xair:preamp_state" && id != param && id != GAIN_SYNC {
                    anyhow::ensure!(
                        id == "usbreturn" && self.get_param(strip, id).await? == *before,
                        "xair: preamp context changed; reopen the control"
                    );
                }
            }
        }
        let (address, argument) = match (param, &value) {
            ("gain", ParamValue::Float(db)) if scope.gain => {
                anyhow::ensure!(
                    (headamp::GAIN_MIN_DB..=target.max_db).contains(db)
                        && (db / headamp::GAIN_STEP_DB).fract() == 0.0,
                    "xair: invalid gain position"
                );
                let wire = (db - headamp::GAIN_MIN_DB) / (target.max_db - headamp::GAIN_MIN_DB);
                (headamp::headamp_gain(target.headamp), OscType::Float(wire))
            }
            ("phantom", ParamValue::Bool(on)) if scope.phantom => (
                headamp::headamp_phantom(target.headamp),
                codec::bool_arg(*on),
            ),
            _ => anyhow::bail!("xair: preamp control unavailable for this source or link"),
        };
        let session = self.session().await?.as_ref().unwrap().clone();
        let read = || scope.values(&session, param, None);
        // The last look, right before the send and at the end: source, value
        // and stored selectors in one round trip.
        let look = || async {
            let configs = async {
                if expected.contains_key("xair:preamp_state") {
                    scope.confirm_configs(&session, param).await?;
                }
                Ok::<_, anyhow::Error>(())
            };
            tokio::try_join!(read(), self.source_is(strip, &scope.source), configs)
                .map(|(values, same_source, ())| (values, same_source))
        };
        let (before, now) = tokio::join!(read(), self.fresh_preamp_scope(strip));
        anyhow::ensure!(now? == scope, ScopeMoved);
        let before = before?;
        let index = scope
            .heads
            .iter()
            .position(|&head| head == target.headamp)
            .ok_or_else(|| anyhow::anyhow!("xair: missing physical preamp"))?;
        anyhow::ensure!(
            prior.is_none_or(|v| v == &before[index]),
            "xair: preamp value changed; reopen the control"
        );
        let reviewed = if before.iter().any(|v| v != &before[index]) {
            Some(scope.gain_revisions(self))
        } else {
            None
        };
        // Stored scenes carry source alone. Only a reviewed live edit
        // may collapse unequal gains, and only to a reviewed level.
        if expected.len() > 1 {
            anyhow::ensure!(
                expected.get("xair:preamp_state")
                    == Some(&ParamValue::Text(scope.descriptor(self, &before)?)),
                "xair: shared preamp or link changed; reopen the control"
            );
        }
        if reviewed.is_some() {
            anyhow::ensure!(
                param == "gain"
                    && approval == Some(&ParamValue::Bool(true))
                    && before.contains(&value),
                "xair: review unequal preamps and choose a gain to match"
            );
        } else {
            anyhow::ensure!(approval.is_none(), "xair: gain match no longer applies");
        }
        let direct_receipt = publish_gain && param == "gain" && scope.gain_independent;
        let receipt = |started, observed: &[ParamValue]| {
            direct_receipt.then(|| (started, observed[index].clone()))
        };
        let started = Instant::now();
        let (last, same_source) = look().await?;
        anyhow::ensure!(
            same_source && last == before,
            "xair: preamp scope or value changed; reopen the control"
        );
        authorize()?;
        let desired = vec![value; before.len()];
        if before == desired {
            return Ok(receipt(started, &before));
        }
        session
            .send_checked(&address, vec![argument], &|| {
                authorize()?;
                if let Some(revisions) = &reviewed {
                    anyhow::ensure!(
                        scope.gain_revisions(self) == *revisions,
                        "xair: linked gain changed before dispatch"
                    );
                }
                Ok(())
            })
            .await?;
        if reviewed.is_some() {
            // A datagram has left the process. Spend the approval even
            // when the desk never echoes it or confirmation is cancelled.
            for &head in &scope.heads {
                self.preamp_scope.gain_revisions[usize::from(head - 1)]
                    .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            }
        }
        let mut refresh = RefreshAfterWrite {
            driver: self,
            scope: &scope,
            skip: None,
        };
        let confirm = async {
            // The engine consumes this receipt directly. RefreshAfterWrite
            // retires an interrupted write. Other callers may discard their
            // observations, so their physical changes must still invalidate.
            let publishing = direct_receipt.then_some(&desired[index]);
            let settle = || scope.values(&session, param, publishing);
            let settled = async {
                // Allow one late pre-image. A different edit is never overwritten.
                let first = settle().await?;
                if first != desired {
                    anyhow::ensure!(
                        first
                            .iter()
                            .zip(&before)
                            .zip(&desired)
                            .all(|((actual, old), new)| actual == new || actual == old),
                        "unexpected physical preamp change"
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(35)).await;
                    let second = settle().await?;
                    if second == before {
                        return Err(WriteLost.into());
                    }
                    anyhow::ensure!(second == desired, "gain or phantom did not settle");
                }
                Ok::<_, anyhow::Error>(())
            };
            // Both leave after the write.
            let (settled, now) = tokio::join!(settled, self.fresh_preamp_scope(strip));
            settled?;
            anyhow::ensure!(now? == scope, "preamp route changed");
            let started = Instant::now();
            let (observed, same_source) = look().await?;
            anyhow::ensure!(
                observed == desired && same_source,
                "preamp route or value changed"
            );
            authorize()?;
            Ok::<_, anyhow::Error>(receipt(started, &observed))
        }
        .await;
        if confirm.is_ok() && approval.is_none() {
            // The engine publishes the independent receipt or refreshes
            // the addressed value if a shared control needs an extra read.
            refresh.skip = Some(strip);
        }
        confirm.map_err(|e| match e.is::<WriteLost>() {
            true => e,
            false => anyhow::anyhow!("xair: preamp sent but not confirmed. Check the mixer. {e}"),
        })
    }
}

impl XAirDriver {
    /// Observed scope an edit of this parameter must carry.
    pub fn preamp_guard_field(&self, param: &str) -> Option<&'static str> {
        if matches!(param, "gain" | "phantom") {
            return self.known_model().then_some("xair:preamp_state");
        }
        self.input_stage_guard(param)
    }

    /// Fields that lose their value when a preamp or a source changes.
    pub fn preamp_invalidation_fields(&self, source: bool) -> &'static [&'static str] {
        if self.known_model() {
            if source {
                return &[
                    "source",
                    "xair:preamp_state",
                    "xair:input_stage",
                    "gain",
                    "phantom",
                    "usbreturn",
                ];
            }
            return &["gain", "phantom", "xair:preamp_state"];
        }
        if source {
            &["source", "xair:preamp_state", "gain", "phantom"]
        } else {
            &["gain", "phantom"]
        }
    }
}
