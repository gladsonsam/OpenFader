//! Model-specific FX parameter metadata from a WING Compact 3.0.5 schema.
//! See schema/README.md for provenance and the upstream Apache-2.0 license.
mod words;

use crate::mapping::{Mapping, WireKind};
use openfader_core::ParamValue;
use rosc::OscType;

#[derive(Clone, Copy, Debug)]
pub enum FxKind {
    Linear,
    Log,
    Int,
    Enum,
    FloatEnum,
    Fader,
}
#[derive(Clone, Copy, Debug)]
pub struct FxParameter {
    pub name: &'static str,
    pub label: &'static str,
    pub unit: &'static str,
    pub kind: FxKind,
    pub min: f32,
    pub max: f32,
    pub steps: u32,
    pub choices: &'static [(&'static str, &'static str)],
    pub values: &'static [f32],
}
#[derive(Clone, Copy, Debug)]
pub struct FxModel {
    pub id: &'static str,
    pub label: &'static str,
    pub premium: bool,
    pub params: &'static [FxParameter],
}
include!("schema/fx.rs");

impl FxModel {
    /// The position of the parameter that follows a tapped tempo: the time of a
    /// delay, else the speed of a modulation.
    pub fn tap_target(self) -> Option<usize> {
        let find = |labels: &[&str], unit: &str| {
            self.params
                .iter()
                .position(|p| labels.contains(&p.label) && p.unit_symbol() == unit)
        };
        find(&["TIME"], "ms").or_else(|| find(&["SPEED", "LO SPEED"], "Hz"))
    }
}

impl FxParameter {
    pub fn encode(self, v: f32) -> anyhow::Result<OscType> {
        anyhow::ensure!(
            v.is_finite() && (0.0..=1.0).contains(&v),
            "invalid WING FX value"
        );
        Ok(match self.kind {
            FxKind::Enum | FxKind::FloatEnum => {
                let i = (v * (self.choices.len() - 1) as f32).round() as usize;
                OscType::String(self.choices[i].0.to_string())
            }
            FxKind::Fader => OscType::Float(crate::mapping::fader_db(v)?),
            _ => {
                let v = if self.steps > 1 {
                    (v * (self.steps - 1) as f32).round() / (self.steps - 1) as f32
                } else {
                    v
                };
                let value = if matches!(self.kind, FxKind::Log) {
                    self.min * (self.max / self.min).powf(v)
                } else {
                    self.min + (self.max - self.min) * v
                };
                if matches!(self.kind, FxKind::Int) {
                    OscType::Int(value.round() as i32)
                } else {
                    OscType::Float(value)
                }
            }
        })
    }
    pub fn decode(self, msg: &rosc::OscMessage) -> anyhow::Result<f32> {
        let arg = match msg.args.as_slice() {
            [one] => one,
            [OscType::String(_), OscType::Float(_), value] => value,
            _ => anyhow::bail!("invalid WING FX reply"),
        };
        if matches!(self.kind, FxKind::Enum | FxKind::FloatEnum) {
            let index = match arg {
                OscType::String(s) => self.choices.iter().position(|(v, _)| *v == s),
                OscType::Float(v) => self.values.iter().position(|n| (*n - *v).abs() < 0.0001),
                _ => None,
            }
            .ok_or_else(|| anyhow::anyhow!("unknown WING FX enum"))?;
            return Ok(if self.choices.len() > 1 {
                index as f32 / (self.choices.len() - 1) as f32
            } else {
                0.
            });
        }
        let kind = match self.kind {
            FxKind::Int => {
                WireKind::Int(self.min.min(self.max) as i32, self.min.max(self.max) as i32)
            }
            FxKind::Fader => WireKind::Fader,
            _ => WireKind::Float(self.min.min(self.max), self.min.max(self.max)),
        };
        let ParamValue::Float(value) = (Mapping {
            path: msg.addr.clone(),
            kind,
            model: None,
        })
        .decode(msg)?
        else {
            anyhow::bail!("invalid FX value")
        };
        if matches!(self.kind, FxKind::Fader) {
            return Ok(value);
        }
        let unit = if matches!(self.kind, FxKind::Log) {
            (value / self.min).ln() / (self.max / self.min).ln()
        } else {
            (value - self.min) / (self.max - self.min)
        };
        anyhow::ensure!(unit.is_finite(), "invalid WING FX range");
        Ok(unit.clamp(0., 1.))
    }
    /// Whether a reading can be this value. Another firmware can have other
    /// steps, and then rounds to its own.
    fn agrees(self, read: f32, wanted: f32) -> bool {
        let half_step = match self.kind {
            FxKind::Linear | FxKind::Log if self.steps > 1 => 0.5 / (self.steps - 1) as f32,
            _ => 0.,
        };
        (read - wanted).abs() <= half_step.max(0.002)
    }
    /// The unit as it is written behind a value.
    pub fn unit_symbol(self) -> &'static str {
        match self.unit {
            "seconds" => "s",
            "meters" => "m",
            unit => unit,
        }
    }
    pub fn is_whole(self) -> bool {
        matches!(self.kind, FxKind::Int)
    }
    /// What there is to choose from. A whole number from 0 to 1 is a switch.
    pub fn choice_labels(self) -> Vec<&'static str> {
        if self.is_whole() && self.min == 0.0 && self.max == 1.0 {
            return vec!["Off", "On"];
        }
        self.choices.iter().map(|(_, label)| *label).collect()
    }
    pub fn scale(self) -> &'static str {
        match self.kind {
            FxKind::Log => "log",
            FxKind::Enum | FxKind::FloatEnum => "enum",
            _ => "lin",
        }
    }
}

use crate::{WingDriver, QUERY_TIMEOUT};
use anyhow::{ensure, Context};
use openfader_transport::OscSession;

async fn read_value(session: &OscSession, slot: u8, def: &FxParameter) -> anyhow::Result<f32> {
    let reply = session
        .query_timeout(&format!("/fx/{slot}/{}", def.name), QUERY_TIMEOUT)
        .await?;
    def.decode(&reply)
}

fn model_mapping(slot: u8) -> Mapping {
    Mapping {
        path: format!("/fx/{slot}/mdl"),
        kind: WireKind::Text(32),
        model: None,
    }
}

impl WingDriver {
    pub async fn fx_model(&self, slot: u8) -> anyhow::Result<u8> {
        ensure!((1..=16).contains(&slot), "WING: FX slot out of range");
        let value = self.read(&model_mapping(slot)).await?;
        let ParamValue::Text(id) = value else {
            unreachable!()
        };
        MODELS
            .iter()
            .position(|m| m.id == id)
            .map(|i| i as u8)
            .context("WING: unknown FX model")
    }
    pub async fn set_fx_model(&self, slot: u8, model: &str) -> anyhow::Result<()> {
        self.ensure_writable()?;
        ensure!((1..=16).contains(&slot), "WING: FX slot out of range");
        let model = MODELS
            .iter()
            .find(|m| m.id == model || m.label == model)
            .context("WING: unknown FX model")?;
        ensure!(
            slot <= 8 || !model.premium,
            "WING: this model requires a premium FX slot (1–8)"
        );
        let session = self.session()?;
        let _guard = self.writes.write().await;
        self.ensure_current(&session)?;
        session
            .send(
                &format!("/fx/{slot}/mdl"),
                vec![OscType::String(model.id.into())],
            )
            .await?;
        let wanted = ParamValue::Text(model.id.into());
        let read = self.read_written(&model_mapping(slot), |read| *read == wanted).await?;
        ensure!(read == wanted, "WING: FX model readback did not match");
        self.ensure_current(&session)
    }
    pub async fn read_fx(&self, slot: u8, param: u8, expected: Option<u8>) -> anyhow::Result<f32> {
        let session = self.session()?;
        let actual = self.fx_model(slot).await?;
        ensure!(
            expected.is_none_or(|e| actual == e),
            "WING: FX model changed"
        );
        let model = &MODELS[actual as usize];
        let def = model
            .params
            .get(param as usize)
            .context("WING: FX parameter out of range")?;
        self.ensure_current(&session)?;
        let value = read_value(&session, slot, def).await?;
        ensure!(
            self.fx_model(slot).await? == actual,
            "WING: FX model changed during read"
        );
        self.ensure_current(&session)?;
        Ok(value)
    }
    /// Every value of an effect, with the model read once before and once after
    /// all of them. Uses a quarter of the reads that a load may have under way.
    pub async fn read_fx_slot(&self, slot: u8, effect: u8) -> anyhow::Result<Vec<(u8, f32)>> {
        use futures::StreamExt;
        let session = self.session()?;
        let model = MODELS
            .get(usize::from(effect))
            .context("WING: unknown FX model")?;
        ensure!(
            self.fx_model(slot).await? == effect,
            "WING: FX model changed"
        );
        let mut reads = Vec::new();
        for def in model.params {
            reads.push(read_value(&session, slot, def));
        }
        let values: Vec<_> = futures::stream::iter(reads)
            .buffered((session.load_window() / 4).max(1))
            .collect()
            .await;
        ensure!(
            self.fx_model(slot).await? == effect,
            "WING: FX model changed during read"
        );
        self.ensure_current(&session)?;
        Ok((0u8..)
            .zip(values)
            .filter_map(|(index, value)| Some((index, value.ok()?)))
            .collect())
    }
    /// Set a whole effect, by position in the model's parameter list. Only
    /// values that differ are sent, and lost ones are sent again.
    pub async fn recall_fx(
        &self,
        slot: u8,
        model: u8,
        values: &[(usize, f32)],
    ) -> anyhow::Result<()> {
        const ROUNDS: usize = 5;
        let row = MODELS
            .get(usize::from(model))
            .context("WING: unknown FX model")?;
        let mut round = 0;
        while self.fx_model(slot).await? != model {
            ensure!(round < ROUNDS, "WING: FX model readback did not match");
            round += 1;
            // Its own readback may still see the model of before.
            if let Err(error) = self.set_fx_model(slot, row.id).await {
                ensure!(round < ROUNDS, error);
            }
        }
        let session = self.session()?;
        // Several slots are recalled at the same time.
        let _guard = self.writes.read().await;
        let mut open = Vec::new();
        for &(param, value) in values {
            let def = row
                .params
                .get(param)
                .context("WING: FX parameter out of range")?;
            let path = format!("/fx/{slot}/{}", def.name);
            let arg = def.encode(value)?;
            let wanted = def.decode(&rosc::OscMessage {
                addr: path.clone(),
                args: vec![arg.clone()],
            })?;
            open.push((path, def, arg, wanted, None));
        }
        for round in 0..=ROUNDS {
            let paths: Vec<_> = open.iter().map(|(path, ..)| path.as_str()).collect();
            let replies = session.query_all(&paths, QUERY_TIMEOUT).await?;
            ensure!(
                self.fx_model(slot).await? == model,
                "WING: FX model changed during recall"
            );
            self.ensure_current(&session)?;
            let mut wrong = Vec::new();
            for (mut leaf, (_, reply)) in open.into_iter().zip(&replies) {
                let (_, def, _, wanted, before) = &mut leaf;
                let now = def.decode(reply)?;
                // A write that got lost leaves the value from before it. Any
                // other value is what somebody set since, and it stays.
                if def.agrees(now, *wanted) || before.is_some_and(|before| before != now) {
                    continue;
                }
                *before = Some(now);
                wrong.push(leaf);
            }
            open = wrong;
            let Some((_, def, ..)) = open.first() else {
                break;
            };
            ensure!(
                round < ROUNDS,
                "WING: FX slot {slot} did not take {} ({} settings)",
                def.label,
                open.len()
            );
            for (path, _, arg, ..) in &open {
                session.send(path, vec![arg.clone()]).await?;
            }
        }
        Ok(())
    }
    pub(crate) async fn write_fx(&self, slot: u8, param: u8, value: f32) -> anyhow::Result<()> {
        self.write_fx_checked(slot, param, value, None).await
    }

    pub async fn write_fx_checked(
        &self,
        slot: u8,
        param: u8,
        value: f32,
        expected: Option<u8>,
    ) -> anyhow::Result<()> {
        self.ensure_writable()?;
        let session = self.session()?;
        let _guard = self.writes.write().await;
        self.ensure_current(&session)?;
        let model = self.fx_model(slot).await?;
        ensure!(
            expected.is_none_or(|e| e == model),
            "WING: FX model changed before write"
        );
        let def = MODELS[model as usize]
            .params
            .get(param as usize)
            .context("WING: FX parameter out of range")?;
        let arg = def.encode(value)?;
        let path = format!("/fx/{slot}/{}", def.name);
        let encoded = def.decode(&rosc::OscMessage {
            addr: path.clone(),
            args: vec![arg.clone()],
        })?;
        ensure!(
            self.fx_model(slot).await? == model,
            "WING: FX model changed before write"
        );
        self.ensure_current(&session)?;
        session.send(&path, vec![arg]).await?;
        let reply = session
            .query_written(&path, QUERY_TIMEOUT, &|reply: &rosc::OscMessage| {
                def.decode(reply).is_ok_and(|read| def.agrees(read, encoded))
            })
            .await?;
        let actual = def.decode(&reply).with_context(|| {
            format!(
                "WING: FX slot {slot} model {} parameter {} invalid readback {:?}",
                MODELS[model as usize].id, def.name, reply.args
            )
        })?;
        ensure!(
            self.fx_model(slot).await? == model,
            "WING: FX model changed during write"
        );
        self.ensure_current(&session)?;
        ensure!(
            def.agrees(actual, encoded),
            "WING: FX slot {slot} model {} parameter {} readback mismatch: expected {encoded}, got {actual}, reply {:?}",
            MODELS[model as usize].id, def.name, reply.args
        );
        Ok(())
    }
}
