//! Input topology controls. /in/set/$mode is read-only; editable M/ST/M-S
//! belongs to the shared `/io/in/<group>/<index>/mode` source, not a channel.
//! Mode writes carry the captured source identity and optionally old mode.
use crate::{
    mapping::{mapping, Mapping, WireKind},
    native,
    presentation::choice,
    WingDriver, ROUTING_GROUPS,
};
use anyhow::{ensure, Context};
use openfader_core::{params::*, ParamValue, StripId};

pub const MODES: &[&str] = &["M", "ST", "M/S"];
pub const MODE: &str = "wing:source_mode";
pub const WRITABLE: &str = "wing:source_mode_writable";
pub const EFFECTIVE: &str = "wing:input_mode";
pub const AUTO: &str = "wing:source_auto";
/// The strip shows the name, icon and color of its source.
pub const LINK: &str = "wing:source_link";
pub const BALANCE: &str = "wing:input_balance";
pub const WIDTH: &str = "wing:width";
pub const NAME: &str = "wing:source_name";
pub const COLOR: &str = "wing:source_color";
pub const MUTE: &str = "wing:source_mute";

/// What the socket itself carries, for every strip that uses it. The value
/// names its socket, as the mode does: `A/1:Vocal`.
fn label(param: &str) -> Option<(&'static str, WireKind)> {
    Some(match param {
        NAME => ("name", WireKind::Text(16)),
        COLOR => ("col", WireKind::Color),
        MUTE => ("mute", WireKind::Bool),
        _ => return None,
    })
}
pub fn is_label(param: &str) -> bool {
    label(param).is_some()
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    token: String,
    path: String,
}
fn tagged(value: &str) -> Option<(&str, Option<&str>, &str)> {
    let (target, mode) = value.split_once(':')?;
    let (group, index) = target.split_once('/')?;
    let count = ROUTING_GROUPS.iter().find(|(g, _, _)| *g == group)?.2;
    let index: u8 = index.parse().ok()?;
    if index == 0 || index > count {
        return None;
    }
    let (old, new) = match mode.split_once('>') {
        Some((a, b)) => (Some(a), b),
        None => (None, mode),
    };
    if !MODES.contains(&new) || old.is_some_and(|m| !MODES.contains(&m)) {
        return None;
    }
    Some((target, old, new))
}
pub fn tagged_agree(read: &str, written: &str) -> bool {
    match (tagged(read), tagged(written)) {
        (Some((a, _, ma)), Some((b, _, mb))) => a == b && ma == mb,
        _ => false,
    }
}
impl WingDriver {
    async fn source_mode_target(&self, strip: StripId) -> anyhow::Result<Target> {
        let selector = self.read(&mapping(strip, "source_select")?).await?;
        let source = self
            .routing_source(
                strip,
                if selector == ParamValue::Float(1.) {
                    "alt"
                } else {
                    "main"
                },
            )
            .await?;
        let (group, index) = source
            .split_once(' ')
            .context("WING: no source mode for Off input")?;
        ensure!(
            matches!(
                group,
                "LCL"
                    | "AUX"
                    | "A"
                    | "B"
                    | "C"
                    | "SC"
                    | "USB"
                    | "CRD"
                    | "MOD"
                    | "PLAY"
                    | "AES"
                    | "USR"
                    | "OSC"
            ),
            "WING: internal source mode is read-only; use the effective input mode"
        );
        let index: u8 = index.parse()?;
        self.check_source(group, index)?;
        ensure!(
            self.read(&mapping(strip, "source_select")?).await? == selector,
            "WING: selected source changed during read"
        );
        Ok(Target {
            token: format!("{group}/{index}"),
            path: format!("/io/in/{group}/{index}/mode"),
        })
    }
    pub async fn source_mode_value(&self, strip: StripId) -> anyhow::Result<String> {
        self.source_mode_read(strip, false).await
    }
    pub async fn source_mode_capture(&self, strip: StripId) -> anyhow::Result<String> {
        self.source_mode_read(strip, true).await
    }
    async fn source_mode_read(
        &self,
        strip: StripId,
        writable_only: bool,
    ) -> anyhow::Result<String> {
        let session = self.session()?;
        let target = self.source_mode_target(strip).await?;
        if writable_only {
            let def = self.parameter_definition(&target.path).await?;
            ensure!(!def.read_only, "WING: source mode is read-only");
        }
        let value = self
            .read(&Mapping {
                path: target.path.clone(),
                kind: WireKind::Enum(MODES),
                model: None,
            })
            .await?;
        ensure!(
            self.source_mode_target(strip).await? == target,
            "WING: selected source changed during read"
        );
        self.ensure_current(&session)?;
        let ParamValue::Float(mode) = value else {
            unreachable!()
        };
        Ok(format!("{}:{}", target.token, MODES[mode as usize]))
    }
    pub async fn source_mode_writable(&self, strip: StripId) -> anyhow::Result<bool> {
        let session = self.session()?;
        let target = self.source_mode_target(strip).await?;
        let def = self.parameter_definition(&target.path).await?;
        ensure!(
            self.source_mode_target(strip).await? == target,
            "WING: selected source changed during read"
        );
        self.ensure_current(&session)?;
        let known = match &def.kind {
            native::Kind::Enum(choices) => {
                choices.len() == MODES.len()
                    && MODES
                        .iter()
                        .all(|m| choices.iter().any(|(name, _)| name == m))
            }
            _ => false,
        };
        Ok(!def.read_only && known)
    }
    pub async fn set_source_mode(&self, strip: StripId, tagged_value: &str) -> anyhow::Result<()> {
        self.ensure_writable()?;
        let (token, old, new) =
            tagged(tagged_value).context("WING: source mode requires source-tagged text")?;
        let session = self.session()?;
        let _guard = self.writes.write().await;
        self.ensure_current(&session)?;
        let target = self.source_mode_target(strip).await?;
        ensure!(
            target.token == token,
            "WING: selected source changed; reopen the source mode control"
        );
        let def = self.parameter_definition(&target.path).await?;
        ensure!(!def.read_only, "WING: source mode is read-only");
        let native::Kind::Enum(choices) = &def.kind else {
            anyhow::bail!("WING: unsupported source mode definition")
        };
        ensure!(
            choices.iter().any(|(name, _)| name == new),
            "WING: source mode unavailable on this firmware"
        );
        let mapping = Mapping {
            path: target.path.clone(),
            kind: WireKind::Enum(MODES),
            model: None,
        };
        if let Some(old) = old {
            let expected = MODES.iter().position(|m| *m == old).unwrap() as f32;
            ensure!(
                self.read(&mapping).await? == ParamValue::Float(expected),
                "WING: source mode changed; reopen the control"
            );
        }
        ensure!(
            self.source_mode_target(strip).await? == target,
            "WING: selected source changed; reopen the source mode control"
        );
        self.ensure_current(&session)?;
        let desired = ParamValue::Float(MODES.iter().position(|m| *m == new).unwrap() as f32);
        session
            .send(&mapping.path, vec![mapping.encode(desired.clone())?])
            .await?;
        ensure!(
            self.read_written(&mapping, |read| *read == desired).await? == desired,
            "WING: source mode readback did not match"
        );
        ensure!(
            self.source_mode_target(strip).await? == target,
            "WING: selected source changed during write"
        );
        self.ensure_current(&session)
    }
}

pub const DEFS: &[ParamDef] = &[
    def(
        MODE,
        "Shared source mode",
        ParamKind::Text,
        0.,
        0.,
        "",
        SCOPES_INPUT_AUX,
    ),
    def(
        WRITABLE,
        "Source mode writable",
        ParamKind::Bool,
        0.,
        1.,
        "",
        SCOPES_INPUT_AUX,
    ),
    def(
        EFFECTIVE,
        "Effective input mode",
        ParamKind::Enum,
        0.,
        2.,
        "",
        SCOPES_INPUT_AUX,
    ),
    def(NAME, "Source name", ParamKind::Text, 0., 0., "", SCOPES_INPUT_AUX),
    def(COLOR, "Source color", ParamKind::Text, 0., 0., "", SCOPES_INPUT_AUX),
    def(MUTE, "Source mute", ParamKind::Text, 0., 0., "", SCOPES_INPUT_AUX),
    def(
        AUTO,
        "Automatic alternate source",
        ParamKind::Bool,
        0.,
        1.,
        "",
        SCOPES_INPUT_AUX,
    ),
    def(
        LINK,
        "Follow source name",
        ParamKind::Bool,
        0.,
        1.,
        "",
        SCOPES_INPUT_AUX,
    ),
    def(
        BALANCE,
        "Input balance",
        ParamKind::Float,
        -9.,
        9.,
        "dB",
        crate::presentation::DSP,
    ),
    def(
        WIDTH,
        "Stereo width",
        ParamKind::Float,
        -150.,
        150.,
        "%",
        crate::presentation::DSP,
    ),
];
const SCOPES_INPUT_AUX: &[openfader_core::StripKind] = crate::presentation::INPUTS;
const fn def(
    id: &'static str,
    label: &'static str,
    kind: ParamKind,
    min: f32,
    max: f32,
    unit: &'static str,
    scopes: &'static [openfader_core::StripKind],
) -> ParamDef {
    ParamDef {
        id,
        label,
        kind,
        scope: ParamScope::Channel,
        scopes,
        min,
        max,
        unit,
        default: match kind {
            ParamKind::Bool => ParamDefault::Bool(false),
            ParamKind::Text => ParamDefault::Text(""),
            _ => ParamDefault::Float(0.),
        },
    }
}
impl WingDriver {
    pub async fn source_label(&self, strip: StripId, param: &str) -> anyhow::Result<String> {
        let session = self.session()?;
        let target = self.source_mode_target(strip).await?;
        let value = self.read(&target.label(param)?).await?;
        ensure!(
            self.source_mode_target(strip).await? == target,
            "WING: selected source changed during read"
        );
        self.ensure_current(&session)?;
        Ok(match value {
            ParamValue::Text(name) => format!("{}:{name}", target.token),
            ParamValue::Float(color) => format!("{}:{color}", target.token),
            ParamValue::Bool(muted) => format!("{}:{}", target.token, u8::from(muted)),
        })
    }
    pub async fn set_source_label(
        &self,
        strip: StripId,
        param: &str,
        tagged: &str,
    ) -> anyhow::Result<()> {
        self.ensure_writable()?;
        let (token, value) = tagged
            .split_once(':')
            .context("WING: source settings require source-tagged text")?;
        let session = self.session()?;
        let _guard = self.writes.write().await;
        self.ensure_current(&session)?;
        let target = self.source_mode_target(strip).await?;
        ensure!(
            target.token == token,
            "WING: selected source changed; reopen the control"
        );
        let mapping = target.label(param)?;
        let desired = match mapping.kind {
            WireKind::Text(_) => ParamValue::Text(value.into()),
            WireKind::Bool => ParamValue::Bool(match value {
                "0" => false,
                "1" => true,
                _ => anyhow::bail!("WING: invalid source mute"),
            }),
            _ => ParamValue::Float(value.parse()?),
        };
        session
            .send(&mapping.path, vec![mapping.encode(desired.clone())?])
            .await?;
        ensure!(
            self.read_written(&mapping, |read| *read == desired).await? == desired,
            "WING: the mixer did not take this source setting"
        );
        self.ensure_current(&session)
    }
}
impl Target {
    fn label(&self, param: &str) -> anyhow::Result<Mapping> {
        let (leaf, kind) = label(param).context("WING: unknown source setting")?;
        Ok(Mapping {
            path: format!("{}/{leaf}", self.path.trim_end_matches("/mode")),
            kind,
            model: None,
        })
    }
}

pub const PRESENTATIONS: &[ParamPresentation] = &[ParamPresentation {
    id: EFFECTIVE,
    when: None,
    choices: &[
        choice(0., "Mono"),
        choice(1., "Stereo"),
        choice(2., "Mid/side"),
    ],
    value_labels: &[],
    limiter_value: None,
    hidden: false,
    curve: None,
}];
