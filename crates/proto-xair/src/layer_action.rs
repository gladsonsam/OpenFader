//! Reviewed arranger controls and selective scene actions.
//! A step never advances on the strength of a previous write alone.
mod pairs;
mod setting;
mod source;
use super::*;
use assignments::{admit_input_links, channel_link_address, channel_links, CHANNEL_LINKS};
use openfader_core::layer_action::{Check, Control, Readback, SceneInput, Setting, State, Step};
use openfader_core::StripKind;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

const READ: Duration = Duration::from_millis(350);
const MAX_SPAN: Duration = Duration::from_secs(2);

/// Guard earlier inputs while the rest of the plan is sampled. Solicited
/// replies are handled by the independent reads, outside this change feed.
struct Changes {
    updates: std::sync::Mutex<broadcast::Receiver<OscMessage>>,
    guarded: HashSet<String>,
    renewals: HashMap<String, i32>,
    expected_echo: Vec<(String, Setting)>,
    sent: AtomicBool,
}

impl Changes {
    fn check(&self) -> anyhow::Result<()> {
        let mut updates = self.updates.lock().unwrap();
        loop {
            let msg = match updates.try_recv() {
                Ok(msg) => msg,
                Err(broadcast::error::TryRecvError::Empty) => return Ok(()),
                Err(_) => anyhow::bail!("Input change stream interrupted"),
            };
            // Meter renewal sends raw queries for these leaves, so matching
            // replies share the change feed with genuine remote edits.
            if matches!(msg.args.as_slice(), [OscType::Int(v)]
                if self.renewals.get(&msg.addr) == Some(v))
            {
                continue;
            }
            if self.sent.load(Ordering::Acquire)
                && self.expected_echo.iter().any(|(addr, arg)| {
                    msg.addr == *addr
                        && setting::decode(arg.control(), &msg.args).is_ok_and(|v| v == *arg)
                })
            {
                continue;
            }
            let node_changed = msg.addr == "/node"
                && msg.args.iter().any(|arg| {
                    matches!(arg, OscType::String(text) if text.lines()
                    .filter_map(|line| line.split_whitespace().next())
                    .any(|path| self.guarded.contains(path)))
                });
            anyhow::ensure!(
                !node_changed && !self.guarded.contains(&msg.addr),
                "Mixer input changed. Review again."
            );
        }
    }
}

#[derive(Default)]
pub(super) struct InputMix {
    dispatch: Mutex<()>,
    revision: AtomicU64,
}

impl InputMix {
    pub(super) fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub(super) async fn reviewed(
        &self,
        expected: u64,
    ) -> anyhow::Result<tokio::sync::MutexGuard<'_, ()>> {
        let guard = self.dispatch.lock().await;
        anyhow::ensure!(
            self.revision() == expected,
            "Input changed. Review the pair again."
        );
        self.revision.fetch_add(1, Ordering::AcqRel);
        Ok(guard)
    }

    pub(super) async fn ordinary(&self) -> tokio::sync::MutexGuard<'_, ()> {
        let guard = self.dispatch.lock().await;
        self.revision.fetch_add(1, Ordering::AcqRel);
        guard
    }
}

async fn read_control(
    session: &OscSession,
    field: Control,
    address: &str,
) -> anyhow::Result<(Setting, Instant)> {
    let (received, reply) = session.query_received_timeout(address, READ).await?;
    anyhow::ensure!(reply.addr == address, "Wrong input control reply");
    Ok((setting::decode(field, &reply.args)?, received))
}

struct InputAddresses {
    target: String,
    name: String,
    companion: (Control, String),
    channel: bool,
}

impl InputAddresses {
    async fn companion(&self, session: &OscSession) -> anyhow::Result<Setting> {
        let (field, address) = &self.companion;
        Ok(read_control(session, *field, address).await?.0)
    }
}

impl XAirDriver {
    pub(super) async fn input_mix_lane(
        &self,
        strip: StripId,
        kind: openfader_core::StripKind,
    ) -> anyhow::Result<Option<tokio::sync::MutexGuard<'_, ()>>> {
        if !matches!(kind, StripKind::In | StripKind::Ret) || !self.known_model() {
            return Ok(None);
        }
        if kind == StripKind::In {
            self.check_channel(strip.0)?;
        }
        anyhow::ensure!(
            usize::from(strip.0) < self.input_mix_lanes.len(),
            "Unknown input"
        );
        Ok(Some(
            self.input_mix_lanes[usize::from(strip.0)].ordinary().await,
        ))
    }

    pub fn layer_actions_available(&self) -> bool {
        self.known_model() && self.connected.load(Ordering::Acquire)
    }

    async fn layer_links(
        &self,
        session: &OscSession,
        current: impl FnOnce() -> bool,
    ) -> anyhow::Result<[bool; 8]> {
        let started = Instant::now();
        let (received, reply) = session.query_received_timeout(CHANNEL_LINKS, READ).await?;
        let links =
            channel_links(&reply).ok_or_else(|| anyhow::anyhow!("Invalid input link reply"))?;
        admit_input_links(
            &self.link_cache,
            &self.link_writes,
            started,
            received,
            links.into_iter().enumerate(),
            current,
        )?;
        Ok(links)
    }

    /// Check the actual link flags even if the control cache has aged out.
    /// A newer link event or a pending link write can still veto a candidate.
    pub async fn independent_layer_inputs(
        &self,
        strips: &[StripId],
    ) -> anyhow::Result<Vec<StripId>> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        anyhow::ensure!(self.layer_actions_available(), "Input actions unavailable");
        let session = self.session().await?.as_ref().unwrap().clone();
        let links = self
            .layer_links(&session, || {
                self.layer_actions_available()
                    && self.connection_generation.load(Ordering::Acquire) == generation
            })
            .await?;
        let mut available = Vec::new();
        for &strip in strips {
            if !self.layer_action_target(strip) {
                continue;
            }
            if strip_root(strip.0)?.0 == StripKind::Ret {
                available.push(strip);
                continue;
            }
            let (pair, _) = channel_link_address(strip)?;
            if !links[pair] && self.stereo_control_members(strip, "mute")? == [strip] {
                available.push(strip);
            }
        }
        Ok(available)
    }

    /// The optional step carries the expected whole plan, selected row and
    /// explicit state. A true check marks the precise checked send boundary.
    pub async fn layer_controls(
        &self,
        fields: &[Control],
        strips: &[StripId],
        scene: Option<&[SceneInput]>,
        step: Option<Step<'_>>,
        check: Check<'_>,
    ) -> anyhow::Result<Vec<Readback>> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let current = || {
            self.layer_actions_available()
                && self.connection_generation.load(Ordering::Acquire) == generation
        };
        check(false)?;
        anyhow::ensure!(current() && !strips.is_empty(), "Input control unavailable");
        let mut addresses = Vec::with_capacity(strips.len());
        let mut lanes = Vec::with_capacity(strips.len());
        let mut guarded = HashSet::new();
        let mut renewals = HashMap::new();
        anyhow::ensure!(
            fields.len() == strips.len()
                && scene.is_none_or(|rows| rows.len() == strips.len()
                    && fields.iter().all(|field| *field == fields[0])),
            "Incomplete action scope"
        );
        let pair = scene.and_then(|rows| rows.iter().find_map(|row| row.pair.as_ref()));
        let paired = pair.is_some();
        if let Some(pair) = pair {
            renewals.insert(
                pairs::POLICY.to_owned(),
                i32::from(pair.shared.contains(&Control::Mute)),
            );
            guarded.extend(["/config/linkcfg".to_owned(), pairs::POLICY.to_owned()]);
        }
        let mut width = 1;
        if let Some(row) = &step {
            anyhow::ensure!(row.index < strips.len(), "Unknown input action");
            if let Some(input) = scene
                .map(|rows| &rows[row.index])
                .filter(|input| input.shared(fields[row.index]))
            {
                anyhow::ensure!(
                    strips.get(row.index + 1) == input.pair.as_ref().map(|pair| &pair.partner),
                    "Select adjacent linked inputs"
                );
                width = 2;
            }
        }
        for (i, &strip) in strips.iter().enumerate() {
            let (kind, root) = strip_root(strip.0)?;
            let field = fields[i];
            let channel = kind == StripKind::In;
            anyhow::ensure!(
                self.layer_action_target(strip)
                    && !strips[..i].contains(&strip)
                    && (scene.is_none() || channel)
                    && (field != Control::Pan || scene.is_some()),
                "Choose available, distinct inputs"
            );
            let address = match field {
                Control::Mute => strip_mix_on(&root),
                Control::Fader => strip_mix_fader(&root),
                Control::Pan => format!("{root}/mix/pan"),
            };
            // An unmute exposes the current fader. A level change can
            // become audible if another controller has opened this input.
            // Pin both values on every step, even for local shortcuts.
            let companion = match field {
                Control::Mute => (Control::Fader, strip_mix_fader(&root)),
                Control::Fader | Control::Pan => (Control::Mute, strip_mix_on(&root)),
            };
            guarded.insert(companion.1.clone());
            guarded.insert(address.clone());
            addresses.push(InputAddresses {
                target: address,
                name: strip_config_name(&root),
                companion,
                channel,
            });
            guarded.insert(root.clone());
            if channel {
                guarded.insert(CHANNEL_LINKS.to_owned());
                guarded.insert(channel_link_address(strip)?.1);
            } else {
                guarded.insert(format!("{root}/preamp/rtntrim"));
                if let Some(slot) = fx_return_slot(strip.0) {
                    let (_, effect) = self.fx_send_state(slot)?;
                    renewals.insert(fx::fx_type(slot)?, i32::from(effect));
                    renewals.insert(fx::fx_insert(slot)?, 0);
                    guarded.insert(format!("/fx/{slot}"));
                    guarded.insert(fx::fx_type(slot)?);
                    guarded.insert(fx::fx_insert(slot)?);
                }
            }
            for suffix in [
                "config",
                "config/name",
                "config/insrc",
                "config/rtnsrc",
                "preamp",
                "preamp/rtnsw",
                "mix",
            ] {
                guarded.insert(format!("{root}/{suffix}"));
            }
            let lane = &self.input_mix_lanes[usize::from(strip.0)];
            let _idle = lane
                .dispatch
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Input control busy"))?;
            lanes.push((lane, lane.revision.load(Ordering::Acquire)));
        }

        let session = self.session().await?.as_ref().unwrap().clone();
        let changes = Changes {
            updates: std::sync::Mutex::new(session.subscribe_updates()),
            guarded,
            renewals,
            expected_echo: step.as_ref().map_or_else(Vec::new, |row| {
                addresses[row.index..row.index + width]
                    .iter()
                    .map(|input| (input.target.clone(), row.desired.clone()))
                    .collect()
            }),
            sent: AtomicBool::new(false),
        };
        let guard = |sending| {
            anyhow::ensure!(current(), "Input control connection changed");
            anyhow::ensure!(
                lanes
                    .iter()
                    .all(|(lane, revision)| lane.revision.load(Ordering::Acquire) == *revision),
                "Another input edit interrupted the action"
            );
            changes.check()?;
            check(sending)?;
            if sending {
                changes.sent.store(true, Ordering::Release);
            }
            Ok::<_, anyhow::Error>(())
        };
        let links_current = || {
            if let Some(scene) = scene {
                return self.check_scene_links(strips, scene);
            }
            for (i, &strip) in strips.iter().enumerate() {
                if !addresses[i].channel {
                    continue;
                }
                anyhow::ensure!(
                    self.stereo_control_members(strip, fields[i].field())? == [strip],
                    "Input link changed or unverified"
                );
            }
            Ok::<(), anyhow::Error>(())
        };
        let read_links = || async {
            guard(false)?;
            if !addresses.iter().any(|input| input.channel) {
                return Ok(());
            }
            let links = self.layer_links(&session, current).await?;
            for (i, &strip) in strips.iter().enumerate() {
                if !addresses[i].channel {
                    continue;
                }
                let (pair, _) = channel_link_address(strip)?;
                anyhow::ensure!(
                    links[pair] == scene.is_some_and(|rows| rows[i].pair.is_some()),
                    "Input link changed or unavailable"
                );
            }
            if paired {
                self.refresh_scene_policy(&session, generation).await?;
            }
            guard(false)?;
            links_current()
        };
        let read = || async {
            let started = Instant::now();
            let mut observed = Vec::with_capacity(addresses.len());
            let mut sources = Vec::with_capacity(addresses.len());
            for (i, (&strip, input)) in strips.iter().zip(&addresses).enumerate() {
                guard(false)?;
                let source = self
                    .layer_source(&session, strip, scene.map(|rows| &rows[i]))
                    .await?;
                guard(false)?;
                let label = session.query_timeout(&input.name, READ).await?;
                let [OscType::String(name)] = label.args.as_slice() else {
                    anyhow::bail!("Invalid input name reply");
                };
                anyhow::ensure!(
                    label.addr == input.name
                        && name.len() <= 128
                        && !name.chars().any(char::is_control),
                    "Unusable input label"
                );
                let companion = input.companion(&session).await?;
                let (setting, received) = read_control(&session, fields[i], &input.target).await?;
                observed.push(Readback {
                    state: State {
                        setting,
                        name: name.clone(),
                        source: source.label(self.model_facts()),
                        companion: Some(companion),
                        identity: serde_json::json!([generation, lanes[i].1, source.identity()]),
                    },
                    received,
                });
                sources.push(source);
            }
            read_links().await?;
            anyhow::ensure!(started.elapsed() <= MAX_SPAN, "Input review expired");
            for (source, &strip) in sources.iter().zip(strips) {
                source.current(self, strip)?;
            }
            Ok::<_, anyhow::Error>((observed, sources))
        };

        if paired {
            read_links().await?;
        }
        let (before, sources) = read().await?;
        if let Some(rows) = scene {
            for (index, input) in rows
                .iter()
                .enumerate()
                .filter(|(index, input)| input.shared(fields[*index]))
            {
                let partner = strips
                    .iter()
                    .position(|strip| input.pair.as_ref().is_some_and(|p| p.partner == *strip))
                    .ok_or_else(|| anyhow::anyhow!("Missing paired input"))?;
                anyhow::ensure!(
                    before[index].state.setting == before[partner].state.setting,
                    "Linked input positions disagree"
                );
            }
        }
        let Some(Step {
            expected,
            index,
            desired,
        }) = step
        else {
            return Ok(before);
        };
        let field = fields[index];
        if scene.is_none() {
            if let Setting::Fader(level) = desired {
                anyhow::ensure!(
                    self.layer_level_presets(strips[index]).contains(level),
                    "Unsupported level preset"
                );
            }
        }
        anyhow::ensure!(
            desired.control() == field
                && before.iter().map(|row| &row.state).eq(expected)
                && index < before.len(),
            "Input controls changed. Review again."
        );
        if before[index].state.setting == *desired {
            return Ok(before);
        }
        let address = &addresses[index].target;
        for i in index..index + width {
            guard(false)?;
            anyhow::ensure!(
                read_control(&session, field, &addresses[i].target).await?.0
                    == before[i].state.setting,
                "Input control changed"
            );
            anyhow::ensure!(
                Some(addresses[i].companion(&session).await?) == before[i].state.companion,
                "Input level or mute changed. Review again."
            );
        }
        {
            // Ordinary edits take priority during the reads. Only serialize
            // the actual UDP dispatch with these inputs and link writes.
            let _links = self
                .preamp_write
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Input edits busy"))?;
            let _fx = strips
                .iter()
                .any(|s| fx_return_slot(s.0).is_some())
                .then(|| self.fx_slot_write.try_lock())
                .transpose()
                .map_err(|_| anyhow::anyhow!("FX slot busy"))?;
            let _lanes = lanes
                .iter()
                .map(|(lane, _)| {
                    lane.dispatch
                        .try_lock()
                        .map_err(|_| anyhow::anyhow!("Input control busy"))
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            session
                .send_checked(address, vec![setting::encode(desired)?], &|| {
                    anyhow::ensure!(
                        before[0].received.elapsed() <= MAX_SPAN,
                        "Input review expired"
                    );
                    links_current()?;
                    for (source, &strip) in sources.iter().zip(strips) {
                        source.current(self, strip)?;
                    }
                    guard(true)
                })
                .await?;
        }
        // A successful UDP send is not a receipt. Query this input and
        // independently re-read the complete reviewed state before returning.
        // On XR18 1.20 an immediate query can still see the old state for
        // the first few milliseconds. Keep the change feed active across
        // the settle window and never retry a control write.
        tokio::time::sleep(Duration::from_millis(20)).await;
        guard(false)?;
        let mut wanted = before;
        for i in index..index + width {
            anyhow::ensure!(
                read_control(&session, field, &addresses[i].target).await?.0 == *desired,
                "Input control unconfirmed"
            );
            wanted[i].state.setting = desired.clone();
        }
        let (after, _) = read().await?;
        anyhow::ensure!(
            after
                .iter()
                .map(|r| &r.state)
                .eq(wanted.iter().map(|r| &r.state)),
            "Inputs changed during readback"
        );
        Ok(after)
    }
}
