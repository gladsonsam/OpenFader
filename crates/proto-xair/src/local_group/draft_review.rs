//! Private one-use review of proposed draft inputs. Observe the complete
//! signal path and all companion values between Compare and the final step.
use super::*;
use openfader_core::layer_action::{Check as Dispatch, DraftInput};

pub struct DraftReview {
    driver: Arc<XAirDriver>,
    generation: u64,
    strips: Vec<StripId>,
    inputs: Vec<SceneInput>,
    states: Vec<State>,
    sample: Arc<Sample>,
    observer: Option<Observer>,
    first: bool,
}

impl XAirDriver {
    pub async fn review_mix_draft(
        self: Arc<Self>,
        rows: &[(StripId, DraftInput)],
        check: Check<'_>,
    ) -> Result<DraftReview> {
        let generation = self.mix_draft_connection().context("Mix unavailable")?;
        let current = || {
            ensure!(
                self.mix_draft_connection() == Some(generation),
                "Mixer changed"
            );
            check()
        };
        current()?;
        let strips: Vec<_> = rows.iter().map(|(strip, _)| *strip).collect();
        ensure!(!strips.is_empty(), "No draft inputs");
        let session = self.session().await?.as_ref().unwrap().clone();
        let mut rx = session.subscribe_received_updates();
        let sample =
            Arc::new(read_scope(self.model_facts(), &session, &strips, true, false).await?);
        let inputs: Vec<_> = strips
            .iter()
            .map(|s| scope(&sample, *s, None))
            .collect::<Result<_>>()?;
        let fields = vec![Control::Fader; strips.len()];
        let observed = self
            .layer_controls(&fields, &strips, Some(&inputs), None, &|sending| {
                ensure!(!sending, "Read only");
                current()
            })
            .await?;
        ensure!(observed.len() == rows.len(), "Missing inputs");
        let mut states = Vec::new();
        for ((readback, input), (strip, original)) in observed.into_iter().zip(&inputs).zip(rows) {
            let state = readback.state;
            let revision = self.mix_draft_revision(*strip).context("Input changed")?;
            let (identity, source_witness) = self
                .draft_identity(&session, generation, *strip, input, revision)
                .await?;
            ensure!(
                original.identity == identity
                    && original.source_witness.as_ref() == Some(&source_witness)
                    && state.name == original.name
                    && state.source == original.source
                    && state.setting == Setting::Fader(original.fader.clone())
                    && state.companion == Some(Setting::Mute(original.mute)),
                "Draft input changed"
            );
            states.push(state);
        }
        current()?;
        drain(&mut rx, &sample)?;
        let observer = Some(Observer::start(rx, sample.clone()));
        Ok(DraftReview {
            driver: self,
            generation,
            strips,
            inputs,
            states,
            sample,
            observer,
            first: true,
        })
    }
}

impl DraftReview {
    pub async fn step(
        &mut self,
        strip: StripId,
        desired: &Setting,
        last: bool,
        check: Dispatch<'_>,
    ) -> Result<ParamUpdate> {
        let index = self
            .strips
            .iter()
            .position(|s| *s == strip)
            .context("Unknown draft input")?;
        let driver = &self.driver;
        let _groups = driver
            .mute_group_write
            .try_lock()
            .context("Mixer group busy")?;
        let session = driver.session().await?.as_ref().unwrap().clone();
        let mut before = self.states[index].clone();
        let (_, root) = strip_root(strip.0)?;
        let (address, value) = match desired {
            Setting::Fader(f) => {
                ensure!(
                    driver.layer_scene_number(Control::Fader, f.value).as_ref() == Some(f),
                    "Invalid fader detent"
                );
                (strip_mix_fader(&root), OscType::Float(f.value))
            }
            Setting::Mute(m) => {
                swap_controls(std::slice::from_mut(&mut before))?;
                (strip_mix_on(&root), OscType::Int(i32::from(!*m)))
            }
            _ => anyhow::bail!("Unsupported draft control"),
        };
        ensure!(before.setting != *desired, "Already set");
        let mut after = (*self.sample).clone();
        ensure!(
            after.values.insert(address, value).is_some(),
            "Control missing"
        );
        let rx = StdMutex::new(
            self.observer
                .take()
                .context("Draft expired")?
                .finish()
                .await?,
        );
        let sent = AtomicBool::new(false);
        let guard = |sending| -> Result<()> {
            ensure!(
                driver.mix_draft_connection() == Some(self.generation),
                "Mixer changed"
            );
            let expected = if sent.load(Ordering::Acquire) {
                &after
            } else {
                &self.sample
            };
            drain(&mut rx.lock().unwrap(), expected)?;
            check(sending)?;
            if sending {
                ensure!(!sent.swap(true, Ordering::AcqRel), "Already dispatched");
            }
            Ok(())
        };
        guard(false)?;
        let member = [strip];
        // Recheck the entire review before touching the first input. Later
        // steps recheck their own path under the same continuous observer.
        let reread = |all| if all { self.strips.as_slice() } else { &member };
        let fresh = read_scope(
            driver.model_facts(),
            &session,
            reread(self.first),
            true,
            false,
        )
        .await?;
        ensure!(
            fresh
                .values
                .iter()
                .all(|(k, v)| self.sample.values.get(k) == Some(v)),
            "Signal path changed"
        );
        guard(false)?;
        let mut observed = driver
            .layer_controls(
                &[desired.control()],
                &member,
                Some(std::slice::from_ref(&self.inputs[index])),
                Some(Step {
                    expected: std::slice::from_ref(&before),
                    index: 0,
                    desired,
                }),
                &guard,
            )
            .await?;
        before.setting = desired.clone();
        ensure!(
            sent.load(Ordering::Acquire) && observed.len() == 1 && observed[0].state == before,
            "Unconfirmed control"
        );
        let receipt = observed.pop().unwrap();
        let fresh = read_scope(driver.model_facts(), &session, reread(last), true, false).await?;
        ensure!(
            fresh
                .values
                .iter()
                .all(|(k, v)| after.values.get(k) == Some(v)),
            "Signal path changed"
        );
        guard(false)?;
        let mut rx = rx.into_inner().unwrap();
        drain(&mut rx, &after)?;
        if !last {
            if desired.control() == Control::Mute {
                swap_controls(std::slice::from_mut(&mut before))?;
            }
            self.states[index] = before;
            self.sample = Arc::new(after);
            self.observer = Some(Observer::start(rx, self.sample.clone()));
            self.first = false;
        }
        Ok(ParamUpdate {
            strip,
            received_at: receipt.received,
            param: desired.control().field().into(),
            value: desired.parameter(),
        })
    }
}
