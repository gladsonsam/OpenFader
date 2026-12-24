//! What a scene recall needs from a network that loses packets: the links it
//! relies on, and proof that its plain writes arrived.
use super::*;
use openfader_core::link_settings::SceneLinkState;

const READ: std::time::Duration = std::time::Duration::from_millis(350);
/// Rounds of reading back and sending again. At 15% loss a write is still
/// missing after all of them about once in 100 000.
const ROUNDS: usize = 5;

/// A setting that is not as saved, by strip and parameter id. One without a
/// strip belongs to the whole mixer.
pub type SettingLeft = (Option<StripId>, String);

type Check<'a> = dyn Fn() -> anyhow::Result<()> + Send + Sync + 'a;

fn same(read: &OscMessage, written: &[OscType]) -> bool {
    same_args(&read.args, written)
}

fn same_args(read: &[OscType], written: &[OscType]) -> bool {
    read.len() == written.len()
        && read.iter().zip(written).all(|pair| match pair {
            (OscType::Float(a), OscType::Float(b)) => (a - b).abs() <= 0.002,
            (a, b) => a == b,
        })
}

/// Settings that nothing else reads back. Levels, mutes, links, preamps and
/// effect slots have their own checks, and a link or an effect must not be
/// set again after somebody changed it. A mute group that opens late would
/// also open what somebody muted meanwhile. Addresses under `/-` are actions.
fn confirmable(address: &str) -> bool {
    let root = address.trim_start_matches('/').split('/').next();
    matches!(
        root,
        Some("ch" | "rtn" | "bus" | "fxsend" | "lr" | "dca" | "config" | "routing")
    ) && ![
        "/mix/fader",
        "/mix/on",
        "/tap",
        "/grpon",
        "/insert/on",
        "/insert/sel",
    ]
    .iter()
    .any(|leaf| address.ends_with(leaf))
        && ![
            "/config/chlink",
            "/config/buslink",
            "/config/linkcfg",
            "/config/mute/",
        ]
        .iter()
        .any(|own| address.starts_with(own))
}

fn setting_address(strip: StripId, root: &str, param: &str) -> Option<String> {
    Some(match param {
        "name" => strip_config_name(root),
        "color" => look::strip_color(root),
        "icon" => look::strip_icon(root),
        "pan" => format!("{root}/mix/pan"),
        "lr_assign" => mix::mix_lr(root),
        _ => return input_processors::address(strip, root, param).ok(),
    })
}

fn setting_at(address: &str) -> SettingLeft {
    for strip in (0..XAIR_STRIPS as u16).map(StripId) {
        let Ok((_, root)) = strip_root(strip.0) else {
            continue;
        };
        let Some(leaf) = address
            .strip_prefix(root.as_str())
            .and_then(|rest| rest.strip_prefix('/'))
        else {
            continue;
        };
        let id = match leaf {
            "config/icon" => "icon",
            "config/insrc" => "source",
            "automix/group" => "automix_group",
            "grp/dca" => "dca_groups",
            "grp/mute" => "mute_groups",
            _ => XAIR_CAPABILITIES
                .iter()
                .copied()
                .find(|id| setting_address(strip, &root, id).as_deref() == Some(address))
                .unwrap_or(leaf),
        };
        return (Some(strip), id.replace('/', "_"));
    }
    let id = if address.starts_with("/config/amix") {
        "automix"
    } else if address.starts_with("/config/solo") {
        "monitor"
    } else if address.starts_with("/routing/") {
        "routing"
    } else {
        "mixer"
    };
    (None, id.to_owned())
}

/// The distance between two positions of this setting on the wire, where the
/// mixer's steps are known.
fn wire_step(id: &str) -> Option<f32> {
    let intervals = match id {
        "pan" => mix::PAN_INTERVALS,
        "comp_knee" => 5,
        "automix_weight" => return Some(automix::AUTOMIX_WEIGHT_STEP),
        "trim" | input::RETURN_TRIM_ID => 144,
        _ => match generic_send(id) {
            Ok((_, "level")) => 160,
            Ok((_, "pan")) => mix::PAN_INTERVALS,
            _ => processor_steps::scale(id)?.intervals,
        },
    };
    Some(1. / f32::from(intervals))
}

/// Whether the mixer can have made this of the written value itself: the next
/// step below or above, or a shortened name. Also true where nobody can tell.
fn may_be_rounded(id: &str, read: &[OscType], written: &[OscType], steps_known: bool) -> bool {
    if read.len() != written.len() {
        return true;
    }
    read.iter().zip(written).all(|pair| match pair {
        (OscType::Int(a), OscType::Int(b)) => a == b,
        (OscType::Float(a), OscType::Float(b)) => wire_step(id)
            .filter(|_| steps_known)
            .is_none_or(|step| (a - b).abs() <= step + 0.0001),
        (OscType::String(a), OscType::String(b)) => {
            !b.is_ascii() || a == b || (!a.is_empty() && b.starts_with(a.as_str()))
        }
        _ => true,
    })
}

impl XAirDriver {
    /// The stereo links right now, for a recall that has to start again.
    pub async fn read_scene_link_state(&self) -> anyhow::Result<SceneLinkState> {
        let settings = self.read_link_settings_snapshot().await?;
        let session = self.session().await?.as_ref().unwrap().clone();
        let reply = session
            .query_timeout(assignments::CHANNEL_LINKS, READ)
            .await?;
        let inputs = assignments::channel_links(&reply)
            .ok_or_else(|| anyhow::anyhow!("Invalid input links reply"))?;
        Ok(SceneLinkState {
            settings,
            inputs: inputs.to_vec(),
        })
    }

    pub async fn log_scene_writes(&self, on: bool) -> anyhow::Result<()> {
        let session = self.session().await?.as_ref().unwrap().clone();
        session.log_writes(on);
        if !on {
            return Ok(());
        }
        // While a link is on, a write can reach the other half of the pair.
        // Somebody who switches it on and off again must not go unnoticed.
        let (settings, inputs) = futures::try_join!(
            session.query_all(&link_settings::LEAVES, READ),
            session.query_timeout(assignments::CHANNEL_LINKS, READ),
        )?;
        let inputs = assignments::channel_links(&inputs)
            .ok_or_else(|| anyhow::anyhow!("Invalid input links reply"))?;
        let mut links: std::collections::HashMap<_, _> = settings
            .into_iter()
            .map(|(_, reply)| (reply.addr, reply.args))
            .collect();
        for (pair, linked) in inputs.into_iter().enumerate() {
            let (_, address) = assignments::channel_link_address(StripId(pair as u16 * 2))?;
            links.insert(address, vec![codec::bool_arg(linked)]);
        }
        session.watch_settings(links);
        Ok(())
    }

    /// Whether another client changed a stereo link since the recall began.
    pub fn scene_links_moved(&self) -> bool {
        let session = self.health_session.lock().unwrap().1.upgrade();
        session.is_some_and(|session| session.watched_setting_moved())
    }

    /// Set the master of a mute group and do not go on before the mixer shows
    /// it. What another client reports after our write stays.
    pub(super) async fn write_scene_mute_group(
        &self,
        address: &str,
        muted: bool,
        check: &Check<'_>,
    ) -> anyhow::Result<()> {
        let session = self.session().await?.as_ref().unwrap().clone();
        let args = vec![OscType::Int(i32::from(muted))];
        for _ in 0..=ROUNDS {
            session.send_checked(address, args.clone(), check).await?;
            for wait in [0, 20, 60] {
                tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
                let reply = session.query_timeout(address, READ).await?;
                let theirs = session.reported_since_write(address).is_some();
                if theirs || same(&reply, &args) {
                    return Ok(());
                }
            }
        }
        anyhow::bail!("{address}: the mixer did not confirm the mute group")
    }

    /// Whether another client changed this setting after the recall wrote it.
    /// A recall that starts again leaves it as they left it.
    pub async fn scene_setting_taken(&self, strip: StripId, param: &str) -> bool {
        let Ok((_, root)) = strip_root(strip.0) else {
            return false;
        };
        let Some(address) = setting_address(strip, &root, param) else {
            return false;
        };
        if !confirmable(&address) {
            return false;
        }
        let Some(session) = self.session().await.ok().and_then(|s| s.clone()) else {
            return false;
        };
        let Some(theirs) = session.reported_since_write(&address) else {
            return false;
        };
        let written = session.logged_writes();
        let ours = written.iter().find(|(path, _)| *path == address);
        ours.is_some_and(|(_, args)| !same_args(&theirs, args))
    }

    /// Read back every plain write of the recall and send the lost ones
    /// again. A value the mixer keeps refusing is its own choice, such as a
    /// name it shortens. A setting that another client changed after our
    /// write stays as they left it. If the network also lost the mixer's
    /// report of that change, it looks like a lost write and the scene's
    /// value goes out once more. Returns the settings that are still not as
    /// written, without those that the mixer may only have rounded.
    pub async fn confirm_scene_writes(
        &self,
        check: &Check<'_>,
    ) -> anyhow::Result<Vec<SettingLeft>> {
        let session = self.session().await?.as_ref().unwrap().clone();
        // Address, what was written and what the mixer has.
        let mut open: Vec<(String, Vec<OscType>, Vec<OscType>)> = session
            .logged_writes()
            .into_iter()
            .filter(|(address, _)| confirmable(address))
            .map(|(address, args)| (address, args, Vec::new()))
            .collect();
        let theirs = |address: &str, args: &[OscType]| {
            session
                .reported_since_write(address)
                .is_some_and(|value| !same_args(&value, args))
        };
        let mut left = 0;
        for round in 0..=ROUNDS {
            check()?;
            let addresses: Vec<_> = open.iter().map(|(address, ..)| address).collect();
            let replies = session.query_all(&addresses, READ).await?;
            let mut replies = replies.into_iter();
            open.retain_mut(|(_, args, read)| {
                replies.next().is_some_and(|(_, reply)| {
                    *read = reply.args;
                    !same_args(read, args)
                })
            });
            let lost = open.len();
            open.retain(|(address, args, _)| !theirs(address, args));
            left += lost - open.len();
            if open.is_empty() || round == ROUNDS {
                break;
            }
            for (address, args, _) in &open {
                check()?;
                if !theirs(address, args) {
                    session.send(address, args.clone()).await?;
                }
            }
        }
        if left > 0 {
            openfader_core::diagnostic!(
                "scene recall: left {left} setting(s) that another client changed meanwhile"
            );
        }
        if let Some((address, ..)) = open.first() {
            openfader_core::diagnostic!(
                "scene recall: the mixer kept its own value for {} setting(s), first {address}",
                open.len()
            );
        }
        let steps_known = self.known_model();
        let mut wrong = Vec::new();
        for (address, args, read) in &open {
            let setting = setting_at(address);
            if !may_be_rounded(&setting.1, read, args, steps_known) && !wrong.contains(&setting) {
                wrong.push(setting);
            }
        }
        wrong.sort_by_key(|(strip, _)| strip.map_or(u16::MAX, |strip| strip.0));
        Ok(wrong)
    }
}
