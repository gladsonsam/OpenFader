//! Gain and phantom power belong to a preamp, and the source of a channel says
//! which one: `/-ha/NN/index`, where 00 to 31 are channels, 32 to 39 aux inputs
//! and -1 means no preamp. They are at `/headamp/NNN/gain|phantom`. A write reads
//! the index again just before, so that a change of the source at the console
//! cannot send it to another preamp.
use crate::{
    headamp_table::{read_indexes, Since},
    mapping::{fam_of, ha_index_addr, Mapping, WireKind},
    X32Driver,
};
use anyhow::{ensure, Context};
use openfader_core::{ParamValue, StripId};
use openfader_transport::edit;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

/// How long to wait for a reading of all inputs that another one makes.
const SHARE_LIMIT: Duration = Duration::from_secs(3);

/// The strip was read, and its source has no preamp to control.
#[derive(Debug)]
struct NoPreamp(String);

impl std::fmt::Display for NoPreamp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NoPreamp {}

/// What an edit of a preamp needs to know about its input.
struct PreampScope {
    source: ParamValue,
    index: i32,
    members: Vec<StripId>,
}

fn headamp_mapping(index: i32) -> anyhow::Result<(Mapping, Mapping)> {
    anyhow::ensure!(
        (0..=127).contains(&index),
        "x32: headamp index out of range"
    );
    let root = format!("/headamp/{index:03}");
    Ok((
        Mapping {
            path: format!("{root}/gain"),
            kind: WireKind::Gain,
        },
        Mapping {
            path: format!("{root}/phantom"),
            kind: WireKind::Bool,
        },
    ))
}

impl X32Driver {
    /// The source of an input and the preamp behind it, read at the same time.
    async fn preamp_route(&self, strip: StripId) -> anyhow::Result<(ParamValue, i32)> {
        let (source, index) = tokio::join!(self.source_label(strip), self.read_ha_index(strip));
        let source = source?;
        ensure!(
            source != ParamValue::Text("OFF".into()),
            NoPreamp("The input source is off.".into())
        );
        Ok((source, self.headamp(index?)?))
    }

    /// Resolve the routed headamp index for a channel/aux strip.
    /// `-1` (internal source) and non-channel strips are unavailable,
    /// never derived from the channel number.
    pub async fn resolve_headamp(&self, strip: StripId) -> anyhow::Result<i32> {
        let (root, fam) = fam_of(strip)?;
        let _ = root;
        ensure!(
            fam.is_ch || fam.is_aux,
            "x32: headamp gain/phantom is channel/aux only"
        );
        ensure!(
            self.source_label(strip).await? != ParamValue::Text("OFF".into()),
            NoPreamp("The input source is off.".into())
        );
        let addr = ha_index_addr(strip)?;
        self.headamp(self.read_int(&addr).await?)
    }

    /// The preamp behind a headamp index of this model.
    fn headamp(&self, index: i32) -> anyhow::Result<i32> {
        ensure!(
            (0..=127).contains(&index),
            NoPreamp("This source has no mic preamp.".into())
        );
        // 0..=31 are the console's own preamps; higher ones are on AES50.
        let local = i32::from(self.model_facts().local_inputs);
        ensure!(
            index >= 32 || index < local,
            NoPreamp(format!("This model has no local input {}.", index + 1))
        );
        Ok(index)
    }

    /// Current `source` label for the context guard.
    pub async fn source_label(&self, strip: StripId) -> anyhow::Result<ParamValue> {
        let (root, fam) = fam_of(strip)?;
        ensure!(fam.is_ch || fam.is_aux, "x32: source is channel/aux only");
        let index = self.read_int(&format!("{root}/config/source")).await?;
        Ok(ParamValue::Text(crate::addrs::source_label(index)?))
    }

    pub async fn preamp_capture_applicable(
        &self,
        strip: StripId,
        param: &str,
    ) -> anyhow::Result<bool> {
        let _ = param;
        // Only a source without a preamp has nothing to save. A lost answer
        // must not leave the gain out of the scene.
        let mut tries = 0;
        loop {
            match self.resolve_headamp(strip).await {
                Ok(_) => return Ok(true),
                Err(error) if error.is::<NoPreamp>() => return Ok(false),
                Err(error) if tries == 2 => return Err(error),
                Err(_) => tries += 1,
            }
        }
    }

    /// State readout for the generic preamp contract (`source` is
    /// produced by the same [`Self::source_label`] read as the `source`
    /// leaf). Channels and aux strips resolve the shared physical
    /// headamp through the documented 0..39 input index. Internal
    /// sources report gain/phantom unavailable.
    pub async fn preamp_state_text(&self, strip: StripId) -> anyhow::Result<String> {
        let source = match self.source_label(strip).await? {
            ParamValue::Text(label) => label,
            _ => anyhow::bail!("x32: invalid source label"),
        };
        let resolved = self.resolve_headamp(strip).await;
        ensure!(
            self.source_label(strip).await? == ParamValue::Text(source.clone()),
            "x32: input source changed during preamp context read"
        );
        if let Ok(index) = &resolved {
            ensure!(
                self.resolve_headamp(strip).await? == *index,
                "x32: routed headamp changed during preamp context read"
            );
        }
        Ok(Self::preamp_state(&source, resolved))
    }

    fn preamp_state(source: &str, resolved: anyhow::Result<i32>) -> String {
        let reason = resolved
            .as_ref()
            .err()
            .and_then(|error| Some(error.downcast_ref::<NoPreamp>()?.0.clone()));
        let headamp = resolved.ok();
        serde_json::json!({
            "source": source,
            "headamp": headamp,
            "gain_reason": reason,
            "phantom_reason": reason,
            "gain_available": headamp.is_some(),
            "gain_min": headamp.map(|_| -12.0),
            "gain_max": headamp.map(|_| 60.0),
            "phantom_available": headamp.is_some(),
        })
        .to_string()
    }

    /// Source, state, gain and phantom of one input. The route is read before
    /// and after the values, as it is for each of them alone.
    pub(crate) async fn read_preamp(
        &self,
        strip: StripId,
    ) -> anyhow::Result<Vec<(u16, &'static str, ParamValue)>> {
        let session = self.session()?;
        let route = || futures::future::try_join(self.source_label(strip), self.read_ha_index(strip));
        let (label, index) = route().await?;
        let ParamValue::Text(source) = &label else {
            anyhow::bail!("x32: invalid source label");
        };
        let resolved = if source == "OFF" {
            Err(NoPreamp("The input source is off.".into()).into())
        } else {
            self.headamp(index)
        };
        let mut values = Vec::with_capacity(4);
        if let Ok(index) = &resolved {
            let (gain, phantom) = headamp_mapping(*index)?;
            let (gain, phantom) =
                futures::future::try_join(self.read(&gain), self.read(&phantom)).await?;
            values.extend([(strip.0, "gain", gain), (strip.0, "phantom", phantom)]);
        }
        ensure!(
            route().await? == (label.clone(), index),
            "x32: input source changed during preamp read"
        );
        self.ensure_current(&session)?;
        let state = Self::preamp_state(source, resolved);
        values.push((strip.0, "x32:preamp_state", ParamValue::Text(state)));
        values.push((strip.0, "source", label));
        Ok(values)
    }

    /// The preamp of an input with its gain, and the trim behind it. It is the
    /// same text on every connection while none of them changes.
    pub async fn source_level(&self, strip: StripId) -> anyhow::Result<String> {
        let trim = crate::mapping::mapping(strip, "trim")?;
        let (preamp, trim) =
            futures::future::try_join(self.read_preamp(strip), self.read(&trim)).await?;
        let find = |id: &str| preamp.iter().find(|row| row.1 == id).map(|row| &row.2);
        let bits = |value: &ParamValue| match value {
            ParamValue::Float(value) => Ok(format!("{:08x}", value.to_bits())),
            _ => anyhow::bail!("x32: invalid gain"),
        };
        let Some(ParamValue::Text(state)) = find("x32:preamp_state") else {
            anyhow::bail!("x32: no preamp state");
        };
        let state: serde_json::Value = serde_json::from_str(state)?;
        let gain = find("gain").map(bits).transpose()?;
        Ok(format!(
            "v1:{}:{}:{}",
            state["headamp"],
            gain.as_deref().unwrap_or("none"),
            bits(&trim)?
        ))
    }

    /// Display read: resolved headamp value, or an error when no
    /// headamp is routed (the engine omits the value, never invents one).
    pub async fn preamp_display(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        let session = self.session()?;
        let route = self.preamp_route(strip).await?;
        let (gain, phantom) = headamp_mapping(route.1)?;
        let value = match param {
            "gain" => self.read(&gain).await,
            "phantom" => self.read(&phantom).await,
            _ => anyhow::bail!("x32: unknown preamp parameter"),
        }?;
        ensure!(
            self.preamp_route(strip).await? == route,
            "x32: input source changed during preamp read"
        );
        self.ensure_current(&session)?;
        Ok(value)
    }

    async fn read_ha_index(&self, strip: StripId) -> anyhow::Result<i32> {
        self.read_int(&ha_index_addr(strip)?).await
    }

    /// Every strip consuming the same physical headamp is affected, even
    /// when the strips have different source labels or are not linked.
    pub async fn preamp_control_members(
        &self,
        strip: StripId,
        param: &str,
    ) -> anyhow::Result<Vec<StripId>> {
        if self.shares_indexes(param)? {
            return Ok(self.preamp_members(strip).await?.members);
        }
        let index = self.resolve_headamp(strip).await?;
        let mut members = self.linked_members_now(strip).await?;
        let strips: Vec<_> = (0..40).map(StripId).collect();
        let reads: Vec<_> = strips
            .iter()
            .map(|member| self.read_ha_index(*member))
            .collect();
        for (member, observed) in strips.into_iter().zip(futures::future::try_join_all(reads).await?) {
            ensure!(
                (-1..=127).contains(&observed),
                "x32: invalid routed headamp index"
            );
            if observed == index && !members.contains(&member) {
                members.push(member);
            }
        }
        ensure!(
            self.resolve_headamp(strip).await? == index,
            "x32: routed headamp changed while resolving affected strips"
        );
        members.sort_by_key(|member| member.0);
        Ok(members)
    }

    /// Whether one reading of all inputs may serve several writes. A single
    /// change of phantom power reads them for itself.
    fn shares_indexes(&self, param: &str) -> anyhow::Result<bool> {
        Ok(param == "gain" || self.session()?.logging_writes())
    }

    /// Every strip that a preamp edit affects, and the route of the edited one,
    /// which is always read. The moves of one gesture share what the other
    /// inputs go by, and so do the writes of a recall. It only decides whose
    /// access is checked.
    async fn preamp_members(&self, strip: StripId) -> anyhow::Result<PreampScope> {
        let asked = Instant::now();
        let (session, table) = {
            let link = self.link.read().unwrap();
            let link = link.as_ref().context("x32: not connected")?;
            (link.session.clone(), link.headamps.clone())
        };
        let (route, linked) =
            tokio::join!(self.preamp_route(strip), self.linked_members_now(strip));
        let (source, index) = route?;
        let mut members = linked?;
        let (since, limit) = match edit::made() {
            _ if session.logging_writes() => (Since::Recall(asked), SHARE_LIMIT),
            Some(made) => (Since::Edit(made), edit::EDIT_LIMIT),
            None => (Since::Asked(asked), SHARE_LIMIT),
        };
        let own = (usize::from(strip.0), index);
        let known = || table.known(since, own, &session.silence());
        let indexes = match known() {
            Some(indexes) => indexes,
            None => {
                let _turn = tokio::time::timeout(limit, table.turn.lock()).await.ok();
                let indexes = match known() {
                    Some(indexes) => indexes,
                    None => {
                        let begun = table.begin();
                        let indexes = read_indexes(&session).await?;
                        table.keep(begun, indexes);
                        indexes
                    }
                };
                ensure!(
                    self.preamp_route(strip).await? == (source.clone(), index),
                    "x32: routed headamp changed while resolving affected strips"
                );
                indexes
            }
        };
        self.ensure_current(&session)?;
        for (member, routed) in (0..).map(StripId).zip(indexes) {
            if routed == index && !members.contains(&member) {
                members.push(member);
            }
        }
        members.sort_by_key(|member| member.0);
        Ok(PreampScope {
            source,
            index,
            members,
        })
    }

    /// Guarded write: the caller's captured `source` must still match
    /// the live source, then the headamp index is resolved fresh and
    /// the write goes to that physical preamp only.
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
        ensure!(
            matches!(param, "gain" | "phantom"),
            "x32: unknown preamp parameter"
        );
        // Pin the value encoding first (range-checked, no I/O).
        let probe = match param {
            "gain" => Mapping {
                path: String::new(),
                kind: WireKind::Gain,
            },
            _ => Mapping {
                path: String::new(),
                kind: WireKind::Bool,
            },
        };
        let arg = probe.encode(value.clone())?;
        let captured_source = expected
            .get("source")
            .ok_or_else(|| anyhow::anyhow!("x32: preamp write requires captured source"))?;
        let Some(ParamValue::Text(context)) = expected.get("x32:preamp_state") else {
            anyhow::bail!("x32: preamp write requires captured physical headamp context");
        };
        let context: serde_json::Value = serde_json::from_str(context)?;
        let captured_headamp = context["headamp"]
            .as_i64()
            .filter(|index| (0..=127).contains(index))
            .ok_or_else(|| anyhow::anyhow!("x32: captured physical headamp is unavailable"))?
            as i32;
        ensure!(
            context["source"]
                .as_str()
                .map(|source| ParamValue::Text(source.into()))
                .as_ref()
                == Some(captured_source),
            "x32: captured preamp source does not match source context"
        );
        ensure!(
            expected
                .keys()
                .all(|id| matches!(id.as_str(), "source" | "x32:preamp_state")),
            "x32: unknown preamp context field"
        );
        let session = self.session()?;
        let headamp = format!("/headamp/{captured_headamp:03}");
        let _guard = self.setting_guard(&session, &headamp).await;
        self.ensure_current(&session)?;
        let members = if self.shares_indexes(param)? {
            let captured = |scope: &PreampScope| -> anyhow::Result<()> {
                ensure!(
                    scope.index == captured_headamp && scope.source == *captured_source,
                    "Input source or physical headamp changed; reopen the control."
                );
                Ok(())
            };
            let scope = self.preamp_members(strip).await?;
            captured(&scope)?;
            check(&scope.members)?;
            let again = self.preamp_members(strip).await?;
            captured(&again)?;
            ensure!(
                again.members == scope.members,
                "x32: shared headamp membership changed; reopen the control"
            );
            again.members
        } else {
            ensure!(
                self.resolve_headamp(strip).await? == captured_headamp
                    && self.source_label(strip).await? == *captured_source,
                "Input source or physical headamp changed; reopen the control."
            );
            let members = self.preamp_control_members(strip, param).await?;
            check(&members)?;
            ensure!(
                self.preamp_control_members(strip, param).await? == members,
                "x32: shared headamp membership changed; reopen the control"
            );
            ensure!(
                self.resolve_headamp(strip).await? == captured_headamp
                    && self.source_label(strip).await? == *captured_source,
                "Input source or physical headamp changed; reopen the control."
            );
            members
        };
        self.ensure_current(&session)?;
        check(&members)?;
        let (gain, phantom) = headamp_mapping(captured_headamp)?;
        let m = if param == "gain" { gain } else { phantom };
        let ok = |read: &ParamValue| match (&value, read) {
            // 0.5 dB steps: tolerate one desk quantum.
            (ParamValue::Float(a), ParamValue::Float(b)) => (a - b).abs() <= 0.26,
            (ParamValue::Bool(a), ParamValue::Bool(b)) => a == b,
            _ => false,
        };
        let agrees = |reply: &rosc::OscMessage| m.decode(reply).is_ok_and(|read| ok(&read));
        if param == "gain" && !session.logging_writes() {
            session.send(&m.path, vec![arg]).await?;
            // The route is read again with the value. If the input still has
            // this preamp, nobody has to ask for its gain once more.
            let asked = Instant::now();
            let (actual, route) = tokio::join!(
                session.query_written(&m.path, crate::QUERY_TIMEOUT, &agrees),
                self.preamp_route(strip)
            );
            self.ensure_current(&session)?;
            let read = m.decode(&actual?)?;
            ensure!(
                ok(&read),
                "x32: headamp readback did not match the requested write"
            );
            let same = route.is_ok_and(|(source, index)| {
                index == captured_headamp && source == *captured_source
            });
            if let (true, ParamValue::Float(level)) = (same, read) {
                edit::shown(asked, level);
            }
            return Ok(());
        }
        // Fresh independent readback of the same physical leaf.
        let Some(actual) = self.send_and_read(&session, &m.path, arg, &agrees).await? else {
            return Ok(());
        };
        ensure!(
            ok(&m.decode(&actual)?),
            "x32: headamp readback did not match the requested write"
        );
        Ok(())
    }
}
