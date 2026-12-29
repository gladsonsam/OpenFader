//! The strips that hold an effect of the rack, by their pre and post inserts.
//! The search for changes already reads whole strips, so it tells most of this
//! without a request of its own.
use crate::{
    inserts::{self, SLOTS},
    mapping::{mapping, root, TOPOLOGY},
    WingDriver, QUERY_TIMEOUT,
};
use anyhow::{ensure, Context};
use openfader_core::{
    destinations::DestinationControl,
    effect_inserts::{Insert, Point, Rack},
    StripId,
};
use openfader_transport::OscSession;
use rosc::{OscMessage, OscType};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{atomic::Ordering, Arc, OnceLock},
    time::Instant,
};

/// A post insert with another mode is no effect insert.
const EFFECT_MODE: &str = "FX";

/// The parts of one insert, below the strip. A channel uses its post insert
/// for an effect or for automix.
struct Place {
    strip: StripId,
    on: String,
    effect: String,
    mode: Option<String>,
}

/// Every insert point, always in the same order.
fn places() -> &'static [Place] {
    static PLACES: OnceLock<Vec<Place>> = OnceLock::new();
    PLACES.get_or_init(find_places)
}

fn find_places() -> Vec<Place> {
    let path = |strip, param| mapping(strip, param).ok().map(|m| m.path);
    let place = |strip, on, effect, mode| {
        Some(Place {
            strip,
            on: path(strip, on)?,
            effect: path(strip, effect)?,
            mode: path(strip, mode),
        })
    };
    (0..crate::mapping::STRIPS as u16)
        .map(StripId)
        .flat_map(|strip| {
            [
                place(strip, inserts::PRE_ON, inserts::PRE_SLOT, ""),
                place(
                    strip,
                    inserts::POST_ON,
                    inserts::POST_SLOT,
                    inserts::POST_MODE,
                ),
            ]
        })
        .flatten()
        .collect()
}

pub(crate) fn points() -> Vec<Point> {
    let point = |place: &Place| {
        let index = usize::from(place.strip.0);
        let family = TOPOLOGY.iter().find(|f| f.contains(index))?;
        Some(Point {
            strip: openfader_core::strip_key_for_index(TOPOLOGY, index)?,
            name: format!("{} {}", family.name_prefix, index - family.first + 1),
            switch: place.on.clone(),
        })
    };
    // The place in this list is the number of a point, so none may be missing.
    let points: Option<Vec<_>> = places().iter().map(point).collect();
    points.unwrap_or_default()
}

/// None when this is no known word.
fn slot_of(effect: &str, mode: Option<&str>) -> Option<Option<u8>> {
    if mode.is_some_and(|mode| mode != EFFECT_MODE) {
        return Some(None);
    }
    let slot = SLOTS.iter().position(|name| *name == effect)?;
    Some((slot > 0).then_some(slot as u8))
}

fn switch_of(on: &str) -> Option<bool> {
    match on {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

/// A reply holds the text, the position and the value. A change that the mixer
/// reports holds the value alone.
fn switch_in(args: &[OscType]) -> Option<bool> {
    match args {
        [OscType::Int(on @ 0..=1)] | [_, _, OscType::Int(on @ 0..=1)] => Some(*on == 1),
        _ => None,
    }
}

pub(crate) struct InsertRack {
    session: Arc<OscSession>,
    /// By the address of the switch.
    places: HashMap<&'static str, &'static Place>,
}

impl InsertRack {
    pub(crate) fn new(session: Arc<OscSession>) -> Self {
        let places = places().iter().map(|place| (place.on.as_str(), place));
        Self {
            session,
            places: places.collect(),
        }
    }

    async fn value(&self, path: &str) -> anyhow::Result<Vec<OscType>> {
        let message = self
            .session
            .query_with_args_timeout(path, vec![], QUERY_TIMEOUT, crate::shared_reads::is_value)
            .await?;
        Ok(message.args)
    }

    async fn word(&self, path: &str) -> anyhow::Result<String> {
        match self.value(path).await?.as_slice() {
            [OscType::String(word), ..] => Ok(word.clone()),
            other => anyhow::bail!("WING: expected a name for {path}, got {other:?}"),
        }
    }
}

impl Rack for InsertRack {
    async fn read(&self, point: &Point) -> anyhow::Result<Insert> {
        let place = self.places.get(point.switch.as_str());
        let place = place.context("WING: no such insert")?;
        let mode = async {
            match &place.mode {
                Some(path) => self.word(path).await.map(Some),
                None => Ok(None),
            }
        };
        let (on, effect, mode) =
            futures::try_join!(self.value(&place.on), self.word(&place.effect), mode)?;
        let on = switch_in(&on)
            .with_context(|| format!("WING: expected a switch, got {on:?}"))?;
        let slot = slot_of(&effect, mode.as_deref()).context("WING: unknown insert effect")?;
        Ok(Insert { slot, on })
    }

    async fn switch(
        &self,
        point: &Point,
        on: bool,
        admit: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let value = vec![OscType::Int(on.into())];
        self.session.send_checked(&point.switch, value, admit).await
    }
}

impl WingDriver {
    /// Follow the replies to single settings. The effect of a post insert that
    /// can also be automix needs its mode, which only the whole strip tells.
    pub(crate) fn note_inserts(&self) -> impl Fn(Instant, &OscMessage) + Send + 'static {
        let inserts = self.inserts.clone();
        let mut known = HashMap::new();
        for (index, place) in places().iter().enumerate() {
            known.insert(place.on.as_str(), (index, true));
            if place.mode.is_none() {
                known.insert(place.effect.as_str(), (index, false));
            }
        }
        move |at, msg| match (known.get(msg.addr.as_str()), msg.args.as_slice()) {
            (Some((index, true)), args) => {
                if let Some(on) = switch_in(args) {
                    inserts.note(*index, None, Some(on), at);
                }
            }
            (Some((index, false)), [OscType::String(effect), ..]) => {
                if let Some(slot) = slot_of(effect, None) {
                    inserts.note(*index, Some(slot), None, at);
                }
            }
            _ => {}
        }
    }

    /// Take the inserts out of the settings of a whole strip.
    pub(crate) fn learn_inserts(
        &self,
        strip: StripId,
        settings: &BTreeMap<String, &str>,
        since: Instant,
    ) {
        let Ok((base, _)) = root(strip) else { return };
        let value = |path: &str| {
            let below = path.strip_prefix(&base)?.strip_prefix('/')?;
            settings.get(below).copied()
        };
        for (index, place) in places().iter().enumerate() {
            if place.strip != strip {
                continue;
            }
            let mode = match &place.mode {
                Some(path) => match value(path) {
                    Some(mode) => Some(mode),
                    None => continue,
                },
                None => None,
            };
            let slot = value(&place.effect).and_then(|effect| slot_of(effect, mode));
            let on = value(&place.on).and_then(switch_of);
            if let (Some(slot), Some(on)) = (slot, on) {
                self.inserts.note(index, Some(slot), Some(on), since);
            }
        }
    }

    pub(crate) async fn write_effect_insert(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[DestinationControl],
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<DestinationControl> {
        self.ensure_writable()?;
        ensure!(
            control == openfader_core::effect_inserts::CONTROL,
            "WING: unknown effect control {control:?}"
        );
        let session = self.session()?;
        let _guard = self.writes.read().await;
        self.ensure_current(&session)?;
        let rack = InsertRack::new(session);
        let written = self
            .inserts
            .write(&rack, target, value, expected, snapshot, check)
            .await;
        // The browser of all settings must not trust what it read before.
        self.native_revision.fetch_add(1, Ordering::AcqRel);
        written
    }
}
