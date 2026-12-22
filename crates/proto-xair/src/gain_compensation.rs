//! A bounded, explicitly reviewed input level and pre-fader monitor move.
//! XR18 OSC provides no atomic transaction. Confirm the attenuation before
//! any boost, and never retry or automatically undo a partially heard move.
use super::*;
use anyhow::{ensure, Context, Result};
use input_link::{drain, sample::Sample, Observer};
use openfader_core::{
    gain_compensation::{Monitor, Preview, Progress},
    mix_copy::{Check, Readback},
    strip_key_for_index,
};
use std::{
    sync::{atomic::Ordering, Arc, Mutex as StdMutex},
    time::{Duration, Instant},
};

mod analog;
mod path;
use path::{capture, Path};
use preamp::scope::Independent;

pub struct Review {
    driver: Arc<XAirDriver>,
    generation: u64,
    route_revision: u64,
    mix_revision: u64,
    owner: Option<Independent>,
    path: Path,
    before: Arc<Sample>,
    observer: Observer,
}

impl XAirDriver {
    pub fn gain_compensation_targets(&self) -> Vec<String> {
        if !self.known_model() || !self.connected.load(Ordering::Acquire) {
            return Vec::new();
        }
        (0..addrs::INPUT_CHANNELS)
            .filter_map(|i| strip_key_for_index(&XAIR_TOPOLOGY, usize::from(i)))
            .collect()
    }

    /// Use precisely the values reported by the active source parameter.
    /// A configured return number alone does not select the return bank.
    pub fn gain_compensation_sources(&self) -> Vec<String> {
        if !self.usb_audio() {
            return Vec::new();
        }
        (input::RTNSRC_MIN..=input::RTNSRC_MAX)
            .map(|index| input::source_label(self.model_facts(), 1, index))
            .collect()
    }

    pub fn gain_compensation_mics(&self) -> Vec<String> {
        let model = self.model_facts();
        (0..model.map_or(0, |m| m.mic_preamps))
            .map(|index| input::source_label(model, 0, i32::from(index)))
            .collect()
    }

    fn gain_session(&self, generation: u64) -> Result<()> {
        ensure!(
            self.connected.load(Ordering::Acquire)
                && self.connection_generation.load(Ordering::Acquire) == generation
                && self.known_model()
                && self.link_policy_pending.load(Ordering::Acquire) == 0
                && self.bus_link_pending.load(Ordering::Acquire) == 0,
            "Mixer or links changed"
        );
        Ok(())
    }

    pub async fn review_gain_compensation(
        self: Arc<Self>,
        strip: StripId,
        check: Check<'_>,
    ) -> Result<Review> {
        self.review_gain_compensation_scope(strip, false, check)
            .await
    }

    pub async fn review_gain_compensation_scope(
        self: Arc<Self>,
        strip: StripId,
        all_monitors: bool,
        check: Check<'_>,
    ) -> Result<Review> {
        self.review_gain_compensation_field(strip, None, all_monitors, check)
            .await
    }

    pub async fn review_gain_compensation_field(
        self: Arc<Self>,
        strip: StripId,
        field: Option<&str>,
        all_monitors: bool,
        check: Check<'_>,
    ) -> Result<Review> {
        ensure!(
            matches!(field, None | Some("gain")),
            "Unsupported input control"
        );
        let physical = field.is_some();
        ensure!(strip.0 < addrs::INPUT_CHANNELS, "Input unavailable");
        let generation = self.connection_generation.load(Ordering::Acquire);
        self.gain_session(generation)?;
        check()?;
        let session = self.session().await?.as_ref().unwrap().clone();
        let mut rx = session.subscribe_received_updates();
        let index = usize::from(strip.0);
        let mix_revision = self.input_mix_lanes[index].revision();
        let route_revision = self.preamp_scope.routes[index].load(Ordering::Acquire);
        let owners = self.preamp_scope.changes.load(Ordering::Acquire);
        let before = Arc::new(capture(self.model_facts(), &session, strip, physical).await?);
        let owner = physical
            .then(|| Independent::reviewed(&self, strip, &before, generation, owners))
            .transpose()?;
        let path = Path::from_sample(
            self.model_facts(),
            strip,
            &before,
            all_monitors,
            owner.as_ref().map(Independent::head),
        )?;
        self.gain_session(generation)?;
        check()?;
        drain(&mut rx, &before).context("Signal path changed")?;
        let observer = Observer::start(rx, before.clone());
        Ok(Review {
            driver: self,
            generation,
            route_revision,
            mix_revision,
            owner,
            path,
            before,
            observer,
        })
    }
}

impl Review {
    pub fn preview(&self) -> &Preview {
        &self.path.preview
    }

    pub async fn apply(self, delta: f32, check: Check<'_>, progress: &mut Progress) -> Result<()> {
        let Self {
            driver,
            generation,
            route_revision,
            mix_revision,
            owner,
            path,
            before,
            observer,
        } = self;
        let physical = owner.is_some();
        let preview = &path.preview;
        ensure!(
            preview.deltas_db.contains(&delta),
            "Choose an available step"
        );
        let strip = path.strip;
        let index = usize::from(strip.0);
        let key = strip_key_for_index(&XAIR_TOPOLOGY, index).context("Input unavailable")?;
        let trim_db = preview.trim_db + delta;
        let trim = (
            std::slice::from_ref(&preview.field),
            std::slice::from_ref(&path.level),
            path::input_wire(trim_db, physical)?,
            trim_db,
        );
        // Fully resolve every controller and all linked observations before
        // the first write. There is never a partial selection or rounding.
        let mut moves = Vec::with_capacity(preview.total());
        ensure!(
            path.sends.len() + 1 == preview.total(),
            "Monitor scope changed"
        );
        for (send, monitor) in path.sends.iter().zip(preview.monitors()) {
            let db = monitor.send_db - delta;
            moves.push((
                monitor.send_fields.as_slice(),
                send.levels.as_slice(),
                path::send_wire(db)?,
                db,
            ));
        }
        // All attenuations must be individually observed before any boost.
        moves.insert(if delta < 0.0 { 0 } else { moves.len() }, trim);
        let current = || {
            driver.gain_session(generation)?;
            ensure!(
                driver.preamp_scope.routes[index].load(Ordering::Acquire) == route_revision
                    && owner.as_ref().is_none_or(|scope| scope.current(&driver)),
                "Input changed"
            );
            check()
        };
        current()?;
        // Follow the stereo review lock order. Keep unrelated fader/mute
        // traffic live while excluding all competing send and route writes.
        let permit = Arc::new(driver.bus_dispatch.clone().write_owned().await);
        let _window = driver
            .input_link_window
            .open(generation, [strip; 2], permit);
        // Audition writes have separate lanes. Try them in exclusive Solo
        // order before the preamp lane. Never wait while holding bus_dispatch:
        // an ordinary Solo can already hold its lane and need the bus lock.
        let _solo = driver.target_solo_write.try_lock().context("Solo busy")?;
        let _key = driver
            .key_listen_write
            .try_lock()
            .context("Key listen busy")?;
        let _processor = driver.processor_lane.write().await;
        let _preamp = driver.preamp_write.lock().await;
        let _mix = driver.input_mix_lanes[index].reviewed(mix_revision).await?;
        let _output = driver.output_route_write.lock().await;
        let session = driver.session().await?.as_ref().unwrap().clone();
        current()?;
        ensure!(!driver.read_stereo_link(strip).await?, "Input link changed");
        for send in &path.sends {
            ensure!(
                driver.bus_control_members(send.buses[0]).await?.as_ref() == Some(&send.buses),
                "Monitor pair changed"
            );
        }
        ensure!(
            capture(driver.model_facts(), &session, strip, physical).await? == *before,
            "Signal path changed"
        );
        let rx = StdMutex::new(observer.finish().await.context("Signal path changed")?);
        let mut expected = (*before).clone();
        let mut physical_refresh = None;
        for (fields, paths, value, db) in moves {
            let verify = || {
                current()?;
                for send in &path.sends {
                    let pair = usize::from((send.slot - 1) / 2);
                    ensure!(
                        driver.bus_link_cache.lock().unwrap()[pair]
                            .1
                            .is_some_and(|(at, linked)| linked == (send.buses.len() == 2)
                                && at.elapsed() <= Duration::from_secs(5)),
                        "Monitor pair changed"
                    );
                    driver.authorize_send(
                        strip,
                        send.slot.into(),
                        Some(&|members| {
                            ensure!(
                                members.strip_prefix(&[strip]) == Some(send.buses.as_slice()),
                                "Send scope changed"
                            );
                            Ok(())
                        }),
                    )?;
                }
                drain(&mut rx.lock().unwrap(), &expected).context("Signal path changed")
            };
            // The path sweep can be long. Verify the interface again next
            // to dispatch without relying on the background settings cache.
            if driver.usb_audio() {
                prefs::require_full_usb(&session).await?;
            }
            if let Some(scope) = &owner {
                analog::confirm(&session, &expected, strip, scope.head()).await?;
            }
            let guard = driver.session().await?;
            ensure!(
                Arc::ptr_eq(&session, guard.as_ref().unwrap()),
                "Mixer session changed"
            );
            session
                .send_checked(&paths[0], vec![OscType::Float(value)], &verify)
                .await?;
            drop(guard);
            progress.attempted += 1;
            progress.pending = Some(fields[0].clone());
            let observed = if let Some(scope) = owner.as_ref().filter(|_| paths[0] == path.level) {
                physical_refresh = Some(scope.dispatched(&driver));
                analog::readback(&session, &paths[0], db, &expected, &rx).await?
            } else {
                OscType::Float(value)
            };
            for addr in paths {
                expected.values.insert(addr.clone(), observed.clone());
            }
            // Parent records and individual leaves must agree on the changed
            // value and every linked leg. Ordered updates catch edit/revert.
            let sampled = Instant::now();
            ensure!(
                capture(driver.model_facts(), &session, strip, physical).await? == expected,
                "Review mixer readback"
            );
            drain(&mut rx.lock().unwrap(), &expected).context("Signal path changed")?;
            progress.confirmed += 1;
            progress.pending = None;
            for field in fields {
                progress.readbacks.push(Readback {
                    key: key.clone(),
                    field: field.clone(),
                    value: db,
                    started: sampled,
                });
            }
            current()?;
        }
        if let Some(write) = physical_refresh {
            write.confirmed(strip);
        }
        Ok(())
    }
}
