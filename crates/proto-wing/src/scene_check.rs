//! What a scene recall set, compared with the mixer once it is done. The mixer
//! reports nothing by itself, so each strip is read as one text. Only what
//! looks different there is read again by its own address.
use crate::{
    changes::{known_settings, node_text},
    console_metadata::{readback_agrees, value_of},
    control::same_step,
    groups,
    mapping::{mapping, root, Mapping, WireKind},
    native::Definition,
    source, WingDriver, QUERY_TIMEOUT,
};
use futures::stream::StreamExt;
use openfader_core::{ParamValue, StripId};
use openfader_transport::OscSession;
use rosc::{OscMessage, OscType};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

type Check<'a> = dyn Fn() -> anyhow::Result<()> + Send + Sync + 'a;

#[derive(Clone)]
enum Wanted {
    Param(Mapping, ParamValue),
    /// A setting of any processor model.
    Leaf(Definition, Value),
    /// What plays on the main or the alternate input.
    Source(&'static str, String),
}

#[derive(Clone)]
pub(crate) struct Written {
    strip: StripId,
    /// The parameter id, where the write knew it.
    field: Option<String>,
    path: String,
    arg: Option<OscType>,
    /// The setting exists only while this model of a block is loaded.
    model: Option<(&'static str, String)>,
    wanted: Wanted,
    /// Another value that the mixer had right after the write.
    taken: Option<ParamValue>,
}

/// The last write to each address during a recall.
#[derive(Default)]
pub(crate) struct SceneWrites(Mutex<BTreeMap<String, Written>>);

impl SceneWrites {
    pub(crate) fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
    fn note(&self, session: &OscSession, written: Written) {
        if session.logging_writes() {
            let mut all = self.0.lock().unwrap();
            all.insert(written.path.clone(), written);
        }
    }
    pub(crate) fn param(
        &self,
        session: &OscSession,
        (strip, param): (StripId, &str),
        m: &Mapping,
        value: &ParamValue,
        taken: Option<ParamValue>,
    ) {
        // The mixer may show another name, icon or color than the stored one.
        if matches!(param, "name" | "color" | "icon" | source::LINK) {
            return;
        }
        let written = Written {
            strip,
            field: Some(param.to_string()),
            path: m.path.clone(),
            arg: m.encode(value.clone()).ok(),
            model: m.model.map(|(block, model)| (block, model.to_string())),
            wanted: Wanted::Param(m.clone(), value.clone()),
            taken,
        };
        self.note(session, written);
    }
    pub(crate) fn model(
        &self,
        session: &OscSession,
        strip: StripId,
        block: &'static str,
        model: &str,
    ) {
        let Ok((base, _)) = root(strip) else { return };
        let m = Mapping {
            path: format!("{base}/{block}/mdl"),
            kind: WireKind::Text(32),
            model: None,
        };
        let written = Written {
            strip,
            field: None,
            path: m.path.clone(),
            arg: Some(OscType::String(model.into())),
            model: None,
            wanted: Wanted::Param(m, ParamValue::Text(model.into())),
            taken: None,
        };
        self.note(session, written);
    }
    pub(crate) fn leaf(
        &self,
        session: &OscSession,
        strip: StripId,
        (block, model): (&'static str, &str),
        path: &str,
        (def, arg, value): (&Definition, &OscType, &Value),
    ) {
        let written = Written {
            strip,
            field: None,
            path: path.to_string(),
            arg: Some(arg.clone()),
            model: Some((block, model.to_string())),
            wanted: Wanted::Leaf(def.clone(), value.clone()),
            taken: None,
        };
        self.note(session, written);
    }
    /// `plays` is written as [`WingDriver::routing_source`] tells it.
    pub(crate) fn source(&self, session: &OscSession, strip: StripId, alt: bool, plays: &str) {
        let Ok((base, _)) = root(strip) else { return };
        let (target, prefix) = if alt { ("alt", "alt") } else { ("main", "") };
        let written = Written {
            strip,
            field: Some("source".into()),
            path: format!("{base}/in/conn/{prefix}grp"),
            arg: None,
            model: None,
            wanted: Wanted::Source(target, plays.to_string()),
            taken: None,
        };
        self.note(session, written);
    }
}

/// Whether a value in the text of a strip is the written one. False where the
/// text may only write it in another way.
fn text_agrees(text: &str, arg: &OscType) -> bool {
    match arg {
        OscType::Float(wanted) => text.trim().parse::<f32>().is_ok_and(|now| {
            same_step(&ParamValue::Float(now), &ParamValue::Float(*wanted))
        }),
        OscType::Int(wanted) => text.trim().parse::<i32>().is_ok_and(|now| now == *wanted),
        OscType::String(wanted) => text == wanted,
        _ => false,
    }
}

impl Written {
    /// Whether this has to be read by its own address. Without the text of the
    /// strip that is only what the mixer did not take as it was sent.
    fn unclear(&self, text: Option<&BTreeMap<String, &str>>) -> bool {
        let base = root(self.strip).map(|(base, _)| base).unwrap_or_default();
        let leaf = self.path.strip_prefix(&base);
        let Some(leaf) = leaf.and_then(|leaf| leaf.strip_prefix('/')) else {
            // A preamp is in no strip.
            return true;
        };
        let Some(text) = text else {
            return self.taken.is_some();
        };
        if let Some((block, model)) = &self.model {
            let loaded = text.get(&format!("{block}/mdl"));
            if loaded.is_some_and(|loaded| loaded != model) {
                return false;
            }
        }
        let Some(now) = text.get(leaf) else {
            return true;
        };
        match (&self.wanted, &self.arg) {
            (Wanted::Source(_, plays), _) => {
                let index = text.get(&leaf.replace("grp", "in")).copied();
                let now = match (*now, index) {
                    ("OFF", _) => "-".to_string(),
                    (group, index) => format!("{group} {}", index.unwrap_or_default()),
                };
                now != *plays
            }
            (_, Some(arg)) => !text_agrees(now, arg),
            _ => true,
        }
    }

    fn agrees(&self, reply: &OscMessage) -> bool {
        match &self.wanted {
            Wanted::Param(m, wanted) => match (m.decode(reply), wanted) {
                (Ok(ParamValue::Text(now)), ParamValue::Text(wanted))
                    if self.path.ends_with("/tags") =>
                {
                    groups::equivalent(wanted, &now)
                }
                (Ok(now), wanted) => same_step(&now, wanted),
                (Err(_), _) => false,
            },
            Wanted::Leaf(def, wanted) => value_of(def, reply)
                .and_then(|now| readback_agrees(def, wanted, &now))
                .is_ok_and(|(agrees, _)| agrees),
            Wanted::Source(..) => false,
        }
    }

    /// The parameter id to show for this setting. One that has none goes by
    /// its processor.
    fn name(&self) -> String {
        if let Some(field) = &self.field {
            return field.clone();
        }
        let known = crate::capabilities().iter().find(|id| {
            mapping(self.strip, id).is_ok_and(|m| {
                m.path == self.path && !matches!(m.kind, WireKind::Fixed(_) | WireKind::Model(_))
            })
        });
        match known {
            Some(id) => id.to_string(),
            None if self.path.contains("/gate/") => "gate_on".into(),
            None if self.path.contains("/dyn/") => "comp_on".into(),
            None => "eq_on".into(),
        }
    }
}

enum Look {
    Agrees,
    /// The reply, except for a source.
    Differs(Option<OscMessage>),
}

impl WingDriver {
    async fn look(&self, session: &OscSession, written: &Written) -> anyhow::Result<Look> {
        if let Wanted::Source(target, plays) = &written.wanted {
            let now = self.routing_source(written.strip, target).await?;
            return Ok(if now == *plays {
                Look::Agrees
            } else {
                Look::Differs(None)
            });
        }
        let reply = session.query_timeout(&written.path, QUERY_TIMEOUT).await?;
        Ok(if written.agrees(&reply) {
            Look::Agrees
        } else {
            Look::Differs(Some(reply))
        })
    }

    /// Whether the mixer can have made this of the written number itself. Also
    /// true where its steps cannot be read.
    async fn rounded(&self, written: &Written, reply: &OscMessage) -> bool {
        let (Some(OscType::Float(wanted)), Some(OscType::Float(now))) =
            (&written.arg, reply.args.last())
        else {
            return false;
        };
        if written.path.starts_with("/io/in/") {
            let steps = self.gain_steps();
            let step = steps.iter().map(|gain| gain.step).fold(0., f32::max);
            if (now - wanted).abs() < step {
                return true;
            }
        }
        match self.parameter_definition(&written.path).await {
            Ok(def) => readback_agrees(&def, &json!(wanted), &json!(now))
                .map_or(true, |(agrees, _)| agrees),
            Err(_) => true,
        }
    }

    /// The settings of one strip that differ now, and how many did not answer.
    async fn differing_writes(
        &self,
        session: &OscSession,
        strip: StripId,
        written: Vec<Written>,
        texts: bool,
    ) -> anyhow::Result<(Vec<(Written, Option<OscMessage>)>, usize)> {
        let text = match texts {
            true => node_text(session, &root(strip)?.0).await.ok(),
            false => None,
        };
        let known = text.as_deref().and_then(known_settings);
        let unclear: Vec<_> = written
            .into_iter()
            .filter(|written| written.unclear(known.as_ref()))
            .collect();
        let mut looks = Vec::new();
        for written in &unclear {
            looks.push(self.look(session, written));
        }
        let looks = futures::future::join_all(looks).await;
        let mut differing = Vec::new();
        let mut unread = 0;
        for (written, look) in unclear.into_iter().zip(looks) {
            match look {
                Ok(Look::Agrees) => {}
                Ok(Look::Differs(reply)) => differing.push((written, reply)),
                Err(_) => unread += 1,
            }
        }
        Ok((differing, unread))
    }

    /// Send a setting once more that the mixer did not take as it was sent:
    /// what was set after it can have made room for it. One that was right and
    /// changed since is left alone, because somebody can have moved it.
    /// Returns whether it is still not as written.
    async fn settle_write(
        &self,
        session: &Arc<OscSession>,
        written: &Written,
        reply: Option<OscMessage>,
        check: &Check<'_>,
    ) -> anyhow::Result<bool> {
        let Some(reply) = reply else {
            return Ok(true);
        };
        if self.rounded(written, &reply).await {
            return Ok(false);
        }
        let (Wanted::Param(m, _), Some(taken), Some(arg)) =
            (&written.wanted, &written.taken, &written.arg)
        else {
            return Ok(true);
        };
        if m.decode(&reply).ok().as_ref() != Some(taken) {
            return Ok(true);
        }
        {
            let _shared = self.writes.read().await;
            let _turn = match self.strip_writes.get(usize::from(written.strip.0)) {
                Some(turn) => turn.lock().await,
                None => return Ok(true),
            };
            if self.check_model(written.strip, m).await.is_err() {
                return Ok(true);
            }
            self.ensure_current(session)?;
            self.ensure_writable()?;
            check()?;
            session.send(&written.path, vec![arg.clone()]).await?;
        }
        Ok(match self.look(session, written).await {
            Ok(Look::Agrees) => false,
            Ok(Look::Differs(Some(reply))) => !self.rounded(written, &reply).await,
            _ => true,
        })
    }

    /// Compare the settings of a recall with the mixer. Returns the ones that
    /// are still not as written, without those that it only rounded. Levels
    /// and mutes have their own check.
    pub async fn confirm_scene_writes(
        &self,
        check: &Check<'_>,
    ) -> anyhow::Result<Vec<(Option<StripId>, String)>> {
        let session = self.session()?;
        let mut strips = BTreeMap::<u16, Vec<Written>>::new();
        for written in self.scene_writes.0.lock().unwrap().values() {
            strips.entry(written.strip.0).or_default().push(written.clone());
        }
        let Some(first) = strips.keys().next().copied() else {
            return Ok(Vec::new());
        };
        check()?;
        // Not every network carries these long replies. Ask before all strips
        // wait for one.
        let node = root(StripId(first))?.0;
        let texts =
            node_text(&session, &node).await.is_ok() || node_text(&session, &node).await.is_ok();
        self.ensure_current(&session)?;
        check()?;
        let mut looks = Vec::new();
        for (strip, written) in strips {
            looks.push(self.differing_writes(&session, StripId(strip), written, texts));
        }
        let looks: Vec<_> = futures::stream::iter(looks)
            .buffer_unordered(self.blocks_at_once())
            .collect()
            .await;
        self.ensure_current(&session)?;
        let mut differing = Vec::new();
        let mut unread = 0;
        for look in looks {
            let (more, silent) = look?;
            differing.extend(more);
            unread += silent;
        }
        if unread > 0 {
            openfader_core::diagnostic!("scene recall: {unread} setting(s) not read back");
        }
        let mut settles = Vec::new();
        for (written, reply) in differing {
            let session = &session;
            settles.push(async move {
                let left = self.settle_write(session, &written, reply, check).await?;
                Ok::<_, anyhow::Error>(left.then(|| (Some(written.strip), written.name())))
            });
        }
        let settled: Vec<_> = futures::stream::iter(settles)
            .buffer_unordered(self.blocks_at_once())
            .collect()
            .await;
        let mut wrong = Vec::<(Option<StripId>, String)>::new();
        for left in settled {
            wrong.extend(left?);
        }
        wrong.sort_by(|a, b| {
            (a.0.map(|strip| strip.0), &a.1).cmp(&(b.0.map(|strip| strip.0), &b.1))
        });
        wrong.dedup();
        Ok(wrong)
    }
}
