//! Relative Main input groups. The channel fader grid differs from the
//! send grid. The console has no atomic group write or rollback.
mod draft_review;
pub use draft_review::DraftReview;
mod draft;
mod level;
pub use level::MainLevel;
mod pairs;
use super::*;
use anyhow::{ensure, Context, Result};
use assignments::{channel_link_address, CHANNEL_LINKS};
use input_link::{drain, sample::Sample, Observer};
use openfader_core::{
    layer_action::{Control, SceneInput, ScenePair, Setting, State, Step},
    local_group::{Action, Capture, Member, Move, Profile, Progress},
    mix_copy::Check,
    strip_key_for_index, ParamUpdate, StripKind,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex as StdMutex,
    },
};

pub struct Review {
    driver: Arc<XAirDriver>,
    generation: u64,
    strips: Vec<StripId>,
    inputs: Vec<SceneInput>,
    capture: Capture,
    current: Vec<State>,
    sample: Arc<Sample>,
    observer: Option<Observer>,
    applied: Option<Control>,
}

// The piecewise-linear law maps each detent to an integral number of
// 1/N dB units. Intersect the actual positions across all active inputs
// instead of rounding an offset independently at each channel.
fn moves(driver: &XAirDriver, members: &[Member]) -> Result<Vec<Move>> {
    const N: i32 = mix::FADER_INTERVALS as i32;
    let ticks = |v| -> Result<i32> { Ok((mix::wire_to_send_db(v)? * N as f32).round() as i32) };
    let mut grid = BTreeMap::new();
    for index in 1..=N {
        let v = index as f32 / N as f32;
        grid.insert(ticks(v)?, v);
    }
    let bases = members
        .iter()
        .filter(|m| !m.silent)
        .map(|m| ticks(m.fader.value))
        .collect::<Result<Vec<_>>>()?;
    let Some(first) = bases.first() else {
        return Ok(Vec::new());
    };
    let available = grid
        .keys()
        .map(|t| t - first)
        .filter(|d| {
            *d != 0 && d.abs() <= 6 * N && bases.iter().all(|t| grid.contains_key(&(t + d)))
        })
        .collect::<Vec<_>>();
    // Offer the nearest reversible choices within each bound. Never cross
    // a bound or advertise a move into silence.
    let mut choices = BTreeSet::new();
    for sign in [-1, 1] {
        for limit in [N / 2, N, 3 * N, 6 * N] {
            if let Some(delta) = available
                .iter()
                .copied()
                .filter(|d| d.signum() == sign && d.abs() <= limit)
                .max_by_key(|d| d.abs())
            {
                choices.insert(delta);
            }
        }
    }
    choices
        .into_iter()
        .map(|delta| {
            let levels = members
                .iter()
                .map(|m| {
                    if m.silent {
                        return Ok(m.fader.clone());
                    }
                    let v = grid[&(ticks(m.fader.value)? + delta)];
                    driver
                        .layer_scene_number(Control::Fader, v)
                        .context("Input unavailable")
                })
                .collect::<Result<_>>()?;
            Ok(Move {
                offset_db: f64::from(delta) / f64::from(N),
                levels,
            })
        })
        .collect()
}

fn scope(sample: &Sample, strip: StripId, pair: Option<ScenePair>) -> Result<SceneInput> {
    let (_, root) = strip_root(strip.0)?;
    let get = |suffix: &str| sample.int(&format!("{root}/{suffix}"));
    pairs::verify(sample, strip, pair.as_ref())?;
    ensure!(get("mix/lr")? == 1, "Input not assigned to main");
    ensure!(
        get("grp/dca")? == 0 && get("grp/mute")? == 0,
        "Input in a mixer group"
    );
    let bank = get("preamp/rtnsw")?;
    let analog = get("config/insrc")?;
    ensure!(bank == 1 || analog != 18, "No input source");
    // The existing scene control path rechecks all three selectors and
    // link revisions and validates the exact native detent.
    Ok(SceneInput {
        pair,
        selectors: BTreeMap::from([
            ("bank", bank),
            ("analog", analog),
            ("usb", get("config/rtnsrc")?),
        ]),
    })
}

async fn read_scope(
    model: Option<&'static models::ModelFacts>,
    session: &Arc<OscSession>,
    strips: &[StripId],
    selected: bool,
    paired: bool,
) -> Result<Sample> {
    let mut sample = Sample::default();
    let mut rows = vec![(CHANNEL_LINKS.to_owned(), "bbbbbbbb")];
    if paired {
        pairs::rows(strips, &mut rows)?;
    }
    if selected {
        rows.push(("/config/buslink".into(), "bbb"));
    }
    for strip in strips {
        let (kind, root) = strip_root(strip.0)?;
        ensure!(kind == StripKind::In, "Select inputs");
        if selected {
            input_link::sample::input_rows(*strip, &mut rows);
            continue;
        }
        for (suffix, shape) in [
            ("config", "siii"),
            ("preamp", "fbbbf"),
            ("mix", "bfbf"),
            ("grp", "ii"),
        ] {
            rows.push((format!("{root}/{suffix}"), shape));
        }
    }
    sample
        .query(session, rows)
        .await
        .context("Input group unavailable")?;
    if !selected {
        return Ok(sample);
    }
    preamp::signal::pin(model, session, &mut sample, strips)
        .await
        .context("Input gain unavailable")?;
    Ok(sample)
}

impl XAirDriver {
    pub fn local_group_profile(&self) -> Option<Profile> {
        let main = XAIR_TOPOLOGY.iter().find(|f| f.kind == StripKind::Main)?;
        self.layer_actions_available().then_some(Profile {
            destination: strip_key_for_index(&XAIR_TOPOLOGY, main.first)?,
            max_members: 8,
        })
    }

    pub async fn local_group_targets(&self, strips: &[StripId]) -> Result<Vec<StripId>> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let candidates = self.independent_layer_inputs(strips).await?;
        let session = self.session().await?.as_ref().unwrap().clone();
        let sample = read_scope(self.model_facts(), &session, &candidates, false, false).await?;
        ensure!(
            self.layer_actions_available()
                && self.connection_generation.load(Ordering::Acquire) == generation,
            "Connection changed"
        );
        Ok(candidates
            .into_iter()
            .filter(|&s| scope(&sample, s, None).is_ok())
            .collect())
    }

    pub async fn review_local_group(
        self: Arc<Self>,
        strips: &[StripId],
        check: Check<'_>,
    ) -> Result<Review> {
        self.review_paired_local_group(strips, &[], check).await
    }

    pub async fn review_paired_local_group(
        self: Arc<Self>,
        strips: &[StripId],
        pairs: &[[StripId; 2]],
        check: Check<'_>,
    ) -> Result<Review> {
        self.review_inputs(strips, pairs, check, false).await
    }

    async fn review_inputs(
        self: Arc<Self>,
        strips: &[StripId],
        pairs: &[[StripId; 2]],
        check: Check<'_>,
        absolute: bool,
    ) -> Result<Review> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let profile = self.local_group_profile().context("Group unavailable")?;
        if !absolute {
            ensure!(
                (2..=profile.max_members).contains(&strips.len()),
                "Invalid group size"
            );
        }
        let session = self.session().await?.as_ref().unwrap().clone();
        let mut rx = session.subscribe_received_updates();
        check()?;
        let sample = Arc::new(
            read_scope(
                self.model_facts(),
                &session,
                strips,
                true,
                !pairs.is_empty(),
            )
            .await?,
        );
        let inputs = self.group_inputs(&sample, strips, pairs).await?;
        let observed = self
            .layer_controls(
                &vec![Control::Fader; strips.len()],
                strips,
                Some(&inputs),
                None,
                &|_| check(),
            )
            .await?;
        let current: Vec<_> = observed.into_iter().map(|r| r.state).collect();
        let members = members(&current, strips)?;
        // A group can reopen a muted input. Pin the companion mute as
        // strictly as the fader before issuing either kind of review.
        for ids in pairs {
            let i = strips
                .windows(2)
                .position(|w| w == ids)
                .context("Missing paired input")?;
            let (left, right) = (&members[i], &members[i + 1]);
            ensure!(
                left.fader == right.fader && left.muted == right.muted,
                "Linked levels or mutes disagree"
            );
        }
        let capture = Capture {
            moves: if absolute {
                Vec::new()
            } else {
                moves(&self, &members)?
            },
            can_mute: !absolute && members.iter().any(|m| !m.muted),
            members,
        };
        check()?;
        ensure!(
            self.connection_generation.load(Ordering::Acquire) == generation,
            "Connection changed"
        );
        drain(&mut rx, &sample).context("Inputs changed")?;
        let observer = Some(Observer::start(rx, sample.clone()));
        Ok(Review {
            driver: self,
            generation,
            strips: strips.to_vec(),
            inputs,
            capture,
            current,
            sample,
            observer,
            applied: None,
        })
    }
}

fn members(states: &[State], strips: &[StripId]) -> Result<Vec<Member>> {
    ensure!(states.len() == strips.len(), "Incomplete group");
    let mut members = Vec::new();
    for (state, &strip) in states.iter().zip(strips) {
        let (Setting::Fader(fader), Some(Setting::Mute(muted))) =
            (&state.setting, &state.companion)
        else {
            anyhow::bail!("Missing fader or mute")
        };
        members.push(Member {
            key: strip_key_for_index(&XAIR_TOPOLOGY, usize::from(strip.0))
                .context("Unknown input")?,
            name: state.name.clone(),
            source: state.source.clone(),
            silent: fader.value == 0.0,
            fader: fader.clone(),
            muted: *muted,
        });
    }
    Ok(members)
}

fn swap_controls(states: &mut [State]) -> Result<()> {
    for state in states {
        let companion = state
            .companion
            .as_mut()
            .context("Missing companion control")?;
        std::mem::swap(&mut state.setting, companion);
    }
    Ok(())
}

impl Review {
    pub fn capture(&self) -> &Capture {
        &self.capture
    }

    fn targets(&self, action: Action<'_>) -> Result<(Control, Vec<Setting>)> {
        let members = &self.capture.members;
        Ok(match (self.applied, action) {
            (None, Action::Move(m)) if self.capture.moves.contains(m) => (
                Control::Fader,
                m.levels.iter().cloned().map(Setting::Fader).collect(),
            ),
            (None, Action::Mute) if self.capture.can_mute => {
                (Control::Mute, vec![Setting::Mute(true); members.len()])
            }
            (Some(Control::Mute), Action::Restore) => (
                Control::Mute,
                members.iter().map(|m| Setting::Mute(m.muted)).collect(),
            ),
            (Some(Control::Fader), Action::Restore) => (
                Control::Fader,
                members
                    .iter()
                    .map(|m| Setting::Fader(m.fader.clone()))
                    .collect(),
            ),
            _ => anyhow::bail!("Group choice unavailable"),
        })
    }

    pub async fn apply(
        &mut self,
        action: Action<'_>,
        check: Check<'_>,
        progress: &mut Progress,
    ) -> Result<Vec<Member>> {
        let (control, targets) = self.targets(action)?;
        let guard = |dispatch| if dispatch { Ok(()) } else { check() };
        self.apply_targets(control, targets, &guard, progress, None)
            .await
    }

    async fn apply_targets(
        &mut self,
        control: Control,
        targets: Vec<Setting>,
        check: openfader_core::layer_action::Check<'_>,
        progress: &mut Progress,
        mut receipts: Option<&mut Vec<openfader_core::mix_copy::Readback>>,
    ) -> Result<Vec<Member>> {
        let driver = &self.driver;
        let session = driver.session().await?.as_ref().unwrap().clone();
        let _groups = driver
            .mute_group_write
            .try_lock()
            .context("Mixer group busy")?;
        let current = || {
            ensure!(
                driver.layer_actions_available()
                    && driver.connection_generation.load(Ordering::Acquire) == self.generation,
                "Connection changed"
            );
            check(false)
        };
        current()?;
        let observer = self.observer.take().context("Group review expired")?;
        let rx = StdMutex::new(
            observer
                .finish()
                .await
                .context("Group changed. Review again.")?,
        );
        let mut expected = (*self.sample).clone();
        let mut states = self.current.clone();
        let fields = vec![control; self.strips.len()];
        if control == Control::Mute {
            swap_controls(&mut states)?;
        }
        let paired = self.inputs.iter().any(|input| input.pair.is_some());
        for (index, desired) in targets.iter().enumerate() {
            if states[index].setting == *desired {
                continue;
            }
            current()?;
            let end = if self.inputs[index].shared(control) {
                ensure!(
                    self.strips.get(index + 1)
                        == self.inputs[index].pair.as_ref().map(|p| &p.partner)
                        && targets.get(index + 1) == Some(desired),
                    "Incomplete paired group step"
                );
                index + 2
            } else {
                index + 1
            };
            let affected = &self.strips[index..end];
            // Before the first write sample everybody. Later turns recheck
            // the next path, with the ordered observer covering the rest.
            let selected = if progress.attempted.is_empty() {
                &self.strips[..]
            } else {
                affected
            };
            let sample = read_scope(driver.model_facts(), &session, selected, true, paired).await?;
            ensure!(
                sample
                    .values
                    .iter()
                    .all(|(path, v)| expected.values.get(path) == Some(v)),
                "Input group changed"
            );
            let keys = || {
                self.capture.members[index..end]
                    .iter()
                    .map(|m| m.key.clone())
            };
            let mut after = expected.clone();
            for &strip in affected {
                let (_, root) = strip_root(strip.0)?;
                let (address, value) = match desired {
                    Setting::Fader(f) => (strip_mix_fader(&root), OscType::Float(f.value)),
                    Setting::Mute(m) => (strip_mix_on(&root), OscType::Int(i32::from(!*m))),
                    _ => anyhow::bail!("Invalid group control"),
                };
                ensure!(
                    after.values.insert(address, value).is_some(),
                    "Missing group control"
                );
            }
            // Observe even transient remote edits between member writes and
            // throughout the restore window. Never repeat an uncertain send.
            let sent = AtomicBool::new(false);
            let guard = |dispatch| {
                current()?;
                let snapshot = if sent.load(Ordering::Acquire) {
                    &after
                } else {
                    &expected
                };
                drain(&mut rx.lock().unwrap(), snapshot).context("Inputs changed")?;
                if dispatch {
                    check(true)?;
                    ensure!(!sent.swap(true, Ordering::AcqRel), "Already sent");
                }
                Ok(())
            };
            let result = driver
                .layer_controls(
                    &fields,
                    &self.strips,
                    Some(&self.inputs),
                    Some(Step {
                        expected: &states,
                        index,
                        desired,
                    }),
                    &guard,
                )
                .await;
            if sent.load(Ordering::Acquire) {
                progress.attempted.extend(keys());
                progress.pending = keys().next();
            }
            let observed = result?;
            for state in &mut states[index..end] {
                state.setting = desired.clone();
            }
            ensure!(
                sent.load(Ordering::Acquire) && observed.iter().map(|r| &r.state).eq(&states),
                "Unconfirmed input group"
            );
            guard(false)?;
            progress.confirmed.extend(keys());
            progress.pending = None;
            if let Some(reads) = receipts.as_mut() {
                // The engine validates the complete linked receipt before
                // either member can be published as a verified observation.
                for (key, observation) in keys().zip(&observed[index..end]) {
                    let Setting::Fader(level) = &observation.state.setting else {
                        anyhow::bail!("Expected a Main fader")
                    };
                    reads.push(openfader_core::mix_copy::Readback {
                        key,
                        field: control.field().into(),
                        value: level.value,
                        started: observation.received,
                    });
                }
            } else {
                for (&strip, observation) in affected.iter().zip(&observed[index..end]) {
                    let _ = driver.update_tx.send(ParamUpdate {
                        strip,
                        received_at: observation.received,
                        param: control.field().into(),
                        value: desired.parameter(),
                    });
                }
            }
            states = observed.into_iter().map(|r| r.state).collect();
            expected = after;
        }
        ensure!(
            !progress.confirmed.is_empty()
                && read_scope(driver.model_facts(), &session, &self.strips, true, paired).await?
                    == expected,
            "Group readback changed"
        );
        current()?;
        let mut rx = rx.into_inner().unwrap();
        drain(&mut rx, &expected).context("Inputs changed")?;
        if control == Control::Mute {
            swap_controls(&mut states)?;
        }
        self.current = states;
        self.sample = Arc::new(expected);
        if receipts.is_none() {
            self.observer = Some(Observer::start(rx, self.sample.clone()));
        }
        self.applied = Some(control);
        members(&self.current, &self.strips)
    }
}
